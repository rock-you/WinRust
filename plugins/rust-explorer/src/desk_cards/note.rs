//! The note card: a sticky note on the desktop. Its text is a file as it is, `%APPDATA%\WinRust\desktop-note.txt`, so
//! any editor can change it too and the card follows. A click on the card writes it in place: an edit box of the
//! card's own comes over the text with the keyboard, and leaves when another window takes the keyboard (the note is
//! kept), on Esc (it is not) or on Ctrl+Enter (it is). Enter makes a new line, as in the file.
use super::*;
use windows_sys::Win32::{Graphics::Gdi::{CreateCompatibleDC, CreateSolidBrush, DT_CALCRECT, DT_EDITCONTROL, DT_LEFT, DT_NOPREFIX, DT_TOP, DT_VCENTER, DT_WORDBREAK, DT_WORD_ELLIPSIS, DeleteDC, DeleteObject, DrawTextW, HDC, SelectObject, SetBkColor, SetTextColor}, UI::Input::KeyboardAndMouse::{GetFocus, VK_CONTROL, VK_ESCAPE, VK_RETURN}};

const LINE: i32 = 13; // the note's text size, design px
const MOST: i32 = 360; // the tallest the card grows, design px; what is below is still there to read and write in the edit box
const END: u32 = WM_APP + 0x7f01; // the edit box's own message: another window took the keyboard, the note is to be kept

thread_local! {
    pub(super) static NOTE: RefCell<(Option<std::time::SystemTime>, String)> = const { RefCell::new((None, String::new())) }; // the file's stamp when last read, and its text
    static MEASURED: Cell<(u64, i32, i32)> = const { Cell::new((0, 0, 0)) }; // the text measured last: its stamp, the width, the height
    static EDIT: Cell<(isize, isize)> = const { Cell::new((0, 0)) }; // the edit box over the note (a child of its card), and the window procedure it had
    static FONT: Cell<isize> = const { Cell::new(0) }; // the text's font, made once: the card and its edit box share it
    static BRUSH: Cell<(u32, isize)> = const { Cell::new((0, 0)) }; // the edit box's background brush, and the colour it is
}

/// The header the card is dragged by.
pub(super) fn head() -> i32 { ui::sc(30) }

/// The note as the file keeps it: lines end with `\n` alone, and the byte-order mark some editors put in front of a
/// UTF-8 file is not a character of the note.
fn to_file(text: String) -> String { text.trim_start_matches('\u{feff}').replace("\r\n", "\n") }

/// The note as an edit control needs it: lines end with `\r\n`.
fn to_edit(text: &str) -> Vec<u16> { w(&text.replace('\n', "\r\n")) }

/// A text as one number, for a repaint to be owed only when the text changed.
fn stamp(text: &str) -> u64 { text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |a, b| (a ^ b as u64).wrapping_mul(0x100_0000_01b3)) }

/// How tall the text makes the card: two lines at least (an empty note keeps its room and says so), `most` at most.
fn fit(measured: i32, two_lines: i32, most: i32) -> i32 { measured.max(two_lines).min(most) }

/// Where the text is, in card px: under the header, a padding in — as tall as the card measured its text, and one
/// pixel over. The room is what the card's own height leaves (not two paddings scaled on their own, whose rounding
/// can eat a pixel): DrawTextW drops a last line that does not fit whole.
fn room(w: i32, h: i32) -> Rect {
    let (pad, top) = (ui::sc(16), ui::sc(14));
    Rect { l: pad, t: head() + top, r: w - pad, b: h - (ui::sc(24) - top) + 1 }
}

fn note_file() -> PathBuf { icons_marker().with_file_name("desktop-note.txt") }

fn text() -> String { NOTE.with_borrow(|n| n.1.clone()) }

fn editing() -> bool { let e = EDIT.get().0; e != 0 && unsafe { IsWindowVisible(e as HWND) != 0 } }

