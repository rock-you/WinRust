use windows_sys::Win32::{
    System::DataExchange::GlobalGetAtomNameW,
    UI::{Shell::SHFreeShared, WindowsAndMessaging::WM_USER},
};

pub(super) const SHARED_DELIVERY: u32 = WM_USER + 238;

const MARC: u64 = u64::from_le_bytes(*b"MARC\0\0\0\0");
const NAME_LEN: usize = 32;

fn addressed_to(name: &[u16], pid: u32) -> bool {
    if name.len() != NAME_LEN || !name.iter().all(|c| (33..=96).contains(c)) {
        return false;
    }
    let mut words = [0u64; 3];
    for (i, &c) in name.iter().enumerate() {
        let six_bits = u64::from((c - 32) & 63);
        let bit = i * 6;
        let shift = bit % 64;
        words[bit / 64] |= six_bits << shift;
        if shift > 58 {
            words[bit / 64 + 1] |= six_bits >> (64 - shift);
        }
    }
    let [tag, handle, owner] = words;
    tag == MARC && owner == u64::from(pid) && (4..=u64::from(u32::MAX)).contains(&handle) && handle & 3 == 0
}

fn is_our_transfer(token: isize) -> bool {
    if !(0xc000..=0xffff).contains(&token) {
        return false;
    }
    let mut name = [0u16; NAME_LEN + 2];
    let n = unsafe { GlobalGetAtomNameW(token as u16, name.as_mut_ptr(), name.len() as i32) } as usize;
    n == NAME_LEN && addressed_to(&name[..n], std::process::id())
}

pub(super) fn release(token: isize) -> bool {
    is_our_transfer(token) && unsafe { SHFreeShared(token as _, std::process::id()) != 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(tag: u64, handle: u64, owner: u64) -> Vec<u16> {
        let mut bits = [tag, handle, owner].into_iter().flat_map(|word| (0..64).map(move |i| (word >> i) as u16 & 1));
        (0..NAME_LEN).map(|_| {
            let n = (0..6).fold(0, |n, i| n | bits.next().unwrap() << i);
            if n == 0 { 96 } else { 32 + n }
        }).collect()
    }

    #[test]
    fn only_accepts_a_complete_transfer_for_the_recipient() {
        let mut valid = name(MARC, 0x1234, 42);
        assert!(addressed_to(&valid, 42));
        assert!(!addressed_to(&valid, 43));
        assert!(!addressed_to(&name(MARC + 1, 0x1234, 42), 42));
        for handle in [0, 5, 1 << 32] {
            assert!(!addressed_to(&name(MARC, handle, 42), 42));
        }
        assert!(!addressed_to(&valid[..31], 42));
        valid.push(96);
        assert!(!addressed_to(&valid, 42));
        valid[2] = 0;
        assert!(!addressed_to(&valid[..32], 42));
    }

    #[test]
    fn ignores_values_outside_the_string_atom_range() {
        for token in [isize::MIN, -1, 0, 1, 0xbfff, 0x10000, 0x1c000, isize::MAX] {
            assert!(!release(token));
        }
    }

    #[test]
    #[ignore = "requires Windows shell transfers backed by global atoms"]
    fn tray_releases_cross_process_transfers() {
        use std::io::Write;
        use std::process::{Command, Stdio};
        use windows_sys::Win32::UI::Shell::SHAllocShared;

        const CHILD: &str = "WINRUST_TRAY_TRANSFER_TEST_CHILD";
        if std::env::var_os(CHILD).is_some() {
            let mut input = String::new();
            std::io::stdin().read_line(&mut input).unwrap();
            let token = input.trim().parse::<isize>().unwrap();
            assert!(is_our_transfer(token));
            unsafe { crate::tray::tray_proc(std::ptr::null_mut(), SHARED_DELIVERY, 0, token); }
            assert!(!is_our_transfer(token));
            assert!(!release(token));
            return;
        }

        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "tray::delivery::tests::tray_releases_cross_process_transfers", "--ignored", "--nocapture"])
            .env(CHILD, "1").stdin(Stdio::piped()).spawn().unwrap();
        let token = unsafe { SHAllocShared(std::ptr::null(), 64, child.id()) } as isize;
        assert_ne!(token, 0);
        assert!(!is_our_transfer(token));
        writeln!(child.stdin.take().unwrap(), "{token}").unwrap();
        assert!(child.wait().unwrap().success());
    }
}
