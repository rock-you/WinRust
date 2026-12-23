//! Launcher icon resolution, IME placement, and GDI/GDI+ rendering (split out of rs-launcher.rs).
use super::*;

/// A Run-box entry ("cmd", "%appdata%", "control") as a real path the shell has an icon for: %VARIABLES% expanded and a
/// bare name looked up on PATH like Win+R does. Anything else comes back as it was.
pub(super) unsafe fn icon_path(p: &str) -> String {
    use windows_sys::Win32::Storage::FileSystem::SearchPathW;
    let mut e = String::new();
    let mut rest = p;
    while let Some(a) = rest.find('%') {
        e.push_str(&rest[..a]);
        let after = &rest[a + 1..];
        match after.find('%').and_then(|b| std::env::var(&after[..b]).ok().map(|v| (b, v))) {
            Some((b, v)) => {
                e.push_str(&v);
                rest = &after[b + 1..];
            }
            None => {
                e.push('%');
                rest = after;
            }
        }
    }
    e.push_str(rest);
    if e.contains(['\\', '/', ':']) {
        return e;
    }
    let mut b = [0u16; 520];
    let n = SearchPathW(null(), wide(&e).as_ptr(), wide(".exe").as_ptr(), b.len() as u32, b.as_mut_ptr(), null_mut()) as usize;
    if n > 0 && n < b.len() { String::from_utf16_lossy(&b[..n]) } else { e }
}

// Icons load on a worker thread: SHGetFileInfoW can hang for minutes on a cloud-only file or an offline drive,
// and on the window thread that froze the card for good (#134). Rows show without an icon until it arrives.
pub(super) const WM_ICONS: u32 = WM_APP + 9;
pub(super) static ICONS_DONE: std::sync::Mutex<Vec<(String, isize)>> = std::sync::Mutex::new(Vec::new());

/// Where the IME should put its composition text and its candidate list: the spot the input row draws the caret at.
///
/// The card is a borderless popup without child controls, so there is nothing for the IME to anchor to on its own: without
/// an explicit position Windows falls back to (0, 0), which put the candidate list in the screen's top-left corner. Told once
/// is not enough either — the position has to be re-stated whenever the text, the window height or the input method changes
/// (a switch drops the old one), so `ime_follow` is called from all of those places, not only at the start of a composition.
pub(super) unsafe fn place_ime(h: HWND) {
    use windows_sys::Win32::UI::Input::Ime::{CANDIDATEFORM, CFS_CANDIDATEPOS, CFS_POINT, COMPOSITIONFORM, ImmGetContext, ImmReleaseContext, ImmSetCandidateWindow, ImmSetCompositionWindow};
    let (scale, font, text) = st(|s| (s.scale, s.fonts[F_INPUT], s.text.clone()));
    let p = |v: i32| (v as f32 * scale).round() as i32;
    let mut rc: RECT = zeroed();
    if GetClientRect(h, &mut rc) == 0 {
        return;
    }
    let dc = GetDC(h);
    let old = SelectObject(dc, font as _);
    let mut size: SIZE = zeroed();
    GetTextExtentPoint32W(dc, text.as_ptr(), text.len() as i32, &mut size);
    SelectObject(dc, old);
    ReleaseDC(h, dc);
    // the same spot draw() puts the caret: the end of the text, kept inside the input area
    let x = (p(58) + size.cx + p(2)).min(rc.right - p(24)).max(p(24));
    // the composition runs at the input row's baseline; the candidate list opens just under the whole input row, so neither
    // the card nor the typed text hides it (it used to start inside the input box, which read as "jumping to the top")
    let (top, bottom) = (p(INPUT_H) / 2 - p(12), p(INPUT_H) + p(6));
    let imc = ImmGetContext(h);
    if !imc.is_null() {
        let mut cf: COMPOSITIONFORM = zeroed();
        cf.dwStyle = CFS_POINT;
        cf.ptCurrentPos = POINT { x, y: top };
        ImmSetCompositionWindow(imc, &cf);
        let mut cand: CANDIDATEFORM = zeroed();
        cand.dwStyle = CFS_CANDIDATEPOS;
        cand.ptCurrentPos = POINT { x, y: bottom };
        ImmSetCandidateWindow(imc, &cand);
        ImmReleaseContext(h, imc);
    }
    // kept for the TSF fallback: `WM_IME_REQUEST` asks for these when no hIMC could be set directly (Microsoft Pinyin and
    // other TSF IMEs do that), and `WM_IME_SETCONTEXT` asks for the composition window
    st(|s| s.ime = Some((x, top, bottom)));
}

