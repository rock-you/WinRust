//! The notifications under the calendar (#126): Windows keeps them, UserNotificationListener reads and dismisses them.
//! The calls wait, so they run in a thread; the flyout paints the last answer.
use std::sync::{
    Mutex,
    atomic::{AtomicBool, AtomicU32, Ordering::Relaxed},
};
use windows::UI::Notifications::{KnownNotificationBindings, Management::UserNotificationListener, Management::UserNotificationListenerAccessStatus, NotificationKinds, UserNotification};

#[derive(Clone)]
pub struct Note {
    pub id: u32,
    pub app: String,
    pub text: String,
    pub ts: i64, // unix seconds, from CreationTime
}

/// The pop-up hint by the clock caps at this many; the panel's height comes from the grouped slots instead.
pub const ROWS: usize = 6;

/// FILETIME ticks (100 ns since 1601) to unix seconds.
fn unix_from_filetime(t: i64) -> i64 { t / 10_000_000 - 11_644_473_600 }

/// The app groups of a newest-first list: newest group first, newest note first within one.
pub struct Group {
    pub key: u32, // the app's stable key, for the flyout's Copy actions
    pub app: String,
    pub notes: Vec<Note>,
}

pub fn groups(list: &[Note]) -> Vec<Group> {
    let mut g: Vec<Group> = Vec::new();
    for n in list {
        match g.iter_mut().find(|x| x.app == n.app) {
            Some(x) => x.notes.push(n.clone()),
            None => g.push(Group { key: key_of(&n.app), app: n.app.clone(), notes: vec![n.clone()] }),
        }
    }
    g
}

/// Stable per-process keys for app names, so the flyout's Copy actions can name a group.
type KeyedApp = (u32, String);
static APP_KEYS: Mutex<Vec<KeyedApp>> = Mutex::new(Vec::new());
static NEXT_KEY: AtomicU32 = AtomicU32::new(1);

fn key_of(app: &str) -> u32 {
    let mut k = APP_KEYS.lock().unwrap();
    if let Some((id, _)) = k.iter().find(|(_, a)| a == app) {
        return *id;
    }
    let id = NEXT_KEY.fetch_add(1, Relaxed);
    k.push((id, app.to_string()));
    id
}

fn app_of(key: u32) -> Option<String> {
    APP_KEYS.lock().unwrap().iter().find(|(id, _)| *id == key).map(|(_, a)| a.clone())
}

/// How many rows an expanded group shows before the rest fold into the group's count.
pub const GROUP_ROWS: usize = 3;
/// The panel's slots together (headers, rows and the "more" line): every height and hit-test derives from this.
pub const MAX_SLOTS: usize = 8;

/// One painted row of the notification block; 56 px each, like the flat list before it.
pub enum Slot {
    Header { key: u32, app: String, count: usize, latest: String, expanded: bool },
    Note(Note),
    More(usize), // notifications behind it, after the visible ones
}

/// The visible slots of a list: newest group first, each expanded group showing its newest
/// `GROUP_ROWS` rows, everything past `MAX_SLOTS` slots folded into one closing `More` line.
pub fn slots(list: &[Note], collapsed: &[u32]) -> Vec<Slot> {
    let mut v: Vec<Slot> = Vec::new();
    let mut hidden = 0usize;
    for g in groups(list) {
        let expanded = !collapsed.contains(&g.key);
        let show = if expanded { g.notes.len().min(GROUP_ROWS) } else { 0 };
        // a group needs room for its header and at least one row — a lone header would only be
        // stripped again for the More line, taking the previous group's rows with it
        if v.len() + 1 + usize::from(show > 0) > MAX_SLOTS {
            hidden += g.notes.len();
            continue;
        }
        let fit = (MAX_SLOTS - v.len() - 1).min(show); // the rows that fit under their header
        v.push(Slot::Header {
            key: g.key,
            app: g.app.clone(),
            count: g.notes.len(),
            latest: g.notes.first().map(|n| n.text.clone()).unwrap_or_default(),
            expanded,
        });
        v.extend(g.notes.iter().take(fit).cloned().map(Slot::Note));
        hidden += g.notes.len() - fit;
    }
    if hidden > 0 {
        while v.len() >= MAX_SLOTS {
            match v.pop() {
                Some(Slot::Note(_)) => hidden += 1,
                Some(Slot::Header { .. }) => {
                    while matches!(v.last(), Some(Slot::Note(_))) { // the header's rows go with it
                        v.pop();
                        hidden += 1;
                    }
                }
                _ => break,
            }
        }
        v.push(Slot::More(hidden));
    }
    v
}

