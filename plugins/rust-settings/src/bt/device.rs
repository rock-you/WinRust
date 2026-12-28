//! Bluetooth device pairing, audio endpoint connection/disconnection via Kernel Streaming, and unpairing.

use super::{BUSY, PIN_SHOWN, refresh, with};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use winrust_common::bt::{ConnectOutcome, format_mac, toggle_audio_connection};
use windows::{
    Devices::{
        Bluetooth::BluetoothDevice,
        Enumeration::{DeviceInformation, DevicePairingKinds, DevicePairingResultStatus, DeviceUnpairingResultStatus},
    },
    Foundation::TypedEventHandler,
    core::HSTRING,
};

fn pairing_text(code: i32) -> String {
    match DevicePairingResultStatus(code) {
        DevicePairingResultStatus::Paired => t!("Устройство подключено", "Device paired", ar: "اقترن الجهاز", ja: "デバイスをペアリングしました", pt: "Dispositivo pareado", zh: "设备已配对", es: "Dispositivo emparejado", de: "Gerät gekoppelt", fr: "Appareil associé", tr: "Cihaz eşleştirildi", tw: "裝置已配對", uk: "Пристрій сполучено", pl: "Urządzenie sparowane").into(),
        DevicePairingResultStatus::AlreadyPaired => t!("Уже сопряжено", "Already paired", ar: "مقترن بالفعل", ja: "すでにペアリング済みです", pt: "Já pareado", zh: "已配对", es: "Ya está emparejado", de: "Bereits gekoppelt", fr: "Déjà associé", tr: "Zaten eşleştirilmiş", tw: "已配對", uk: "Уже сполучено", pl: "Już sparowane").into(),
        DevicePairingResultStatus::AuthenticationFailure | DevicePairingResultStatus::AuthenticationNotAllowed => t!("Сопряжение отклонено устройством", "The device refused to pair", ar: "رفض الجهاز الاقتران", ja: "デバイスがペアリングを拒否しました", pt: "O dispositivo recusou o pareamento", zh: "设备拒绝配对", es: "El dispositivo rechazó el emparejamiento", de: "Das Gerät hat das Koppeln abgelehnt", fr: "L’appareil a refusé l’association", tr: "Cihaz eşleştirmeyi reddetti", tw: "裝置拒絕配對", uk: "Пристрій відхилив сполучення", pl: "Urządzenie odmówiło parowania").into(),
        DevicePairingResultStatus::RequiredHandlerNotRegistered | DevicePairingResultStatus::RejectedByHandler => t!("Для этого устройства нужен ввод PIN: сопрягите его в параметрах Windows", "This device needs a PIN: pair it in Windows' own settings", ar: "يحتاج هذا الجهاز إلى PIN: اقرنه في إعدادات Windows نفسها", ja: "このデバイスには PIN が必要です。Windows の設定でペアリングしてください", pt: "Este dispositivo precisa de um PIN: pareie-o nas configurações do próprio Windows", zh: "此设备需要 PIN：请在 Windows 设置中配对", es: "Este dispositivo necesita un PIN: emparéjalo desde la Configuración de Windows", de: "Dieses Gerät benötigt eine PIN: Koppeln Sie es in den Windows-Einstellungen", fr: "Cet appareil nécessite un code PIN : associez-le dans les paramètres de Windows", tr: "Bu cihaz PIN istiyor: Windows'un kendi ayarlarından eşleştir", tw: "此裝置需要 PIN 碼：請在 Windows 設定中進行配對", uk: "Цьому пристрою потрібен PIN-код: створіть пару в параметрах Windows", pl: "To urządzenie wymaga kodu PIN: sparuj je w ustawieniach Windows").into(),
        _ => tf!("Не удалось сопрячь (код {})", "Could not pair (code {})", ar: "تعذر الاقتران (الرمز {})", ja: "ペアリングできませんでした (コード {})", pt: "Não foi possível parear (código {})", zh: "无法配对（代码 {}）", es: "No se pudo emparejar (código {})", de: "Koppeln nicht möglich (Code {})", fr: "Impossible d’associer (code {})", tr: "Eşleştirilemedi (kod {})", tw: "無法配對（代碼 {}）", uk: "Не вдалося створити пару (код {})", pl: "Nie udało się sparować (kod {})", code),
    }
}