/// Restates the IME position after anything that can move the caret or hand the card to another input method.
pub(super) unsafe fn ime_follow(h: HWND) {
    // only while the card is on screen and no dialog of ours has it: a hidden card has no caret to point at
    if IsWindowVisible(h) != 0 && st(|s| s.ta > 0.0) {
        place_ime(h);
    }
}

/// `WM_IME_REQUEST`: a TSF input method asks where its text and its list belong. `wParam` names the question, `lParam` the
/// struct to fill in; a non-zero result means "answered". TSF IMEs (Microsoft Pinyin among them) prefer this to `hIMC`, and
/// the card has no `hIMC` to give them when none is attached yet, so answering here is what keeps the list at the caret.
pub(super) unsafe fn ime_request(h: HWND, wp: WPARAM, lp: LPARAM) -> LRESULT {
    use windows_sys::Win32::UI::Input::Ime::{CANDIDATEFORM, CFS_CANDIDATEPOS, CFS_POINT, COMPOSITIONFORM, IMR_CANDIDATEWINDOW, IMR_COMPOSITIONWINDOW};
    let _ = h;
    let Some((x, top, bottom)) = st(|s| s.ime) else { return 0 };
    if lp == 0 {
        return 0;
    }
    match wp as u32 {
        IMR_COMPOSITIONWINDOW => {
            let cf = lp as usize as *mut COMPOSITIONFORM;
            (*cf).dwStyle = CFS_POINT;
            (*cf).ptCurrentPos = POINT { x, y: top };
            1
        }
        IMR_CANDIDATEWINDOW => {
            let cand = lp as usize as *mut CANDIDATEFORM;
            (*cand).dwIndex = 0;
            (*cand).dwStyle = CFS_CANDIDATEPOS;
            (*cand).ptCurrentPos = POINT { x, y: bottom };
            1
        }
        _ => 0,
    }
}

pub(super) unsafe fn ensure_icons(h: HWND) {
    st(|s| {
        if s.icons.len() > 300 {
            for (_, i) in s.icons.drain() {
                if i != 0 {
                    DestroyIcon(i as _);
                }
            }
        }
    });
    // a pending path is cached as 0 at once, so it is asked for only once even if its worker never returns
    let need: Vec<String> = st(|s| {
        let need: Vec<String> = s.results.iter().skip(s.top).take(MAX_ROWS).filter(|p| !s.icons.contains_key(*p) && quick::split(p).is_none()).cloned().collect();
        need.iter().for_each(|p| _ = s.icons.insert(p.clone(), 0));
        need
    });
    if need.is_empty() {
        return;
    }
    let run = st(|s| s.run);
    let hw = h as isize;
    std::thread::spawn(move || unsafe {
        use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
        CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32);
        for p in need {
            if winrust_common::apps::id_of(&p).is_some() {
                ICONS_DONE.lock().unwrap().push((p.clone(), shell_item_icon(&p)));
                PostMessageW(hw as HWND, WM_ICONS, 0, 0);
                continue;
            }
            let mut fi: SHFILEINFOW = zeroed();
            let path = icon_path(&p);
            if run {
                // a Run-mode command can be the AppExecLink alias of a Store app: show that app's icon (run.rs, alias_row)
                fi.hIcon = run::alias_row(&path).map_or(0, |row| shell_item_icon(&row)) as _;
            }
            if fi.hIcon.is_null() {
                let path = wide(&path);
                SHGetFileInfoW(path.as_ptr(), 0, &mut fi, size_of::<SHFILEINFOW>() as u32, SHGFI_ICON | SHGFI_LARGEICON);
                if fi.hIcon.is_null() {
                    // no icon of its own (unregistered type, vanished file): the generic one for that extension
                    SHGetFileInfoW(path.as_ptr(), 0x80, &mut fi, size_of::<SHFILEINFOW>() as u32, SHGFI_ICON | SHGFI_LARGEICON | SHGFI_USEFILEATTRIBUTES);
                }
            }
            ICONS_DONE.lock().unwrap().push((p, fi.hIcon as isize));
            PostMessageW(hw as HWND, WM_ICONS, 0, 0); // each icon shows as soon as it is ready
        }
    });
}