/// The current slots of the live list (one lock at a time; the worker replaces it wholesale).
pub fn slots_now() -> Vec<Slot> {
    let list = LIST.lock().unwrap().clone().unwrap_or_default();
    let collapsed = COLLAPSED.lock().unwrap().clone();
    slots(&list, &collapsed)
}

/// The apps folded away in this session (a flyout's memory, not a setting).
static COLLAPSED: Mutex<Vec<u32>> = Mutex::new(Vec::new());

pub fn toggle_collapsed(key: u32) {
    let mut c = COLLAPSED.lock().unwrap();
    if let Some(i) = c.iter().position(|k| *k == key) {
        c.remove(i);
    } else {
        c.push(key);
    }
}

/// None: not read yet or Windows does not let us.
pub static LIST: Mutex<Option<Vec<Note>>> = Mutex::new(None);
static BUSY: AtomicBool = AtomicBool::new(false);

/// One line out of a toast's text elements.
fn one_line(parts: &[String]) -> String {
    parts.iter().flat_map(|p| p.split_whitespace()).collect::<Vec<_>>().join(" ")
}

fn note(n: &UserNotification) -> windows::core::Result<Note> {
    let texts = n.Notification()?.Visual()?.GetBinding(&KnownNotificationBindings::ToastGeneric()?)?.GetTextElements()?;
    let parts: Vec<String> = texts.into_iter().filter_map(|t| t.Text().ok().map(|s| s.to_string())).collect();
    let app = n.AppInfo().and_then(|a| a.DisplayInfo()).and_then(|d| d.DisplayName()).map(|s| s.to_string()).unwrap_or_default();
    let ts = unix_from_filetime(n.CreationTime()?.UniversalTime);
    Ok(Note { id: n.Id()?, app, text: one_line(&parts), ts })
}

fn read() -> windows::core::Result<Option<Vec<Note>>> {
    let l = UserNotificationListener::Current()?;
    if l.GetAccessStatus()? != UserNotificationListenerAccessStatus::Allowed {
        return Ok(None);
    }
    let all = l.GetNotificationsAsync(NotificationKinds::Toast)?.join()?;
    let mut v: Vec<Note> = all.into_iter().filter_map(|n| note(&n).ok()).collect();
    v.reverse(); // newest first
    Ok(Some(v))
}

/// Runs `f` on the listener (if given), then reads the list again. One thread at a time.
fn run(f: Option<Box<dyn FnOnce(&UserNotificationListener) + Send>>) {
    if BUSY.swap(true, Relaxed) && f.is_none() {
        return;
    }
    std::thread::spawn(move || {
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
        if let (Some(f), Ok(l)) = (f, UserNotificationListener::Current()) {
            f(&l);
        }
        *LIST.lock().unwrap() = read().ok().flatten();
        BUSY.store(false, Relaxed);
    });
}

pub fn refresh() {
    if super::fly::PREVIEW.load(Relaxed) {
        return; // the preview's seeded rows are the fixture; a live read would wipe them
    }
    run(None);
}

/// Notifications that came since the last look, for the bar's pop-up.
pub static FRESH: Mutex<Vec<Note>> = Mutex::new(Vec::new());
static SEEN: Mutex<Option<Vec<u32>>> = Mutex::new(None);

