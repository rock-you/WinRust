//! Windows Update through the Windows Update Agent COM API (documented): look for updates, download and install them.
//! Searching and installing take minutes, so they run in a thread; the window shows `state()`. Installing needs administrator
//! rights: without them a helper that has them installs (see `elevate`).
//! Like the Settings app, the updates Windows installs by itself ("Available updates") are kept apart from the optional
//! ones ("Optional updates": drivers, previews and the like), which are installed only when picked, one by one or all at
//! once, or with "Install all now" (#335).
mod elevate;
mod outcome;
use outcome::reason;
pub use outcome::Outcome;
use std::sync::Mutex;
use windows::{
    Win32::System::{
        Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
        UpdateAgent::*,
    },
    core::{BSTR, HRESULT, Interface},
};

/// An update waiting to be installed.
#[derive(Clone)]
pub struct Found {
    pub id: String, // UpdateID: the same update after another search
    pub title: String,
    pub optional: bool,
    pub driver: bool,
}

#[derive(Clone, Default)]
pub struct State {
    pub busy: Option<String>,      // what is going on right now
    pub found: Option<Vec<Found>>, // the updates waiting; None: not looked yet
    pub picked: Vec<String>,       // the optional updates picked to install, by id
    pub note: String,              // the result of the last action
    pub results: Results,          // when that was an install: what became of each update
}

/// What became of each update of an install.
pub type Results = Vec<(Found, Outcome)>;

/// What `install` installs.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Which {
    Available, // what Windows would install by itself
    Picked,    // the optional ones picked
    All,       // both, whatever is picked
}

static STATE: Mutex<State> = Mutex::new(State { busy: None, found: None, picked: Vec::new(), note: String::new(), results: Vec::new() });

pub fn state() -> State {
    STATE.lock().map(|s| s.clone()).unwrap_or_default()
}

fn with<T>(f: impl FnOnce(&mut State) -> T) {
    if let Ok(mut s) = STATE.lock() {
        f(&mut s);
    }
}

/// Picks an optional update to install, or unpicks it.
pub fn pick(id: &str) {
    with(|s| match s.picked.iter().position(|p| p == id) {
        Some(i) => _ = s.picked.remove(i),
        None => s.picked.push(id.to_string()),
    });
}

/// Picks every optional update, or unpicks them when all are picked.
pub fn pick_all() {
    with(State::toggle_all);
}

impl State {
    fn toggle_all(&mut self) {
        self.picked = if self.all_picked() { Vec::new() } else { self.optional_ids() };
    }

    fn optional_ids(&self) -> Vec<String> {
        self.found.iter().flatten().filter(|f| f.optional).map(|f| f.id.clone()).collect()
    }

    /// Every optional update is picked (false when there is none).
    pub fn all_picked(&self) -> bool {
        let ids = self.optional_ids();
        !ids.is_empty() && ids.iter().all(|id| self.picked.contains(id))
    }

    /// The optional updates that `which` installs, by id. `All` means the ones on the list at the click: `install` searches
    /// again, and a driver that turns up only then was never shown to the user.
    fn optional_for(&self, which: Which) -> Vec<String> {
        match which {
            Which::Available => Vec::new(),
            Which::Picked => self.picked.clone(),
            Which::All => self.optional_ids(),
        }
    }
}

fn wanted(f: &Found, which: Which, optional: &[String]) -> bool {
    if f.optional { optional.contains(&f.id) } else { which != Which::Picked }
}

fn session() -> windows::core::Result<IUpdateSession> {
    unsafe {
        crate::com::hold_mta();
        CoCreateInstance(&UpdateSession, None, CLSCTX_INPROC_SERVER)
    }
}

fn search(s: &IUpdateSession) -> windows::core::Result<IUpdateCollection> {
    // no Type filter: drivers and firmware too, as Windows Update itself offers them (#100); they land among the optional ones
    unsafe { s.CreateUpdateSearcher()?.Search(&BSTR::from("IsInstalled=0 and IsHidden=0"))?.Updates() }
}