/// The note's file, read again when it changed (a note written elsewhere is on the card within 2 s). A file that is
/// not there is an empty note; one that cannot be read just now is asked again next time.
pub(super) fn follow() {
    let f = note_file();
    let stamp = fs::metadata(&f).and_then(|m| m.modified()).ok();
    if NOTE.with_borrow(|n| n.0 == stamp) { return; }
    let text = match fs::read_to_string(&f) {
        Ok(t) => to_file(t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(_) => return,
    };
    NOTE.with_borrow_mut(|n| *n = (stamp, text));
}

/// What the card shows that a repaint must follow: the text.
pub(super) fn key() -> Vec<u64> { vec![stamp(&text())] }

/// The note's font, made the first time it is asked for and kept for the process.
unsafe fn font() -> isize {
    if FONT.get() == 0 { FONT.set(ui::font(LINE, 400, ui::ui_face())); }
    FONT.get()
}

/// The height of `text` wrapped into `w` px, as DrawTextW lays it out — the way the card draws it. Measured once per
/// text and width.
unsafe fn measure(text: &str, w: i32) -> i32 {
    let (was, was_w, was_h) = MEASURED.get();
    let now = stamp(text);
    if was == now && was_w == w { return was_h; }
    let dc = CreateCompatibleDC(ptr::null_mut());
    let old = SelectObject(dc, font() as _);
    let units: Vec<u16> = text.encode_utf16().chain([0]).collect();
    let mut r = RECT { left: 0, top: 0, right: w, bottom: 0 };
    DrawTextW(dc, units.as_ptr(), -1, &mut r, DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX | DT_EDITCONTROL);
    SelectObject(dc, old);
    DeleteDC(dc);
    let h = r.bottom.max(0);
    MEASURED.set((now, w, h));
    h
}

/// The card's size: as wide as every card, as tall as its text is once wrapped — two lines at least, `MOST` at most.
pub(super) fn size() -> (i32, i32) {
    let text = text();
    let (w, inner) = (column_width(), column_width() - ui::sc(32));
    unsafe {
        let two = measure("Mg\r\nMg", inner);
        let shown = if text.trim().is_empty() { two } else { fit(measure(&text, inner), two, ui::sc(MOST)) };
        (w, head() + ui::sc(24) + shown)
    }
}

/// Several lines of text in `r`, wrapped, the last of them cut with an ellipsis where the room ends.
unsafe fn paragraph(dc: HDC, text: &str, r: Rect, color: u32) {
    SetTextColor(dc, color);
    let units: Vec<u16> = text.encode_utf16().chain([0]).collect();
    DrawTextW(dc, units.as_ptr(), -1, &mut r.win(), DT_WORDBREAK | DT_WORD_ELLIPSIS | DT_NOPREFIX | DT_EDITCONTROL | DT_TOP | DT_LEFT);
}

/// The note on its card's surface (`w`×`h`): the header with the card's name, the text under it — or, while the note
/// is empty, a line that says to click. While the edit box is up it covers the text: the header is all that is drawn.
pub(super) unsafe fn draw(dc: HDC, w: i32, h: i32) {
    let pal = winrust_common::style::pal();
    let text = text();
    surface(dc, w, h);
    let old = SelectObject(dc, font() as _);
    line(dc, t!("Записка", "Note", ja: "付箋", pt: "Nota", zh: "便签", cs: "Poznámka", es: "Nota", de: "Notiz", fr: "Note", tr: "Not", tw: "便箋", ko: "메모"), RECT { left: ui::sc(16), top: 0, right: w - ui::sc(16), bottom: head() }, pal.dim, DT_LEFT | DT_VCENTER);
    if !editing() {
        let r = room(w, h);
        if text.trim().is_empty() {
            paragraph(dc, t!("Нажмите, чтобы записать", "Click to write", ja: "クリックして書く", pt: "Clique para escrever", zh: "点击写便签", cs: "Kliknutím sem napíšete", es: "Haz clic para escribir", de: "Zum Notieren klicken", fr: "Cliquez pour écrire", tr: "Yazmak için tıklayın", tw: "點擊寫便籤", ko: "클릭하여 메모 작성"), r, pal.dim);
        } else {
            paragraph(dc, &text, r, pal.text);
        }
    }
    SelectObject(dc, old);
}

/// The edit box, made the first time it is asked for: a child of the card, so it moves and goes with it.
unsafe fn edit(card: HWND) -> HWND {
    let (e, _) = EDIT.get();
    if e != 0 { return e as HWND; }
    let e = CreateWindowExW(0, w("EDIT").as_ptr(), ptr::null(), WS_CHILD | ES_LEFT as u32 | ES_MULTILINE as u32 | ES_AUTOVSCROLL as u32 | ES_WANTRETURN as u32, 0, 0, 0, 0, card, 0 as _, GetModuleHandleW(ptr::null()), ptr::null());
    EDIT.set((e as isize, SetWindowLongPtrW(e, GWLP_WNDPROC, edit_proc as *const () as isize)));
    SendMessageW(e, WM_SETFONT, font() as usize, 1);
    SendMessageW(e, EM_SETMARGINS, (EC_LEFTMARGIN | EC_RIGHTMARGIN) as usize, 0); // the text starts where the card draws it
    e
}

/// The edit box over the note's text, where the card's size has it now.
pub(super) unsafe fn place(card: HWND) {
    let e = EDIT.get().0 as HWND;
    if e.is_null() { return; }
    let mut c: RECT = std::mem::zeroed();
    GetClientRect(card, &mut c);
    let r = room(c.right, c.bottom);
    SetWindowPos(e, ptr::null_mut(), r.l, r.t, r.r - r.l, r.b - r.t, SWP_NOZORDER | SWP_NOACTIVATE);
}

/// A click on the note's body: the edit box comes over the text with the note in it, the caret where the pointer is,
/// and the keyboard.
pub(super) unsafe fn begin(card: HWND, x: i32, y: i32) {
    let e = edit(card);
    if e.is_null() { return; } // not made: the note stays as it is, and the keyboard stays where it is
    let units = to_edit(&text());
    SetWindowTextW(e, units.as_ptr());
    place(card); // sized to the text's room first: the caret is placed by the edit box's own px
    let mut c: RECT = std::mem::zeroed();
    GetClientRect(card, &mut c);
    let r = room(c.right, c.bottom);
    let mut p = POINT { x: x - r.l, y: y - r.t };
    let at = SendMessageW(e, EM_CHARFROMPOS, 0, &mut p as *mut POINT as LPARAM) & 0xffff;
    SendMessageW(e, EM_SETSEL, at as usize, at); // WPARAM counts in usize, LPARAM in isize
    ShowWindow(e, SW_SHOWNOACTIVATE);
    SetFocus(e);
}

/// The edit box asks its parent for its colours: it is the card's surface it sits on.
pub(super) unsafe fn colors(dc: HDC) -> LRESULT {
    let pal = winrust_common::style::pal();
    SetTextColor(dc, pal.text);
    SetBkColor(dc, pal.bg);
    let (was, brush) = BRUSH.get();
    if brush == 0 || was != pal.bg {
        if brush != 0 { DeleteObject(brush as _); }
        BRUSH.set((pal.bg, CreateSolidBrush(pal.bg) as isize));
    }
    BRUSH.get().1 as LRESULT
}

/// A click anywhere else on the cards, or a command of the menu, while the note is being written: the note is kept
/// first, so that what follows (a drag, a card hidden) finds the cards settled.
pub(super) unsafe fn blur() {
    if editing() { end(true); }
}

/// The card's window is going (the note was hidden): its edit box goes with it.
pub(super) fn forget() { EDIT.set((0, 0)); }

/// The edit box is done. The text is the note's — and its file's — when `save`. The keyboard goes back to the icons
/// when the box still had it (Esc, Ctrl+Enter); when another window took it, that window keeps it.
unsafe fn end(save: bool) {
    let e = EDIT.get().0 as HWND;
    if e.is_null() || IsWindow(e) == 0 || IsWindowVisible(e) == 0 { return; }
    let (root, had) = (GetAncestor(e, GA_ROOT), GetFocus() == e);
    ShowWindow(e, SW_HIDE);
    if save {
        let n = SendMessageW(e, WM_GETTEXTLENGTH, 0, 0).min(1 << 20) as usize;
        let mut units: Vec<u16> = vec![0; n + 1];
        SendMessageW(e, WM_GETTEXT, units.len() as WPARAM, units.as_mut_ptr() as LPARAM);
        let written = to_file(String::from_utf16_lossy(&units[..units.iter().position(|&c| c == 0).unwrap_or(n)]));
        let f = note_file();
        let stamp = if written != text() {
            if let Some(d) = f.parent() { let _ = fs::create_dir_all(d); }
            let _ = fs::write(&f, &written);
            fs::metadata(&f).and_then(|m| m.modified()).ok()
        } else {
            NOTE.with_borrow(|n| n.0) // nothing changed: the file is not touched
        };
        NOTE.with_borrow_mut(|n| *n = (stamp, written));
    }
    if had {
        let list = ST.with_borrow(|st| st.p().list); // read first: the change of focus runs window procedures
        SetFocus(list);
    }
    settle(root); // the card is as tall as its text now; the icons dodge
}

unsafe extern "system" fn edit_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // the panic net, as every window procedure here has one
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe { edit_body(h, m, wp, lp) }))
        .unwrap_or_else(|_| unsafe { DefWindowProcW(h, m, wp, lp) })
}

