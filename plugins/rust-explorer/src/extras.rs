//! Practical power-user extras for rust-explorer:
//! - Current-folder instant quick-filter matching (`Ctrl+Shift+F` or `/ <terms>`)
//! - Streaming native CNG SHA-256 checksum (`Copy SHA-256` on background thread)
//! - Multi-select batch rename planner + modal Win32 dialog (`F2` with 2+ items)
//! - Short-lived status-bar notices
#![allow(unsafe_op_in_unsafe_fn)]
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    ffi::c_void,
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{
        DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData},
        LibraryLoader::GetModuleHandleW,
        Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock},
    },
    UI::{
        Input::KeyboardAndMouse::{EnableWindow, SetFocus, VK_ESCAPE},
        WindowsAndMessaging::*,
    },
};
use winrust_common::{t, tf};

thread_local! {
    static NOTICE: RefCell<Option<(String, Instant)>> = const { RefCell::new(None) };
}

pub fn set_notice(msg: String) {
    NOTICE.set(Some((msg, Instant::now())));
}

/// The notice has served its purpose (the folder listing arrived): wipe it even before its 6 s are up.
pub fn clear_notice() {
    NOTICE.with_borrow_mut(|n| *n = None);
}

pub fn notice() -> Option<String> {
    NOTICE.with_borrow_mut(|n| {
        if let Some((msg, at)) = n.as_ref() {
            if at.elapsed() < Duration::from_secs(6) {
                return Some(msg.clone());
            }
        }
        *n = None;
        None
    })
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

pub unsafe fn copy_text(hwnd: HWND, s: &str) -> bool {
    let w = wide(s);
    let g = GlobalAlloc(GMEM_MOVEABLE, w.len() * 2);
    if g.is_null() {
        return false;
    }
    let p = GlobalLock(g) as *mut u16;
    if p.is_null() {
        GlobalFree(g);
        return false;
    }
    std::ptr::copy_nonoverlapping(w.as_ptr(), p, w.len());
    GlobalUnlock(g);
    let mut ok = false;
    if OpenClipboard(hwnd) != 0 {
        EmptyClipboard();
        ok = !SetClipboardData(13 /* CF_UNICODETEXT */, g as _).is_null();
        CloseClipboard();
    }
    if !ok {
        GlobalFree(g);
    }
    ok
}

// ============================================================================
// Current-folder instant quick-filter
// ============================================================================
// The matching itself lives in `filters` (row-aware: ext:, size:, dm:, file:/folder:, globs, !negation).

// ============================================================================
// Streaming Windows CNG SHA-256 (bcrypt.dll, zero extra dependencies)
// ============================================================================

pub fn sha256_file(path: &Path) -> Result<String, String> {
    #[link(name = "bcrypt")]
    unsafe extern "system" {
        fn BCryptOpenAlgorithmProvider(alg: *mut *mut c_void, id: *const u16, imp: *const u16, flags: u32) -> i32;
        fn BCryptCloseAlgorithmProvider(alg: *mut c_void, flags: u32) -> i32;
        fn BCryptCreateHash(alg: *mut c_void, hash: *mut *mut c_void, obj: *mut u8, obj_len: u32, secret: *const u8, secret_len: u32, flags: u32) -> i32;
        fn BCryptHashData(hash: *mut c_void, input: *const u8, input_len: u32, flags: u32) -> i32;
        fn BCryptFinishHash(hash: *mut c_void, output: *mut u8, output_len: u32, flags: u32) -> i32;
        fn BCryptDestroyHash(hash: *mut c_void) -> i32;
    }

    let mut file = File::open(path).map_err(|e| format!("{e}"))?;
    let alg_name = wide("SHA256");
    let mut alg: *mut c_void = null_mut();
    let st = unsafe { BCryptOpenAlgorithmProvider(&mut alg, alg_name.as_ptr(), null(), 0) };
    if st < 0 || alg.is_null() {
        return Err(format!("BCryptOpenAlgorithmProvider failed: 0x{:08x}", st as u32));
    }
    let mut hash: *mut c_void = null_mut();
    let st = unsafe { BCryptCreateHash(alg, &mut hash, null_mut(), 0, null(), 0, 0) };
    if st < 0 || hash.is_null() {
        unsafe { BCryptCloseAlgorithmProvider(alg, 0) };
        return Err(format!("BCryptCreateHash failed: 0x{:08x}", st as u32));
    }

    let mut buf = vec![0u8; 256 * 1024];
    let mut err: Option<String> = None;
    loop {
        match file.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                let st = unsafe { BCryptHashData(hash, buf.as_ptr(), n as u32, 0) };
                if st < 0 {
                    err = Some(format!("BCryptHashData failed: 0x{:08x}", st as u32));
                    break;
                }
            }
            Err(e) => {
                err = Some(format!("{e}"));
                break;
            }
        }
    }

    let mut digest = [0u8; 32];
    if err.is_none() {
        let st = unsafe { BCryptFinishHash(hash, digest.as_mut_ptr(), 32, 0) };
        if st < 0 {
            err = Some(format!("BCryptFinishHash failed: 0x{:08x}", st as u32));
        }
    }
    unsafe {
        BCryptDestroyHash(hash);
        BCryptCloseAlgorithmProvider(alg, 0);
    }
    if let Some(e) = err {
        return Err(e);
    }
    let mut hex = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    Ok(hex)
}