/// The icon of a shell item that is no file ("shell:AppsFolder\<app id>"): the path form of SHGetFileInfoW does not
/// parse it, its item id list does. 0 = none. Runs on the icon worker (COM is initialized there).
pub(super) unsafe fn shell_item_icon(name: &str) -> isize {
    use windows_sys::Win32::{System::Com::CoTaskMemFree, UI::Shell::{SHGFI_PIDL, SHParseDisplayName}};
    let mut pidl = null_mut();
    if SHParseDisplayName(wide(name).as_ptr(), null_mut(), &mut pidl, 0, null_mut()) != 0 || pidl.is_null() {
        return 0;
    }
    let mut fi: SHFILEINFOW = zeroed();
    SHGetFileInfoW(pidl as *const u16, 0, &mut fi, size_of::<SHFILEINFOW>() as u32, SHGFI_PIDL | SHGFI_ICON | SHGFI_LARGEICON);
    CoTaskMemFree(pidl as *const _);
    fi.hIcon as isize
}

pub(super) unsafe fn paint(h: HWND) {
    ensure_icons(h);
    let v = st(|s| View {
        scale: s.scale,
        fonts: s.fonts,
        text: s.text.clone(),
        rows: s.results.iter().enumerate().skip(s.top).take(MAX_ROWS).map(|(i, p)| {
            let (a, mut b) = if s.run { run_labels(p, s.run_src.get(i).copied()) } else { labels(p) };
            if !s.run && winrust_common::search::is_pinned(&s.pins, p) {
                b = format!("{}  \u{00B7}  {b}", winrust_common::t!("Закреплено", "Pinned", ja: "ピン留め済み", pt: "Fixado", zh: "已置顶", es: "Fijado", de: "Angeheftet", fr: "Épinglé", tr: "Sabitlendi", tw: "已置頂", ko: "고정됨"));
            }
            (a, b, s.icons.get(p).copied().unwrap_or(0), quick::split(p).map_or(String::new(), |q| q.2.to_string()))
        }).collect(),
        total: s.results.len(),
        sel_f: s.sel_f,
        caret: s.caret,
        all: s.all,
        renaming: s.rename.is_some(),
        menu: s.menu.as_ref().map(|m| {
            let (l, t, ..) = menu_rect(s, m);
            (l, t, m.hot, m.len)
        }),
        menu_items: s.menu.as_ref().map(|m| m.items.clone()).unwrap_or_default(),
        menu_pinned: !s.run && s.menu.as_ref().is_some_and(|m| start_pinned(&m.path)),
        menu_search_pinned: !s.run && s.menu.as_ref().is_some_and(|m| winrust_common::search::is_pinned(&s.pins, &m.path)),
        purge: purge_view(s),
        run: s.run,
        recent: s.recent,
    });
    let mut ps: PAINTSTRUCT = zeroed();
    let dc = BeginPaint(h, &mut ps);
    let mut rc: RECT = zeroed();
    GetClientRect(h, &mut rc);
    let (w, hgt) = (rc.right, rc.bottom);
    let mem = CreateCompatibleDC(dc);
    let bmp = CreateCompatibleBitmap(dc, w, hgt);
    let old = SelectObject(mem, bmp);
    draw(mem, w, hgt, &v);
    // the search results as UIA regions (screen px): Narrator reads each result and Invoke opens it
    if !v.text.is_empty() && v.purge.is_none() {
        let mut org = windows_sys::Win32::Foundation::POINT { x: 0, y: 0 };
        ClientToScreen(h, &mut org);
        let s_val = v.scale;
        let rtop = ((INPUT_H + PAD) as f32 * s_val).round() as i32;
        let rh = (ROW_H as f32 * s_val).round() as i32;
        let pad = (PAD as f32 * s_val).round() as i32;
        let regions = v
            .rows
            .iter()
            .enumerate()
            .map(|(i, (name, ..))| winrust_common::uia::Region {
                id: i as i32,
                name: name.clone(),
                rect: (
                    (org.x + pad) as f64,
                    (org.y + rtop + i as i32 * rh) as f64,
                    (w - 2 * pad) as f64,
                    rh as f64,
                ),
            })
            .collect();
        winrust_common::uia::set_regions(h, regions);
    }
    BitBlt(dc, 0, 0, w, hgt, mem, 0, 0, SRCCOPY);
    SelectObject(mem, old);
    DeleteObject(bmp);
    DeleteDC(mem);
    EndPaint(h, &ps);
}

