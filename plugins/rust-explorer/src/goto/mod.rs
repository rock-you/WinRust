//! Goto submenu: bookmarks (`goto.txt`), quick access, drives, and copy/move to favorite folders.
mod action;
mod config;

pub use action::execute;
use action::{can_transfer_to, normalize_path};
use config::{GotoConfig, GotoItem, GroupNode, ItemKind, build_tree, glyph_for, load_config};

use std::path::{Path, PathBuf};
use windows_sys::Win32::{
    Storage::FileSystem::GetLogicalDrives,
    UI::WindowsAndMessaging::{CreatePopupMenu, HMENU},
};
use winrust_common::t;
use crate::{menu, pins, sh};

pub const MENU_GOTO_BASE: u32 = 0x9200;
const MENU_GOTO_MAX: u32 = 0x93FF;

#[derive(Clone, Debug)]
pub enum GotoAction {
    Open(GotoItem),
    CopyTo(PathBuf),
    MoveTo(PathBuf),
    AddPath { path: PathBuf, group: Vec<String> },
    OpenConfig,
}

#[derive(Clone, Debug)]
pub struct GotoEntry {
    pub id: u32,
    pub action: GotoAction,
}

struct MenuAlloc {
    entries: Vec<GotoEntry>,
    next_id: u32,
}

impl MenuAlloc {
    fn new() -> Self { Self { entries: Vec::new(), next_id: MENU_GOTO_BASE } }
    fn alloc(&mut self, action: GotoAction) -> Option<usize> {
        if self.next_id > MENU_GOTO_MAX { return None; }
        let id = self.next_id;
        self.next_id += 1;
        self.entries.push(GotoEntry { id, action });
        Some(id as usize)
    }
}

fn local_drives() -> Vec<PathBuf> {
    let mask = unsafe { GetLogicalDrives() };
    (0..26u32).filter(|&i| (mask & (1 << i)) != 0).map(|i| PathBuf::from(format!("{}:\\", (b'A' + i as u8) as char))).collect()
}