unsafe fn edit_body(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let old = EDIT.get().1;
    let through = |h: HWND, m: u32, wp: WPARAM, lp: LPARAM| match old {
        0 => DefWindowProcW(h, m, wp, lp),
        _ => CallWindowProcW(std::mem::transmute::<isize, WNDPROC>(old), h, m, wp, lp),
    };
    match m {
        WM_CHAR if IsWindowVisible(h) == 0 => 0, // the Enter that ended the edit on Ctrl+Enter is typed nowhere
        WM_CHAR if wp == VK_ESCAPE as usize => { end(false); 0 } // Esc: the note stays as it was
        WM_KEYDOWN if wp == VK_RETURN as usize && GetKeyState(VK_CONTROL as i32) < 0 => { end(true); 0 } // Ctrl+Enter keeps it
        WM_KILLFOCUS => { let r = through(h, m, wp, lp); PostMessageW(h, END, 0, 0); r } // kept once the change of focus is over
        END => { end(true); 0 }
        _ => through(h, m, wp, lp),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_text_keeps_its_lines_however_it_is_carried() {
        assert_eq!(to_file("one\r\ntwo\r\n".to_string()), "one\ntwo\n");
        assert_eq!(to_file("\u{feff}one\r\n".to_string()), "one\n"); // saved with a byte-order mark: the first character is still "o"
        assert_eq!(to_edit("one\ntwo"), w("one\r\ntwo")); // the control's own line ends, and the NUL that w() adds
        assert_ne!(stamp("one"), stamp("two"));
        assert_eq!(stamp(""), stamp(""));
    }

    #[test]
    fn the_note_is_two_lines_tall_at_least_and_stops_at_a_height() {
        assert_eq!(fit(10, 40, 300), 40); // shorter than two lines: two lines
        assert_eq!(fit(120, 40, 300), 120);
        assert_eq!(fit(900, 40, 300), 300); // past the most: the rest is still there to edit
    }

    #[test]
    fn the_edit_box_sits_where_the_card_draws_the_text() {
        assert_eq!(room(466, 110), Rect { l: 16, t: 44, r: 450, b: 101 }); // the text's room, and the pixel over
    }

    #[test]
    fn the_text_fits_the_card_whole_at_every_scale() { // 100 %, 125 %, 150 %: a padding rounded up on its own once ate the last line
        for dpi in [96, 120, 144] {
            std::thread::spawn(move || {
                ui::set_dpi(dpi);
                let text = "买牛奶、面包\nCall the dentist before Friday\n这一行很长，用来看自动换行：便签卡片的高度会跟着文字一起长，长到一定程度就不再长，多出来的字在编辑框里还能看到。\n\n浇花";
                NOTE.with_borrow_mut(|n| *n = (None, text.to_string()));
                let (w, h) = size();
                let (room, needed) = (room(w, h), unsafe { measure(text, w - ui::sc(32)) });
                assert!(room.size().1 >= needed, "{dpi} dpi: the room is {} px, the text {needed}", room.size().1);
            }).join().unwrap();
        }
    }

    #[test]
    fn the_card_grows_with_its_text() { // the real measuring: DrawTextW, as the card draws it
        fn tall(text: &str) -> i32 {
            NOTE.with_borrow_mut(|n| *n = (None, text.to_string()));
            size().1
        }
        let (two, six) = (tall("Mg\r\nMg"), tall("one\r\ntwo\r\nthree\r\nfour\r\nfive\r\nsix"));
        assert_eq!(tall(""), two); // an empty note keeps the room of two lines
        assert!(six > two && six < tall(&"line\r\n".repeat(300)), "{two} {six}");
        assert_eq!(tall(&"line\r\n".repeat(300)), head() + 24 + MOST); // at ui::sc 1:1 under test
    }
}
