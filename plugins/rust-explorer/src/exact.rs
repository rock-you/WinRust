//! Files whose name an ordinary path cannot say. Windows drops a dot or a space at the end of a name, so `C:\x\foo.` is
//! `C:\x\foo`: deleting the first removed the second. The `\\?\` form is taken literally. The functions here are std::fs
//! with such paths put into that form; every job that reads, writes or deletes a user's file uses them as `fs`.
//! And names with half of a surrogate pair, which a row's String cannot hold: `show_name` writes them so that `row_path` finds the
//! same file again, not a neighbour that really has U+FFFD in its name.
use std::{borrow::Cow, ffi::{OsStr, OsString}, io, os::windows::ffi::{OsStrExt, OsStringExt}, path::{Component, Path, PathBuf, Prefix}};
pub(crate) use std::fs::OpenOptions; // its open() needs exact() by hand
use std::fs::{Metadata, Permissions, ReadDir};

fn odd(name: &OsStr) -> bool {
    let b = name.as_encoded_bytes();
    let stem = b.split(|&c| c == b'.').next().unwrap_or(b).trim_ascii_end();
    b.ends_with(b".") || b.ends_with(b" ") || std::str::from_utf8(stem).is_ok_and(winrust_common::files::is_device_name)
}

/// `p`, in the `\\?\` form when Windows would read it as another path.
pub(crate) fn exact(p: &Path) -> Cow<'_, Path> {
    if !p.components().any(|c| matches!(c, Component::Normal(n) if odd(n))) { return Cow::Borrowed(p); }
    let mut parts = p.components();
    let (Some(Component::Prefix(pre)), Some(Component::RootDir)) = (parts.next(), parts.next()) else { return Cow::Borrowed(p) };
    let mut out = match pre.kind() {
        Prefix::Disk(d) => OsString::from(format!(r"\\?\{}:", d as char)),
        Prefix::UNC(server, share) => {
            let mut s = OsString::from(r"\\?\UNC\");
            s.push(server);
            s.push(r"\");
            s.push(share);
            s
        }
        _ => return Cow::Borrowed(p), // already literal, or a device
    };
    for c in parts {
        let Component::Normal(n) = c else { return Cow::Borrowed(p) }; // ".." means nothing in a literal path
        out.push(r"\");
        out.push(n);
    }
    Cow::Owned(out.into())
}

/// Windows' shell takes no literal paths: it cannot be asked about this file at all.
pub(crate) fn beyond_shell(p: &Path) -> bool { matches!(exact(p), Cow::Owned(_)) }

macro_rules! same_as_std {
    ($($name:ident -> $out:ty),*) => { $(pub(crate) fn $name(p: impl AsRef<Path>) -> io::Result<$out> { std::fs::$name(exact(p.as_ref())) })* };
}
same_as_std!(metadata -> Metadata, symlink_metadata -> Metadata, read_dir -> ReadDir, canonicalize -> PathBuf, read -> Vec<u8>,
    create_dir -> (), create_dir_all -> (), remove_file -> (), remove_dir -> (), remove_dir_all -> ());

pub(crate) struct File;
impl File {
    pub(crate) fn open(p: impl AsRef<Path>) -> io::Result<std::fs::File> { std::fs::File::open(exact(p.as_ref())) }
    pub(crate) fn create(p: impl AsRef<Path>) -> io::Result<std::fs::File> { std::fs::File::create(exact(p.as_ref())) }
}

pub(crate) fn set_permissions(p: &Path, perm: Permissions) -> io::Result<()> { std::fs::set_permissions(exact(p), perm) }
pub(crate) fn is_dir(p: &Path) -> bool { metadata(p).is_ok_and(|m| m.is_dir()) }

/// Renames inside its folder what the shell cannot; never onto another file.
pub(crate) fn rename_in_place(from: &Path, name: &str) -> io::Result<()> {
    let name = name.trim_end_matches(['.', ' ']); // as the shell does: no new names of this kind
    let mut parts = Path::new(name).components();
    if !matches!((parts.next(), parts.next()), (Some(Component::Normal(n)), None) if n == name) { return Err(io::ErrorKind::InvalidInput.into()); }
    let to = from.with_file_name(name);
    if symlink_metadata(&to).is_ok() && !crate::jobs::is_itself(from, &to) { return Err(io::Error::from_raw_os_error(183)); } // ERROR_ALREADY_EXISTS
    std::fs::rename(exact(from), exact(&to))
}

/// The name for a row: half a surrogate pair becomes U+FFFD and its four hex digits.
pub(crate) fn show_name(name: &OsStr) -> String {
    if let Some(s) = name.to_str() { return s.to_string(); }
    char::decode_utf16(name.encode_wide()).fold(String::new(), |mut s, c| {
        match c {
            Ok(c) => s.push(c),
            Err(e) => s += &format!("\u{FFFD}{:04X}", e.unpaired_surrogate()),
        }
        s
    })
}

/// The file of a row of `dir`, see `show_name`.
pub(crate) fn row_path(dir: &Path, name: &str) -> PathBuf {
    let plain = dir.join(name);
    if !name.contains('\u{FFFD}') { return plain; }
    let mut parts = name.split('\u{FFFD}');
    let mut wide: Vec<u16> = parts.next().unwrap_or_default().encode_utf16().collect();
    for part in parts {
        let half = part.get(..4).and_then(|h| u16::from_str_radix(h, 16).ok()).filter(|u| (0xD800..0xE000).contains(u));
        wide.push(half.unwrap_or(0xFFFD));
        wide.extend(part[if half.is_some() { 4 } else { 0 }..].encode_utf16());
    }
    let real = dir.join(OsString::from_wide(&wide));
    match (symlink_metadata(&plain).is_ok(), real != plain && symlink_metadata(&real).is_ok()) {
        (true, true) => dir.join("?"), // both exist and the row does not say which: no file rather than the wrong one
        (false, true) => real,
        _ => plain,
    }
}
