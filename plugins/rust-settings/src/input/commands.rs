//! Command execution (`run_cmd`) and UI font picker helpers.

use super::*;

/// Arms `key` for a second click (or confirms it); another key replaces the armed one.
fn arm(armed: &mut Option<String>, key: &str) -> bool {
    let again = armed.as_deref() == Some(key);
    *armed = if again { None } else { Some(key.to_string()) };
    again
}

pub(crate) fn once_more(label: &str) -> bool {
    APP.with_borrow_mut(|a| arm(&mut a.armed, label))
}

/// Transfers a Unicode text block to the clipboard only after preparing it successfully.
fn copy_text(hwnd: HWND, text: &str) -> bool {
    use windows_sys::Win32::{Foundation::GlobalFree, System::{DataExchange::*, Memory::*}};
    const CF_UNICODETEXT: u32 = 13;
    let text = wide(text);
    unsafe {
        let block = GlobalAlloc(GMEM_MOVEABLE, text.len() * std::mem::size_of::<u16>());
        if block.is_null() { return false; }
        let dest = GlobalLock(block);
        if dest.is_null() {
            GlobalFree(block);
            return false;
        }
        std::ptr::copy_nonoverlapping(text.as_ptr(), dest.cast::<u16>(), text.len());
        GlobalUnlock(block);
        if OpenClipboard(hwnd) == 0 {
            GlobalFree(block);
            return false;
        }
        let copied = EmptyClipboard() != 0 && !SetClipboardData(CF_UNICODETEXT, block).is_null();
        CloseClipboard();
        if !copied { GlobalFree(block); } // otherwise the clipboard owns it
        copied
    }
}

