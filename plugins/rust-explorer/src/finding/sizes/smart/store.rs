//! Local, bounded snapshots. Only volume / directory IDs and totals, never file names.
use super::{Config, Index, Node};
use std::{
    fs,
    io::{self, Write},
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

const MAGIC: &[u8; 8] = b"RXSIZE03";
const HEADER: usize = 6 * 8;
const RECORD: usize = 28; // 3 u64 + u32 count, then 4 bytes per single-link file
pub(super) const MAX_NODES: usize = 100_000;

pub(super) fn capacity(cfg: Config) -> usize {
    if cfg.persist { MAX_NODES.min((cfg.limit() - HEADER) / RECORD) } else { MAX_NODES }
}

pub(super) fn location() -> Option<PathBuf> {
    let path = PathBuf::from(std::env::var_os("LOCALAPPDATA")?);
    path.is_absolute().then(|| path.join("rust-explorer").join("smart-sizes"))
}

fn file(base: &Path, serial: u32) -> PathBuf {
    base.join(format!("{serial:08x}.rxi"))
}

fn checksum(bytes: &[u8]) -> u64 {
    use std::hash::Hasher;
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    hash.write(bytes);
    hash.finish()
}

fn encode(idx: &Index, generation: u64) -> Vec<u8> {
    let mut buf = Vec::with_capacity(HEADER + RECORD * idx.used());
    buf.extend(MAGIC);
    for v in [generation, idx.serial as u64, idx.journal, idx.next as u64] {
        buf.extend(v.to_le_bytes());
    }
    for (&id, node) in &idx.nodes {
        for v in [id, node.parent, node.bytes] {
            buf.extend(v.to_le_bytes());
        }
        buf.extend((node.singles.len() as u32).to_le_bytes());
        for v in &node.singles {
            buf.extend(v.to_le_bytes());
        }
    }
    // SIZE_UNKNOWN is not a valid folder total. These records map a
    // multi-link file ID to every cached directory containing an alias.
    for (&id, parents) in &idx.links {
        for &parent in parents {
            for v in [id, parent, crate::SIZE_UNKNOWN] {
                buf.extend(v.to_le_bytes());
            }
            buf.extend(0u32.to_le_bytes());
        }
    }
    buf.extend(checksum(&buf).to_le_bytes());
    buf
}

fn decode(data: &[u8], serial: u32, generation: u64) -> Option<Index> {
    if data.len() < HEADER
        || data.len() > HEADER + RECORD * MAX_NODES
        || !(data.len() - HEADER).is_multiple_of(4)
        || !data.starts_with(MAGIC)
    {
        return None;
    }
    let end = data.len() - 8;
    let num = |offset| u64::from_le_bytes(data[offset..offset + 8].try_into().unwrap());
    if num(8) != generation || num(16) != u64::from(serial) || num(end) != checksum(&data[..end]) {
        return None;
    }
    let mut idx = Index { serial, journal: num(24), next: num(32) as i64, persisted: num(32) as i64, ..Default::default() };
    let mut off = 40;
    while off < end {
        if end - off < RECORD {
            return None;
        }
        let count = u32::from_le_bytes(data[off + 24..off + 28].try_into().unwrap()) as usize;
        let start = off + RECORD;
        if count > (end - start) / 4 {
            return None;
        }
        let next = start + count * 4;
        let singles = data[start..next].chunks_exact(4).map(|p| u32::from_le_bytes(p.try_into().unwrap())).collect();
        let n = Node { parent: num(off + 8), bytes: num(off + 16), singles };
        idx.single_count += count;
        if n.bytes == crate::SIZE_UNKNOWN {
            if count != 0 || !idx.nodes.contains_key(&n.parent) {
                return None;
            }
            idx.links.entry(num(off)).or_default().push(n.parent);
            idx.link_count += 1;
        } else if idx.nodes.insert(num(off), n).is_some() {
            return None;
        }
        off = next;
    }
    Some(idx)
}

pub(super) fn load(base: &Path, serial: u32, cfg: Config) -> Option<Index> {
    use std::io::Read;
    let mut buf = Vec::new();
    let max = cfg.limit().min(HEADER + MAX_NODES * RECORD);
    fs::File::open(file(base, serial)).ok()?.take(max as u64 + 1).read_to_end(&mut buf).ok()?;
    if buf.len() > max {
        return None;
    }
    decode(&buf, serial, cfg.generation)
}

fn lock(base: &Path) -> io::Result<fs::File> {
    fs::create_dir_all(base)?;
    fs::File::options().write(true).create(true).truncate(false).share_mode(0).open(base.join("writer.lock"))
}

fn atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension("tmp");
    if tmp.try_exists()? {
        fs::remove_file(&tmp)?;
    }
    let mut f = fs::File::options().create_new(true).write(true).open(&tmp)?;
    let result = f.write_all(bytes);
    drop(f);
    let result = result.and_then(|_| fs::rename(&tmp, path));
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

fn prune(base: &Path, limit: u64, exclude: Option<&Path>) -> io::Result<()> {
    let mut files = vec![];
    let mut used = 0u64;
    for item in fs::read_dir(base)? {
        let item = item?;
        let path = item.path();
        if path.extension().is_none_or(|s| s != "rxi")
            || exclude == Some(&path)
            || !item.file_type()?.is_file()
            || !path.file_stem().and_then(|s| s.to_str()).is_some_and(|s| s.len() == 8 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            continue;
        }
        let m = item.metadata()?;
        used = used.saturating_add(m.len());
        files.push((m.modified()?, m.len(), path));
    }
    files.sort_unstable();
    for (_, n, path) in files {
        if used <= limit {
            break;
        }
        fs::remove_file(path)?;
        used -= n;
    }
    Ok(())
}

pub(super) fn save(base: &Path, idx: &Index, cfg: Config) -> io::Result<()> {
    let _guard = lock(base)?;
    // Another window may have disabled the option or cleared the cache.
    if !cfg.persist || Config::read(base) != cfg || idx.nodes.is_empty() {
        return Ok(());
    }
    let path = file(base, idx.serial);
    // Compare only the small header under the writer lock. If another window
    // has advanced farther, never replace its view with an older checkpoint.
    if let Ok(mut f) = fs::File::open(&path) {
        use std::io::Read;
        let mut h = [0u8; 40];
        if f.read_exact(&mut h).is_ok()
            && h.starts_with(MAGIC)
            && h[8..16] == cfg.generation.to_le_bytes()
            && h[16..24] == u64::from(idx.serial).to_le_bytes()
            && h[24..32] == idx.journal.to_le_bytes()
            && i64::from_le_bytes(h[32..40].try_into().unwrap()) > idx.next
            && load(base, idx.serial, cfg).is_some()
        {
            return Ok(());
        }
    }
    let buf = encode(idx, cfg.generation);
    let left = cfg.limit().checked_sub(buf.len()).ok_or_else(|| io::Error::other("size index exceeded its budget"))?;
    prune(base, left as u64, Some(&path))?;
    atomic(&path, &buf)
}

pub(super) fn configure(base: &Path, cfg: Config, clear: bool) -> io::Result<()> {
    let _guard = lock(base)?;
    let data = format!("{} {} {} {} {}", cfg.on as u8, cfg.persist as u8, cfg.pause as u8, cfg.mb, cfg.generation);
    atomic(&base.join("options"), data.as_bytes())?;
    prune(base, if clear || !cfg.persist { 0 } else { cfg.limit() as u64 }, None)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_torn_wrong_volume_and_old_generation() {
        let mut idx = Index { serial: 10, journal: 5, next: 7, ..Default::default() };
        idx.nodes.insert(9, Node { parent: 8, bytes: 42, ..Default::default() });
        let mut buf = encode(&idx, 4);
        assert_eq!(decode(&buf, 10, 4).unwrap().nodes[&9].bytes, 42);
        assert!(decode(&buf, 11, 4).is_none());
        assert!(decode(&buf, 10, 5).is_none());
        assert!(decode(&buf[..buf.len() - 1], 10, 4).is_none());
        buf[18] ^= 1;
        assert!(decode(&buf, 10, 4).is_none());
    }
}