fn quick_access_entries() -> Vec<(String, &'static str, PathBuf)> {
    let known = pins::known_folders();
    pins::load(&known).into_iter().map(|p| {
        let found = known.iter().find(|k| pins::same_path(&k.path, &p));
        let lbl = found.map(|k| k.label.to_string())
            .or_else(|| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .unwrap_or_else(|| p.to_string_lossy().into_owned());
        let glyph = found.map(|k| k.glyph).unwrap_or("\u{E8B7}");
        (lbl, glyph, p)
    }).collect()
}

fn favorite_folders(custom: &[GotoItem], qa: &[(String, &'static str, PathBuf)]) -> Vec<(String, PathBuf)> {
    let mut out: Vec<(String, PathBuf)> = Vec::new();
    let mut push_unique = |label: String, path: PathBuf| {
        let norm = normalize_path(&path);
        if norm.is_dir() && !out.iter().any(|(_, e)| pins::same_path(e, &norm)) { out.push((label, norm)); }
    };
    for it in custom {
        if it.kind == ItemKind::Folder {
            let lbl = if it.group.is_empty() { it.label.clone() } else { format!("{} / {}", it.group.join(" / "), it.label) };
            push_unique(lbl, PathBuf::from(&it.target));
        }
    }
    for (lbl, _, p) in qa { push_unique(lbl.clone(), p.clone()); }
    out
}

fn add_here_label(is_cur_dir: bool) -> &'static str {
    if is_cur_dir {
        t!("Добавить папку", "Add folder", ar: "إضافة المجلد", ja: "このフォルダーを追加", pt: "Adicionar pasta", zh: "添加当前目录", cs: "Přidat složku", es: "Añadir carpeta", de: "Ordner hinzufügen", fr: "Ajouter ce dossier", tr: "Klasörü ekle", tw: "新增目前資料夾", ko: "현재 폴더 추가", uk: "Додати теку", pl: "Dodaj folder")
    } else {
        t!("Добавить сюда", "Add here", ar: "إضافة هنا", ja: "ここに追加", pt: "Adicionar aqui", zh: "添加到此", cs: "Přidat sem", es: "Añadir aquí", de: "Hier hinzufügen", fr: "Ajouter ici", tr: "Buraya ekle", tw: "新增至此", ko: "여기에 추가", uk: "Додати сюди", pl: "Dodaj tutaj")
    }
}

unsafe fn append_transfer_submenus(sub: HMENU, alloc: &mut MenuAlloc, selection: &[PathBuf], favs: &[(String, PathBuf)]) {
    if selection.is_empty() { return; }
    let copy_targets: Vec<_> = favs.iter().filter(|(_, d)| can_transfer_to(selection, d, false)).collect();
    let move_targets: Vec<_> = favs.iter().filter(|(_, d)| can_transfer_to(selection, d, true)).collect();
    if copy_targets.is_empty() && move_targets.is_empty() { return; }
    if !copy_targets.is_empty() {
        let csub = unsafe { CreatePopupMenu() };
        for (lbl, dir) in copy_targets {
            if let Some(id) = alloc.alloc(GotoAction::CopyTo(dir.clone())) { unsafe { menu::item(csub, id, "\u{E8B7}", lbl, false) }; }
        }
        let lbl = t!("Копировать в", "Copy to", ar: "نسخ إلى", ja: "コピー先", pt: "Copiar para", zh: "复制到", cs: "Kopírovat do", es: "Copiar a", de: "Kopieren nach", fr: "Copier vers", tr: "Kopyala", tw: "複製到", ko: "복사 위치", uk: "Копіювати до", pl: "Kopiuj do");
        unsafe { menu::submenu(sub, "\u{E8C8}", lbl, csub) };
    }
    if !move_targets.is_empty() {
        let msub = unsafe { CreatePopupMenu() };
        for (lbl, dir) in move_targets {
            if let Some(id) = alloc.alloc(GotoAction::MoveTo(dir.clone())) { unsafe { menu::item(msub, id, "\u{E8B7}", lbl, false) }; }
        }
        let lbl = t!("Переместить в", "Move to", ar: "نقل إلى", ja: "移動先", pt: "Mover para", zh: "移动到", cs: "Přesunout do", es: "Mover a", de: "Verschieben nach", fr: "Déplacer vers", tr: "Taşı", tw: "移動到", ko: "이동 위치", uk: "Перемістити до", pl: "Przenieś do");
        unsafe { menu::submenu(sub, "\u{E8DE}", lbl, msub) };
    }
    unsafe { menu::sep(sub) };
}

unsafe fn append_group_submenu(parent: HMENU, alloc: &mut MenuAlloc, node: &GroupNode, path: &[String], add_target: Option<&(PathBuf, bool)>) {
    let gsub = unsafe { CreatePopupMenu() };
    for it in &node.items {
        if let Some(id) = alloc.alloc(GotoAction::Open(it.clone())) {
            unsafe { menu::item(gsub, id, glyph_for(it.kind), &it.label, false) };
        }
    }
    for child in &node.children {
        let mut child_path = path.to_vec();
        child_path.push(child.name.clone());
        unsafe { append_group_submenu(gsub, alloc, child, &child_path, add_target) };
    }
    let has_content = !node.items.is_empty() || !node.children.is_empty();
    if let Some((target_path, is_cur_dir)) = add_target {
        if let Some(id) = alloc.alloc(GotoAction::AddPath { path: target_path.clone(), group: path.to_vec() }) {
            if has_content { unsafe { menu::sep(gsub) }; }
            unsafe { menu::item(gsub, id, "\u{E710}", add_here_label(*is_cur_dir), false) };
        }
    } else if !has_content {
        let empty_lbl = t!("(Пусто)", "(Empty)", ar: "(فارغ)", ja: "(空)", pt: "(Vazio)", zh: "(空)", cs: "(Prázdné)", es: "(Vacío)", de: "(Leer)", fr: "(Vide)", tr: "(Boş)", tw: "(空)", ko: "(비어 있음)", uk: "(Порожньо)", pl: "(Pusto)");
        unsafe { menu::item_off(gsub, 0, "", empty_lbl) };
    }
    unsafe { menu::submenu(parent, "\u{E838}", &node.name, gsub) };
}

unsafe fn append_bookmarks(sub: HMENU, alloc: &mut MenuAlloc, cfg: &GotoConfig, add_target: Option<&(PathBuf, bool)>) {
    let tree = build_tree(cfg);
    if tree.items.is_empty() && tree.children.is_empty() { return; }
    for it in &tree.items {
        if let Some(id) = alloc.alloc(GotoAction::Open(it.clone())) {
            unsafe { menu::item(sub, id, glyph_for(it.kind), &it.label, false) };
        }
    }
    for child in &tree.children {
        let path = vec![child.name.clone()];
        unsafe { append_group_submenu(sub, alloc, child, &path, add_target) };
    }
    unsafe { menu::sep(sub) };
}

unsafe fn append_quick_access(sub: HMENU, alloc: &mut MenuAlloc, qa: &[(String, &'static str, PathBuf)]) {
    if qa.is_empty() { return; }
    let menu_qa = unsafe { CreatePopupMenu() };
    for (lbl, glyph, p) in qa {
        let item = GotoItem { group: Vec::new(), label: lbl.clone(), target: p.to_string_lossy().into_owned(), args: String::new(), admin: false, kind: ItemKind::Folder };
        if let Some(id) = alloc.alloc(GotoAction::Open(item)) { unsafe { menu::item(menu_qa, id, glyph, lbl, false) }; }
    }
    let lbl = t!("Быстрый доступ", "Quick access", ar: "الوصول السريع", ja: "クイック アクセス", pt: "Acesso rápido", zh: "快速访问", cs: "Rychlý přístup", es: "Acceso rápido", de: "Schnellzugriff", fr: "Accès rapide", tr: "Hızlı erişim", tw: "快速存取", ko: "빠른 액세스", uk: "Швидкий доступ", pl: "Szybki dostęp");
    unsafe { menu::submenu(sub, "\u{E718}", lbl, menu_qa) };
}

unsafe fn append_drives(sub: HMENU, alloc: &mut MenuAlloc) {
    let drives = local_drives();
    if drives.is_empty() { return; }
    let dsub = unsafe { CreatePopupMenu() };
    for d in drives {
        let lbl = d.to_string_lossy().into_owned();
        let item = GotoItem { group: Vec::new(), label: lbl.clone(), target: lbl.clone(), args: String::new(), admin: false, kind: ItemKind::Folder };
        if let Some(id) = alloc.alloc(GotoAction::Open(item)) { unsafe { menu::item(dsub, id, "\u{EDA2}", &lbl, false) }; }
    }
    let lbl = t!("Диски", "Drives", ar: "محركات الأقراص", ja: "ドライブ", pt: "Unidades", zh: "本地磁盘", cs: "Jednotky", es: "Unidades", de: "Laufwerke", fr: "Lecteurs", tr: "Sürücüler", tw: "本機磁碟", ko: "드라이브", uk: "Диски", pl: "Dyski");
    unsafe { menu::submenu(sub, "\u{EDA2}", lbl, dsub) };
}

unsafe fn append_footer(sub: HMENU, alloc: &mut MenuAlloc, add_target: Option<(PathBuf, bool)>) {
    unsafe { menu::sep(sub) };
    if let Some((target_path, is_cur_dir)) = add_target {
        if let Some(id) = alloc.alloc(GotoAction::AddPath { path: target_path, group: Vec::new() }) {
            let lbl = if is_cur_dir {
                add_here_label(true)
            } else {
                t!("Добавить", "Add", ar: "إضافة", ja: "追加", pt: "Adicionar", zh: "添加", cs: "Přidat", es: "Añadir", de: "Hinzufügen", fr: "Ajouter", tr: "Ekle", tw: "新增", ko: "추가", uk: "Додати", pl: "Dodaj")
            };
            unsafe { menu::item(sub, id, "\u{E710}", lbl, false) };
        }
    }
    if let Some(id) = alloc.alloc(GotoAction::OpenConfig) {
        let lbl = t!("Изменить…", "Edit…", ar: "تحرير…", ja: "編集…", pt: "Editar…", zh: "编辑…", cs: "Upravit…", es: "Editar…", de: "Bearbeiten…", fr: "Modifier…", tr: "Düzenle…", tw: "編輯…", ko: "편집…", uk: "Змінити…", pl: "Edytuj…");
        unsafe { menu::item(sub, id, "\u{E70F}", lbl, false) };
    }
}

pub unsafe fn append_submenu(parent_menu: HMENU, selection: &[PathBuf], cur_dir: Option<&Path>) -> Vec<GotoEntry> {
    let cfg = load_config();
    let qa = quick_access_entries();
    let favs = favorite_folders(&cfg.items, &qa);
    let add_target: Option<(PathBuf, bool)> = match selection {
        [single] if single.is_absolute() && !sh::is_portable(single) => Some((single.clone(), false)),
        [] => cur_dir.filter(|d| d.is_dir() && d.is_absolute()).map(|d| (d.to_path_buf(), true)),
        _ => None,
    };

    let mut alloc = MenuAlloc::new();
    let sub = unsafe { CreatePopupMenu() };
    unsafe {
        append_transfer_submenus(sub, &mut alloc, selection, &favs);
        append_bookmarks(sub, &mut alloc, &cfg, add_target.as_ref());
        append_quick_access(sub, &mut alloc, &qa);
        append_drives(sub, &mut alloc);
        append_footer(sub, &mut alloc, add_target);
        let title = t!("Перейти", "Goto", ar: "الانتقال إلى", ja: "移動", pt: "Ir para", zh: "前往", cs: "Přejít na", es: "Ir a", de: "Gehe zu", fr: "Aller à", tr: "Git", tw: "前往", ko: "이동", uk: "Перейти", pl: "Przejdź do");
        menu::submenu(parent_menu, "\u{E72A}", title, sub);
    }
    alloc.entries
}

pub fn is_goto_id(id: u32) -> bool { (MENU_GOTO_BASE..=MENU_GOTO_MAX).contains(&id) }
