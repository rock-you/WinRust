//! What became of each update of the last install, and why one failed.
use windows::{
    Win32::{Foundation::E_ACCESSDENIED, System::UpdateAgent::*},
    core::HRESULT,
};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Outcome {
    Installed,
    Restart, // installed, but only a restart finishes it
    NotDownloaded(HRESULT),
    Failed(HRESULT),
}

impl Outcome {
    pub fn installed(self) -> bool {
        matches!(self, Outcome::Installed | Outcome::Restart)
    }

    /// The outcome in a word or two.
    #[allow(dead_code)] // upstream shows these in its install progress; this fork shows the note line
    pub fn text(self) -> &'static str {
        match self {
            Outcome::Installed => t!("Установлено", "Installed", ar: "مثبّت", ja: "インストール済み", pt: "Instalada", zh: "已安装", cs: "Nainstalováno", es: "Instalada", de: "Installiert", fr: "Installée", tr: "Yüklendi", tw: "已安裝", ko: "설치됨", uk: "Встановлено", pl: "Zainstalowano"),
            Outcome::Restart => t!("Нужна перезагрузка", "Restart to finish", ar: "أعد التشغيل للإنهاء", ja: "再起動が必要です", pt: "Reinicie para concluir", zh: "需要重启", cs: "Dokončete restartem", es: "Reinicia para terminar", de: "Neustart nötig", fr: "Redémarrage requis", tr: "Yeniden başlatma gerekli", tw: "需要重新啟動", ko: "다시 시작 필요", uk: "Потрібне перезавантаження", pl: "Wymagany restart"),
            Outcome::NotDownloaded(_) => t!("Не загружено", "Not downloaded", ar: "لم يُنزّل", ja: "ダウンロード失敗", pt: "Não baixada", zh: "未下载", cs: "Nestaženo", es: "No descargada", de: "Nicht heruntergeladen", fr: "Non téléchargée", tr: "İndirilmedi", tw: "未下載", ko: "다운로드 안 됨", uk: "Не завантажено", pl: "Nie pobrano"),
            Outcome::Failed(_) => t!("Не установлено", "Not installed", ar: "لم يُثبّت", ja: "未インストール", pt: "Não instalada", zh: "未安装", cs: "Nenainstalováno", es: "No instalada", de: "Nicht installiert", fr: "Non installée", tr: "Yüklenmedi", tw: "未安裝", ko: "설치 안 됨", uk: "Не встановлено", pl: "Nie zainstalowano"),
        }
    }

    /// Why it failed; empty when it did not.
    #[allow(dead_code)] // same
    pub fn why(self) -> String {
        match self {
            Outcome::Installed | Outcome::Restart => String::new(),
            Outcome::NotDownloaded(code) | Outcome::Failed(code) => reason(code),
        }
    }
}