/// Optional: Windows would not install it by itself. It is not selected automatically (`AutoSelectOnWebSites`: driver
/// offers, previews) or is offered only to someone who browses for it (`IUpdate3::BrowseOnly`).
fn is_optional(u: &IUpdate) -> bool {
    unsafe {
        let browse_only = u.cast::<IUpdate3>().and_then(|u| u.BrowseOnly()).is_ok_and(|b| b.as_bool());
        browse_only || u.AutoSelectOnWebSites().is_ok_and(|b| !b.as_bool())
    }
}

fn describe(u: &IUpdate) -> Option<Found> {
    unsafe {
        Some(Found {
            id: u.Identity().ok()?.UpdateID().ok()?.to_string(),
            title: u.Title().ok()?.to_string(),
            optional: is_optional(u),
            driver: u.Type().is_ok_and(|t| t == utDriver),
        })
    }
}

fn list(c: &IUpdateCollection) -> Vec<Found> {
    unsafe { (0..c.Count().unwrap_or(0)).filter_map(|i| c.get_Item(i).ok()).filter_map(|u| describe(&u)).collect() }
}

/// How many updates Windows would install by itself.
pub fn available(found: &[Found]) -> usize {
    found.iter().filter(|f| !f.optional).count()
}

fn start(what: &str, done: impl FnOnce() + Send + 'static, job: impl FnOnce() -> String + Send + 'static) {
    let mut busy = true;
    with(|s| {
        busy = s.busy.is_some();
        if !busy {
            s.busy = Some(what.to_string());
            (s.note, s.results) = (String::new(), Vec::new()); // those of the action before
        }
    });
    if busy {
        return;
    }
    std::thread::spawn(move || {
        let note = job();
        with(|s| (s.busy, s.note) = (None, note));
        done();
    });
}

/// Looks for updates.
pub fn check(done: impl FnOnce() + Send + 'static) {
    start(t!("Поиск обновлений…", "Checking for updates…", ar: "جارٍ التحقق من وجود تحديثات…", ja: "更新プログラムを確認しています…", pt: "Verificando atualizações…", zh: "正在检查更新…", es: "Buscando actualizaciones…", de: "Suche nach Updates …", fr: "Recherche de mises à jour…", tr: "Güncellemeler denetleniyor…", tw: "正在檢查更新…", uk: "Пошук оновлень…", pl: "Sprawdzanie aktualizacji…"), done, || match session().and_then(|s| search(&s)) {
        Ok(c) => {
            let t = list(&c);
            let n = available(&t);
            let note = if t.is_empty() {
                t!("Обновлений нет: установлены все", "You're up to date", ar: "جهازك محدّث", ja: "最新の状態です", pt: "Você está atualizado", zh: "已安装所有更新", es: "Estás al día", de: "Sie sind auf dem neuesten Stand", fr: "Votre système est à jour", tr: "Her şey güncel", tw: "您的裝置已是最新狀態", uk: "Оновлень немає: усе встановлено", pl: "Wszystko jest aktualne").into()
            } else {
                tf!("Найдено обновлений: {}", "Updates found: {}", ar: "التحديثات الموجودة: {}", ja: "見つかった更新プログラム: {}", pt: "Atualizações encontradas: {}", zh: "找到更新：{}", es: "Actualizaciones encontradas: {}", de: "Gefundene Updates: {}", fr: "Mises à jour trouvées : {}", tr: "Bulunan güncellemeler: {}", tw: "找到更新：{}", uk: "Знайдено оновлень: {}", pl: "Znalezione aktualizacje: {}", n) + &if n < t.len() { tf!(", необязательных: {}", ", optional: {}", ar: "، اختياري: {}", ja: "、オプション: {}", pt: ", opcionais: {}", zh: "，可选：{}", es: ", opcionales: {}", tw: "，選用：{}", uk: ", необов'язкових: {}", fr: ", facultatives : {}", de: ", optional: {}", tr: ", isteğe bağlı: {}", pl: ", opcjonalne: {}", t.len() - n) } else { String::new() }
            };
            with(|s| {
                s.picked.retain(|p| t.iter().any(|f| f.optional && &f.id == p)); // a pick survives a new search
                s.found = Some(t);
            });
            note
        }
        Err(e) => tf!("Не удалось проверить: {}", "Could not check: {}", ar: "تعذّر التحقق: {}", ja: "確認できませんでした: {}", pt: "Não foi possível verificar: {}", zh: "无法检查：{}", es: "No se pudo comprobar: {}", de: "Prüfung nicht möglich: {}", fr: "Impossible de rechercher les mises à jour : {}", tr: "Denetlenemedi: {}", tw: "無法檢查：{}", uk: "Не вдалося перевірити: {}", pl: "Nie udało się sprawdzić: {}", reason(e.code())),
    });
}

