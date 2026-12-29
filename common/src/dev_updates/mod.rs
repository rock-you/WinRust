//! Shared Developer Updates build discovery and GCM-authenticated artifact download.
//! Discovery is strictly anonymous against official `HuhDept/WinRust` `build.yml` `main` push runs.
//! Downloads require interactive user-context Git Credential Manager auth and never auto-execute unsigned installers.
use crate::{t, tf};
use std::io::Write;

mod dialogs;
mod discovery;
mod download;
mod gcm;
mod manifest;
mod public_http;
mod progress;
pub use progress::progress_label;
#[cfg(feature = "ed25519-dalek")]
mod signed;
#[cfg(feature = "ed25519-dalek")]
pub use signed::{probe_signed_dev, verify_dev_manifest};
mod winhttp;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod gcm_tests;

pub use dialogs::{enable_dev_spec, gcm_missing_spec, gcm_signin_spec, stable_restore_spec, unsigned_install_spec};
pub use discovery::{discover_latest, find_build_by_ids, parse_eligible_runs, pick_artifact_for_arch, runs_api_url, validate_artifact_url, validate_artifact_url_for_id};
pub use download::{VerifiedArtifact, download_and_verify, extract_verified_installer_to, inspect_installer_archive};
pub use gcm::{AuthContext, AuthMode, CmdOutput, CmdRunner, GcmStatus, SystemCmdRunner, Token, active_credential_helpers, current_auth_context, detect_gcm, eval_auth_context, request_token};
pub use manifest::{DEV_MANIFEST_MAGIC, DEV_RELEASE_BASE, DEV_UPDATE_PUBKEY, DevManifest, dev_asset_name, dev_key_configured, dev_manifest_sig_url, dev_manifest_url, dev_signing_configured, dev_versioned_asset_name, parse_dev_manifest_body};
pub use public_http::{download_public_dev_asset, get_public_dev_bytes, is_allowed_dev_release_url};
pub use winhttp::{WinHttpClient, is_allowed_redirect_host, parse_https_url, should_send_auth};

pub const OFFICIAL_REPO: &str = "HuhDept/WinRust";
pub const WORKFLOW_FILE: &str = "build.yml";
pub const WORKFLOW_PATH: &str = ".github/workflows/build.yml";
pub const MAIN_BRANCH: &str = "main";
pub const PUSH_EVENT: &str = "push";
pub const INSTALLER_ENTRY: &str = "plugin-launcher.exe";
pub const MAX_API_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_ARCHIVE_BYTES: u64 = 150 * 1024 * 1024;
pub const MAX_INSTALLER_BYTES: u64 = 256 * 1024 * 1024;
pub const MAX_REDIRECTS: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arch {
    X64,
    Arm64,
}

impl Arch {
    /// Returns the matching developer artifact architecture for this binary, if supported.
    pub fn current() -> Option<Self> {
        if cfg!(target_arch = "x86_64") {
            Some(Self::X64)
        } else if cfg!(target_arch = "aarch64") {
            Some(Self::Arm64)
        } else {
            None
        }
    }

