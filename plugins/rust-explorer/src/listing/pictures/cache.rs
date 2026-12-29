//! Pure caches and algorithms for `listing::pictures`: bounded, visit-weighted thumbnail cache across A->B->A navigation,
//! bounded negative thumbnail cache, dirty-range merging, and viewport-distance eviction (#3040).

use crate::Row;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::Path;

/// Key identifying a cached real thumbnail's content and physical pixel edge.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct ThumbKey {
    pub path: String,
    pub time: u64,
    pub size: u64,
    pub px: i32,
}

/// Key identifying a file/folder checked to have no genuine Shell thumbnail at physical pixel size `px`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct NegKey {
    pub path: String,
    pub time: u64,
    pub size: u64,
    pub px: i32,
}

/// Normalizes a filesystem path into a case-folded cache key.
pub(super) fn norm_path_key(path: &Path) -> String {
    path.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_lowercase()
}

/// Keep well-used folders warm without retaining any GDI handles. At equal visit scores the
/// oldest picture goes first, including when one large folder fills the whole cache.
const MAX_PICTURES: usize = 2700;

type Priority = (u32, u64); // visit score, then insertion number
struct Picture { priority: Priority, pixels: Box<[u32]> }

pub(super) struct WarmThumbCache {
    cap: usize,
    bytes: usize,
    next: u64,
    map: HashMap<ThumbKey, Picture>,
    by_path: HashMap<String, Vec<ThumbKey>>,
    order: BTreeMap<Priority, ThumbKey>,
    scores: HashMap<String, u32>,
}

// Already normalized by norm_path_key. A drive root uses "c:" in both caches.
fn parent(path: &str) -> &str { path.rsplit_once('\\').map_or("", |(dir, _)| dir) }

impl WarmThumbCache {
    pub(super) fn new(cap: usize) -> Self {
        Self { cap, bytes: 0, next: 0, map: HashMap::new(), by_path: HashMap::new(), order: BTreeMap::new(), scores: HashMap::new() }
    }

    /// Rank once per navigation, including warm hits. Draining a thumbnail needs no folder-history
    /// lock and never scans all the other folders looking for a victim.
    pub(super) fn visit(&mut self, dir: String, score: impl Fn(&str) -> f32) {
        // Nonnegative finite scores sort in the same order as their unsigned bit patterns.
        let rank = |name: &str| score(name).abs().to_bits();
        self.scores.clear();
        let current = rank(&dir);
        self.scores.insert(dir, current);
        for (key, pic) in &mut self.map {
            let name = parent(&key.path);
            let value = match self.scores.get(name) {
                Some(&s) => s,
                None => {
                    let s = rank(name);
                    self.scores.insert(name.to_owned(), s);
                    s
                }
            };
            if pic.priority.0 == value { continue; }
            self.order.remove(&pic.priority);
            pic.priority.0 = value;
            self.order.insert(pic.priority, key.clone());
        }
    }

    pub(super) fn clear(&mut self) {
        self.map.clear();
        self.by_path.clear();
        self.order.clear();
        self.bytes = 0;
    }

    pub(super) fn contains(&self, key: &ThumbKey) -> bool { self.map.contains_key(key) }

    pub(super) fn get(&self, key: &ThumbKey) -> Option<&[u32]> { self.map.get(key).map(|p| p.pixels.as_ref()) }

    fn remove(&mut self, key: &ThumbKey) {
        let Some(p) = self.map.remove(key) else { return };
        self.bytes -= p.pixels.len() * 4;
        self.order.remove(&p.priority);
        if let Some(keys) = self.by_path.get_mut(&key.path) {
            keys.retain(|k| k != key);
            if keys.is_empty() { self.by_path.remove(&key.path); }
        }
    }

    pub(super) fn remove_path(&mut self, path_key: &str) {
        if let Some(keys) = self.by_path.remove(path_key) {
            for k in keys { self.remove(&k); }
        }
    }