/// Shows an update's licence terms; they are accepted only by the user's "Yes".
fn agrees(title: &str, terms: &str) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{IDYES, MB_DEFBUTTON2, MB_SETFOREGROUND, MB_TOPMOST, MB_YESNO, MessageBoxW};
    // shortcut: a message box cannot scroll, long terms are cut; a scrolling dialog if real updates need it
    let cut: String = terms.chars().take(2000).collect();
    let text = tf!("{cut}\n\nПринять условия лицензии и установить?", "{cut}\n\nAccept the licence terms and install?", ar: "{cut}\n\nهل تقبل شروط الترخيص وتثبّت؟", ja: "{cut}\n\nライセンス条項に同意してインストールしますか?", pt: "{cut}\n\nAceitar os termos de licença e instalar?", zh: "{cut}\n\n接受许可条款并安装吗？", es: "{cut}\n\n¿Aceptar los términos de licencia e instalar?", de: "{cut}\n\nLizenzbedingungen akzeptieren und installieren?", fr: "{cut}\n\nAccepter les termes de la licence et installer ?", tr: "{cut}\n\nLisans koşulları kabul edilip yüklensin mi?", tw: "{cut}\n\n接受授權條款並安裝嗎？", uk: "{cut}\n\nПрийняти умови ліцензії та встановити?", pl: "{cut}\n\nZaakceptować postanowienia licencyjne i zainstalować?");
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let flags = MB_YESNO | MB_DEFBUTTON2 | MB_SETFOREGROUND | MB_TOPMOST;
    unsafe { MessageBoxW(std::ptr::null_mut(), wide(&text).as_ptr(), wide(title).as_ptr(), flags) == IDYES }
}

fn succeeded(c: OperationResultCode) -> bool {
    c == orcSucceeded || c == orcSucceededWithErrors
}