// ============================================================================
// Multi-select Batch Rename
// ============================================================================

#[derive(Clone, Debug, Default)]
pub struct BatchOpts {
    pub find: String,
    pub replace: String,
    pub prefix: String,
    pub suffix: String,
    pub number: bool,
    pub start: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenameStep {
    pub from: PathBuf,
    pub to: PathBuf,
    pub old_name: String,
    pub new_name: String,
    pub error: Option<String>,
}

fn valid_win_name(name: &str) -> bool {
    !name.is_empty()
        && !name.ends_with('.')
        && !name.ends_with(' ')
        && !name.chars().any(|c| matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || (c as u32) < 32)
}

fn split_stem_ext(name: &str, is_dir: bool) -> (&str, &str) {
    if is_dir {
        return (name, "");
    }
    match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    }
}

pub fn plan_batch_rename(paths: &[PathBuf], opts: &BatchOpts) -> Vec<RenameStep> {
    let pad = ((opts.start as usize + paths.len()).to_string().len()).max(2);
    let mut steps: Vec<RenameStep> = Vec::with_capacity(paths.len());
    let mut seen_targets: HashMap<String, usize> = HashMap::new();

    for (idx, path) in paths.iter().enumerate() {
        let old_name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let is_dir = path.is_dir();
        let (stem, ext) = split_stem_ext(&old_name, is_dir);
        let replaced = if opts.find.is_empty() {
            stem.to_string()
        } else {
            stem.replace(&opts.find, &opts.replace)
        };
        let seq = format!("{:0width$}", opts.start + idx as u32, width = pad);
        let mut combined = format!("{}{}{}", opts.prefix, replaced, opts.suffix);
        if opts.number {
            if combined.contains("{n}") {
                combined = combined.replace("{n}", &seq);
            } else {
                combined.push('_');
                combined.push_str(&seq);
            }
        }
        let new_name = format!("{combined}{ext}");
        let to = path.parent().map_or_else(|| PathBuf::from(&new_name), |d| d.join(&new_name));
        let mut error = if !valid_win_name(&new_name) {
            Some(t!("Недопустимое имя", "Invalid name", ja: "無効な名前", pt: "Nome inválido", zh: "无效文件名").into())
        } else {
            None
        };
        let key = to.to_string_lossy().to_lowercase();
        if error.is_none() {
            if let Some(prev) = seen_targets.insert(key, idx) {
                let dup = t!("Конфликт имён", "Name collision", ja: "名前の重複", pt: "Conflito de nome", zh: "名称冲突").to_string();
                steps[prev].error = Some(dup.clone());
                error = Some(dup);
            }
        }
        steps.push(RenameStep { from: path.clone(), to, old_name, new_name, error });
    }

    // Check collisions against untouched existing files on disk
    let sources: HashSet<String> = paths.iter().map(|p| p.to_string_lossy().to_lowercase()).collect();
    for step in &mut steps {
        if step.error.is_none() && step.from != step.to {
            let key = step.to.to_string_lossy().to_lowercase();
            if !sources.contains(&key) && step.to.exists() {
                step.error = Some(t!("Уже существует", "Already exists", ja: "既に存在します", pt: "Já existe", zh: "目标已存在").into());
            }
        }
    }
    steps
}