pub(super) unsafe fn fill(dc: HDC, l: i32, t: i32, r: i32, b: i32, c: Rgb) {
    let br = CreateSolidBrush(rgb(c));
    FillRect(dc, &RECT { left: l, top: t, right: r, bottom: b }, br);
    DeleteObject(br);
}

pub(super) unsafe fn round_rect(g: *mut GpGraphics, x: f32, y: f32, w: f32, h: f32, r: f32, c: Rgb) {
    let r = if style().square() { 0.5 } else { r }; // a hair of a radius: zero-size arcs would drop the whole shape
    let mut path: *mut GpPath = null_mut();
    GdipCreatePath(FillModeAlternate, &mut path);
    let d = r * 2.0;
    GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
    GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0);
    GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
    GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
    GdipClosePathFigure(path);
    let mut b: *mut GpSolidFill = null_mut();
    GdipCreateSolidFill(argb(c), &mut b);
    GdipFillPath(g, b as *mut GpBrush, path);
    GdipDeleteBrush(b as *mut GpBrush);
    GdipDeletePath(path);
}

pub(super) unsafe fn text(dc: HDC, font: isize, c: Rgb, mut r: RECT, s: &str, flags: u32) {
    let w: Vec<u16> = s.encode_utf16().collect();
    let old = SelectObject(dc, font as _);
    SetTextColor(dc, rgb(c));
    DrawTextW(dc, w.as_ptr(), w.len() as i32, &mut r, flags | DT_NOPREFIX);
    SelectObject(dc, old);
}