    /// Check the entire cost first. If a large picture would displace a more popular folder,
    /// leave even the smaller, less popular pictures intact.
    fn make_room(&mut self, score: u32, add: usize) -> bool {
        let mut free = self.cap - self.bytes;
        let mut victims = Vec::new();
        for (&(rank, _), key) in &self.order {
            if free >= add && self.map.len() - victims.len() < MAX_PICTURES { break; }
            if rank > score { return false; }
            free += self.map[key].pixels.len() * 4;
            victims.push(key.clone());
        }
        for key in victims { self.remove(&key); }
        true
    }

    pub(super) fn insert(&mut self, key: ThumbKey, pixels: Box<[u32]>) {
        let add = pixels.len().saturating_mul(4);
        if add == 0 || add > self.cap { return; }
        self.remove(&key);
        let score = self.scores.get(parent(&key.path)).copied().unwrap_or(0);
        if !self.make_room(score, add) { return; }
        self.next += 1;
        let priority = (score, self.next);
        self.bytes += add;
        self.order.insert(priority, key.clone());
        self.by_path.entry(key.path.clone()).or_default().push(key.clone());
        self.map.insert(key, Picture { priority, pixels });
    }

    #[cfg(test)]
    pub(super) fn bytes(&self) -> usize { self.bytes }
}

/// Bounded negative cache of items known to lack a Shell thumbnail, indexed by path for O(1) invalidation.
pub(super) struct NegativeCache {
    cap: usize,
    len: usize,
    by_path: HashMap<String, HashSet<(u64, u64, i32)>>,
    order: VecDeque<NegKey>,
}

impl NegativeCache {
    pub(super) fn new(cap: usize) -> Self {
        Self { cap, len: 0, by_path: HashMap::new(), order: VecDeque::new() }
    }

    pub(super) fn clear(&mut self) {
        self.by_path.clear();
        self.order.clear();
        self.len = 0;
    }

    pub(super) fn contains(&self, key: &NegKey) -> bool {
        self.by_path.get(&key.path).is_some_and(|s| s.contains(&(key.time, key.size, key.px)))
    }

    pub(super) fn insert(&mut self, key: NegKey) {
        if self.contains(&key) { return; }
        while self.len >= self.cap {
            let Some(evict) = self.order.pop_front() else { break };
            if let Some(s) = self.by_path.get_mut(&evict.path) && s.remove(&(evict.time, evict.size, evict.px)) {
                self.len -= 1;
                if s.is_empty() { self.by_path.remove(&evict.path); }
            }
        }
        self.by_path.entry(key.path.clone()).or_default().insert((key.time, key.size, key.px));
        self.len += 1;
        self.order.push_back(key);
        if self.order.len() > self.cap.saturating_mul(2) {
            self.order.retain(|k| self.by_path.get(&k.path).is_some_and(|s| s.contains(&(k.time, k.size, k.px))));
        }
    }

    pub(super) fn remove_path(&mut self, path_key: &str) {
        if let Some(removed) = self.by_path.remove(path_key) {
            self.len = self.len.saturating_sub(removed.len());
        }
    }
}

/// Which row gives its picture up for that of `row`: the one furthest from the screen, if it is further than `row`.
pub(super) fn victim(rows: &[Row], row: usize, away: impl Fn(usize) -> usize) -> Option<usize> {
    let far = (0..rows.len()).filter(|&i| rows[i].thumb >= 0).max_by_key(|&i| away(i))?;
    (away(far) > away(row)).then_some(far)
}

/// Merges row indices into sorted inclusive `(first, last)` ranges for batched `LVM_REDRAWITEMS`.
pub(crate) fn merge_ranges(rows: &[usize]) -> Vec<(usize, usize)> {
    if rows.is_empty() { return Vec::new(); }
    let mut sorted = rows.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    let mut out = Vec::new();
    let (mut start, mut end) = (sorted[0], sorted[0]);
    for &r in &sorted[1..] {
        if r == end + 1 {
            end = r;
        } else {
            out.push((start, end));
            (start, end) = (r, r);
        }
    }
    out.push((start, end));
    out
}