/// Applies a validated batch rename plan, using temporary staging names whenever a target overlaps another source.
pub fn apply_batch_rename(steps: &[RenameStep]) -> Result<usize, String> {
    if let Some(bad) = steps.iter().find(|s| s.error.is_some()) {
        return Err(format!("{}: {}", bad.new_name, bad.error.as_deref().unwrap_or("")));
    }
    let active: Vec<&RenameStep> = steps.iter().filter(|s| s.from != s.to).collect();
    if active.is_empty() {
        return Ok(0);
    }
    let source_keys: HashSet<String> = active.iter().map(|s| s.from.to_string_lossy().to_lowercase()).collect();
    let needs_staging = active.iter().any(|s| source_keys.contains(&s.to.to_string_lossy().to_lowercase()));

    let mut renamed = 0usize;
    if needs_staging {
        let mut staged: Vec<(PathBuf, &Path)> = Vec::with_capacity(active.len());
        let tag = std::process::id();
        for (i, s) in active.iter().enumerate() {
            let dir = s.from.parent().unwrap_or_else(|| Path::new("."));
            let tmp = dir.join(format!(".winrust-ren-{tag}-{i}.tmp"));
            fs::rename(&s.from, &tmp).map_err(|e| format!("{}: {e}", s.old_name))?;
            staged.push((tmp, s.to.as_path()));
        }
        for (tmp, dst) in staged {
            fs::rename(&tmp, dst).map_err(|e| format!("{}: {e}", dst.display()))?;
            renamed += 1;
        }
    } else {
        for s in active {
            fs::rename(&s.from, &s.to).map_err(|e| format!("{}: {e}", s.old_name))?;
            renamed += 1;
        }
    }
    Ok(renamed)
}

// ---- Modal Win32 dialog for batch rename ----

struct RenDlg {
    paths: Vec<PathBuf>,
    find: HWND,
    repl: HWND,
    pref: HWND,
    suff: HWND,
    num: HWND,
    preview: HWND,
    ok_btn: HWND,
    font: HFONT,
    done: bool,
    renamed: usize,
}

thread_local! {
    static RENDLG: RefCell<Option<RenDlg>> = const { RefCell::new(None) };
}

const ID_FIND: i32 = 101;
const ID_REPL: i32 = 102;
const ID_PREF: i32 = 103;
const ID_SUFF: i32 = 104;
const ID_NUM: i32 = 105;
const ID_OK: i32 = 1;
const ID_CANCEL: i32 = 2;

unsafe fn read_edit(h: HWND) -> String {
    let n = GetWindowTextLengthW(h);
    if n <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; n as usize + 1];
    let got = GetWindowTextW(h, buf.as_mut_ptr(), buf.len() as i32) as usize;
    String::from_utf16_lossy(&buf[..got])
}

unsafe fn dlg_opts(d: &RenDlg) -> BatchOpts {
    BatchOpts {
        find: read_edit(d.find),
        replace: read_edit(d.repl),
        prefix: read_edit(d.pref),
        suffix: read_edit(d.suff),
        number: SendMessageW(d.num, 0x00F0 /* BM_GETCHECK */, 0, 0) == 1,
        start: 1,
    }
}