/// What a click on an `Item` row does.
pub(crate) unsafe fn run_cmd(hwnd: HWND, label: &str, cmd: Cmd) {
    unsafe {
        let say = |m: String| {
            APP.with_borrow_mut(|a| a.msg = Some(m));
            SetTimer(hwnd, MSG_TIMER, MSG_MS, None);
        };
        match cmd {
            // destructive ones need a second click on the same row
            Cmd::Uninstall(c, _) => {
                if once_more(label) {
                    say(if ext::uninstall(&c) { tf!("Запущено удаление «{}»", "Uninstalling \"{}\"", ar: "جارٍ إلغاء تثبيت \"{}\"", ja: "「{}」をアンインストールしています", pt: "Desinstalando \"{}\"", zh: "正在卸载“{}”", es: "Desinstalando «{}»", de: "„{}“ wird deinstalliert", fr: "Désinstallation de « {} »", tr: "\"{}\" kaldırılıyor", tw: "正在解除安裝「{}」", uk: "Запущено видалення «{}»", pl: "Odinstalowywanie „{}”", label) } else { tf!("Не удалось запустить удаление «{}»", "Could not start uninstalling \"{}\"", ar: "تعذر بدء إلغاء تثبيت \"{}\"", ja: "「{}」のアンインストールを開始できませんでした", pt: "Não foi possível iniciar a desinstalação de \"{}\"", zh: "无法开始卸载“{}”", es: "No se pudo iniciar la desinstalación de «{}»", de: "Deinstallation von „{}“ konnte nicht gestartet werden", fr: "Impossible de démarrer la désinstallation de « {} »", tr: "\"{}\" kaldırma işlemi başlatılamadı", tw: "無法開始解除安裝「{}」", uk: "Не вдалося запустити видалення «{}»", pl: "Nie udało się rozpocząć odinstalowywania „{}”", label) });
                }
            }
            // many drivers at once
            Cmd::Install(wu::Which::All) => {
                if once_more(label) {
                    wu::install(wu::Which::All, ping);
                    ping();
                }
            }
            Cmd::Restore(path) => {
                if once_more(label) {
                    security::restore(path);
                }
            }
            Cmd::RemoveExclusion(path) => {
                if once_more(label) {
                    security::remove_exclusion(path);
                }
            }
            Cmd::RemoveVideo(path) => {
                if once_more(&path) {
                    match live::remove(std::path::Path::new(&path)) {
                        Ok(()) => {
                            let p = pages(); // outside the borrow, as in refresh_page
                            APP.with_borrow_mut(|a| a.pages = p);
                            say(t!("Видео удалено", "Video removed", ar: "أُزيل الفيديو", ja: "動画を削除しました", pt: "Vídeo removido", zh: "视频已删除", cs: "Video odstraněno", es: "Vídeo eliminado", de: "Video entfernt", fr: "Vidéo supprimée", tr: "Video kaldırıldı", tw: "影片已移除", ko: "동영상이 제거되었습니다", uk: "Відео видалено", pl: "Usunięto wideo").into());
                        }
                        Err(e) => say(e),
                    }
                }
            }
            // never removes: a second click used to unpair the headset someone was trying to connect (#768)
            Cmd::BtDevice(id) => {
                APP.with_borrow_mut(|a| a.armed = None);
                let on = bt::connected(&id);
                bt::connect(id, label.to_string(), !on, ping);
            }
            Cmd::BtRemove(id) => {
                if once_more(&id) {
                    bt::unpair(id, ping);
                }
            }
            c => {
                if !matches!(c, Cmd::BarAction(6)) { // the reset asks twice as well
                    APP.with_borrow_mut(|a| a.armed = None);
                }
                match c {
                    Cmd::Vpn(v) => {
                        let name = v.name.clone();
                        if v.on {
                            std::thread::spawn(move || {
                                ext::hang_up(&name);
                                note(tf!("VPN «{}» отключён", "VPN \"{}\" disconnected", ar: "انقطع اتصال VPN \"{}\"", ja: "VPN「{}」を切断しました", pt: "VPN \"{}\" desconectada", zh: "VPN“{}”已断开", es: "VPN «{}» desconectada", de: "VPN „{}“ getrennt", fr: "VPN « {} » déconnecté", tr: "VPN \"{}\" bağlantısı kesildi", tw: "VPN「{}」已中斷連線", uk: "VPN «{}» відключено", pl: "Rozłączono VPN „{}”", name));
                            });
                        } else {
                            say(tf!("Подключение к «{}»…", "Connecting to \"{}\"…", ar: "جارٍ الاتصال بـ\"{}\"…", ja: "「{}」に接続中…", pt: "Conectando a \"{}\"…", zh: "正在连接“{}”…", es: "Conectando a «{}»…", de: "Verbindung mit „{}“ wird hergestellt …", fr: "Connexion à « {} »…", tr: "\"{}\" ağına bağlanılıyor…", tw: "正在連線至「{}”…", uk: "Підключення до «{}»…", pl: "Łączenie z „{}”…", name));
                            std::thread::spawn(move || note(ext::dial(&name, v.pbk.as_deref()).map_or_else(|e| e, |_| tf!("VPN «{}» подключён", "VPN \"{}\" connected", ar: "اتصل VPN \"{}\"", ja: "VPN「{}」に接続しました", pt: "VPN \"{}\" conectada", zh: "VPN“{}”已连接", es: "VPN «{}» conectada", de: "VPN „{}“ verbunden", fr: "VPN « {} » connecté", tr: "VPN \"{}\" bağlandı", tw: "VPN「{}」已連線", uk: "VPN «{}» підключено", pl: "Połączono VPN „{}”", name))));
                        }
                    }
                    Cmd::CleanTemp => {
                        ext::clean_temp(hwnd, || say(t!("Очистка…", "Cleaning…", ar: "جارٍ التنظيف…", ja: "クリーンアップ中…", pt: "Limpando…", zh: "正在清理…", es: "Limpiando…", de: "Bereinigung läuft …", fr: "Nettoyage…", tr: "Temizleniyor…", tw: "正在清理…", uk: "Очищення…", pl: "Czyszczenie…").into()), note);
                    }
                    Cmd::ResetColors => {
            look::reset_colors();
            InvalidateRect(hwnd, null(), 0);
        }
        Cmd::OpenPage(p) => {
            goto(hwnd, p);
            return;
        }
        Cmd::BarAction(id) => {
            if id == 6 && !once_more(label) { return; }
            if id == 1 {
                topbar_opts::cards::open_bar_menu();
                APP.with_borrow_mut(|a| { (a.scroll, a.hover, a.armed) = (0, None, None); });
                refresh_page(hwnd);
                return;
            }
            if let Some(m) = topbar_opts::editors::run_action(hwnd, id) { say(m); }
            if matches!(id, 0 | 5 | 6 | 10..=25 | 30..=45) { refresh_page(hwnd); }
        }
        Cmd::UiFont => {
            let cur = winrust_common::style::ui_face();
            if let Some(name) = pick_ui_font(hwnd, cur) {
                match winrust_common::style::set_custom_ui_font(&name) {
                    Ok(()) => {
                        sync_ui_font_row(hwnd);
                        say(tf!("Шрифт изменён: {}", "UI font changed: {}", ar: "تغيّر خط واجهة المستخدم: {}", zh: "界面字体已改为 {}", es: "Fuente de la interfaz cambiada: {}", tw: "介面字型已變更：{}", uk: "Шрифт змінено: {}", fr: "Police de l’interface modifiée : {}", de: "Schriftart der Oberfläche geändert: {}", tr: "Arayüz yazı tipi değişti: {}", pl: "Zmieniono czcionkę interfejsu: {}", name));
                    }
                    Err(e) => say(e),
                }
            }
        }
        Cmd::ResetUiFont => {
            match winrust_common::style::set_custom_ui_font("") {
                Ok(()) => {
                    sync_ui_font_row(hwnd);
                    say(t!("Шрифт интерфейса сброшен", "UI font reset to default", ar: "أُعيد خط واجهة المستخدم إلى الافتراضي", zh: "界面字体已恢复默认", es: "Fuente de la interfaz restablecida a la predeterminada", tw: "介面字型已重設為預設值", uk: "Шрифт інтерфейсу скинуто", fr: "Police de l’interface par défaut rétablie", de: "Schriftart der Oberfläche zurückgesetzt", tr: "Arayüz yazı tipi varsayılana döndürüldü", pl: "Przywrócono domyślną czcionkę interfejsu").into());
                }
                Err(e) => say(e),
            }
        }
        Cmd::Wallpaper => {
                        match backdrop::choose(hwnd) {
                            Ok(true) => say(t!("Обои изменены", "Wallpaper changed", zh: "壁纸已更换", ja: "壁紙を変更しました", pt: "Plano de fundo alterado", es: "Fondo de pantalla cambiado", de: "Hintergrundbild geändert", fr: "Fond d’écran modifié", tr: "Duvar kâğıdı değiştirildi", tw: "桌布已變更", uk: "Шпалери змінено", ar: "تغيّرت الخلفية", pl: "Zmieniono tapetę").into()),
                            Ok(false) => {}
                            Err(e) => say(e),
                        }
                    }
                    Cmd::LockWallpaper => wall::lock::choose(hwnd),
                    Cmd::LockFromDesktop => wall::lock::set_from_desktop(),
                    Cmd::WallpaperSite(url) => wall::link::open_site(url),
                    Cmd::Video(v) => {
                        if let Err(e) = live::play(Some(&v.path)) {
                            say(e);
                        }
                    }
                    Cmd::AddVideo => {
                        if let Some(file) = sys::pick_file(hwnd, &live::filter()) {
                            match live::add(std::path::Path::new(&file)) {
                                Ok(()) => {
                                    let p = pages(); // the list has a new row
                                    APP.with_borrow_mut(|a| a.pages = p);
                                    refresh_page(hwnd);
                                }
                                Err(e) => say(e),
                            }
                        }
                    }
                    Cmd::Engine => live::open_engine(),
                    Cmd::MoreWalls => {
                        live::toggle_all();
                        APP.with_borrow_mut(|a| a.pages = pages());
                        refresh_page(hwnd);
                    }
                    Cmd::LiveOff => {
                        if let Err(e) = live::play(None) {
                            say(e);
                        }
                    }
                    Cmd::Defender(args) => security::defender(args.iter().map(|a| a.to_string()).collect()),
                    Cmd::ScanFolder => {
                        if let Some(folder) = sys::pick_folder(hwnd) {
                            security::defender(["-Scan", "-ScanType", "3", "-File"].iter().map(|a| a.to_string()).chain([folder]).collect());
                        }
                    }
                    Cmd::DefenderUri(uri) => security::open_uri(hwnd, uri),
                    Cmd::ThemesPage => deskicon_rows::open_theme_page(hwnd),
                    Cmd::SecToggle(kind) => security::toggle_defender(hwnd, kind),
                    Cmd::AddExclusion => {
                        if let Some(folder) = sys::pick_folder(hwnd) {
                            security::add_exclusion(folder);
                        }
                    }
                    Cmd::DefaultApps(app, _) => default_apps::open(hwnd, &app),
                    Cmd::OpenShortcuts(tool) => {
                        if !winrust_common::shortcuts::open_tool(tool) {
                            if winrust_common::shortcuts::open_file_in_notepad() {
                                say(t!("rust-shortcuts не установлен — файл shortcuts.txt открыт в Блокноте.", "rust-shortcuts is not installed — opened shortcuts.txt in Notepad.", ar: "rust-shortcuts غير مثبت — فُتح shortcuts.txt في المفكرة.", ja: "rust-shortcuts が未導入のため、shortcuts.txt をメモ帳で開きました。", pt: "rust-shortcuts não está instalado — shortcuts.txt aberto no Bloco de Notas.", zh: "未安装 rust-shortcuts，已用记事本打开 shortcuts.txt。", es: "rust-shortcuts no está instalado; se abrió shortcuts.txt en el Bloc de notas.", tw: "尚未安裝 rust-shortcuts，已用記事本開啟 shortcuts.txt。", uk: "rust-shortcuts не встановлено — файл shortcuts.txt відкрито в Блокноті.", fr: "rust-shortcuts n’est pas installé — shortcuts.txt a été ouvert dans le Bloc-notes.", de: "rust-shortcuts ist nicht installiert — shortcuts.txt wurde im Editor geöffnet.", tr: "rust-shortcuts yüklü değil — shortcuts.txt Not Defteri'nde açıldı.", pl: "rust-shortcuts nie jest zainstalowany — otwarto shortcuts.txt w Notatniku.").into());
                            } else {
                                say(t!("Установите rust-shortcuts через установщик WinRust.", "Install rust-shortcuts from the WinRust setup.", ar: "ثبّت rust-shortcuts من إعداد WinRust.", ja: "WinRust セットアップから rust-shortcuts をインストールしてください。", pt: "Instale o rust-shortcuts pelo instalador da WinRust.", zh: "请先通过 WinRust 安装程序安装 rust-shortcuts。", es: "Instala rust-shortcuts desde el instalador de WinRust.", tw: "請透過 WinRust 安裝程式安裝 rust-shortcuts。", uk: "Установіть rust-shortcuts через інсталятор WinRust.", fr: "Installez rust-shortcuts depuis le programme d’installation de WinRust.", de: "Installieren Sie rust-shortcuts über das WinRust-Setup.", tr: "rust-shortcuts'ı WinRust kurulumundan yükle.", pl: "Zainstaluj rust-shortcuts z instalatora WinRust.").into());
                            }
                        }
                    }
                    Cmd::EmptyBin => {
                        if ext::empty_bin(hwnd) {
                            say(t!("Корзина очищена", "Recycle Bin emptied", ar: "أُفرغت سلة المحذوفات", ja: "ごみ箱を空にしました", pt: "Lixeira esvaziada", zh: "回收站已清空", es: "Papelera de reciclaje vaciada", de: "Papierkorb geleert", fr: "Corbeille vidée", tr: "Geri Dönüşüm Kutusu boşaltıldı", tw: "資源回收筒已清空", uk: "Кошик очищено", pl: "Opróżniono Kosz").into());
                        }
                    }
                    Cmd::BtPair(id) => bt::pair(id, ping),
                    Cmd::BtScan(_) => bt::unfold(ping_page),
                    Cmd::BtFiles(arg) => {
                        if std::process::Command::new("fsquirt.exe").arg(arg).spawn().is_err() {
                            say(t!("Мастер передачи файлов Bluetooth (fsquirt.exe) не найден", "The Bluetooth file transfer wizard (fsquirt.exe) was not found", ar: "لم يتم العثور على معالج نقل ملفات Bluetooth (fsquirt.exe)", ja: "Bluetooth ファイル転送ウィザード (fsquirt.exe) が見つかりません", pt: "O assistente de transferência de arquivos Bluetooth (fsquirt.exe) não foi encontrado", zh: "找不到蓝牙文件传输向导（fsquirt.exe）", es: "No se encontró el asistente de transferencia de archivos Bluetooth (fsquirt.exe)", de: "Der Bluetooth-Dateiübertragungs-Assistent (fsquirt.exe) wurde nicht gefunden", fr: "L’assistant de transfert de fichiers Bluetooth (fsquirt.exe) est introuvable", tr: "Bluetooth dosya aktarım sihirbazı (fsquirt.exe) bulunamadı", tw: "找不到藍牙檔案傳輸精靈（fsquirt.exe）", uk: "Майстер передавання файлів Bluetooth (fsquirt.exe) не знайдено", pl: "Nie znaleziono kreatora transferu plików Bluetooth (fsquirt.exe)").into());
                        }
                    }
                    Cmd::WinRustUpdate => check_winrust_for_channel(),
                    Cmd::WinRustApply(ver) => run_winrust_apply(ver.clone()),
                    Cmd::WinRustRestart(id) => run_winrust_restart(Some(id)),
                    Cmd::WinRustRestartAll => run_winrust_restart(None),
                    Cmd::WinRustDevRetry => retry_dev_plugin_refresh(),
                    Cmd::WinRustDevDownload => download_dev_build(hwnd),
                    Cmd::WinRustDevOpenUrl(url) => open_dev_url(&url),
                    Cmd::WinRustDevOpenFolder(dir) => open_dev_folder(&dir),
                    Cmd::WinRustDevInstallSigned(sha, rid) => install_signed_dev(sha, rid),
                    Cmd::WinRustDevInstallUnsigned => install_unsigned_dev(hwnd),
                    Cmd::WinRustDevReturnStable => toggle_dev_channel(hwnd),
                    Cmd::Check => {
                        wu::check(ping);
                        ping();
                    }
                    Cmd::AppsSort => {
                        if let Ok(mut order) = APP_ORDER.lock() { *order = order.next(); }
                        ping();
                    }
                    Cmd::Install(which) => {
                        wu::install(which, ping);
                        ping();
                    }
                    Cmd::Reveal(path) => {
                        if !winrust_common::launch::explorer_select(&path) {
                            say(t!("Не удалось открыть проводник", "Could not open File Explorer", ar: "تعذر فتح مستكشف الملفات", ja: "エクスプローラーを開けませんでした", pt: "Não foi possível abrir o Explorador de Arquivos", zh: "无法打开文件资源管理器", es: "No se pudo abrir el Explorador de archivos", de: "Datei-Explorer konnte nicht geöffnet werden", fr: "Impossible d’ouvrir l’Explorateur de fichiers", tr: "Dosya Gezgini açılamadı", tw: "無法開啟檔案總管", ko: "파일 탐색기를 열 수 없습니다", uk: "Не вдалося відкрити Провідник", pl: "Nie udało się otworzyć Eksploratora plików").into());
                        }
                    }
                    Cmd::PickUpdate(id) => wu::pick(&id),
                    Cmd::PickAllUpdates => wu::pick_all(),
                    Cmd::DisconnectWifi(n) => {
                        winrust_common::portal::clear();
                        if wifi::disconnect(&n.iface) {
                            say(tf!("Отключено от «{}»", "Disconnected from \"{}\"", ar: "تم قطع الاتصال بـ\"{}\"", ja: "「{}」から切断しました", pt: "Desconectado de \"{}\"", zh: "已断开与“{}”的连接", cs: "Odpojeno od sítě „{}“", es: "Desconectado de «{}»", de: "Von „{}“ getrennt", fr: "Déconnecté de « {} »", tr: "\"{}\" bağlantısı kesildi", tw: "已中斷與「{}」的連線", ko: "\"{}\"에서 연결이 끊어졌습니다", uk: "Відключено від «{}»", pl: "Rozłączono z siecią „{}”", n.ssid));
                        } else {
                            say(tf!("Не удалось отключиться от «{}»", "Could not disconnect from \"{}\"", ar: "تعذر قطع الاتصال بـ\"{}\"", ja: "「{}」から切断できませんでした", pt: "Não foi possível desconectar de \"{}\"", zh: "无法断开与“{}”的连接", cs: "Nepodařilo se odpojit od sítě „{}“", es: "No se pudo desconectar de «{}»", de: "Trennung von „{}“ nicht möglich", fr: "Impossible de se déconnecter de « {} »", tr: "\"{}\" bağlantısı kesilemedi", tw: "無法中斷與「{}」的連線", ko: "\"{}\"과(와)의 연결을 끊을 수 없습니다", uk: "Не вдалося відключитися від «{}»", pl: "Nie udało się rozłączyć z siecią „{}”", n.ssid));
                        }
                    }
                    Cmd::Portal => {
                        if !winrust_common::portal::open_current() {
                            say(t!("Не удалось открыть страницу входа", "Could not open the login page", ar: "تعذّر فتح صفحة تسجيل الدخول", ja: "ログイン ページを開けませんでした", pt: "Não foi possível abrir a página de login", zh: "无法打开登录页面", cs: "Nepodařilo se otevřít přihlašovací stránku", es: "No se pudo abrir la página de inicio de sesión", de: "Anmeldeseite konnte nicht geöffnet werden", fr: "Impossible d’ouvrir la page de connexion", tr: "Giriş sayfası açılamadı", tw: "無法開啟登入頁面", ko: "로그인 페이지를 열 수 없습니다", uk: "Не вдалося відкрити сторінку входу", pl: "Nie udało się otworzyć strony logowania").into());
                        }
                    }
                    Cmd::ControlApplet(applet) => {
                        if !winrust_common::launch::program(applet) {
                            say(tf!("Не удалось открыть {}", "Could not open {}", ar: "تعذّر فتح {}", ja: "{} を開けませんでした", pt: "Não foi possível abrir {}", zh: "无法打开 {}", es: "No se pudo abrir {}", de: "{} konnte nicht geöffnet werden", fr: "Impossible d’ouvrir {}", tr: "{} açılamadı", tw: "無法開啟 {}", ko: "{}을(를) 열 수 없습니다", uk: "Не вдалося відкрити {}", pl: "Nie udało się otworzyć {}", applet));
                        }
                    }
                    Cmd::NativeSettings(uri) => winrust_common::settings::open_native(uri),
                    Cmd::CopyWindowsInfo(text) => {
                        say(if copy_text(hwnd, &text) {
                            t!("Сведения о Windows скопированы", "Windows details copied", ar: "تم نسخ تفاصيل Windows", ja: "Windows の詳細をコピーしました", pt: "Detalhes do Windows copiados", zh: "已复制 Windows 详细信息", cs: "Údaje o Windows byly zkopírovány", es: "Detalles de Windows copiados", de: "Windows-Details kopiert", fr: "Informations Windows copiées", tr: "Windows bilgileri kopyalandı", tw: "已複製 Windows 詳細資料", ko: "Windows 정보를 복사했습니다", uk: "Відомості про Windows скопійовано", pl: "Skopiowano informacje o Windows")
                        } else {
                            t!("Не удалось скопировать сведения о Windows", "Could not copy Windows details", ar: "تعذر نسخ تفاصيل Windows", ja: "Windows の詳細をコピーできませんでした", pt: "Não foi possível copiar os detalhes do Windows", zh: "无法复制 Windows 详细信息", cs: "Údaje o Windows se nepodařilo zkopírovat", es: "No se pudieron copiar los detalles de Windows", de: "Windows-Details konnten nicht kopiert werden", fr: "Impossible de copier les informations Windows", tr: "Windows bilgileri kopyalanamadı", tw: "無法複製 Windows 詳細資料", ko: "Windows 정보를 복사할 수 없습니다", uk: "Не вдалося скопіювати відомості про Windows", pl: "Nie udało się skopiować informacji o Windows")
                        }.into());
                    }
                    Cmd::AdapterStatus(guid, up) => {
                        if !net::status::open(hwnd, &guid, up) {
                            say(t!("Не удалось открыть состояние адаптера", "Could not open adapter status", ar: "تعذّر فتح حالة المحوّل", ja: "アダプターの状態を開けませんでした", pt: "Não foi possível abrir o status do adaptador", zh: "无法打开适配器状态", cs: "Nepodařilo se otevřít stav adaptéru", es: "No se pudo abrir el estado del adaptador", de: "Adapterstatus konnte nicht geöffnet werden", fr: "Impossible d’ouvrir l’état de la carte", tr: "Bağdaştırıcı durumu açılamadı", tw: "無法開啟介面卡狀態", ko: "어댑터 상태를 열 수 없습니다", uk: "Не вдалося відкрити стан адаптера", pl: "Nie udało się otworzyć stanu karty").into());
                        }
                    }
                    Cmd::Uninstall(..) | Cmd::BtDevice(_) | Cmd::BtRemove(_) | Cmd::Restore(_) | Cmd::RemoveExclusion(_) | Cmd::RemoveVideo(_) => {}
                }
            }
        }
        refresh_page(hwnd);
    }
}