/// What is new in `now`; the first look only remembers.
fn fresh(seen: &mut Option<Vec<u32>>, now: &[Note]) -> Vec<Note> {
    let old = seen.replace(now.iter().map(|n| n.id).collect());
    old.map(|o| now.iter().filter(|n| !o.contains(&n.id)).cloned().collect()).unwrap_or_default()
}

/// Looks for new notifications and tells the bar; nothing pops up over a game, a presentation or in quiet hours.
// shortcut: asked every 4 s; Windows gives its own event only to packaged apps
pub fn poll() {
    if BUSY.swap(true, Relaxed) {
        return;
    }
    std::thread::spawn(|| {
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
        if let Ok(Some(v)) = read() {
            let new = fresh(&mut SEEN.lock().unwrap(), &v);
            *LIST.lock().unwrap() = Some(v);
            let mut quns = 0;
            let free = unsafe { windows_sys::Win32::UI::Shell::SHQueryUserNotificationState(&mut quns) } < 0 || quns == 5; // QUNS_ACCEPTS_NOTIFICATIONS
            if !new.is_empty() && free {
                FRESH.lock().unwrap().extend(new.into_iter().take(ROWS));
                unsafe { windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(super::BAR.load(Relaxed) as _, super::TOAST, 0, 0) };
            }
        }
        BUSY.store(false, Relaxed);
    });
}

/// The row has room for one line: the whole text in a box (#339).
pub fn open(id: u32) {
    let Some(n) = LIST.lock().unwrap().iter().flatten().find(|n| n.id == id).cloned() else { return };
    std::thread::spawn(move || {
        use windows_sys::Win32::UI::WindowsAndMessaging::{MB_SETFOREGROUND, MB_TOPMOST, MessageBoxW};
        let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
        unsafe { MessageBoxW(std::ptr::null_mut(), wide(&n.text).as_ptr(), wide(&n.app).as_ptr(), MB_TOPMOST | MB_SETFOREGROUND) };
    });
}

pub fn dismiss(id: u32) {
    if let Some(v) = LIST.lock().unwrap().as_mut() {
        v.retain(|n| n.id != id); // the row goes at once; the read after corrects it
    }
    run(Some(Box::new(move |l| _ = l.RemoveNotification(id))));
}

/// Every notification of one app: the group header's clear button.
pub fn dismiss_app(key: u32) {
    let Some(app) = app_of(key) else { return };
    let ids: Vec<u32> = LIST.lock().unwrap().as_mut().map(|v| {
        let ids = v.iter().filter(|n| n.app == app).map(|n| n.id).collect();
        v.retain(|n| n.app != app);
        ids
    }).unwrap_or_default();
    run(Some(Box::new(move |l| {
        for id in ids {
            let _ = l.RemoveNotification(id);
        }
    })));
}

/// The row's label for Narrator: "app: text".
pub fn text_of(id: u32) -> Option<String> {
    LIST.lock().unwrap().iter().flatten().find(|n| n.id == id).map(|n| if n.app.is_empty() { n.text.clone() } else { format!("{}: {}", n.app, n.text) })
}

pub fn clear() {
    let ids: Vec<u32> = LIST.lock().unwrap().as_mut().map(|v| v.drain(..).map(|n| n.id).collect()).unwrap_or_default();
    run(Some(Box::new(move |l| {
        let _ = l.ClearNotifications(); // fails for an unpackaged app like this one: they came back on the next look (#315)
        for id in ids {
            let _ = l.RemoveNotification(id);
        }
    })));
}

#[cfg(test)]
mod tests {
    fn n(id: u32, app: &str, text: &str) -> super::Note {
        super::Note { id, app: app.into(), text: text.into(), ts: id as i64 }
    }

    #[test]
    fn only_what_came_since_the_last_look_is_fresh() {
        let mut seen = None;
        assert!(super::fresh(&mut seen, &[n(1, "", ""), n(2, "", "")]).is_empty()); // the bar just started
        assert_eq!(super::fresh(&mut seen, &[n(3, "", ""), n(2, "", "")]).iter().map(|x| x.id).collect::<Vec<_>>(), [3]);
        assert!(super::fresh(&mut seen, &[n(2, "", "")]).is_empty());
    }