unsafe fn refresh_preview() {
    RENDLG.with_borrow(|slot| {
        let Some(d) = slot.as_ref() else { return };
        let opts = dlg_opts(d);
        let plan = plan_batch_rename(&d.paths, &opts);
        let has_err = plan.iter().any(|s| s.error.is_some());
        let any_change = plan.iter().any(|s| s.from != s.to);
        let mut text = String::new();
        for s in &plan {
            if let Some(e) = &s.error {
                text.push_str(&format!("[!] {}  →  {}  ({e})\r\n", s.old_name, s.new_name));
            } else if s.from == s.to {
                text.push_str(&format!("    {}\r\n", s.old_name));
            } else {
                text.push_str(&format!("    {}  →  {}\r\n", s.old_name, s.new_name));
            }
        }
        SetWindowTextW(d.preview, wide(&text).as_ptr());
        EnableWindow(d.ok_btn, (!has_err && any_change) as i32);
    });
}

unsafe extern "system" fn ren_proc(hw: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_COMMAND => {
            let id = (wp & 0xFFFF) as i32;
            let code = ((wp >> 16) & 0xFFFF) as u32;
            if matches!(id, ID_FIND | ID_REPL | ID_PREF | ID_SUFF) && code == 0x0300 /* EN_CHANGE */ {
                refresh_preview();
                return 0;
            }
            if id == ID_NUM && code == 0 /* BN_CLICKED */ {
                refresh_preview();
                return 0;
            }
            if id == ID_OK {
                let res = RENDLG.with_borrow(|slot| {
                    let d = slot.as_ref()?;
                    let plan = plan_batch_rename(&d.paths, &dlg_opts(d));
                    Some(apply_batch_rename(&plan))
                });
                match res {
                    Some(Ok(n)) => {
                        RENDLG.with_borrow_mut(|s| if let Some(d) = s.as_mut() { d.done = true; d.renamed = n; });
                        DestroyWindow(hw);
                    }
                    Some(Err(e)) => {
                        MessageBoxW(hw, wide(&e).as_ptr(), wide("WinRust Explorer").as_ptr(), MB_ICONWARNING);
                    }
                    None => { DestroyWindow(hw); }
                }
                return 0;
            }
            if id == ID_CANCEL {
                RENDLG.with_borrow_mut(|s| if let Some(d) = s.as_mut() { d.done = true; });
                DestroyWindow(hw);
                return 0;
            }
        }
        WM_CLOSE => {
            RENDLG.with_borrow_mut(|s| if let Some(d) = s.as_mut() { d.done = true; });
            DestroyWindow(hw);
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(hw, msg, wp, lp)
}

/// Opens a modal batch-rename dialog for 2+ selected items; returns the number of renamed items.
pub unsafe fn show_batch_rename(parent: HWND, paths: &[PathBuf]) -> usize {
    if paths.len() < 2 {
        return 0;
    }
    let inst = GetModuleHandleW(null());
    let cls = wide("WinRustBatchRename");
    let wc = WNDCLASSW {
        lpfnWndProc: Some(ren_proc),
        hInstance: inst,
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        hbrBackground: (COLOR_BTNFACE + 1) as HBRUSH,
        lpszClassName: cls.as_ptr(),
        ..std::mem::zeroed()
    };
    RegisterClassW(&wc);

    let title = tf!(
        "Пакетное переименование ({})",
        "Batch rename ({})",
        ja: "一括名前変更 ({})",
        pt: "Renomear em lote ({})",
        zh: "批量重命名（{} 项）",
        paths.len()
    );
    let (w, h) = (540, 420);
    let mut pr: RECT = std::mem::zeroed();
    GetWindowRect(parent, &mut pr);
    let x = pr.left + ((pr.right - pr.left - w) / 2).max(0);
    let y = pr.top + ((pr.bottom - pr.top - h) / 2).max(0);
    let hw = CreateWindowExW(
        WS_EX_DLGMODALFRAME,
        cls.as_ptr(),
        wide(&title).as_ptr(),
        WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_VISIBLE,
        x, y, w, h,
        parent, null_mut(), inst, null(),
    );
    if hw.is_null() {
        return 0;
    }

    let font = CreateFontW(-14, 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET as u32, 0, 0, CLEARTYPE_QUALITY as u32, 0, wide("Segoe UI").as_ptr());
    let mk = |class: &str, text: &str, style: u32, ex: u32, x: i32, y: i32, cw: i32, ch: i32, id: i32| -> HWND {
        let c = CreateWindowExW(ex, wide(class).as_ptr(), wide(text).as_ptr(), WS_CHILD | WS_VISIBLE | style, x, y, cw, ch, hw, id as isize as HMENU, inst, null());
        SendMessageW(c, WM_SETFONT, font as usize, 1);
        c
    };

    mk("STATIC", t!("Найти:", "Find:", ja: "検索:", pt: "Localizar:", zh: "查找："), 0, 0, 16, 16, 100, 20, 0);
    let find = mk("EDIT", "", WS_TABSTOP | ES_AUTOHSCROLL as u32, WS_EX_CLIENTEDGE, 120, 12, 396, 24, ID_FIND);
    mk("STATIC", t!("Заменить на:", "Replace:", ja: "置換:", pt: "Substituir:", zh: "替换为："), 0, 0, 16, 48, 100, 20, 0);
    let repl = mk("EDIT", "", WS_TABSTOP | ES_AUTOHSCROLL as u32, WS_EX_CLIENTEDGE, 120, 44, 396, 24, ID_REPL);
    mk("STATIC", t!("Префикс:", "Prefix:", ja: "接頭辞:", pt: "Prefixo:", zh: "前缀："), 0, 0, 16, 80, 100, 20, 0);
    let pref = mk("EDIT", "", WS_TABSTOP | ES_AUTOHSCROLL as u32, WS_EX_CLIENTEDGE, 120, 76, 160, 24, ID_PREF);
    mk("STATIC", t!("Суффикс:", "Suffix:", ja: "接尾辞:", pt: "Sufixo:", zh: "后缀："), 0, 0, 294, 80, 72, 20, 0);
    let suff = mk("EDIT", "", WS_TABSTOP | ES_AUTOHSCROLL as u32, WS_EX_CLIENTEDGE, 370, 76, 146, 24, ID_SUFF);
    let num = mk(
        "BUTTON",
        t!("Нумерация (01, 02… или {n})", "Add numbering (01, 02… or {n})", ja: "連番を追加 (01, 02… または {n})", pt: "Numeração (01, 02… ou {n})", zh: "添加序号（01, 02… 或使用 {n} 占位）"),
        WS_TABSTOP | 0x0003 /* BS_AUTOCHECKBOX */,
        0, 120, 108, 396, 22, ID_NUM,
    );
    let preview = mk(
        "EDIT",
        "",
        WS_VSCROLL | WS_HSCROLL | ES_MULTILINE as u32 | ES_READONLY as u32 | ES_AUTOVSCROLL as u32 | ES_AUTOHSCROLL as u32,
        WS_EX_CLIENTEDGE,
        16, 138, 500, 196, 0,
    );
    let ok_btn = mk("BUTTON", t!("Переименовать", "Rename", ja: "名前を変更", pt: "Renomear", zh: "开始重命名"), WS_TABSTOP | 0x0001 /* BS_DEFPUSHBUTTON */, 0, 316, 346, 98, 28, ID_OK);
    mk("BUTTON", t!("Отмена", "Cancel", ja: "キャンセル", pt: "Cancelar", zh: "取消"), WS_TABSTOP, 0, 422, 346, 94, 28, ID_CANCEL);

    RENDLG.set(Some(RenDlg { paths: paths.to_vec(), find, repl, pref, suff, num, preview, ok_btn, font, done: false, renamed: 0 }));
    refresh_preview();
    EnableWindow(parent, 0);
    SetFocus(find);

    let mut msg: MSG = std::mem::zeroed();
    while !RENDLG.with_borrow(|s| s.as_ref().is_none_or(|d| d.done)) {
        if !winrust_common::msg::next(&mut msg) {
            break;
        }
        if msg.message == WM_KEYDOWN && msg.wParam == VK_ESCAPE as usize {
            SendMessageW(hw, WM_COMMAND, ID_CANCEL as usize, 0);
            continue;
        }
        if IsDialogMessageW(hw, &msg) == 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    EnableWindow(parent, 1);
    SetForegroundWindow(parent);

    
    RENDLG.with_borrow_mut(|s| {
        let d = s.take()?;
        if !d.font.is_null() {
            DeleteObject(d.font as _);
        }
        Some(d.renamed)
    }).unwrap_or(0)
}

// ---------- the "delete permanently?" box of our own, for the parallel erase (the shell's box belongs to its single thread) ----------

thread_local! {
    static EHDLG: RefCell<Option<bool>> = const { RefCell::new(None) }; // answered: true = erase
}
const ID_ERASE_OK: usize = 1;

unsafe extern "system" fn erase_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match m {
            WM_COMMAND => {
                let ok = (wp & 0xFFFF) == ID_ERASE_OK;
                EHDLG.with_borrow_mut(|s| *s = Some(ok));
                DestroyWindow(h);
                0
            }
            WM_CLOSE => {
                EHDLG.with_borrow_mut(|s| *s = Some(false)); // the X and Esc mean no
                DestroyWindow(h);
                0
            }
            WM_KEYDOWN if wp == VK_ESCAPE as usize => {
                EHDLG.with_borrow_mut(|s| *s = Some(false));
                DestroyWindow(h);
                0
            }
            _ => DefWindowProcW(h, m, wp, lp),
        }
    }
}

