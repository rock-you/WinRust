//! GDI and USER object counts of this process, for leak selftests. The shell is drawn with GDI end to end,
//! and the per-process ceiling of 10,000 objects turns a slow leak into a dead UI hours later. The invariant
//! a selftest asserts: open and close the surface under test N times, and the counts return to their
//! baseline (winrust_common::gdi::current_counts). The live test below is the pattern itself: 500
//! create/destroy cycles must leave the counts where they started.

#![allow(unsafe_op_in_unsafe_fn)]
use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetGuiResources, GR_GDIOBJECTS, GR_USEROBJECTS};

/// (GDI objects, USER objects) held by this process right now.
pub fn current_counts() -> (u32, u32) {
    let h = unsafe { GetCurrentProcess() };
    unsafe { (GetGuiResources(h, GR_GDIOBJECTS), GetGuiResources(h, GR_USEROBJECTS)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn create_destroy_cycles_return_to_the_baseline() {
        let (g0, u0) = current_counts();
        for _ in 0..500 {
            unsafe {
                use windows_sys::Win32::Graphics::Gdi::{CreateFontW, CreatePen, CreateSolidBrush, DeleteObject, PS_SOLID};
                let b = CreateSolidBrush(0x00FF0000);
                let p = CreatePen(PS_SOLID, 1, 0);
                let f = CreateFontW(-12, 0, 0, 0, 400, 0, 0, 0, 0, 0, 0, 0, 0, [0u16; 1].as_ptr());
                DeleteObject(b);
                DeleteObject(p);
                DeleteObject(f);
            }
        }
        let (g1, u1) = current_counts();
        // other tests may run in parallel; a leaked cycle would move the count by 500, noise stays small
        assert!((g1 as i32 - g0 as i32).abs() <= 3, "GDI objects drifted {} -> {} over 500 cycles", g0, g1);
        assert!((u1 as i32 - u0 as i32).abs() <= 3, "USER objects drifted {} -> {} over 500 cycles", u0, u1);
    }
}
