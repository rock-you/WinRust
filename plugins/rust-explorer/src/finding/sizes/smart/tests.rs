use super::*;
struct Sandbox(PathBuf);
impl Sandbox {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("rx-sizes-{}-{:?}", std::process::id(), std::thread::current().id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn off_by_default_and_clear_ends_generation() {
    let dir = Sandbox::new();
    let base = dir.0.join("cache");
    assert!(!Config::read(&base).on);
    assert!(!base.exists());
    let mut cfg = Config { on: true, generation: 1, ..Default::default() };
    store::configure(&base, cfg, false).unwrap();
    let mut idx = Index { serial: 3, journal: 9, ..Default::default() };
    idx.nodes.insert(4, Node { parent: 1, bytes: 1024, ..Default::default() });
    store::save(&base, &idx, cfg).unwrap();
    assert_eq!(store::load(&base, 3, cfg).unwrap().nodes[&4].bytes, 1024);
    let old = cfg;
    cfg.generation = 2;
    store::configure(&base, cfg, true).unwrap();
    store::save(&base, &idx, old).unwrap();
    assert!(store::load(&base, 3, old).is_none());
    cfg.persist = false;
    store::configure(&base, cfg, true).unwrap();
    store::save(&base, &idx, cfg).unwrap();
    assert!(store::load(&base, 3, cfg).is_none());
}

#[test]
fn siblings_survive_invalidation() {
    let mut idx = Index::default();
    for (id, parent) in [(1, 0), (2, 1), (3, 2), (4, 1)] {
        idx.nodes.insert(id, Node { parent, bytes: 64, ..Default::default() });
    }
    idx.invalidate(3);
    assert_eq!(idx.nodes.len(), 1);
    assert_eq!(idx.lookup(4, 1), Some(64));
    assert_eq!(idx.lookup(4, 5), None);
}

fn walk(root: &Path, parent: u64, idx: &mut Index, p: &mut Pace) -> Option<u64> {
    walk_known(root, identity(root, idx.serial)?, parent, idx, p)
}

fn pace() -> Pace {
    Pace {
        era: dir_size_era(),
        hwnd: 0,
        meter: None,
        checked: Instant::now(),
        slice: Instant::now(),
        visited: 0,
        limit: None,
        slow: false,
        cap: store::MAX_NODES,
    }
}

#[test]
fn incomplete_walk_never_returns_a_partial_size() {
    let _exclusive = SIZE_TEST.lock().unwrap_or_else(|e| e.into_inner());
    let sandbox = Sandbox::new();
    let root = &sandbox.0;
    fs::create_dir(root.join("child")).unwrap();
    fs::write(root.join("data"), [3; 32]).unwrap();
    let (_, serial, _) = journal::directory(root).unwrap();
    let mut idx = Index { serial, journal: 5, ..Default::default() };
    let mut p = pace();
    p.limit = Some(1);
    assert_eq!(walk(root, 0, &mut idx, &mut p), None);
    assert!(idx.nodes.is_empty());
    assert_eq!(walk(root, 0, &mut idx, &mut pace()), Some(32));
    let mut stale = pace();
    stale.era = stale.era.wrapping_add(1);
    assert_eq!(walk(root, 0, &mut idx, &mut stale), None);
}

#[test]
fn real_ntfs_replay() {
    let _exclusive = SIZE_TEST.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = Sandbox::new();
    let Some(j) = drive(&tmp.0).and_then(Journal::open) else {
        eprintln!("no local drive");
        return;
    };
    let Some(state) = j.query() else {
        eprintln!("no USN journal");
        return;
    };
    let serial = j.serial;
    let root = tmp.0.join("tree");
    fs::create_dir_all(root.join(r"a\b")).unwrap();
    fs::create_dir_all(root.join(r"side\keep")).unwrap();
    let file = root.join(r"a\b\sample");
    fs::write(&file, [1; 100]).unwrap();
    fs::write(root.join(r"side\keep\other"), [1; 50]).unwrap();
    let mut idx = Index { serial, journal: state.UsnJournalID, next: j.query().unwrap().NextUsn, ..Default::default() };
    let mut p = pace();
    let parent = identity(&tmp.0, serial).unwrap();
    assert_eq!(walk(&root, parent, &mut idx, &mut p), Some(150));
    assert_eq!(p.visited, 5);
    assert!(j.advance(&mut idx, p.era));
    let mut warm = pace();
    assert_eq!(walk(&root, parent, &mut idx, &mut warm), Some(150));
    assert_eq!(warm.visited, 0);
    fs::write(&file, [2; 130]).unwrap();
    assert!(j.advance(&mut idx, p.era));
    let mut update = pace();
    assert_eq!(walk(&root, parent, &mut idx, &mut update), Some(180));
    assert_eq!(update.visited, 3);
    fs::rename(&file, root.join("side/moved")).unwrap();
    assert!(j.advance(&mut idx, p.era));
    assert_eq!(walk(&root, parent, &mut idx, &mut pace()), Some(180));
    assert_eq!(idx.lookup(identity(&root.join("a"), serial).unwrap(), identity(&root, serial).unwrap()), Some(0));
    fs::remove_file(root.join("side/moved")).unwrap();
    assert!(j.advance(&mut idx, p.era));
    assert_eq!(walk(&root, parent, &mut idx, &mut pace()), Some(50));
    eprintln!("NTFS validated cold={} warm={} edited={}", p.visited, warm.visited, update.visited);
}

#[test]
fn incremental_result_survives_reopen() {
    let _exclusive = SIZE_TEST.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = Sandbox::new();
    if drive(&tmp.0).and_then(Journal::open).and_then(|j| j.query()).is_none() {
        return;
    }
    let base = tmp.0.join("cache");
    let file = tmp.0.join("folder/deep/data");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, [5; 100]).unwrap();
    let mut r = Request {
        hwnd: 0,
        era: dir_size_era(),
        dir: tmp.0.clone(),
        items: vec![("folder".into(), 12)],
        limit: Some(100),
        cfg: Config::default(),
    };
    assert!(run(&r, None, &base).is_none());
    assert!(!base.exists());
    r.cfg.on = true;
    // This test checks replay, not the unrelated disk load of the test host.
    r.cfg.pause = false;
    store::configure(&base, r.cfg, false).unwrap();
    let results = || results::values(r.era);
    let idx = run(&r, None, &base).unwrap();
    assert_eq!(results(), vec![(100, 0)]);
    assert!(store::load(&base, idx.serial, r.cfg).is_some());
    fs::write(&file, [1; 250]).unwrap();
    let _ = run(&r, None, &base).unwrap();
    assert_eq!(results(), vec![(250, 0)]);
    // No directory traversal allowed: a verified, persisted hit still succeeds.
    r.limit = Some(0);
    let _ = run(&r, None, &base).unwrap();
    assert_eq!(results().last(), Some(&(250, 0)));
}

#[test]
fn full_small_cache_can_accept_and_persist_new_trees() {
    let dir = Sandbox::new();
    let cfg = Config { on: true, mb: 1, ..Default::default() };
    store::configure(&dir.0, cfg, false).unwrap();
    let cap = store::capacity(cfg);
    assert_eq!(cap, (1024 * 1024 - 48) / 28);
    let mut idx = Index { serial: 3, journal: 9, ..Default::default() };
    for id in 1..=cap as u64 {
        idx.nodes.insert(id, Node { parent: id / 2, bytes: 1024, ..Default::default() });
    }
    idx.reserve_walk(cap);
    assert!(idx.nodes.len() < cap);
    // No retained parent may refer to a removed child.
    for id in 2..=cap as u64 {
        if !idx.nodes.contains_key(&id) {
            assert!(!idx.nodes.contains_key(&(id / 2)));
        }
    }
    idx.nodes.insert(100_000, Node { parent: 0, bytes: 432, ..Default::default() });
    store::save(&dir.0, &idx, cfg).unwrap();
    let saved = store::load(&dir.0, 3, cfg).unwrap();
    assert_eq!(saved.lookup(100_000, 0), Some(432));
}

#[test]
fn stale_writer_cannot_rewind_another_window() {
    let dir = Sandbox::new();
    let cfg = Config { on: true, ..Default::default() };
    store::configure(&dir.0, cfg, false).unwrap();
    let mut idx = Index { serial: 3, journal: 9, next: 20, ..Default::default() };
    idx.nodes.insert(5, Node { parent: 1, bytes: 500, ..Default::default() });
    store::save(&dir.0, &idx, cfg).unwrap();
    idx.next = 10;
    idx.nodes.insert(5, Node { parent: 1, bytes: 250, ..Default::default() });
    store::save(&dir.0, &idx, cfg).unwrap();
    let saved = store::load(&dir.0, 3, cfg).unwrap();
    assert_eq!(saved.next, 20);
    assert_eq!(saved.lookup(5, 1), Some(500));
}

#[test]
fn one_budget_across_siblings_cached_roots_still_work() {
    let _exclusive = SIZE_TEST.lock().unwrap_or_else(|e| e.into_inner());
    let dir = Sandbox::new();
    let mut idx = Index { serial: journal::directory(&dir.0).unwrap().1, journal: 1, ..Default::default() };
    for sub in ["a", "b", "c"] {
        fs::create_dir(dir.0.join(sub)).unwrap();
    }
    let mut p = pace();
    p.limit = Some(2);
    assert_eq!(walk(&dir.0.join("a"), 0, &mut idx, &mut p), Some(0));
    assert_eq!(walk(&dir.0.join("b"), 0, &mut idx, &mut p), Some(0));
    assert_eq!(walk(&dir.0.join("c"), 0, &mut idx, &mut p), None);
    assert_eq!(walk(&dir.0.join("a"), 0, &mut idx, &mut p), Some(0));
    assert_eq!(p.visited, 2);
}

#[test]
fn existing_hard_links_invalidate_both_directories_after_reopen() {
    let _exclusive = SIZE_TEST.lock().unwrap_or_else(|e| e.into_inner());
    let dir = Sandbox::new();
    let Some(j) = drive(&dir.0).and_then(Journal::open) else { return };
    if j.query().is_none() {
        return;
    }
    let root = dir.0.join("root");
    let a = root.join("left");
    let b = root.join("right");
    fs::create_dir_all(&a).unwrap();
    fs::create_dir_all(&b).unwrap();
    fs::write(a.join("one"), [9; 101]).unwrap();
    fs::hard_link(a.join("one"), b.join("two")).unwrap();
    let s = j.query().unwrap();
    let mut idx = Index { serial: j.serial, journal: s.UsnJournalID, next: s.NextUsn, ..Default::default() };
    assert_eq!(walk(&root, 0, &mut idx, &mut pace()), Some(202));
    assert_eq!(idx.link_count, 2);
    let cfg = Config { on: true, ..Default::default() };
    store::configure(&dir.0, cfg, false).unwrap();
    store::save(&dir.0, &idx, cfg).unwrap();
    let mut saved = store::load(&dir.0, j.serial, cfg).unwrap();
    fs::write(b.join("two"), [1; 302]).unwrap();
    assert!(j.advance(&mut saved, dir_size_era()));
    assert!(saved.nodes.is_empty());
    assert_eq!(walk(&root, 0, &mut saved, &mut pace()), Some(604));
}

#[test]
fn unrelated_links_keep_warm_cache_but_new_alias_rechecks_original() {
    let _exclusive = SIZE_TEST.lock().unwrap_or_else(|e| e.into_inner());
    let dir = Sandbox::new();
    let Some(j) = drive(&dir.0).and_then(Journal::open) else { return };
    if j.query().is_none() {
        return;
    }
    let tree = dir.0.join("tree");
    let other = dir.0.join("other");
    fs::create_dir(&tree).unwrap();
    fs::create_dir(&other).unwrap();
    fs::write(tree.join("original"), [1; 51]).unwrap();
    fs::write(other.join("independent"), [2; 11]).unwrap();
    let s = j.query().unwrap();
    let mut idx = Index { serial: j.serial, journal: s.UsnJournalID, next: s.NextUsn, ..Default::default() };
    assert_eq!(walk(&tree, 0, &mut idx, &mut pace()), Some(51));
    let cfg = Config { on: true, ..Default::default() };
    store::configure(&dir.0, cfg, false).unwrap();
    store::save(&dir.0, &idx, cfg).unwrap();
    let mut idx = store::load(&dir.0, j.serial, cfg).unwrap();
    fs::hard_link(other.join("independent"), other.join("other_alias")).unwrap();
    fs::remove_file(other.join("other_alias")).unwrap();
    assert!(j.advance(&mut idx, dir_size_era()));
    let mut warm = pace();
    assert_eq!(walk(&tree, 0, &mut idx, &mut warm), Some(51));
    assert_eq!(warm.visited, 0);
    fs::hard_link(tree.join("original"), other.join("external")).unwrap();
    assert!(j.advance(&mut idx, dir_size_era()));
    assert!(idx.nodes.is_empty());
    assert_eq!(walk(&tree, 0, &mut idx, &mut pace()), Some(51));
    fs::write(other.join("external"), [3; 123]).unwrap();
    assert!(j.advance(&mut idx, dir_size_era()));
    assert_eq!(walk(&tree, 0, &mut idx, &mut pace()), Some(123));
    fs::hard_link(other.join("independent"), tree.join("imported")).unwrap();
    assert!(j.advance(&mut idx, dir_size_era()));
    assert_eq!(walk(&tree, 0, &mut idx, &mut pace()), Some(134));
}