    #[test]
    fn toast_lines_become_one() {
        assert_eq!(super::one_line(&["Title".into(), "two\r\n lines".into(), String::new()]), "Title two lines");
    }

    #[test]
    fn filetime_becomes_unix_seconds() {
        // 2026-01-01 00:00:00 UTC
        assert_eq!(super::unix_from_filetime(134_116_992_000_000_000), 1_767_225_600);
        assert_eq!(super::unix_from_filetime(0), -11_644_473_600);
    }

    #[test]
    fn groups_keep_the_newest_first_and_merge_by_app() {
        let list = [n(1, "Почта", "a"), n(2, "Чат", "b"), n(3, "Почта", "c")];
        let g = super::groups(&list);
        assert_eq!(g.len(), 2);
        assert_eq!(g[0].app, "Почта");
        assert_eq!(g[0].notes.iter().map(|x| x.id).collect::<Vec<_>>(), [1, 3]);
        assert_eq!(g[1].app, "Чат");
    }

    #[test]
    fn slots_cap_one_group_and_fold_the_rest_into_more() {
        let list: Vec<_> = (1..=5).map(|i| n(i, "Чат", "x")).collect();
        let v = super::slots(&list, &[]);
        assert_eq!(v.len(), 5); // header + 3 rows + the More line
        assert!(matches!(&v[0], super::Slot::Header { count: 5, expanded: true, latest, .. } if latest == "x"));
        assert!(matches!(v[4], super::Slot::More(2)));
    }

    #[test]
    fn a_collapsed_group_shows_only_its_header() {
        let list = [n(1, "Чат", "x"), n(2, "Чат", "y")];
        let key = super::groups(&list)[0].key;
        let v = super::slots(&list, &[key]);
        assert_eq!(v.len(), 2); // the header plus the More line for its two rows
        assert!(matches!(&v[0], super::Slot::Header { count: 2, expanded: false, .. }));
        assert!(matches!(v[1], super::Slot::More(2)));
    }

    #[test]
    fn overflow_spares_one_slot_for_the_more_line() {
        let apps = ["А", "Б", "В", "Г", "Д"]; // five groups of one: ten wanted slots
        let list: Vec<_> = apps.iter().enumerate().map(|(i, a)| n(i as u32 + 1, a, "x")).collect();
        let v = super::slots(&list, &[]);
        assert_eq!(v.len(), super::MAX_SLOTS);
        assert!(matches!(v.last(), Some(super::Slot::More(_))));
    }

    #[test]
    fn toggling_the_collapse_changes_the_slots() {
        let list = [n(1, "Календарь", "x"), n(2, "Календарь", "y"), n(3, "Календарь", "z")];
        let key = super::groups(&list)[0].key;
        super::toggle_collapsed(key);
        let folded = super::slots(&list, &super::COLLAPSED.lock().unwrap());
        assert_eq!(folded.len(), 2); // header + More(3)
        super::toggle_collapsed(key);
        let open = super::slots(&list, &super::COLLAPSED.lock().unwrap());
        assert_eq!(open.len(), 4); // header + 3 rows, nothing hidden
    }

    #[test]
    fn more_counts_every_hidden_note() {
        let mut list: Vec<_> = (1..=4).map(|i| n(i, "Чат", "x")).collect();
        list.extend((5..=6).map(|i| n(i, "Почта", "y")));
        list.push(n(7, "Чат", "z"));
        let v = super::slots(&list, &[]);
        let hidden = match v.last() { Some(super::Slot::More(h)) => *h, _ => panic!("no More line") };
        let shown = v.iter().filter(|s| matches!(s, super::Slot::Note(_))).count();
        assert_eq!(shown + hidden, 7);
    }
}