/// Extracts top-down 32-bit BGRA pixels of `bmp` (`px x px`) via `GetDIBits` with negative `biHeight`.
/// Using `GetDIBits` avoids Windows normalizing `DIBSECTION.dsBmih.biHeight` to positive on top-down DIBs.
pub(super) unsafe fn dib_to_pixels(bmp: isize, px: i32) -> Option<Box<[u32]>> {
    use windows_sys::Win32::Graphics::Gdi::*;
    if bmp == 0 || px <= 0 { return None; }
    let mut bm: BITMAP = unsafe { std::mem::zeroed() };
    if unsafe { GetObjectW(bmp as _, std::mem::size_of::<BITMAP>() as i32, &mut bm as *mut _ as _) } == 0 { return None; }
    if bm.bmWidth != px || bm.bmHeight.abs() != px { return None; }
    let n = (px as usize).checked_mul(px as usize)?;
    let mut out = vec![0u32; n].into_boxed_slice();
    let mut bi: BITMAPINFO = unsafe { std::mem::zeroed() };
    bi.bmiHeader = BITMAPINFOHEADER {
        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: px,
        biHeight: -px, // explicitly request top-down pixel order expected by pixels_to_hbitmap
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB,
        ..unsafe { std::mem::zeroed() }
    };
    let dc = unsafe { CreateCompatibleDC(std::ptr::null_mut()) };
    if dc.is_null() { return None; }
    let lines = unsafe { GetDIBits(dc, bmp as _, 0, px as u32, out.as_mut_ptr() as _, &mut bi, DIB_RGB_COLORS) };
    unsafe { DeleteDC(dc); }
    (lines == px).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warm_cache_evicts_oldest_within_byte_budget() {
        let mut c = WarmThumbCache::new(128);
        let mk = |p: &str| ThumbKey { path: p.into(), time: 1, size: 10, px: 4 };
        let px = |v: u32| vec![v; 16].into_boxed_slice(); // 64 bytes
        c.insert(mk("a"), px(1));
        c.insert(mk("b"), px(2));
        assert_eq!(c.bytes(), 128);
        // Re-inserting `a` refreshes its FIFO position so `b` is evicted before `a`.
        c.insert(mk("a"), px(11));
        assert_eq!(c.bytes(), 128);
        c.insert(mk("c"), px(3));
        assert!(!c.contains(&mk("b")), "older `b` must be evicted ahead of refreshed `a`");
        assert_eq!(c.get(&mk("a")).unwrap()[0], 11);
        assert_eq!(c.get(&mk("c")).unwrap()[0], 3);
        c.remove_path("a");
        assert!(!c.contains(&mk("a")));
        assert_eq!(c.bytes(), 64);
    }

    fn photo(path: &str) -> ThumbKey { ThumbKey { path: norm_path_key(Path::new(path)), time: 1, size: 10, px: 4 } }

    #[test]
    fn a_revisit_protects_warm_hits_and_equal_scores_keep_fifo_order() {
        let mut c = WarmThumbCache::new(128);
        let (a, b, d) = (photo(r"C:\Often\a"), photo(r"c:\once\b"), photo(r"c:\new\d"));
        let pixels = || vec![0; 16].into_boxed_slice();
        c.visit(r"c:\often".into(), |_| 1.0);
        c.insert(a.clone(), pixels());
        c.visit(r"c:\once".into(), |_| 1.0);
        c.insert(b.clone(), pixels());
        let score = |p: &str| if p == r"c:\often" { 3.0 } else { 1.0 };
        c.visit(r"c:\often".into(), score);
        assert!(c.get(&a).is_some()); // no re-insertion on a cache hit
        c.visit(r"c:\new".into(), score);
        c.insert(d.clone(), pixels());
        assert!(c.contains(&a) && c.contains(&d) && !c.contains(&b));
        assert!(!c.by_path.contains_key(&b.path));
        assert_eq!(c.bytes(), 128);
    }

    #[test]
    fn a_rare_folder_cannot_displace_a_frequent_one_even_partway() {
        let mut c = WarmThumbCache::new(256);
        let (a, b) = (photo(r"C:\a"), photo(r"\\nas\photos\b"));
        let big = ThumbKey { px: 8, ..photo(r"C:\new\big") };
        let score = |p: &str| if p == "c:" { 5.0 } else { 1.0 };
        c.visit("c:".into(), score);
        c.insert(a.clone(), vec![0; 16].into_boxed_slice());
        c.visit(r"\\nas\photos".into(), score);
        c.insert(b.clone(), vec![0; 16].into_boxed_slice());
        c.visit(r"c:\new".into(), score);
        c.insert(big.clone(), vec![0; 64].into_boxed_slice());
        assert!(c.contains(&a) && c.contains(&b) && !c.contains(&big));
        assert_eq!(c.bytes(), 128);
        c.visit(r"c:\new".into(), |_| 1.0);
        c.insert(big.clone(), vec![0; 64].into_boxed_slice());
        assert!(c.contains(&big) && !c.contains(&a) && !c.contains(&b));
        assert_eq!(c.bytes(), 256);
    }

    #[test]
    fn warm_pictures_are_count_limited_and_invalidation_removes_all_sizes() {
        let mut c = WarmThumbCache::new(48 << 20);
        for i in 0..=MAX_PICTURES {
            c.insert(photo(&format!(r"C:\photos\{i}")), vec![0; 16].into_boxed_slice());
        }
        assert_eq!(c.map.len(), MAX_PICTURES);
        assert!(!c.contains(&photo(r"C:\photos\0")));
        let key = photo(r"C:\photos\2");
        c.insert(ThumbKey { px: 8, ..key.clone() }, vec![0; 64].into_boxed_slice());
        assert!(!c.contains(&ThumbKey { size: 11, ..key.clone() }));
        c.remove_path(&key.path);
        assert_eq!(c.map.len(), MAX_PICTURES - 2);
        assert_eq!(c.bytes(), (MAX_PICTURES - 2) * 64);
        assert_eq!(c.order.len(), MAX_PICTURES - 2);
        c.clear();
        assert!(c.order.is_empty() && c.by_path.is_empty() && c.map.is_empty());
        assert_eq!(c.bytes(), 0);
    }

    #[test]
    fn negative_cache_is_bounded_and_invalidates_by_stamp_size_or_path() {
        let mut n = NegativeCache::new(2);
        let k1 = NegKey { path: "c:\\a.txt".into(), time: 1, size: 10, px: 128 };
        let k2 = NegKey { path: "c:\\b.txt".into(), time: 1, size: 20, px: 128 };
        let k3 = NegKey { path: "c:\\c.txt".into(), time: 1, size: 30, px: 128 };
        n.insert(k1.clone());
        n.insert(k2.clone());
        assert!(n.contains(&k1));
        assert!(!n.contains(&NegKey { time: 2, ..k1.clone() }), "mtime change invalidates negative hit");
        assert!(!n.contains(&NegKey { px: 256, ..k1.clone() }), "different pixel size must not reuse negative hit");
        n.insert(k3.clone());
        assert!(!n.contains(&k1), "oldest entry evicted at capacity");
        n.remove_path("c:\\b.txt");
        assert!(!n.contains(&k2) && n.contains(&k3));
    }

    #[test]
    fn dib_to_pixels_preserves_top_down_orientation_without_vertical_flip() {
        // Asymmetric 4x4 top-down image: top two rows red (0xFFFF0000), bottom two rows blue (0xFF0000FF).
        let mut src = [0u32; 16];
        for px in &mut src[..8] { *px = 0xFFFF_0000; }
        for px in &mut src[8..] { *px = 0xFF00_00FF; }
        unsafe {
            let bmp1 = crate::desk_icons::pixels_to_hbitmap(&src, 4) as isize;
            assert_ne!(bmp1, 0);
            let extracted = dib_to_pixels(bmp1, 4).expect("extracts top-down DIB");
            windows_sys::Win32::Graphics::Gdi::DeleteObject(bmp1 as _);
            assert_eq!(&extracted[..8], &[0xFFFF_0000; 8], "top rows must remain red (not flipped)");
            assert_eq!(&extracted[8..], &[0xFF00_00FF; 8], "bottom rows must remain blue (not flipped)");

            // Round-trip back into an HBITMAP and re-extract to confirm idempotency across A->B->A cache replays.
            let bmp2 = crate::desk_icons::pixels_to_hbitmap(&extracted, 4) as isize;
            assert_ne!(bmp2, 0);
            let round = dib_to_pixels(bmp2, 4).expect("round-trip extraction");
            windows_sys::Win32::Graphics::Gdi::DeleteObject(bmp2 as _);
            assert_eq!(&*round, &src);
        }
    }
}
