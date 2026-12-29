//! Keeps the desktop list view alive when another process sends a pointer-taking LVM_*
//! message: comctl32 never marshals these, so a 32-bit app querying icon positions passes
//! its own address (observed: LVM_GETITEMPOSITION, lParam 0x808e0000) and comctl32 faults
//! while writing the result. Reject any fixed-size output whose buffer is not writable here.
use super::*;

unsafe fn writable(p: isize, need: usize) -> bool {
    use windows_sys::Win32::System::Memory::*;
    if p <= 0 { return false; }
    let mut mbi: MEMORY_BASIC_INFORMATION = std::mem::zeroed();
    if VirtualQuery(p as *const _, &mut mbi, std::mem::size_of::<MEMORY_BASIC_INFORMATION>()) == 0 { return false; }
    if mbi.State != MEM_COMMIT { return false; }
    let prot = mbi.Protect & 0xff;
    let ok = matches!(prot, PAGE_READWRITE | PAGE_WRITECOPY | PAGE_EXECUTE_READWRITE | PAGE_EXECUTE_WRITECOPY);
    let start = mbi.BaseAddress as usize;
    ok && (p as usize).saturating_add(need) <= start.saturating_add(mbi.RegionSize)
}

/// Bytes comctl32 writes through lParam for fixed-size output messages; None = not guarded.
fn need_bytes(m: u32, wp: WPARAM) -> Option<usize> {
    match m {
        LVM_GETITEMPOSITION | LVM_GETORIGIN => Some(8),
        LVM_GETITEMRECT | LVM_GETVIEWRECT => Some(16),
        LVM_HITTEST | LVM_SUBITEMHITTEST => Some(24), // LVHITTESTINFO (64-bit: pt + 3 ints + pad)
        LVM_GETWORKAREAS => Some(wp.saturating_mul(16)),
        _ => None,
    }
}

pub(super) unsafe fn guard(m: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    let need = need_bytes(m, wp)?;
    if need == 0 { return None; }
    (!writable(lp, need)).then_some(0)
}