    pub const fn artifact_name(self) -> &'static str {
        match self {
            Self::X64 => "WinRust",
            Self::Arm64 => "WinRust-arm64",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::X64 => "x64",
            Self::Arm64 => "arm64",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DevBuild {
    pub run_id: u64,
    pub run_number: u64,
    pub commit_sha: String,
    pub arch: Arch,
    pub artifact_id: u64,
    pub artifact_name: String,
    pub size_bytes: u64,
    pub sha256: String,
    pub download_url: String,
    pub expires_at: Option<String>,
}

impl DevBuild {
    pub fn short_sha(&self) -> &str {
        self.commit_sha.get(..7).unwrap_or(&self.commit_sha)
    }

    pub fn commit_url(&self) -> String {
        format!("https://github.com/{OFFICIAL_REPO}/commit/{}", self.commit_sha)
    }

    pub fn run_url(&self) -> String {
        format!("https://github.com/{OFFICIAL_REPO}/actions/runs/{}", self.run_id)
    }
}

#[derive(Clone, Debug)]
pub struct HttpResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl HttpResponse {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

/// Transport abstraction so discovery and download logic can run against mock responses in tests.
pub trait HttpClient {
    /// Performs an anonymous HTTPS GET against a GitHub API URL (never attaches credentials).
    fn get_json(&self, url: &str) -> Result<HttpResponse, DevError>;

    /// Downloads an Actions artifact zip using `token` on the initial API hop only; strips auth on redirects.
    fn download_artifact(&self, url: &str, token: &Token, max_bytes: u64, dst: &mut dyn Write) -> Result<u64, DevError>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DevError {
    UnsupportedArch,
    GitMissing,
    GcmMissing,
    AuthRequired,
    AuthCancelled,
    ElevatedContextBlocked,
    SystemContextBlocked,
    AuthContextUnknown(String),
    Unauthorized,
    Forbidden(String),
    NotFound,
    Expired,
    RateLimited(Option<String>),
    Network(String),
    InvalidResponse(String),
    InvalidRedirect(String),
    NoEligibleBuild,
    SizeMismatch { expected: u64, actual: u64 },
    DigestMismatch,
    InvalidArchive(String),
    SigningKeyMissing,
    Io(String),
}

impl DevError {
    pub fn message(&self) -> String {
        match self {
            Self::UnsupportedArch => t!("Архитектура не поддерживается для dev-сборок.", "This CPU architecture is not supported for developer builds.", ar: "معمارية المعالج هذه غير مدعومة لإصدارات المطورين.", ja: "この CPU アーキテクチャは開発者ビルドに対応していません。", pt: "Esta arquitetura de CPU não é compatível com builds de desenvolvedor.", zh: "此 CPU 架构不支持开发者构建。", cs: "Tato architektura CPU není pro vývojářská sestavení podporována.", es: "Esta arquitectura de CPU no es compatible con compilaciones de desarrollador.", de: "Diese CPU-Architektur wird für Entwickler-Builds nicht unterstützt.", fr: "Cette architecture CPU n’est pas prise en charge pour les versions de développement.", tr: "Bu CPU mimarisi geliştirici derlemeleri için desteklenmiyor.", tw: "此處理器架構不支援開發者建置。", ko: "이 CPU 아키텍처는 개발자 빌드를 지원하지 않습니다.", uk: "Архітектура не підтримується для dev-збірок.", pl: "Ta architektura CPU nie jest obsługiwana dla kompilacji deweloperskich.").into(),
            Self::GitMissing => t!("Для загрузки dev-сборок требуется Git for Windows.", "Git for Windows is required to download developer builds.", ar: "مطلوب Git for Windows لتنزيل إصدارات المطورين.", ja: "開発者ビルドのダウンロードには Git for Windows が必要です。", pt: "O Git for Windows é necessário para baixar builds de desenvolvedor.", zh: "下载开发者构建需要 Git for Windows。", cs: "Ke stažení vývojářských sestavení je vyžadován Git for Windows.", es: "Se requiere Git for Windows para descargar compilaciones de desarrollador.", de: "Für den Download von Entwickler-Builds ist Git for Windows erforderlich.", fr: "Git for Windows est requis pour télécharger les versions de développement.", tr: "Geliştirici derlemelerini indirmek için Git for Windows gerekir.", tw: "下載開發者建置需要安裝 Git for Windows。", ko: "개발자 빌드를 다운로드하려면 Git for Windows가 필요합니다.", uk: "Для завантаження dev-збірок потрібен Git for Windows.", pl: "Do pobierania kompilacji deweloperskich wymagany jest Git for Windows.").into(),
            Self::GcmMissing => t!("Требуется Git Credential Manager (GCM).", "Git Credential Manager (GCM) is required.", ar: "مطلوب Git Credential Manager (GCM).", ja: "Git Credential Manager (GCM) が必要です。", pt: "O Git Credential Manager (GCM) é necessário.", zh: "需要 Git Credential Manager (GCM)。", cs: "Je vyžadován Git Credential Manager (GCM).", es: "Se requiere Git Credential Manager (GCM).", de: "Git Credential Manager (GCM) ist erforderlich.", fr: "Git Credential Manager (GCM) est requis.", tr: "Git Credential Manager (GCM) gerekli.", tw: "需要 Git Credential Manager (GCM)。", ko: "Git Credential Manager(GCM)가 필요합니다.", uk: "Потрібен Git Credential Manager (GCM).", pl: "Wymagany jest Git Credential Manager (GCM).").into(),
            Self::AuthRequired => t!("Требуется вход в GitHub через GCM.", "GitHub sign-in through GCM is required.", ar: "يلزم تسجيل الدخول إلى GitHub عبر GCM.", ja: "GCM 経由の GitHub サインインが必要です。", pt: "É necessário entrar no GitHub pelo GCM.", zh: "需要通过 GCM 登录 GitHub。", cs: "Je vyžadováno přihlášení k GitHubu přes GCM.", es: "Se requiere iniciar sesión en GitHub mediante GCM.", de: "GitHub-Anmeldung über GCM ist erforderlich.", fr: "La connexion à GitHub via GCM est requise.", tr: "GCM üzerinden GitHub oturumu açılması gerekiyor.", tw: "需要透過 GCM 登入 GitHub。", ko: "GCM을 통한 GitHub 로그인이 필요합니다.", uk: "Потрібен вхід у GitHub через GCM.", pl: "Wymagane jest logowanie do GitHuba przez GCM.").into(),
            Self::AuthCancelled => t!("Вход в GitHub отменён.", "GitHub sign-in was canceled.", ar: "أُلغي تسجيل الدخول إلى GitHub.", ja: "GitHub サインインがキャンセルされました。", pt: "O login no GitHub foi cancelado.", zh: "已取消登录 GitHub。", cs: "Přihlášení k GitHubu bylo zrušeno.", es: "Se canceló el inicio de sesión en GitHub.", de: "GitHub-Anmeldung abgebrochen.", fr: "Connexion à GitHub annulée.", tr: "GitHub oturumu iptal edildi.", tw: "已取消登入 GitHub。", ko: "GitHub 로그인이 취소되었습니다.", uk: "Вхід у GitHub скасовано.", pl: "Anulowano logowanie do GitHuba.").into(),
            Self::ElevatedContextBlocked => t!("Аутентификация GCM запрещена в процессе с правами администратора.", "GCM authentication cannot run inside an elevated process.", ar: "لا يمكن تشغيل مصادقة GCM داخل عملية بصلاحيات مسؤول.", ja: "管理者権限のプロセス内では GCM 認証を実行できません。", pt: "A autenticação GCM não pode ser executada em um processo elevado.", zh: "无法在提权进程中运行 GCM 身份验证。", cs: "Ověřování GCM nelze spustit v procesu s oprávněním správce.", es: "La autenticación GCM no puede ejecutarse en un proceso elevado.", de: "Die GCM-Authentifizierung kann nicht in einem erhöhten Prozess ausgeführt werden.", fr: "L’authentification GCM ne peut pas s’exécuter dans un processus élevé.", tr: "GCM kimlik doğrulaması yükseltilmiş bir işlemde çalıştırılamaz.", tw: "禁止在系統管理員權限的程序中執行 GCM 驗證。", ko: "관리자 권한 프로세스에서는 GCM 인증을 실행할 수 없습니다.", uk: "Автентифікація GCM заборонена у процесі з правами адміністратора.", pl: "Uwierzytelnianie GCM nie może działać w procesie z podwyższonymi uprawnieniami.").into(),
            Self::SystemContextBlocked => t!("Аутентификация GCM запрещена от имени SYSTEM.", "GCM authentication cannot run as SYSTEM.", ar: "لا يمكن تشغيل مصادقة GCM بصفتك SYSTEM.", ja: "SYSTEM アカウントでは GCM 認証を実行できません。", pt: "A autenticação GCM não pode ser executada como SYSTEM.", zh: "无法以 SYSTEM 身份运行 GCM 身份验证。", cs: "Ověřování GCM nelze spustit jako SYSTEM.", es: "La autenticación GCM no puede ejecutarse como SYSTEM.", de: "Die GCM-Authentifizierung kann nicht als SYSTEM ausgeführt werden.", fr: "L’authentification GCM ne peut pas s’exécuter en tant que SYSTEM.", tr: "GCM kimlik doğrulaması SYSTEM olarak çalıştırılamaz.", tw: "禁止以 SYSTEM 身分執行 GCM 驗證。", ko: "SYSTEM 계정으로는 GCM 인증을 실행할 수 없습니다.", uk: "Автентифікація GCM заборонена від імені SYSTEM.", pl: "Uwierzytelnianie GCM nie może działać jako SYSTEM.").into(),
            Self::AuthContextUnknown(d) => tf!("Не удалось определить контекст безопасности Windows: {d}", "Could not verify Windows security context: {d}", ar: "تعذّر التحقق من سياق أمان Windows: {d}", ja: "Windows のセキュリティ コンテキストを確認できませんでした: {d}", pt: "Não foi possível verificar o contexto de segurança do Windows: {d}", zh: "无法验证 Windows 安全上下文：{d}", cs: "Nelze ověřit kontext zabezpečení Windows: {d}", es: "No se pudo verificar el contexto de seguridad de Windows: {d}", de: "Windows-Sicherheitskontext konnte nicht geprüft werden: {d}", fr: "Impossible de vérifier le contexte de sécurité Windows : {d}", tr: "Windows güvenlik bağlamı doğrulanamadı: {d}", tw: "無法驗證 Windows 安全性內容：{d}", ko: "Windows 보안 컨텍스트를 확인할 수 없습니다: {d}", uk: "Не вдалося визначити контекст безпеки Windows: {d}", pl: "Nie udało się zweryfikować kontekstu zabezpieczeń Windows: {d}"),
            Self::Unauthorized => t!("GitHub отклонил токен (HTTP 401). Войдите снова через GCM.", "GitHub rejected the credential (HTTP 401). Sign in again via GCM.", ar: "رفض GitHub بيانات الاعتماد (HTTP 401). سجّل الدخول مجددًا عبر GCM.", ja: "GitHub が認証情報を拒否しました (HTTP 401)。GCM で再度サインインしてください。", pt: "O GitHub rejeitou a credencial (HTTP 401). Entre novamente pelo GCM.", zh: "GitHub 拒绝了凭据 (HTTP 401)。请通过 GCM 重新登录。", cs: "GitHub odmítl přihlašovací údaje (HTTP 401). Přihlaste se znovu přes GCM.", es: "GitHub rechazó la credencial (HTTP 401). Inicia sesión de nuevo mediante GCM.", de: "GitHub hat die Anmeldedaten abgelehnt (HTTP 401). Melden Sie sich über GCM erneut an.", fr: "GitHub a refusé les identifiants (HTTP 401). Reconnectez-vous via GCM.", tr: "GitHub kimlik bilgisini reddetti (HTTP 401). GCM ile yeniden giriş yapın.", tw: "GitHub 拒絕了驗證資訊 (HTTP 401)。請透過 GCM 重新登入。", ko: "GitHub에서 자격 증명을 거부했습니다(HTTP 401). GCM으로 다시 로그인하세요.", uk: "GitHub відхилив облікові дані (HTTP 401). Увійдіть знову через GCM.", pl: "GitHub odrzucił poświadczenia (HTTP 401). Zaloguj się ponownie przez GCM.").into(),
            Self::Forbidden(d) if d.is_empty() => t!("Недостаточно прав для загрузки артефакта GitHub (HTTP 403).", "Insufficient permissions to download the GitHub artifact (HTTP 403).", ar: "لا توجد صلاحيات كافية لتنزيل حزمة GitHub (HTTP 403).", ja: "GitHub 成果物をダウンロードする権限が不足しています (HTTP 403)。", pt: "Permissões insuficientes para baixar o artefato do GitHub (HTTP 403).", zh: "没有足够权限下载 GitHub 产物 (HTTP 403)。", cs: "Nedostatečná oprávnění ke stažení artefaktu GitHubu (HTTP 403).", es: "Permisos insuficientes para descargar el artefacto de GitHub (HTTP 403).", de: "Unzureichende Berechtigungen zum Herunterladen des GitHub-Artefakts (HTTP 403).", fr: "Autorisations insuffisantes pour télécharger l’artefact GitHub (HTTP 403).", tr: "GitHub yapıtını indirmek için yetersiz izin (HTTP 403).", tw: "沒有足夠權限下載 GitHub 產物 (HTTP 403)。", ko: "GitHub 아티팩트를 다운로드할 권한이 부족합니다(HTTP 403).", uk: "Недостатньо прав для завантаження артефакту GitHub (HTTP 403).", pl: "Brak uprawnień do pobrania artefaktu GitHuba (HTTP 403).").into(),
            Self::Forbidden(d) => tf!("Доступ запрещён (HTTP 403): {d}", "Access denied (HTTP 403): {d}", ar: "تم رفض الوصول (HTTP 403): {d}", ja: "アクセスが拒否されました (HTTP 403): {d}", pt: "Acesso negado (HTTP 403): {d}", zh: "拒绝访问 (HTTP 403)：{d}", cs: "Přístup odepřen (HTTP 403): {d}", es: "Acceso denegado (HTTP 403): {d}", de: "Zugriff verweigert (HTTP 403): {d}", fr: "Accès refusé (HTTP 403) : {d}", tr: "Erişim reddedildi (HTTP 403): {d}", tw: "存取遭拒 (HTTP 403)：{d}", ko: "액세스가 거부되었습니다(HTTP 403): {d}", uk: "Доступ заборонено (HTTP 403): {d}", pl: "Odmowa dostępu (HTTP 403): {d}"),
            Self::NotFound => t!("Сборка или артефакт не найдены на GitHub (HTTP 404).", "Build or artifact not found on GitHub (HTTP 404).", ar: "لم يتم العثور على الإصدار أو الحزمة على GitHub (HTTP 404).", ja: "GitHub 上でビルドまたは成果物が見つかりません (HTTP 404)。", pt: "Build ou artefato não encontrado no GitHub (HTTP 404).", zh: "在 GitHub 上未找到构建或产物 (HTTP 404)。", cs: "Sestavení nebo artefakt nebyl na GitHubu nalezen (HTTP 404).", es: "Compilación o artefacto no encontrado en GitHub (HTTP 404).", de: "Build oder Artefakt auf GitHub nicht gefunden (HTTP 404).", fr: "Build ou artefact introuvable sur GitHub (HTTP 404).", tr: "Derleme veya yapıt GitHub’da bulunamadı (HTTP 404).", tw: "在 GitHub 上找不到建置或產物 (HTTP 404)。", ko: "GitHub에서 빌드 또는 아티팩트를 찾을 수 없습니다(HTTP 404).", uk: "Збірку або артефакт не знайдено на GitHub (HTTP 404).", pl: "Nie znaleziono kompilacji ani artefaktu na GitHubie (HTTP 404).").into(),
            Self::Expired => t!("Срок хранения артефакта истёк.", "The build artifact has expired.", ar: "انتهت صلاحية حزمة الإصدار.", ja: "ビルド成果物の有効期限が切れました。", pt: "O artefato da build expirou.", zh: "此构建产物已过期。", cs: "Platnost artefaktu sestavení vypršela.", es: "El artefacto de compilación ha caducado.", de: "Das Build-Artefakt ist abgelaufen.", fr: "L’artefact de build a expiré.", tr: "Derleme yapıtının süresi doldu.", tw: "此建置產物已過期。", ko: "빌드 아티팩트가 만료되었습니다.", uk: "Термін зберігання артефакту закінчився.", pl: "Artefakt kompilacji wygasł.").into(),
            Self::RateLimited(Some(reset)) => tf!("Превышен лимит запросов GitHub. Сброс: {reset}.", "GitHub rate limit reached. Resets at: {reset}.", ar: "تم بلوغ حد معدل GitHub. يُعاد الضبط في: {reset}.", ja: "GitHub のレート制限に達しました。リセット時刻: {reset}。", pt: "Limite de requisições do GitHub atingido. Reinicia em: {reset}.", zh: "已达到 GitHub 请求限制。重置时间：{reset}。", cs: "Dosažen limit požadavků GitHubu. Obnovení: {reset}.", es: "Se alcanzó el límite de GitHub. Se restablece en: {reset}.", de: "GitHub-Ratenlimit erreicht. Zurückgesetzt um: {reset}.", fr: "Limite de requêtes GitHub atteinte. Réinitialisation : {reset}.", tr: "GitHub istek sınırına ulaşıldı. Sıfırlanma: {reset}.", tw: "已達 GitHub 請求頻率限制。重設時間：{reset}。", ko: "GitHub 요청 한도에 도달했습니다. 초기화: {reset}.", uk: "Перевищено ліміт запитів GitHub. Скидання: {reset}.", pl: "Przekroczono limit zapytań GitHuba. Reset: {reset}."),
            Self::RateLimited(None) => t!("Превышен лимит запросов GitHub. Попробуйте позже.", "GitHub rate limit reached. Try again later.", ar: "تم بلوغ حد معدل GitHub. حاول لاحقًا.", ja: "GitHub のレート制限に達しました。後ほど再試行してください。", pt: "Limite de requisições do GitHub atingido. Tente novamente mais tarde.", zh: "已达到 GitHub 请求限制，请稍后再试。", cs: "Dosažen limit požadavků GitHubu. Zkuste to později.", es: "Se alcanzó el límite de GitHub. Inténtalo más tarde.", de: "GitHub-Ratenlimit erreicht. Bitte später erneut versuchen.", fr: "Limite de requêtes GitHub atteinte. Réessayez plus tard.", tr: "GitHub istek sınırına ulaşıldı. Daha sonra tekrar deneyin.", tw: "已達 GitHub 請求頻率限制，請稍後再試。", ko: "GitHub 요청 한도에 도달했습니다. 나중에 다시 시도하세요.", uk: "Перевищено ліміт запитів GitHub. Спробуйте пізніше.", pl: "Przekroczono limit zapytań GitHuba. Spróbuj ponownie później.").into(),
            Self::Network(d) => tf!("Ошибка сети: {d}", "Network error: {d}", ar: "خطأ في الشبكة: {d}", ja: "ネットワーク エラー: {d}", pt: "Erro de rede: {d}", zh: "网络错误：{d}", cs: "Chyba sítě: {d}", es: "Error de red: {d}", de: "Netzwerkfehler: {d}", fr: "Erreur réseau : {d}", tr: "Ağ hatası: {d}", tw: "網路錯誤：{d}", ko: "네트워크 오류: {d}", uk: "Помилка мережі: {d}", pl: "Błąd sieci: {d}"),
            Self::InvalidResponse(d) => tf!("Неверный ответ GitHub API: {d}", "Invalid GitHub API response: {d}", ar: "استجابة GitHub API غير صالحة: {d}", ja: "無効な GitHub API 応答: {d}", pt: "Resposta inválida da API do GitHub: {d}", zh: "无效的 GitHub API 响应：{d}", cs: "Neplatná odpověď GitHub API: {d}", es: "Respuesta no válida de la API de GitHub: {d}", de: "Ungültige GitHub-API-Antwort: {d}", fr: "Réponse API GitHub non valide : {d}", tr: "Geçersiz GitHub API yanıtı: {d}", tw: "無效的 GitHub API 回應：{d}", ko: "잘못된 GitHub API 응답: {d}", uk: "Неправильна відповідь GitHub API: {d}", pl: "Nieprawidłowa odpowiedź GitHub API: {d}"),
            Self::InvalidRedirect(d) => tf!("Небезопасное перенаправление: {d}", "Rejected redirect: {d}", ar: "تم رفض إعادة التوجيه: {d}", ja: "安全でないリダイレクトを拒否しました: {d}", pt: "Redirecionamento rejeitado: {d}", zh: "已拒绝不安全的重定向：{d}", cs: "Přesměrování odmítnuto: {d}", es: "Redirección rechazada: {d}", de: "Weiterleitung abgelehnt: {d}", fr: "Redirection refusée : {d}", tr: "Yönlendirme reddedildi: {d}", tw: "已拒絕不安全的重新導向：{d}", ko: "거부된 리디렉션: {d}", uk: "Небезпечне перенаправлення: {d}", pl: "Odrzucono przekierowanie: {d}"),
            Self::NoEligibleBuild => t!("Подходящая успешная сборка main не найдена.", "No eligible successful main-branch build was found.", ar: "لم يتم العثور على إصدار main ناجح ومؤهل.", ja: "条件に一致する成功した main ブランチのビルドが見つかりません。", pt: "Nenhuma build bem-sucedida elegível da branch main foi encontrada.", zh: "未找到符合条件的成功 main 分支构建。", cs: "Nebylo nalezeno žádné vhodné úspěšné sestavení větve main.", es: "No se encontró ninguna compilación exitosa válida de la rama main.", de: "Kein geeigneter erfolgreicher main-Build gefunden.", fr: "Aucun build réussi éligible de la branche main n’a été trouvé.", tr: "Uygun başarılı bir main dalı derlemesi bulunamadı.", tw: "找不到符合條件的成功 main 分支建置。", ko: "조건에 맞는 성공한 main 브랜치 빌드를 찾을 수 없습니다.", uk: "Підхожу успішну збірку main не знайдено.", pl: "Nie znaleziono odpowiedniej udanej kompilacji gałęzi main.").into(),
            Self::SizeMismatch { expected, actual } => tf!("Размер архива не совпадает (ожидалось {expected}, получено {actual}).", "Archive size mismatch (expected {expected} bytes, got {actual}).", ar: "عدم تطابق حجم الأرشيف (المتوقع {expected} بايت، الفعلي {actual}).", ja: "アーカイブ サイズが一致しません (期待値 {expected} バイト、実際 {actual})。", pt: "Tamanho do arquivo não corresponde (esperado {expected} bytes, obtido {actual}).", zh: "压缩包大小不匹配（预期 {expected} 字节，实际 {actual}）。", cs: "Velikost archivu neodpovídá (očekáváno {expected} B, získáno {actual}).", es: "El tamaño del archivo no coincide (esperado {expected} bytes, obtenido {actual}).", de: "Archivgröße stimmt nicht überein (erwartet {expected} Bytes, erhalten {actual}).", fr: "Taille d’archive incohérente (attendu {expected} octets, reçu {actual}).", tr: "Arşiv boyutu uyuşmuyor (beklenen {expected} bayt, alınan {actual}).", tw: "壓縮檔大小不符（預期 {expected} 位元組，實際 {actual}）。", ko: "아카이브 크기가 일치하지 않습니다(예상 {expected}바이트, 실제 {actual}).", uk: "Розмір архіву не збігається (очікувалося {expected}, отримано {actual}).", pl: "Rozmiar archiwum nie zgadza się (oczekiwano {expected} B, otrzymano {actual})."),
            Self::DigestMismatch => t!("Хеш SHA-256 архива не совпадает с данными GitHub.", "Archive SHA-256 does not match GitHub's digest.", ar: "لا تتطابق بصمة SHA-256 للأرشيف مع ملخص GitHub.", ja: "アーカイブの SHA-256 が GitHub のダイジェストと一致しません。", pt: "O SHA-256 do arquivo não corresponde ao digest do GitHub.", zh: "压缩包的 SHA-256 与 GitHub 摘要不匹配。", cs: "SHA-256 archivu neodpovídá hodnotě z GitHubu.", es: "El SHA-256 del archivo no coincide con el resumen de GitHub.", de: "Archiv-SHA-256 stimmt nicht mit dem GitHub-Digest überein.", fr: "Le SHA-256 de l’archive ne correspond pas à l’empreinte GitHub.", tr: "Arşiv SHA-256 özeti GitHub değeriyle eşleşmiyor.", tw: "壓縮檔的 SHA-256 雜湊值與 GitHub 提供的摘要不符。", ko: "아카이브 SHA-256이 GitHub 다이제스트와 일치하지 않습니다.", uk: "Хеш SHA-256 архіву не збігається з даними GitHub.", pl: "Suma SHA-256 archiwum nie zgadza się z wartością z GitHuba.").into(),
            Self::InvalidArchive(d) => tf!("Некорректный архив сборки: {d}", "Invalid build archive: {d}", ar: "أرشيف إصدار غير صالح: {d}", ja: "無効なビルド アーカイブ: {d}", pt: "Arquivo de build inválido: {d}", zh: "无效的构建压缩包：{d}", cs: "Neplatný archiv sestavení: {d}", es: "Archivo de compilación no válido: {d}", de: "Ungültiges Build-Archiv: {d}", fr: "Archive de build non valide : {d}", tr: "Geçersiz derleme arşivi: {d}", tw: "無效的建置壓縮檔：{d}", ko: "잘못된 빌드 아카이브: {d}", uk: "Некоректний архів збірки: {d}", pl: "Nieprawidłowe archiwum kompilacji: {d}"),
            Self::SigningKeyMissing => t!("Ключ подписи dev-сборок не настроен; автоматическая установка отключена.", "Developer signing key is not configured; unattended installation is disabled.", ar: "مفتاح توقيع إصدارات المطورين غير مهيأ؛ تم تعطيل التثبيت التلقائي.", ja: "開発者ビルドの署名キーが未設定のため、自動インストールは無効です。", pt: "A chave de assinatura de builds de desenvolvedor não está configurada; instalação automática desativada.", zh: "未配置开发者构建签名密钥；已禁用无人值守安装。", cs: "Podpisový klíč vývojářských sestavení není nastaven; bezobslužná instalace je zakázána.", es: "La clave de firma de compilaciones de desarrollador no está configurada; instalación automática desactivada.", de: "Signaturschlüssel für Entwickler-Builds nicht konfiguriert; automatische Installation deaktiviert.", fr: "La clé de signature des builds de développement n’est pas configurée ; installation automatique désactivée.", tr: "Geliştirici derlemeleri imza anahtarı yapılandırılmadı; gözetimsiz kurulum devre dışı.", tw: "尚未設定開發者建置簽章金鑰；已停用無人值守自動安裝。", ko: "개발자 빌드 서명 키가 구성되지 않아 자동 설치가 비활성화되었습니다.", uk: "Ключ підпису dev-збірок не налаштовано; автоматичне встановлення вимкнено.", pl: "Klucz podpisywania kompilacji deweloperskich nie jest skonfigurowany; instalacja automatyczna jest wyłączona.").into(),
            Self::Io(d) => tf!("Ошибка файла: {d}", "File error: {d}", ar: "خطأ في الملف: {d}", ja: "ファイル エラー: {d}", pt: "Erro de arquivo: {d}", zh: "文件错误：{d}", cs: "Chyba souboru: {d}", es: "Error de arquivo: {d}", de: "Dateifehler: {d}", fr: "Erreur de fichier : {d}", tr: "Dosya hatası: {d}", tw: "檔案錯誤：{d}", ko: "파일 오류: {d}", uk: "Помилка файлу: {d}", pl: "Błąd pliku: {d}"),
        }
    }
}

pub fn hex_lower(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn is_valid_commit_sha(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn parse_sha256_digest(s: &str) -> Option<String> {
    let hex = s.strip_prefix("sha256:")?;
    (hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit())).then(|| hex.to_ascii_lowercase())
}

pub fn map_http_status(status: u16, headers: &[(String, String)], body_hint: &str) -> DevError {
    let hdr = |n: &str| headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(n)).map(|(_, v)| v.as_str());
    match status {
        401 => DevError::Unauthorized,
        404 => DevError::NotFound,
        410 => DevError::Expired,
        429 => DevError::RateLimited(hdr("Retry-After").or_else(|| hdr("X-RateLimit-Reset")).map(str::to_string)),
        403 => {
            let lower = body_hint.to_ascii_lowercase();
            let exhausted = hdr("X-RateLimit-Remaining").is_some_and(|v| v.trim() == "0")
                || lower.contains("rate limit");
            if exhausted {
                DevError::RateLimited(hdr("X-RateLimit-Reset").map(str::to_string))
            } else {
                DevError::Forbidden(body_hint.chars().take(160).collect())
            }
        }
        _ => DevError::Network(format!("HTTP {status}")),
    }
}