/// The modal confirm the parallel Shift+Delete shows instead of the shell's: `items` files and folders are
/// about to go for good. Cancel is the default: Enter without reading must not delete anything.
pub unsafe fn show_erase_confirm(parent: HWND, items: usize) -> bool {
    unsafe {
        let inst = GetModuleHandleW(null());
        let cls = wide("WinRustEraseConfirm");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(erase_proc),
            hInstance: inst,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: (COLOR_BTNFACE + 1) as HBRUSH,
            lpszClassName: cls.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassW(&wc);
        let title = tf!("Удалить навсегда: {items} объект(ов)", "Delete {items} items permanently", ja: "{items} 件を完全に削除", pt: "Excluir {items} itens permanentemente", zh: "永久删除 {items} 项", es: "Eliminar {items} elementos permanentemente", de: "{items} Elemente endgültig löschen", fr: "Supprimer définitivement {items} éléments", tr: "{items} öğeyi kalıcı olarak sil", tw: "永久刪除 {items} 項");
        let (w, h) = (430, 160);
        let mut pr: RECT = std::mem::zeroed();
        GetWindowRect(parent, &mut pr);
        let x = pr.left + ((pr.right - pr.left - w) / 2).max(0);
        let y = pr.top + ((pr.bottom - pr.top - h) / 2).max(0);
        let hw = CreateWindowExW(
            WS_EX_DLGMODALFRAME,
            cls.as_ptr(),
            wide(&title).as_ptr(),
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_VISIBLE,
            x, y, w, h,
            parent, null_mut(), inst, null(),
        );
        if hw.is_null() {
            return false;
        }
        let font = CreateFontW(-14, 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET as u32, 0, 0, CLEARTYPE_QUALITY as u32, 0, wide("Segoe UI").as_ptr());
        let mk = |class: &str, text: &str, style: u32, x: i32, y: i32, cw: i32, ch: i32, id: i32| -> HWND {
            let c = CreateWindowExW(0, wide(class).as_ptr(), wide(text).as_ptr(), WS_CHILD | WS_VISIBLE | style, x, y, cw, ch, hw, id as isize as HMENU, inst, null());
            SendMessageW(c, WM_SETFONT, font as usize, 1);
            c
        };
        mk(
            "STATIC",
            t!("Выбранное будет стёрто сразу: без корзины и без возможности вернуть.", "The selected items will be erased right away — they will not go to the Recycle Bin and cannot be restored.", ja: "選択した項目はすぐに削除され、ごみ箱には入らず、元に戻せません。", pt: "Os itens selecionados serão apagados imediatamente — sem passar pela Lixeira e sem restauração.", zh: "所选内容将被立即删除，不进回收站。此操作无法撤销。", es: "Los elementos seleccionados se borrarán de inmediato: no pasarán por la Papelera y no se podrán recuperar.", de: "Die Auswahl wird sofort gelöscht — ohne Papierkorb, ohne Wiederherstellen.", fr: "La sélection sera supprimée immédiatement — sans passer par la Corbeille, sans retour en arrière.", tr: "Seçilen öğeler hemen silinir — Geri Dönüşüm Kutusu'na gitmez, geri alınamaz.", tw: "所選內容將被立即刪除，不進資源回收筒。此操作無法復原。"),
            0, 20, 24, w - 48, 44, 0,
        );
        // Cancel gets the focus (and the Enter), Delete is one Tab away
        mk("BUTTON", t!("Отмена", "Cancel", ja: "キャンセル", pt: "Cancelar", zh: "取消", es: "Cancelar", de: "Abbrechen", fr: "Annuler", tr: "İptal", tw: "取消"), WS_TABSTOP | 0x0001 /* BS_DEFPUSHBUTTON */, w - 230, h - 52, 100, 28, 2);
        mk("BUTTON", t!("Удалить навсегда", "Delete permanently", ja: "完全に削除", pt: "Excluir permanentemente", zh: "永久删除", es: "Eliminar permanentemente", de: "Endgültig löschen", fr: "Supprimer définitivement", tr: "Kalıcı olarak sil", tw: "永久刪除"), WS_TABSTOP, w - 122, h - 52, 100, 28, ID_ERASE_OK as i32);

        EHDLG.with_borrow_mut(|s| *s = None);
        EnableWindow(parent, 0);
        SetFocus(hw);
        let mut msg: MSG = std::mem::zeroed();
        while EHDLG.with_borrow(|s| s.is_none()) {
            if !winrust_common::msg::next(&mut msg) {
                break;
            }
            if IsDialogMessageW(hw, &msg) == 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        EnableWindow(parent, 1);
        SetForegroundWindow(parent);
        DeleteObject(font as _);
        EHDLG.with_borrow(|s| s.unwrap_or(false))
    }
}

/// Picks a non-colliding sibling path for duplicating `src` (`file - Copy.ext`, `file - Copy (2).ext`, ...).
pub fn unique_copy_path(src: &Path) -> Option<PathBuf> {
    let dir = src.parent()?;
    let name = src.file_name()?.to_string_lossy();
    let (stem, ext) = split_stem_ext(&name, src.is_dir());
    let first = dir.join(format!("{stem} - Copy{ext}"));
    if !first.exists() {
        return Some(first);
    }
    for n in 2..10_000 {
        let cand = dir.join(format!("{stem} - Copy ({n}){ext}"));
        if !cand.exists() {
            return Some(cand);
        }
    }
    None
}

#[cfg(windows)]
fn is_reparse_dir(p: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    fs::symlink_metadata(p).ok().is_some_and(|m| m.is_dir() && m.file_attributes() & 0x400 != 0)
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> std::io::Result<()> {
    if is_reparse_dir(src) {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, format!("refusing to follow reparse point: {}", src.display())));
    }
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let from = entry.path();
        let to = dst.join(entry.file_name());
        let ft = entry.file_type()?;
        if ft.is_dir() && !is_reparse_dir(&from) {
            copy_dir_recursive(&from, &to)?;
        } else {
            fs::copy(&from, &to)?;
        }
    }
    Ok(())
}