/// Asks whether the code the device shows is this one. Without the answer anyone's device in range could pose as it.
fn pin_matches(pin: &str) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{IDYES, MB_DEFBUTTON2, MB_ICONQUESTION, MB_SETFOREGROUND, MB_TOPMOST, MB_YESNO, MessageBoxW};
    let text = tf!("PIN: {}\n\nТот же код показан на устройстве?", "PIN: {}\n\nDoes the device show the same code?", ar: "PIN: {}\n\nهل يعرض الجهاز الرمز نفسه؟", ja: "PIN: {}\n\nデバイスに同じコードが表示されていますか?", pt: "PIN: {}\n\nO dispositivo mostra o mesmo código?", zh: "PIN：{}\n\n设备上显示的是同一个代码吗？", es: "PIN: {}\n\n¿El dispositivo muestra el mismo código?", de: "PIN: {}\n\nZeigt das Gerät denselben Code?", fr: "PIN : {}\n\nL’appareil affiche-t-il le même code ?", tr: "PIN: {}\n\nCihaz aynı kodu gösteriyor mu?", tw: "PIN 碼：{}\n\n裝置上顯示的是同一組代碼嗎？", uk: "PIN: {}\n\nТакий самий код показано на пристрої?", pl: "PIN: {}\n\nCzy urządzenie pokazuje ten sam kod?", pin);
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let flags = MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2 | MB_SETFOREGROUND | MB_TOPMOST;
    unsafe { MessageBoxW(std::ptr::null_mut(), wide(&text).as_ptr(), wide("Bluetooth").as_ptr(), flags) == IDYES }
}

/// Pairs a device from `nearby`: a matching code is confirmed by the user, a PIN to type on the device is shown in the note;
/// a device that wants a PIN typed in here is reported.
pub fn pair(id: String, done: impl FnOnce() + Send + 'static) {
    std::thread::spawn(move || {
        let msg = (|| -> windows::core::Result<String> {
            let info = DeviceInformation::CreateFromIdAsync(&HSTRING::from(&id))?.join()?;
            let custom = info.Pairing()?.Custom()?;
            let declined = std::sync::Arc::new(AtomicBool::new(false));
            let no = declined.clone();
            custom.PairingRequested(&TypedEventHandler::new(move |_, args: windows::core::Ref<windows::Devices::Enumeration::DevicePairingRequestedEventArgs>| {
                if let Some(a) = args.as_ref() {
                    let kind = a.PairingKind()?;
                    if kind == DevicePairingKinds::ConfirmPinMatch {
                        if !pin_matches(&a.Pin().map(|p| p.to_string()).unwrap_or_default()) {
                            no.store(true, Relaxed);
                            return Ok(()); // not accepted: the pairing fails
                        }
                    } else if kind == DevicePairingKinds::DisplayPin {
                        let pin = a.Pin().map(|p| p.to_string()).unwrap_or_default();
                        with(|s| s.note = tf!("Введите PIN {} на устройстве и нажмите Enter", "Type PIN {} on the device, then press Enter", ar: "اكتب PIN {} على الجهاز، ثم اضغط Enter", ja: "デバイスで PIN {} を入力し、Enter を押してください", pt: "Digite o PIN {} no dispositivo e pressione Enter", zh: "请在设备上输入 PIN {}，然后按 Enter", es: "Escribe el PIN {} en el dispositivo y pulsa Intro", de: "PIN {} auf dem Gerät eingeben und Eingabetaste drücken", fr: "Tapez le code PIN {} sur l’appareil, puis Entrée", tr: "Cihazda {} PIN kodunu yazıp Enter tuşuna basın", tw: "請在裝置上輸入 PIN 碼 {}，然後按 Enter", uk: "Введіть PIN {} на пристрої та натисніть Enter", pl: "Wpisz PIN {} na urządzeniu, a potem naciśnij Enter", pin));
                        PIN_SHOWN.store(true, Relaxed);
                        crate::ping(); // now: the device waits for it
                    }
                    a.Accept()?;
                }
                Ok(())
            }))?;
            let kinds = DevicePairingKinds::ConfirmOnly | DevicePairingKinds::DisplayPin | DevicePairingKinds::ConfirmPinMatch;
            let r = custom.PairAsync(kinds)?.join()?;
            if declined.load(Relaxed) {
                return Ok(t!("Сопряжение отменено", "Pairing cancelled", ar: "أُلغي الاقتران", ja: "ペアリングをキャンセルしました", pt: "Pareamento cancelado", zh: "已取消配对", es: "Emparejamiento cancelado", de: "Koppeln abgebrochen", fr: "Association annulée", tr: "Eşleştirme iptal edildi", tw: "已取消配對", uk: "Сполучення скасовано", pl: "Anulowano parowanie").into());
            }
            Ok(pairing_text(r.Status()?.0))
        })()
        .unwrap_or_else(|e| tf!("Не удалось сопрячь: {}", "Could not pair: {}", ar: "تعذر الاقتران: {}", ja: "ペアリングできませんでした: {}", pt: "Não foi possível parear: {}", zh: "无法配对：{}", es: "No se pudo emparejar: {}", de: "Koppeln nicht möglich: {}", fr: "Impossible d’associer : {}", tr: "Eşleştirilemedi: {}", tw: "無法配對：{}", uk: "Не вдалося створити пару: {}", pl: "Nie udało się sparować: {}", e.message()));
        PIN_SHOWN.store(false, Relaxed);
        with(|s| s.note = msg);
        BUSY.store(false, Relaxed);
        refresh(|| {});
        done();
    });
}