/// An error of Windows Update in words, with its code to look up. Windows itself has no text for most of these codes.
pub fn reason(code: HRESULT) -> String {
    let words = match code {
        E_ACCESSDENIED | WU_E_PER_MACHINE_UPDATE_ACCESS_DENIED => t!("Нужны права администратора", "Administrator rights are needed", ar: "يلزم توفر حقوق المسؤول", ja: "管理者権限が必要です", pt: "São necessários direitos de administrador", zh: "需要管理员权限", cs: "Jsou potřeba oprávnění správce", es: "Se necesitan permisos de administrador", de: "Administratorrechte sind erforderlich", fr: "Droits d’administrateur requis", tr: "Yönetici izni gerekiyor", tw: "需要系統管理員權限", ko: "관리자 권한이 필요합니다", uk: "Потрібні права адміністратора", pl: "Wymagane są uprawnienia administratora").into(),
        WU_E_INSTALL_NOT_ALLOWED | WU_E_OPERATIONINPROGRESS => t!("Идёт другая установка или Windows ждёт перезагрузки", "Another installation is running, or Windows is waiting for a restart", ar: "هناك تثبيت آخر قيد التشغيل أو أن Windows ينتظر إعادة التشغيل", ja: "別のインストールの実行中か、Windows の再起動待ちです", pt: "Outra instalação está em andamento ou o Windows aguarda reinicialização", zh: "正在进行其他安装，或 Windows 正在等待重启", cs: "Probíhá jiná instalace nebo Windows čeká na restart", es: "Hay otra instalación en curso o Windows espera un reinicio", de: "Eine andere Installation läuft oder Windows wartet auf einen Neustart", fr: "Une autre installation est en cours ou Windows attend un redémarrage", tr: "Başka bir yükleme sürüyor veya Windows yeniden başlatma bekliyor", tw: "正在進行其他安裝，或 Windows 正在等待重新啟動", ko: "다른 설치가 진행 중이거나 Windows가 다시 시작을 기다리고 있습니다", uk: "Триває інше встановлення або Windows чекає на перезавантаження", pl: "Trwa inna instalacja lub system Windows czeka na ponowne uruchomienie").into(),
        WU_E_UH_INSTALLERFAILURE => t!("Сбой установщика самого обновления", "The update's own installer failed", ar: "فشل برنامج التثبيت الخاص بالتحديث", ja: "更新プログラム自体のインストーラーが失敗しました", pt: "O instalador da própria atualização falhou", zh: "更新自带的安装程序失败", cs: "Selhal vlastní instalátor aktualizace", es: "Falló el instalador de la propia actualización", de: "Das Installationsprogramm des Updates ist fehlgeschlagen", fr: "Le programme d’installation de la mise à jour a échoué", tr: "Güncellemenin kendi yükleyicisi başarısız oldu", tw: "更新本身的安裝程式失敗", ko: "업데이트 자체 설치 프로그램이 실패했습니다", uk: "Збій інсталятора самого оновлення", pl: "Instalator aktualizacji nie powiódł się").into(),
        WU_E_NO_CONNECTION | WU_E_PT_WINHTTP_NAME_NOT_RESOLVED => t!("Нет подключения к интернету", "No internet connection", ar: "لا يوجد اتصال بالإنترنت", ja: "インターネットに接続されていません", pt: "Sem conexão com a Internet", zh: "没有互联网连接", cs: "Bez připojení k internetu", es: "Sin conexión a Internet", de: "Keine Internetverbindung", fr: "Pas de connexion Internet", tr: "İnternet bağlantısı yok", tw: "沒有網際網路連線", ko: "인터넷에 연결되어 있지 않음", uk: "Немає підключення до інтернету", pl: "Brak połączenia z Internetem").into(),
        // not a failure code: its text would read "The operation completed successfully"
        c if c.is_ok() => t!("Windows не сообщила причину", "Windows gave no reason", ar: "لم يذكر Windows السبب", ja: "Windows から理由は通知されませんでした", pt: "O Windows não informou o motivo", zh: "Windows 未提供原因", cs: "Windows neuvedl důvod", es: "Windows no indicó el motivo", de: "Windows nannte keinen Grund", fr: "Windows n’a pas indiqué de raison", tr: "Windows bir neden bildirmedi", tw: "Windows 未提供原因", ko: "Windows가 이유를 알려 주지 않음", uk: "Windows не повідомила причину", pl: "System Windows nie podał przyczyny").into(),
        c => c.message().trim().to_string(),
    };
    let code = format!("0x{:08X}", code.0);
    if words.is_empty() { code } else { format!("{words} ({code})") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_failure_shows_its_code_and_the_known_ones_words() {
        for code in [WU_E_INSTALL_NOT_ALLOWED, WU_E_UH_INSTALLERFAILURE, WU_E_NO_CONNECTION, WU_E_PER_MACHINE_UPDATE_ACCESS_DENIED, E_ACCESSDENIED, HRESULT(0)] {
            let (text, hex) = (reason(code), format!("(0x{:08X})", code.0));
            assert!(text.ends_with(&hex) && text.len() > hex.len() + 1, "{text}");
        }
        assert!(reason(HRESULT(0x8024_FFFF_u32 as i32)).contains("0x8024FFFF"), "one without any text");
    }

    #[test]
    fn only_a_failure_has_a_reason() {
        for (o, ok) in [(Outcome::Installed, true), (Outcome::Restart, true), (Outcome::NotDownloaded(WU_E_NO_CONNECTION), false), (Outcome::Failed(HRESULT(0)), false)] {
            assert_eq!((o.installed(), o.why().is_empty()), (ok, ok), "{o:?}");
        }
    }
}