/// Duplicates each path in-place next to itself with a unique `- Copy` suffix.
pub fn duplicate_items(paths: &[PathBuf]) -> Result<usize, String> {
    let mut made = 0usize;
    for src in paths {
        let Some(dst) = unique_copy_path(src) else {
            return Err(format!("could not pick copy name for {}", src.display()));
        };
        if is_reparse_dir(src) {
            return Err(format!("refusing to follow reparse point: {}", src.display()));
        }
        let is_real_dir = fs::symlink_metadata(src).ok().is_some_and(|m| m.is_dir());
        if is_real_dir {
            copy_dir_recursive(src, &dst).map_err(|e| format!("{}: {e}", src.display()))?;
        } else {
            fs::copy(src, &dst).map_err(|e| format!("{}: {e}", src.display()))?;
        }
        made += 1;
    }
    Ok(made)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_standard_vectors() {
        let dir = std::env::temp_dir().join(format!("winrust-sha256-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let empty = dir.join("empty.bin");
        let abc = dir.join("abc.txt");
        fs::write(&empty, b"").unwrap();
        fs::write(&abc, b"abc").unwrap();
        assert_eq!(sha256_file(&empty).unwrap(), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(sha256_file(&abc).unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn batch_rename_plans_preserves_extensions_detects_collisions_and_swaps() {
        let dir = std::env::temp_dir().join(format!("winrust-ren-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let a = dir.join("photo_a.jpg");
        let b = dir.join("photo_b.jpg");
        fs::write(&a, b"a").unwrap();
        fs::write(&b, b"b").unwrap();

        let opts = BatchOpts { find: "photo_".into(), replace: "trip_".into(), prefix: "".into(), suffix: "_edit".into(), number: true, start: 1 };
        let plan = plan_batch_rename(&[a.clone(), b.clone()], &opts);
        assert_eq!(plan[0].new_name, "trip_a_edit_01.jpg");
        assert_eq!(plan[1].new_name, "trip_b_edit_02.jpg");
        assert!(plan.iter().all(|s| s.error.is_none()));

        let count = apply_batch_rename(&plan).unwrap();
        assert_eq!(count, 2);
        assert!(dir.join("trip_a_edit_01.jpg").exists());
        assert!(dir.join("trip_b_edit_02.jpg").exists());

        // Collision detection
        let dup_opts = BatchOpts { find: "trip_a_edit_01".into(), replace: "trip_b_edit_02".into(), ..Default::default() };
        let bad = plan_batch_rename(&[dir.join("trip_a_edit_01.jpg"), dir.join("trip_b_edit_02.jpg")], &dup_opts);
        assert!(bad.iter().all(|s| s.error.is_some()));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn duplicate_creates_unique_copy_names_for_files_and_dirs() {
        let dir = std::env::temp_dir().join(format!("winrust-dup-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("sub")).unwrap();
        let f = dir.join("notes.txt");
        fs::write(&f, b"hello").unwrap();
        fs::write(dir.join("sub/a.txt"), b"nested").unwrap();

        assert_eq!(duplicate_items(&[f.clone(), dir.join("sub")]).unwrap(), 2);
        assert_eq!(fs::read(dir.join("notes - Copy.txt")).unwrap(), b"hello");
        assert_eq!(fs::read(dir.join("sub - Copy/a.txt")).unwrap(), b"nested");
        // Second duplicate increments to (2)
        assert_eq!(duplicate_items(&[f]).unwrap(), 1);
        assert_eq!(fs::read(dir.join("notes - Copy (2).txt")).unwrap(), b"hello");

        let _ = fs::remove_dir_all(&dir);
    }
}