/// The last install in one line.
fn summary(results: &[(Found, Outcome)]) -> String {
    if results.is_empty() {
        return t!("Нечего устанавливать", "Nothing to install", ar: "لا شيء لتثبيته", ja: "インストールするものはありません", pt: "Nada para instalar", zh: "没有要安装的内容", es: "Nada que instalar", tw: "沒有可安裝的項目", uk: "Немає чого встановлювати", fr: "Rien à installer", de: "Nichts zu installieren", tr: "Yüklenecek bir şey yok", pl: "Nie ma nic do zainstalowania").into();
    }
    let failed = results.iter().filter(|(_, o)| !o.installed()).count();
    if failed > 0 {
        return tf!("Не установлено обновлений: {} из {}", "{} of {} updates were not installed", ar: "لم يُثبّت {} من {} تحديثات", ja: "{} / {} 件の更新プログラムをインストールできませんでした", pt: "{} de {} atualizações não foram instaladas", zh: "有 {} 个更新未安装（共 {} 个）", es: "No se instalaron {} de {} actualizaciones", de: "{} von {} Updates wurden nicht installiert", fr: "{} mises à jour sur {} n’ont pas été installées", tr: "{}/{} güncelleme yüklenemedi", tw: "有 {} 個更新未安裝（共 {} 個）", uk: "Не встановлено оновлень: {} із {}", pl: "Niezainstalowane aktualizacje: {} z {}", failed, results.len());
    }
    if results.iter().any(|(_, o)| *o == Outcome::Restart) { t!("Установлено. Нужна перезагрузка", "Installed. Restart to finish", ar: "تم التثبيت. أعد التشغيل للإنهاء", ja: "インストールしました。完了するには再起動してください", pt: "Instalado. Reinicie para concluir", zh: "安装完成，需要重启", es: "Instaladas. Reinicia para terminar", de: "Installiert. Neustart zum Abschließen", fr: "Installation terminée. Redémarrez pour terminer", tr: "Yüklendi. Tamamlamak için yeniden başlat", tw: "已安裝。請重新啟動以完成更新", uk: "Установлено. Потрібне перезавантаження", pl: "Zainstalowano. Uruchom ponownie, aby zakończyć").into() } else { t!("Обновления установлены", "Updates installed", ar: "تم تثبيت التحديثات", ja: "更新プログラムをインストールしました", pt: "Atualizações instaladas", zh: "更新已安装", es: "Actualizaciones instaladas", de: "Updates installiert", fr: "Mises à jour installées", tr: "Güncellemeler yüklendi", tw: "更新已安裝", uk: "Оновлення встановлено", pl: "Zainstalowano aktualizacje").into() }
}

/// Downloads and installs the updates of `which`.
pub fn install(which: Which, done: impl FnOnce() + Send + 'static) {
    let optional = state().optional_for(which);
    start(t!("Загрузка и установка обновлений…", "Downloading and installing updates…", ar: "جارٍ تنزيل التحديثات وتثبيتها…", ja: "更新プログラムをダウンロードしてインストールしています…", pt: "Baixando e instalando atualizações…", zh: "正在下载并安装更新…", es: "Descargando e instalando actualizaciones…", de: "Updates werden heruntergeladen und installiert …", fr: "Téléchargement et installation des mises à jour…", tr: "Güncellemeler indiriliyor ve yükleniyor…", tw: "正在下載並安裝更新…", uk: "Завантаження та встановлення оновлень…", pl: "Pobieranie i instalowanie aktualizacji…"), done, move || {
        let r = if winrust_common::proc::elevated() { run(which, &optional).map_err(|e| e.code()) } else { elevate::install(which, &optional) };
        match r {
            Ok(results) => {
                let note = summary(&results);
                with(|s| {
                    let installed = |id: &String| results.iter().any(|(f, o)| &f.id == id && o.installed());
                    if let Some(f) = s.found.as_mut() {
                        f.retain(|f| !installed(&f.id));
                    }
                    s.picked.retain(|p| !installed(p));
                    s.results = results;
                });
                note
            }
            Err(e) => tf!("Не удалось установить: {}", "Could not install: {}", ar: "تعذّر التثبيت: {}", ja: "インストールできませんでした: {}", pt: "Não foi possível instalar: {}", zh: "无法安装：{}", es: "No se pudo instalar: {}", de: "Installation nicht möglich: {}", fr: "Impossible d’installer les mises à jour : {}", tr: "Yüklenemedi: {}", tw: "無法安裝：{}", uk: "Не вдалося встановити: {}", pl: "Nie udało się zainstalować: {}", reason(e)),
        }
    });
}