fn cached_identity(id: &str) -> (String, Option<u128>) {
    let from_state = with(|s| s.paired.iter().find(|d| d.id == id).map(|d| (d.mac.clone(), d.container_id))).flatten();
    let cid = from_state.as_ref().and_then(|(_, cid)| *cid);
    if let Some((mac, cid)) = from_state && (!mac.is_empty() || cid.is_some()) {
        return (mac, cid);
    }
    let mac = BluetoothDevice::FromIdAsync(&HSTRING::from(id))
        .and_then(|a| a.join())
        .and_then(|b| b.BluetoothAddress())
        .map(format_mac)
        .unwrap_or_default();
    (mac, cid)
}

fn toggle_connection(id: String, name: String, connect: bool, done: impl FnOnce() + Send + 'static) {
    std::thread::spawn(move || {
        let (mac, container_id) = cached_identity(&id);
        let outcome = toggle_audio_connection(&mac, &name, container_id, connect);
        let msg = match outcome {
            ConnectOutcome::Initiated if connect => {
                tf!("Подключаю «{}»…", "Connecting \"{}\"…", ar: "جارٍ الاتصال بـ\"{}\"…", ja: "「{}」に接続しています…", pt: "Conectando \"{}\"…", zh: "正在连接“{}”…", es: "Conectando «{}»…", de: "„{}“ wird verbunden …", fr: "Connexion de « {} »…", tr: "\"{}\" bağlanıyor…", tw: "正在連線「{}」…", uk: "Підключаю «{}»…", pl: "Łączenie z „{}”…", name)
            }
            ConnectOutcome::Initiated => {
                tf!("Отключаю «{}»…", "Disconnecting \"{}\"…", ar: "جارٍ قطع اتصال \"{}\"…", ja: "「{}」を切断しています…", pt: "Desconectando \"{}\"…", zh: "正在断开“{}”…", es: "Desconectando «{}»…", de: "„{}“ wird getrennt …", fr: "Déconnexion de « {} »…", tr: "\"{}\" bağlantısı kesiliyor…", tw: "正在中斷「{}」的連線…", uk: "Відключаю «{}»…", pl: "Rozłączanie „{}”…", name)
            }
            ConnectOutcome::NotAudio if connect => {
                tf!("«{}» подключается сам, когда включён", "\"{}\" connects by itself when it is on", ar: "يتصل \"{}\" تلقائيًا عند تشغيله", ja: "「{}」は電源が入っていると自動で接続されます", pt: "\"{}\" conecta sozinho quando está ligado", zh: "“{}”开启后会自行连接", es: "«{}» se conecta solo cuando está encendido", de: "„{}“ verbindet sich selbst, wenn eingeschaltet", fr: "« {} » se connecte seul lorsqu’il est allumé", tr: "\"{}\" açıkken kendisi bağlanır", tw: "「{}」開啟後會自行連線", uk: "«{}» підключається автоматично, коли увімкнено", pl: "„{}” łączy się samo, gdy jest włączone", name)
            }
            ConnectOutcome::Failed if connect => {
                tf!("Не удалось подключить «{}»", "Could not connect \"{}\"", ar: "تعذر الاتصال بـ\"{}\"", ja: "「{}」に接続できませんでした", pt: "Não foi possível conectar \"{}\"", zh: "无法连接“{}”", es: "No se pudo conectar «{}»", de: "„{}“ konnte nicht verbunden werden", fr: "Impossible de connecter « {} »", tr: "\"{}\" bağlanamadı", tw: "無法連線至「{}」", uk: "Не вдалося підключити «{}»", pl: "Nie udało się połączyć z „{}”", name)
            }
            ConnectOutcome::NotAudio | ConnectOutcome::Failed => {
                tf!("Не удалось отключить «{}»", "Could not disconnect \"{}\"", ar: "تعذر قطع اتصال \"{}\"", ja: "「{}」を切断できませんでした", pt: "Não foi possível desconectar \"{}\"", zh: "无法断开“{}”", es: "No se pudo desconectar «{}»", de: "„{}“ konnte nicht getrennt werden", fr: "Impossible de déconnecter « {} »", tr: "\"{}\" bağlantısı kesilemedi", tw: "無法中斷「{}」的連線", uk: "Не вдалося від'єднати «{}»", pl: "Nie udało się rozłączyć „{}”", name)
            }
        };
        with(|s| s.note = msg);
        if outcome == ConnectOutcome::Initiated {
            std::thread::sleep(std::time::Duration::from_secs(2)); // the link takes a moment: then the list updates
        }
        BUSY.store(false, Relaxed);
        refresh(|| {});
        done();
    });
}