/// Updates cached fonts and the `UI font…` row label without rebuilding all pages.
pub(crate) unsafe fn sync_ui_font_row(hwnd: HWND) {
    refresh_fonts();
    let face = winrust_common::style::ui_face().to_string();
    APP.with_borrow_mut(|a| {
        for p in &mut a.pages {
            for r in &mut p.rows {
                if let Row::Item(_, val, Cmd::UiFont) = r {
                    *val = face.clone();
                }
            }
        }
    });
    unsafe { InvalidateRect(hwnd, null(), 0) };
}

/// Opens Windows' native font picker pre-seeded with `current` and returns the selected family name.
unsafe fn pick_ui_font(hwnd: HWND, current: &str) -> Option<String> {
    use windows_sys::Win32::{
        Graphics::Gdi::LOGFONTW,
        UI::Controls::Dialogs::{CF_INITTOLOGFONTSTRUCT, CF_SCREENFONTS, CHOOSEFONTW, ChooseFontW},
    };
    unsafe {
        let mut lf: LOGFONTW = std::mem::zeroed();
        lf.lfHeight = -16;
        lf.lfWeight = 400;
        for (dst, src) in lf.lfFaceName.iter_mut().zip(current.encode_utf16()) {
            *dst = src;
        }
        let mut cf: CHOOSEFONTW = std::mem::zeroed();
        cf.lStructSize = std::mem::size_of::<CHOOSEFONTW>() as u32;
        cf.hwndOwner = hwnd;
        cf.lpLogFont = &mut lf;
        cf.Flags = CF_SCREENFONTS | CF_INITTOLOGFONTSTRUCT;
        if ChooseFontW(&mut cf) == 0 {
            return None;
        }
        let end = lf.lfFaceName.iter().position(|&c| c == 0).unwrap_or(lf.lfFaceName.len());
        let name = String::from_utf16_lossy(&lf.lfFaceName[..end]).trim().to_string();
        (!name.is_empty()).then_some(name)
    }
}

#[cfg(test)]
mod tests {
    use super::arm;

    #[test]
    fn a_second_click_confirms_only_the_same_key() {
        let mut armed = None;
        assert!(!arm(&mut armed, "a.mp4"));
        assert_eq!(armed.as_deref(), Some("a.mp4"));
        assert!(!arm(&mut armed, "b.mp4"), "another row disarms the first and arms itself");
        assert_eq!(armed.as_deref(), Some("b.mp4"));
        assert!(arm(&mut armed, "b.mp4"), "the same row confirms");
        assert_eq!(armed, None);
        assert!(!arm(&mut armed, "b.mp4"), "it starts over");
    }
}