pub(super) unsafe fn draw(dc: HDC, w: i32, hgt: i32, v: &View) {
    let s = v.scale;
    let p = |x: i32| (x as f32 * s).round() as i32;
    SetBkMode(dc, TRANSPARENT as i32);
    fill(dc, 0, 0, w, hgt, c_bg());

    let (rows_top, row_h) = (p(INPUT_H + PAD), ROW_H as f32 * s);
    let nrows = v.rows.len();

    // anti-aliased shapes first, then text on top
    let mut g: *mut GpGraphics = null_mut();
    GdipCreateFromHDC(dc, &mut g);
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    if nrows > 0 && v.purge.is_none() {
        let y = rows_top as f32 + v.sel_f * row_h;
        round_rect(g, p(PAD) as f32, y + 2.0 * s, (w - 2 * p(PAD)) as f32, row_h - 4.0 * s, 10.0 * s, c_sel());
        round_rect(g, p(PAD + 4) as f32, y + row_h / 2.0 - 10.0 * s, 3.0 * s, 20.0 * s, 1.5 * s, c_accent());
    }
    GdipDeleteGraphics(g);

    // input row
    let mid = p(INPUT_H) / 2;
    let (glyph, gc) = if v.run { ("\u{E756}", c_accent()) } else { ("\u{E721}", c_dim()) }; // Run mode: a prompt, not a magnifier
    text(dc, v.fonts[F_ICON], gc, RECT { left: p(22), top: mid - p(14), right: p(52), bottom: mid + p(14) }, glyph, DT_SINGLELINE | DT_VCENTER);
    let area = RECT { left: p(58), top: mid - p(18), right: w - p(24), bottom: mid + p(18) };
    let shown = String::from_utf16_lossy(&v.text);
    if v.text.is_empty() {
        let hint = if v.run { winrust_common::t!("Программа, папка, документ или сайт", "Type a program, folder, document or website", ja: "プログラム、フォルダー、ドキュメント、Web サイトを入力", pt: "Digite um programa, pasta, documento ou site", zh: "键入程序、文件夹、文档或网站", es: "Escribe un programa, carpeta, documento o sitio web", de: "Programm, Ordner, Dokument oder Website eingeben", fr: "Saisissez le nom d’un programme, dossier, document ou site web", tr: "Program, klasör, belge veya web sitesi yaz", tw: "輸入程式、資料夾、文件或網站", ko: "프로그램, 폴더, 문서 또는 웹사이트 입력") } else { winrust_common::t!("Файлы, приложения, команды  ·  mods — магазин модов", "Files, apps, commands  ·  mods opens the mod store", ja: "ファイル、アプリ、コマンド  ·  mods で MOD ストア", pt: "Arquivos, apps, comandos  ·  mods abre a loja de mods", zh: "文件、应用、命令  ·  输入 mods 打开模组商店", es: "Archivos, apps, comandos  ·  «mods» abre la tienda de mods", de: "Dateien, Apps, Befehle  ·  mods öffnet den Mod-Store", fr: "Fichiers, applications, commandes · « mods » ouvre la boutique de mods", tr: "Dosyalar, uygulamalar, komutlar · mod mağazası için mods yaz", tw: "檔案、應用程式、命令  ·  輸入 mods 開啟模組商店", ko: "파일, 앱, 명령어 · mods 입력 시 모드 스토어 열기") };
        text(dc, v.fonts[F_INPUT], c_faint(), area, hint, DT_SINGLELINE | DT_VCENTER);
    } else {
        let mut size: SIZE = zeroed();
        let old = SelectObject(dc, v.fonts[F_INPUT] as _);
        GetTextExtentPoint32W(dc, v.text.as_ptr(), v.text.len() as i32, &mut size);
        SelectObject(dc, old);
        let overflow = (size.cx - (area.right - area.left - p(4))).max(0); // keep the end (caret) in view
        let saved = SaveDC(dc);
        IntersectClipRect(dc, area.left, area.top, area.right, area.bottom);
        if v.all {
            fill(dc, area.left - overflow, mid - p(13), area.left - overflow + size.cx, mid + p(13), c_border());
        }
        text(dc, v.fonts[F_INPUT], c_text(), RECT { left: area.left - overflow, ..area }, &shown, DT_SINGLELINE | DT_VCENTER | DT_NOCLIP);
        if v.caret {
            fill(dc, area.left - overflow + size.cx + p(2), mid - p(13), area.left - overflow + size.cx + p(4), mid + p(13), c_accent());
        }
        RestoreDC(dc, saved);
    }
    if v.text.is_empty() && v.caret {
        fill(dc, p(58), mid - p(13), p(58) + p(2), mid + p(13), c_accent());
    }

    if !v.text.is_empty() || v.purge.is_some() || nrows > 0 {
        fill(dc, p(PAD + 6), p(INPUT_H) - 1, w - p(PAD + 6), p(INPUT_H), c_border()); // separator
    }
    if let Some(pv) = &v.purge {
        return draw_purge(dc, w, v, pv);
    }
    if nrows == 0 {
        if !v.text.is_empty() {
            text(dc, v.fonts[F_NAME], c_dim(), RECT { left: 0, top: rows_top, right: w, bottom: rows_top + row_h as i32 }, winrust_common::t!("Нет результатов", "No results", ja: "結果なし", pt: "Nada encontrado", zh: "无结果", es: "Sin resultados", de: "Keine Ergebnisse", fr: "Aucun résultat", tr: "Sonuç yok", tw: "無結果", ko: "검색 결과가 없습니다"), DT_SINGLELINE | DT_VCENTER | DT_CENTER);
        }
        return;
    }

    for (i, (name, sub, icon, glyph)) in v.rows.iter().enumerate() {
        let y0 = rows_top + (i as f32 * row_h) as i32;
        let isz = p(28);
        if !glyph.is_empty() {
            text(dc, v.fonts[F_ICON], c_accent(), RECT { left: p(PAD + 16), top: y0, right: p(PAD + 16) + isz, bottom: y0 + row_h as i32 }, glyph, DT_SINGLELINE | DT_VCENTER | DT_CENTER);
        } else if *icon != 0 {
            DrawIconEx(dc, p(PAD + 16), y0 + (row_h as i32 - isz) / 2, *icon as _, isz, isz, 0, null_mut(), DI_NORMAL);
        }
        let (left, right) = (p(PAD + 16 + 28 + 14), w - p(PAD + 14));
        text(dc, v.fonts[F_NAME], c_text(), RECT { left, top: y0 + p(7), right, bottom: y0 + p(29) }, name, DT_SINGLELINE | DT_END_ELLIPSIS);
        text(dc, v.fonts[F_PATH], c_dim(), RECT { left, top: y0 + p(29), right, bottom: y0 + p(47) }, sub, DT_SINGLELINE | DT_END_ELLIPSIS);
    }
    let foot_y = rows_top + (nrows as f32 * row_h) as i32;
    let more = if v.total > nrows { format!("   \u{2022}   {}", if v.recent { items_text(v.total) } else { results_text(v.total) }) } else { String::new() };
    text(
        dc,
        v.fonts[F_HINT],
        c_faint(),
        RECT { left: p(PAD + 16), top: foot_y + p(4), right: w - p(PAD + 14), bottom: foot_y + p(FOOT_H) },
        &if v.run {
            winrust_common::t!("{21B5} выполнить     Ctrl+Shift+{21B5} от администратора     Tab дополнить     Esc закрыть", "\u{21B5} run     Ctrl+Shift+\u{21B5} as administrator     Tab complete     Esc close", ja: "{21B5} 実行     Ctrl+Shift+{21B5} 管理者として実行     Tab 補完     Esc 閉じる", pt: "{21B5} executar     Ctrl+Shift+{21B5} como administrador     Tab completar     Esc fechar", zh: "↵ 运行     Ctrl+Shift+↵ 以管理员身份运行     Tab 补全     Esc 关闭", es: "\u{21B5} ejecutar     Ctrl+Shift+\u{21B5} como administrador     Tab completar     Esc cerrar", de: "↵ ausführen     Strg+Umschalt+↵ als Administrator     Tab vervollständigen     Esc schließen", fr: "↵ exécuter     Ctrl+Shift+↵ en tant qu’administrateur     Tab compléter     Esc fermer", tr: "↵ çalıştır     Ctrl+Shift+↵ yönetici olarak     Tab tamamla     Esc kapat", tw: "↵ 執行     Ctrl+Shift+↵ 以系統管理員身分執行     Tab 自動完成     Esc 關閉").to_string()
        } else if v.renaming {
            winrust_common::t!("Новое имя     ↵ переименовать     Esc отмена", "Type the new name     \u{21B5} rename     Esc cancel", ja: "新しい名前     ↵ 名前の変更     Esc キャンセル", pt: "Novo nome     ↵ renomear     Esc cancelar", zh: "新名称     ↵ 重命名     Esc 取消", es: "Escribe el nombre nuevo     \u{21B5} cambiar nombre     Esc cancelar", de: "Neuen Namen eingeben     ↵ umbenennen     Esc abbrechen", fr: "Saisissez le nouveau nom     ↵ renommer     Esc annuler", tr: "Yeni adı yaz     ↵ yeniden adlandır     Esc iptal", tw: "輸入新名稱     ↵ 重新命名     Esc 取消").to_string()
        } else {
            let hint: String = winrust_common::tf!("\u{2191}\u{2193} выбор     \u{21B5} открыть     Ctrl+\u{21B5} папка     ПКМ меню     Esc закрыть{}", "\u{2191}\u{2193} select     \u{21B5} open     Ctrl+\u{21B5} folder     Right-click menu     Esc close{}", ja: "\u{2191}\u{2193} 選択     \u{21B5} 開く     Ctrl+\u{21B5} フォルダー     右クリック メニュー     Esc 閉じる{}", pt: "\u{2191}\u{2193} selecionar     \u{21B5} abrir     Ctrl+\u{21B5} pasta     Menu do botão direito     Esc fechar{}", zh: "\u{2191}\u{2193} 选择     \u{21B5} 打开     Ctrl+\u{21B5} 文件夹     右键菜单     Esc 关闭{}", es: "\u{2191}\u{2193} seleccionar     \u{21B5} abrir     Ctrl+\u{21B5} carpeta     Clic derecho: menú     Esc cerrar{}", de: "↑↓ auswählen     ↵ öffnen     Strg+↵ Ordner     Rechtsklick Menü     Esc schließen{}", fr: "↑↓ sélectionner     ↵ ouvrir     Ctrl+↵ dossier     menu clic droit     Esc fermer{}", tr: "↑↓ seç     ↵ aç     Ctrl+↵ klasör     Sağ tık menüsü     Esc kapat{}", tw: "\u{2191}\u{2193} 選擇     \u{21B5} 開啟     Ctrl+\u{21B5} 資料夾     右鍵選單     Esc 關閉{}", more);
            if v.recent {
                format!("{}   \u{00B7}   {hint}", winrust_common::t!("Недавние", "Recent", ja: "最近", pt: "Recentes", zh: "最近打开", es: "Recientes", de: "Zuletzt geöffnet", fr: "Récents", tr: "Son kullanılanlar", tw: "最近開啟", ko: "최근 항목"))
            } else {
                hint
            }
        },
        DT_SINGLELINE | DT_VCENTER,
    );

    if let Some((l, t, hot, len)) = v.menu {
        let (mw, pad, ih) = (p(MENU_W), p(MENU_PAD), p(MENU_ITEM_H));
        let mh = pad * 2 + len as i32 * ih;
        let mut g: *mut GpGraphics = null_mut();
        GdipCreateFromHDC(dc, &mut g);
        GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
        round_rect(g, l as f32, t as f32, mw as f32, mh as f32, 10.0 * s, c_border());
        round_rect(g, (l + 1) as f32, (t + 1) as f32, (mw - 2) as f32, (mh - 2) as f32, 9.0 * s, c_menu_bg());
        round_rect(g, (l + pad) as f32, (t + pad + hot as i32 * ih) as f32, (mw - 2 * pad) as f32, ih as f32, 7.0 * s, c_menu_hot());
        GdipDeleteGraphics(g);
        for (i, &item) in v.menu_items.iter().enumerate().take(len) {
            let label = menu_labels()[item];
            let label = if item == 4 && v.menu_pinned {
                winrust_common::t!("Убрать из Пуска", "Remove from Start", ja: "スタートから削除", pt: "Remover do Iniciar", zh: "从开始菜单移除", es: "Quitar de Inicio", de: "Aus Start entfernen", fr: "Retirer de Démarrer", tr: "Başlat'tan kaldır", tw: "從開始功能表移除")
            } else if item == 5 && v.menu_search_pinned {
                winrust_common::t!("Открепить в поиске", "Unpin from search", ja: "検索のピン留めを外す", pt: "Desafixar da busca", zh: "取消搜索置顶", es: "Dejar de fijar en la búsqueda", de: "In der Suche lösen", fr: "Désépingler de la recherche", tr: "Aramadaki sabitlemeyi kaldır", tw: "取消搜尋置頂", ko: "검색 고정 해제")
            } else {
                label
            };
            let y0 = t + pad + i as i32 * ih;
            let c = if !v.run && item == menu_labels().len() - 1 { DANGER } else { c_text() };
            text(dc, v.fonts[F_PATH], c, RECT { left: l + pad + p(12), top: y0, right: l + mw - pad, bottom: y0 + ih }, label, DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
        }
    }
}