pub fn connect(id: String, name: String, done: impl FnOnce() + Send + 'static) {
    toggle_connection(id, name, true, done);
}

pub fn disconnect(id: String, name: String, done: impl FnOnce() + Send + 'static) {
    toggle_connection(id, name, false, done);
}

/// Removes a paired device.
pub fn unpair(id: String, done: impl FnOnce() + Send + 'static) {
    std::thread::spawn(move || {
        let msg = (|| -> windows::core::Result<String> {
            let info = DeviceInformation::CreateFromIdAsync(&HSTRING::from(&id))?.join()?;
            let r = info.Pairing()?.UnpairAsync()?.join()?;
            Ok(if r.Status()? == DeviceUnpairingResultStatus::Unpaired { t!("Устройство удалено", "Device removed", ar: "أُزيل الجهاز", ja: "デバイスを削除しました", pt: "Dispositivo removido", zh: "设备已移除", es: "Dispositivo quitado", de: "Gerät entfernt", fr: "Appareil supprimé", tr: "Cihaz kaldırıldı", tw: "裝置已移除", uk: "Пристрій видалено", pl: "Usunięto urządzenie").into() } else { tf!("Не удалось удалить (код {})", "Could not remove (code {})", ar: "تعذرت الإزالة (الرمز {})", ja: "削除できませんでした (コード {})", pt: "Não foi possível remover (código {})", zh: "无法移除（代码 {}）", es: "No se pudo quitar (código {})", de: "Entfernen nicht möglich (Code {})", fr: "Impossible de supprimer (code {})", tr: "Kaldırılamadı (kod {})", tw: "無法移除（代碼 {}）", uk: "Не вдалося видалити (код {})", pl: "Nie udało się usunąć (kod {})", r.Status()?.0) })
        })()
        .unwrap_or_else(|e| tf!("Не удалось удалить: {}", "Could not remove: {}", ar: "تعذرت الإزالة: {}", ja: "削除できませんでした: {}", pt: "Não foi possível remover: {}", zh: "无法移除：{}", es: "No se pudo quitar: {}", de: "Entfernen nicht möglich: {}", fr: "Impossible de supprimer : {}", tr: "Kaldırılamadı: {}", tw: "無法移除：{}", uk: "Не вдалося видалити: {}", pl: "Nie udało się usunąć: {}", e.message()));
        with(|s| s.note = msg);
        BUSY.store(false, Relaxed);
        refresh(|| {});
        done();
    });
}