/// The install itself, in a process with administrator rights: `which`, with these optional updates.
fn run(which: Which, optional: &[String]) -> windows::core::Result<Results> {
    let mut results = Vec::new();
    unsafe {
        let s = session()?;
        let all = search(&s)?;
        let collection = || CoCreateInstance::<_, IUpdateCollection>(&UpdateCollection, None, CLSCTX_INPROC_SERVER);
        let (found, ready) = (collection()?, collection()?);
        let mut asked = Vec::new();
        for i in 0..all.Count()? {
            let u = all.get_Item(i)?;
            if let Some(f) = describe(&u).filter(|f| wanted(f, which, optional)) {
                if !u.EulaAccepted()?.as_bool() {
                    if !agrees(&f.title, &u.EulaText()?.to_string()) {
                        continue;
                    }
                    u.AcceptEula()?;
                }
                found.Add(&u)?;
                asked.push(f);
            }
        }
        if asked.is_empty() {
            return Ok(results);
        }
        let d = s.CreateUpdateDownloader()?;
        d.SetUpdates(&found)?;
        let r = d.Download()?;
        // the updates that did download are installed without the others
        let mut downloaded = Vec::new();
        for (i, f) in (0..).zip(asked) {
            let r = r.GetUpdateResult(i)?;
            if succeeded(r.ResultCode()?) {
                ready.Add(&found.get_Item(i)?)?;
                downloaded.push(f);
            } else {
                results.push((f, Outcome::NotDownloaded(HRESULT(r.HResult()?))));
            }
        }
        if !downloaded.is_empty() {
            let inst = s.CreateUpdateInstaller()?;
            inst.SetUpdates(&ready)?;
            let r = inst.Install()?;
            for (i, f) in (0..).zip(downloaded) {
                let r = r.GetUpdateResult(i)?;
                let o = match succeeded(r.ResultCode()?) {
                    true if r.RebootRequired()?.as_bool() => Outcome::Restart,
                    true => Outcome::Installed,
                    false => Outcome::Failed(HRESULT(r.HResult()?)),
                };
                results.push((f, o));
            }
        }
        Ok(results)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn update(id: &str, optional: bool) -> Found {
        Found { id: id.into(), title: id.into(), optional, driver: optional }
    }

    fn found() -> State {
        State { found: Some(vec![update("security", false), update("driver", true), update("preview", true)]), ..Default::default() }
    }

    /// The updates of a later search that `which`, clicked in `s`, installs.
    fn installs(s: &State, which: Which, later: &[Found]) -> Vec<String> {
        let optional = s.optional_for(which);
        later.iter().filter(|f| wanted(f, which, &optional)).map(|f| f.id.clone()).collect()
    }

    #[test]
    fn each_button_installs_its_own_updates() {
        let mut s = found();
        let list = s.found.clone().unwrap();
        s.picked = vec!["preview".into()];
        assert_eq!(installs(&s, Which::Available, &list), ["security"]);
        assert_eq!(installs(&s, Which::Picked, &list), ["preview"]);
        assert_eq!(installs(&s, Which::All, &list), ["security", "driver", "preview"]);
        s.picked.clear();
        assert_eq!(installs(&s, Which::All, &list), ["security", "driver", "preview"], "nothing has to be picked");
    }

    #[test]
    fn an_optional_update_the_list_did_not_show_is_not_installed() {
        let s = found();
        let mut later = s.found.clone().unwrap();
        later.extend([update("firmware", true), update("defender", false)]);
        assert_eq!(installs(&s, Which::All, &later), ["security", "driver", "preview", "defender"]);
    }

    #[test]
    fn select_all_picks_every_optional_update_then_clears_them() {
        let mut s = found();
        s.picked = vec!["preview".into()];
        s.toggle_all();
        assert_eq!(s.picked, ["driver", "preview"], "the ones not picked yet are added");
        s.toggle_all();
        assert!(s.picked.is_empty());
    }

    #[test]
    fn all_picked_needs_every_optional_update() {
        let mut s = found();
        assert!(!s.all_picked());
        s.picked = vec!["driver".into()];
        assert!(!s.all_picked());
        s.picked = s.optional_ids();
        assert_eq!(s.picked, ["driver", "preview"], "never one that Windows installs by itself");
        assert!(s.all_picked());
        assert!(!State::default().all_picked(), "not looked yet");
        assert!(!State { found: Some(vec![update("security", false)]), ..Default::default() }.all_picked(), "none is optional");
    }
}
