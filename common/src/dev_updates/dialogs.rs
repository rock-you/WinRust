//! Shared localized themed dialog specs for Developer Updates (Settings + standalone Updater).
use crate::dialog::{BTN_CANCEL, BTN_PRIMARY, BTN_SECONDARY, ButtonLayout, DialogButton, DialogSpec, Tone};
use crate::{t, tf};

pub fn enable_dev_spec() -> DialogSpec {
    DialogSpec {
        title: "WinRust".into(),
        brand: "WinRust".into(),
        heading: t!("Включить сборки разработчика?", "Enable developer builds?", ar: "تفعيل إصدارات المطورين؟", ja: "開発者ビルドを有効にしますか？", pt: "Ativar builds de desenvolvedor?", zh: "启用开发者构建？", cs: "Povolit vývojářské sestavení?", es: "¿Activar compilaciones de desarrollador?", de: "Entwickler-Builds aktivieren?", fr: "Activer les versions de développement ?", tr: "Geliştirici derlemeleri etkinleştirilsin mi?", tw: "啟用開發者建置？", ko: "개발자 빌드를 사용하시겠습니까?", uk: "Увімкнути збірки розробника?", pl: "Włączyć kompilacje deweloperskie?").into(),
        body: t!(
            "Сборки разработчика содержат последние изменения из ветки main до официального выпуска.",
            "Developer builds include the latest changes from the main branch before an official release.",
            ar: "تتضمن إصدارات المطورين أحدث التغييرات من فرع main قبل الإصدار الرسمي.",
            ja: "開発者ビルドには、正式リリース前の main ブランチの最新変更が含まれます。",
            pt: "As builds de desenvolvedor incluem as alterações mais recentes da branch main antes do lançamento oficial.",
            zh: "开发者构建包含正式版发布前 main 分支的最新更改。",
            cs: "Vývojářská sestavení obsahují nejnovější změny z větve main před oficiálním vydáním.",
            es: "Las compilaciones de desarrollador incluyen los últimos cambios de la rama main antes del lanzamiento oficial.",
            de: "Entwickler-Builds enthalten die neuesten Änderungen aus dem main-Zweig vor einer offiziellen Veröffentlichung.",
            fr: "Les versions de développement incluent les derniers changements de la branche main avant la sortie officielle.",
            tr: "Geliştirici derlemeleri, resmi sürümden önce main dalındaki en son değişiklikleri içerir.",
            tw: "開發者建置包含 main 分支於正式版發行前的最新變更。",
            ko: "개발자 빌드에는 공식 릴리스 전 main 브랜치의 최신 변경 사항이 포함됩니다.",
            uk: "Збірки розробника містять останні зміни з гілки main до офіційного випуску.",
            pl: "Kompilacje deweloperskie zawierają najnowsze zmiany z gałęzi main przed oficjalnym wydaniem."
        ).into(),
        bullets: vec![
            t!("Сборки могут быть нестабильными или содержать регрессии.", "Builds may be unstable or contain regressions.", ar: "قد تكون الإصدارات غير مستقرة أو تحتوي على أخطاء.", ja: "ビルドが不安定であったり、不具合が含まれる可能性があります。", pt: "As builds podem ser instáveis ou conter regressões.", zh: "构建可能不稳定或包含退化问题。", cs: "Sestavení mohou být nestabilní nebo obsahovat regrese.", es: "Las compilaciones pueden ser inestables o contener regresiones.", de: "Builds können instabil sein oder Regressionen enthalten.", fr: "Ces versions peuvent être instables ou contenir des régressions.", tr: "Derlemeler kararsız olabilir veya gerilemeler içerebilir.", tw: "建置可能不穩定或出現退化問題。", ko: "빌드가 불안정하거나 회귀 버그를 포함할 수 있습니다.", uk: "Збірки можуть бути нестабільними або містити регресії.", pl: "Kompilacje mogą być niestabilne lub zawierać regresje.").into(),
            t!("Артефакты не имеют подписи издателя Stable (Ed25519).", "Artifacts lack Stable publisher-signature verification (Ed25519).", ar: "تفتقر الحزم إلى توقيع ناشر الإصدار المستقر (Ed25519).", ja: "成果物には安定版の発行元署名検証 (Ed25519) がありません。", pt: "Os artefatos não têm verificação de assinatura do editor Estável (Ed25519).", zh: "产物没有稳定版发布者签名验证 (Ed25519)。", cs: "Artefakty nemají ověření podpisu vydavatele Stable (Ed25519).", es: "Los artefactos carecen de verificación de firma del editor Estable (Ed25519).", de: "Artefakte haben keine Stable-Herausgebersignaturprüfung (Ed25519).", fr: "Les artefacts ne disposent pas de la signature de l’éditeur Stable (Ed25519).", tr: "Yapıtlar Kararlı yayıncı imza doğrulamasına (Ed25519) sahip değildir.", tw: "產物沒有穩定版的發行者簽章驗證 (Ed25519)。", ko: "아티팩트에는 안정판 게시자 서명 검증(Ed25519)이 없습니다.", uk: "Артефакти не мають підпису видавця Stable (Ed25519).", pl: "Artefakty nie mają weryfikacji podpisu wydawcy Stable (Ed25519).").into(),
            t!("Для загрузки требуются Git for Windows, GCM и вход в GitHub.", "Downloading requires Git for Windows, Git Credential Manager (GCM), and GitHub sign-in.", ar: "يتطلب التنزيل Git for Windows وGit Credential Manager (GCM) وتسجيل الدخول إلى GitHub.", ja: "ダウンロードには Git for Windows、Git Credential Manager (GCM)、GitHub サインインが必要です。", pt: "O download exige Git for Windows, Git Credential Manager (GCM) e login no GitHub.", zh: "下载需要 Git for Windows、Git Credential Manager (GCM) 和 GitHub 登录。", cs: "Stahování vyžaduje Git for Windows, Git Credential Manager (GCM) a přihlášení k GitHubu.", es: "La descarga requiere Git for Windows, Git Credential Manager (GCM) e inicio de sesión en GitHub.", de: "Zum Herunterladen sind Git for Windows, Git Credential Manager (GCM) und die GitHub-Anmeldung erforderlich.", fr: "Le téléchargement nécessite Git for Windows, Git Credential Manager (GCM) et une connexion GitHub.", tr: "İndirme için Git for Windows, Git Credential Manager (GCM) ve GitHub oturumu gerekir.", tw: "下載需要 Git for Windows、Git Credential Manager (GCM) 與 GitHub 登入。", ko: "다운로드하려면 Git for Windows, Git Credential Manager(GCM) 및 GitHub 로그인이 필요합니다.", uk: "Для завантаження потрібні Git for Windows, GCM та вхід у GitHub.", pl: "Pobieranie wymaga Git for Windows, Git Credential Manager (GCM) oraz logowania do GitHuba.").into(),
        ],
        icon: "\u{E7BA}",
        icon_tone: Tone::Warn,
        layout: ButtonLayout::Row,
        default_id: BTN_CANCEL,
        buttons: vec![
            DialogButton::new(BTN_PRIMARY, t!("Включить сборки разработчика", "Enable developer builds", ar: "تفعيل إصدارات المطورين", ja: "開発者ビルドを有効化", pt: "Ativar builds de desenvolvedor", zh: "启用开发者构建", cs: "Povolit vývojářské sestavení", es: "Activar compilaciones de desarrollador", de: "Entwickler-Builds aktivieren", fr: "Activer les versions de développement", tr: "Geliştirici derlemelerini etkinleştir", tw: "啟用開發者建置", ko: "개발자 빌드 사용", uk: "Увімкнути збірки розробника", pl: "Włącz kompilacje deweloperskie"), Some(Tone::Warn)),
            DialogButton::new(BTN_CANCEL, t!("Отмена", "Cancel", ar: "إلغاء", ja: "キャンセル", pt: "Cancelar", zh: "取消", cs: "Zrušit", es: "Cancelar", de: "Abbrechen", fr: "Annuler", tr: "İptal", tw: "取消", ko: "취소", uk: "Скасувати", pl: "Anuluj"), None),
        ],
    }
}

pub fn stable_restore_spec(stable_ver: &str) -> DialogSpec {
    DialogSpec {
        title: "WinRust".into(),
        brand: "WinRust".into(),
        heading: t!("Вернуться на канал Stable?", "Switch back to Stable?", ar: "العودة إلى القناة المستقرة؟", ja: "安定版チャンネルに戻りますか？", pt: "Voltar para o canal Estável?", zh: "切回稳定版频道？", cs: "Přepnout zpět na Stable?", es: "¿Volver al canal Estable?", de: "Zurück zu Stable wechseln?", fr: "Revenir au canal Stable ?", tr: "Kararlı kanala dönülsün mü?", tw: "切換回穩定版頻道？", ko: "안정판 채널로 돌아가시겠습니까?", uk: "Повернутися на канал Stable?", pl: "Wrócić do kanału Stable?").into(),
        body: t!(
            "Сейчас установлена сборка разработчика. Выберите, как вернуться к выпускам Stable:",
            "A developer build is currently installed. Choose how you want to return to Stable releases:",
            ar: "يوجد حاليًا إصدار للمطورين مثبّت. اختر كيفية العودة إلى الإصدارات المستقرة:",
            ja: "現在は開発者ビルドがインストールされています。安定版リリースに戻る方法を選択してください:",
            pt: "Uma build de desenvolvedor está instalada. Escolha como retornar às versões Estáveis:",
            zh: "当前已安装开发者构建。请选择如何返回稳定版发行：",
            cs: "Aktuálně je nainstalováno vývojářské sestavení. Vyberte způsob návratu k vydáním Stable:",
            es: "Hay una compilación de desarrollador instalada. Elige cómo volver a las versiones Estables:",
            de: "Derzeit ist ein Entwickler-Build installiert. Wählen Sie, wie Sie zu Stable-Releases zurückkehren möchten:",
            fr: "Une version de développement est installée. Choisissez comment revenir aux versions Stable :",
            tr: "Şu anda bir geliştirici derlemesi yüklü. Kararlı sürümlere nasıl döneceğinizi seçin:",
            tw: "目前已安裝開發者建置。請選擇要如何返回穩定版發行：",
            ko: "현재 개발자 빌드가 설치되어 있습니다. 안정판 릴리스로 돌아가는 방법을 선택하세요:",
            uk: "Зараз встановлено збірку розробника. Виберіть, як повернутися до випусків Stable:",
            pl: "Obecnie zainstalowana jest kompilacja deweloperska. Wybierz sposób powrotu do wydań Stable:"
        ).into(),
        bullets: Vec::new(),
        icon: "\u{E72C}",
        icon_tone: Tone::Accent,
        layout: ButtonLayout::Stacked,
        default_id: BTN_CANCEL,
        buttons: vec![
            DialogButton::with_subtitle(
                BTN_PRIMARY,
                tf!("Установить последний Stable ({stable_ver}) сейчас", "Install latest Stable ({stable_ver}) now", ar: "تثبيت أحدث إصدار مستقر ({stable_ver}) الآن", ja: "最新の安定版 ({stable_ver}) を今すぐインストール", pt: "Instalar o Estável mais recente ({stable_ver}) agora", zh: "立即安装最新稳定版 ({stable_ver})", cs: "Nainstalovat nejnovější Stable ({stable_ver}) nyní", es: "Instalar el último Estable ({stable_ver}) ahora", de: "Neueste Stable ({stable_ver}) jetzt installieren", fr: "Installer la dernière version Stable ({stable_ver}) maintenant", tr: "En son Kararlı sürümü ({stable_ver}) şimdi yükle", tw: "立即安裝最新穩定版 ({stable_ver})", ko: "최신 안정판({stable_ver}) 지금 설치", uk: "Встановити останній Stable ({stable_ver}) зараз", pl: "Zainstaluj najnowszy Stable ({stable_ver}) teraz"),
                t!("Проверка подписи издателя WinRust (Ed25519)", "Verified with WinRust publisher signature (Ed25519)", ar: "تم التحقق بتوقيع ناشر WinRust (Ed25519)", ja: "WinRust 発行元署名 (Ed25519) で検証", pt: "Verificado com assinatura do editor WinRust (Ed25519)", zh: "使用 WinRust 发布者签名 (Ed25519) 验证", cs: "Ověřeno podpisem vydavatele WinRust (Ed25519)", es: "Verificado con la firma del editor WinRust (Ed25519)", de: "Mit WinRust-Herausgebersignatur (Ed25519) geprüft", fr: "Vérifié avec la signature de l’éditeur WinRust (Ed25519)", tr: "WinRust yayıncı imzasıyla (Ed25519) doğrulanır", tw: "驗證 WinRust 發行者簽章 (Ed25519)", ko: "WinRust 게시자 서명(Ed25519)으로 검증", uk: "Перевірка підпису видавця WinRust (Ed25519)", pl: "Zweryfikowano podpisem wydawcy WinRust (Ed25519)"),
                Some(Tone::Accent),
            ),
            DialogButton::with_subtitle(
                BTN_SECONDARY,
                t!("Оставить текущую сборку до следующего Stable", "Keep current build until the next Stable release", ar: "الاحتفاظ بالإصدار الحالي حتى الإصدار المستقر التالي", ja: "次の安定版リリースまで現在のビルドを保持", pt: "Manter build atual até a próxima versão Estável", zh: "保留当前构建直到下个稳定版发布", cs: "Ponechat aktuální sestavení do dalšího vydání Stable", es: "Mantener compilación actual hasta la próxima Estable", de: "Aktuellen Build bis zum nächsten Stable-Release behalten", fr: "Conserver cette version jusqu’à la prochaine version Stable", tr: "Sonraki Kararlı sürüme kadar mevcut derlemeyi koru", tw: "保留目前建置直到下一個穩定版發行", ko: "다음 안정판 릴리스까지 현재 빌드 유지", uk: "Залишити поточну збірку до наступного Stable", pl: "Zachowaj bieżącą kompilację do następnego wydania Stable"),
                t!("Останавливает проверки dev-сборок до выхода новой версии Stable", "Pauses developer checks until a newer Stable version ships", ar: "يوقف فحص إصدارات المطورين حتى يصدر إصدار مستقر أحدث", ja: "新しい安定版が出るまで開発者ビルドの確認を一時停止します", pt: "Pausa verificações de desenvolvedor até sair uma versão Estável mais nova", zh: "暂停开发者检查，直到有更新的稳定版发布", cs: "Pozastaví kontrolu vývojářských sestavení do novější verze Stable", es: "Pausa las comprobaciones de desarrollador hasta una versión Estable más nueva", de: "Pausiert Entwicklerprüfungen, bis eine neuere Stable-Version erscheint", fr: "Suspend les vérifications dev jusqu’à une version Stable plus récente", tr: "Daha yeni bir Kararlı sürüm çıkana kadar geliştirici denetimlerini duraklatır", tw: "暫停開發者建置檢查，直到有更新的穩定版發行", ko: "새 안정판이 출시될 때까지 개발자 확인을 일시 중지합니다", uk: "Зупиняє перевірки dev-збірок до виходу новішої версії Stable", pl: "Wstrzymuje sprawdzanie kompilacji deweloperskich do nowszej wersji Stable"),
                None,
            ),
            DialogButton::with_subtitle(
                BTN_CANCEL,
                t!("Отмена", "Cancel", ar: "إلغاء", ja: "キャンセル", pt: "Cancelar", zh: "取消", cs: "Zrušit", es: "Cancelar", de: "Abbrechen", fr: "Annuler", tr: "İptal", tw: "取消", ko: "취소", uk: "Скасувати", pl: "Anuluj"),
                t!("Остаться на канале сборок разработчика", "Stay on the developer builds channel", ar: "البقاء على قناة إصدارات المطورين", ja: "開発者ビルドチャンネルのままにする", pt: "Permanecer no canal de builds de desenvolvedor", zh: "留在开发者构建频道", cs: "Zůstat na kanálu vývojářských sestavení", es: "Seguir en el canal de compilaciones de desarrollador", de: "Auf dem Entwickler-Build-Kanal bleiben", fr: "Rester sur le canal des versions de développement", tr: "Geliştirici derlemeleri kanalında kal", tw: "維持在開發者建置頻道", ko: "개발자 빌드 채널에 머무르기", uk: "Залишитися на каналі збірок розробника", pl: "Pozostań na kanale kompilacji deweloperskich"),
                None,
            ),
        ],
    }
}

pub fn gcm_signin_spec() -> DialogSpec {
    DialogSpec {
        title: "WinRust".into(),
        brand: "WinRust".into(),
        heading: t!("Войти в GitHub?", "Sign in to GitHub?", ar: "تسجيل الدخول إلى GitHub؟", ja: "GitHub にサインインしますか？", pt: "Entrar no GitHub?", zh: "登录 GitHub？", cs: "Přihlásit se k GitHubu?", es: "¿Iniciar sesión en GitHub?", de: "Bei GitHub anmelden?", fr: "Se connecter à GitHub ?", tr: "GitHub’a giriş yapılsın mı?", tw: "要登入 GitHub 嗎？", ko: "GitHub에 로그인하시겠습니까?", uk: "Увійти в GitHub?", pl: "Zalogować się do GitHuba?").into(),
        body: t!(
            "Git Credential Manager должен открыть браузер, чтобы скачать эту сборку разработчика с GitHub Actions.",
            "Git Credential Manager needs browser sign-in to download this developer build from GitHub Actions.",
            ar: "يحتاج Git Credential Manager إلى تسجيل الدخول عبر المتصفح لتنزيل إصدار المطورين هذا من GitHub Actions.",
            ja: "GitHub Actions からこの開発者ビルドをダウンロードするには、Git Credential Manager でのブラウザーサインインが必要です。",
            pt: "O Git Credential Manager precisa de login no navegador para baixar esta build de desenvolvedor do GitHub Actions.",
            zh: "Git Credential Manager 需要通过浏览器登录，才能从 GitHub Actions 下载此开发者构建。",
            cs: "Git Credential Manager vyžaduje přihlášení v prohlížeči ke stažení tohoto vývojářského sestavení z GitHub Actions.",
            es: "Git Credential Manager necesita iniciar sesión en el navegador para descargar esta compilación desde GitHub Actions.",
            de: "Git Credential Manager benötigt eine Browser-Anmeldung, um diesen Entwickler-Build von GitHub Actions herunterzuladen.",
            fr: "Git Credential Manager doit ouvrir le navigateur pour télécharger cette version de développement depuis GitHub Actions.",
            tr: "Git Credential Manager’ın bu geliştirici derlemesini GitHub Actions’tan indirmek için tarayıcıdan oturum açması gerekiyor.",
            tw: "Git Credential Manager 需要透過瀏覽器登入，才能從 GitHub Actions 下載此開發者建置。",
            ko: "GitHub Actions에서 이 개발자 빌드를 다운로드하려면 Git Credential Manager 브라우저 로그인이 필요합니다.",
            uk: "Git Credential Manager має відкрити браузер, щоб завантажити цю збірку розробника з GitHub Actions.",
            pl: "Git Credential Manager wymaga logowania w przeglądarce, aby pobrać tę kompilację deweloperską z GitHub Actions."
        ).into(),
        bullets: vec![
            t!("Учётные данные остаются в GCM и не сохраняются в WinRust.", "Your credentials stay in Git Credential Manager and are never saved by WinRust.", ar: "تبقى بيانات اعتمادك داخل GCM ولا يحفظها WinRust أبدًا.", ja: "認証情報は GCM に保持され、WinRust には保存されません。", pt: "Suas credenciais ficam no Git Credential Manager e nunca são salvas pelo WinRust.", zh: "您的凭据保留在 Git Credential Manager 中，WinRust 不会保存。", cs: "Vaše přihlašovací údaje zůstávají v GCM a WinRust je nikdy neukládá.", es: "Tus credenciales permanecen en GCM y WinRust nunca las guarda.", de: "Ihre Anmeldedaten bleiben in GCM und werden von WinRust nie gespeichert.", fr: "Vos identifiants restent dans GCM et ne sont jamais enregistrés par WinRust.", tr: "Kimlik bilgileriniz GCM içinde kalır ve WinRust tarafından asla kaydedilmez.", tw: "您的憑證只會留在 Git Credential Manager 中，WinRust 不會儲存。", ko: "자격 증명은 GCM에 유지되며 WinRust에 저장되지 않습니다.", uk: "Ваші облікові дані залишаються в GCM і не зберігаються у WinRust.", pl: "Twoje poświadczenia pozostają w GCM i nigdy nie są zapisywane przez WinRust.").into(),
            t!("Можно отменить в любой момент без изменения текущей сборки.", "Canceling leaves your current installation and channel unchanged.", ar: "الإلغاء يترك التثبيت الحالي والقناة دون تغيير.", ja: "キャンセルしても現在のインストールとチャンネルは変更されません。", pt: "Cancelar mantém sua instalação e canal atuais inalterados.", zh: "取消不会更改当前的安装和频道设置。", cs: "Zrušením zůstane aktuální instalace i kanál beze změny.", es: "Cancelar deja tu instalación y canal actuales sin cambios.", de: "Durch Abbrechen bleiben Installation und Kanal unverändert.", fr: "Annuler laisse votre installation et votre canal inchangés.", tr: "İptal etmek mevcut kurulumunuzu ve kanalınızı değiştirmez.", tw: "隨時都可以取消，不會變更目前的安裝與頻道設定。", ko: "취소해도 현재 설치와 채널은 변경되지 않습니다.", uk: "Скасування залишає поточну інсталяцію та канал без змін.", pl: "Anulowanie pozostawia bieżącą instalację i kanał bez zmian.").into(),
        ],
        icon: "\u{E72E}",
        icon_tone: Tone::Accent,
        layout: ButtonLayout::Row,
        default_id: BTN_CANCEL,
        buttons: vec![
            DialogButton::new(BTN_PRIMARY, t!("Войти через браузер", "Sign in with browser", ar: "تسجيل الدخول عبر المتصفح", ja: "ブラウザーでサインイン", pt: "Entrar pelo navegador", zh: "通过浏览器登录", cs: "Přihlásit se v prohlížeči", es: "Iniciar sesión en el navegador", de: "Im Browser anmelden", fr: "Se connecter dans le navigateur", tr: "Tarayıcıyla giriş yap", tw: "透過瀏覽器登入", ko: "브라우저로 로그인", uk: "Увійти через браузер", pl: "Zaloguj się w przeglądarce"), Some(Tone::Accent)),
            DialogButton::new(BTN_CANCEL, t!("Отмена", "Cancel", ar: "إلغاء", ja: "キャンセル", pt: "Cancelar", zh: "取消", cs: "Zrušit", es: "Cancelar", de: "Abbrechen", fr: "Annuler", tr: "İptal", tw: "取消", ko: "취소", uk: "Скасувати", pl: "Anuluj"), None),
        ],
    }
}

pub fn gcm_missing_spec(git_missing: bool) -> DialogSpec {
    DialogSpec {
        title: "WinRust".into(),
        brand: "WinRust".into(),
        heading: if git_missing {
            t!("Требуется Git for Windows", "Git for Windows required", ar: "مطلوب Git for Windows", ja: "Git for Windows が必要です", pt: "Git for Windows necessário", zh: "需要 Git for Windows", cs: "Je vyžadován Git for Windows", es: "Se requiere Git for Windows", de: "Git for Windows erforderlich", fr: "Git for Windows requis", tr: "Git for Windows gerekli", tw: "需要 Git for Windows", ko: "Git for Windows 필요", uk: "Потрібен Git for Windows", pl: "Wymagany Git for Windows").into()
        } else {
            t!("Требуется Git Credential Manager", "Git Credential Manager required", ar: "مطلوب Git Credential Manager", ja: "Git Credential Manager が必要です", pt: "Git Credential Manager necessário", zh: "需要 Git Credential Manager", cs: "Je vyžadován Git Credential Manager", es: "Se requiere Git Credential Manager", de: "Git Credential Manager erforderlich", fr: "Git Credential Manager requis", tr: "Git Credential Manager gerekli", tw: "需要 Git Credential Manager", ko: "Git Credential Manager 필요", uk: "Потрібен Git Credential Manager", pl: "Wymagany Git Credential Manager").into()
        },
        body: t!(
            "Для загрузки сборок разработчика с GitHub Actions требуются Git for Windows и Git Credential Manager (GCM).",
            "Downloading developer builds from GitHub Actions requires Git for Windows with Git Credential Manager (GCM) configured.",
            ar: "يتطلب تنزيل إصدارات المطورين من GitHub Actions تثبيت Git for Windows وتكوين Git Credential Manager (GCM).",
            ja: "GitHub Actions から開発者ビルドをダウンロードするには、Git Credential Manager (GCM) を設定した Git for Windows が必要です。",
            pt: "Baixar builds de desenvolvedor do GitHub Actions exige Git for Windows com Git Credential Manager (GCM) configurado.",
            zh: "从 GitHub Actions 下载开发者构建需要安装 Git for Windows 并配置 Git Credential Manager (GCM)。",
            cs: "Stahování vývojářských sestavení z GitHub Actions vyžaduje Git for Windows s nastaveným Git Credential Manager (GCM).",
            es: "Descargar compilaciones de desarrollador desde GitHub Actions requiere Git for Windows con Git Credential Manager (GCM) configurado.",
            de: "Für den Download von Entwickler-Builds aus GitHub Actions ist Git for Windows mit konfiguriertem Git Credential Manager (GCM) nötig.",
            fr: "Télécharger les versions de développement depuis GitHub Actions nécessite Git for Windows avec Git Credential Manager (GCM) configuré.",
            tr: "GitHub Actions’tan geliştirici derlemelerini indirmek için Git Credential Manager (GCM) yapılandırılmış Git for Windows gerekir.",
            tw: "從 GitHub Actions 下載開發者建置需要安裝 Git for Windows 並設定 Git Credential Manager (GCM)。",
            ko: "GitHub Actions에서 개발자 빌드를 다운로드하려면 Git Credential Manager(GCM)가 구성된 Git for Windows가 필요합니다.",
            uk: "Для завантаження збірок розробника з GitHub Actions потрібні Git for Windows і Git Credential Manager (GCM).",
            pl: "Pobieranie kompilacji deweloperskich z GitHub Actions wymaga Git for Windows ze skonfigurowanym Git Credential Manager (GCM)."
        ).into(),
        bullets: vec![
            t!("Установите Git for Windows и оставьте включённым компонент Git Credential Manager.", "Install Git for Windows and keep Git Credential Manager enabled during setup.", ar: "ثبّت Git for Windows وأبقِ Git Credential Manager مفعّلًا أثناء التثبيت.", ja: "Git for Windows をインストールし、セットアップ中に Git Credential Manager を有効のままにしてください。", pt: "Instale o Git for Windows e mantenha o Git Credential Manager ativado na instalação.", zh: "安装 Git for Windows 并在安装期间保持启用 Git Credential Manager。", cs: "Nainstalujte Git for Windows a během instalace ponechte zapnutý Git Credential Manager.", es: "Instala Git for Windows y mantén activado Git Credential Manager durante la instalación.", de: "Installieren Sie Git for Windows und lassen Sie Git Credential Manager dabei aktiviert.", fr: "Installez Git for Windows en laissant Git Credential Manager activé.", tr: "Git for Windows’u kurun ve kurulum sırasında Git Credential Manager’ı etkin bırakın.", tw: "安裝 Git for Windows，並於安裝過程中保留啟用 Git Credential Manager。", ko: "Git for Windows를 설치하고 설정 중 Git Credential Manager를 활성 상태로 유지하세요.", uk: "Встановіть Git for Windows і залиште ввімкненим компонент Git Credential Manager.", pl: "Zainstaluj Git for Windows i pozostaw włączony składnik Git Credential Manager.").into(),
            t!("После установки повторите загрузку сборки разработчика.", "After installation completes, retry downloading this developer build.", ar: "بعد اكتمال التثبيت، أعد محاولة تنزيل إصدار المطورين هذا.", ja: "インストール完了後、この開発者ビルドのダウンロードを再試行してください。", pt: "Após concluir a instalação, tente baixar esta build novamente.", zh: "安装完成后，请重试下载此开发者构建。", cs: "Po dokončení instalace zkuste toto vývojářské sestavení stáhnout znovu.", es: "Al terminar la instalación, vuelve a intentar descargar esta compilación.", de: "Versuchen Sie nach der Installation erneut, diesen Entwickler-Build herunterzuladen.", fr: "Une fois l’installation terminée, réessayez de télécharger cette version.", tr: "Kurulum tamamlandıktan sonra bu geliştirici derlemesini tekrar indirmeyi deneyin.", tw: "安裝完成後，請重試下載此開發者建置。", ko: "설치가 완료되면 이 개발자 빌드의 다운로드를 다시 시도하세요.", uk: "Після завершення інсталяції повторіть завантаження цієї збірки розробника.", pl: "Po zakończeniu instalacji ponów pobieranie tej kompilacji deweloperskiej.").into(),
        ],
        icon: "\u{E896}",
        icon_tone: Tone::Warn,
        layout: ButtonLayout::Row,
        default_id: BTN_CANCEL,
        buttons: vec![
            DialogButton::new(BTN_PRIMARY, t!("Скачать Git for Windows", "Download Git for Windows", ar: "تنزيل Git for Windows", ja: "Git for Windows をダウンロード", pt: "Baixar Git for Windows", zh: "下载 Git for Windows", cs: "Stáhnout Git for Windows", es: "Descargar Git for Windows", de: "Git for Windows herunterladen", fr: "Télécharger Git for Windows", tr: "Git for Windows indir", tw: "下載 Git for Windows", ko: "Git for Windows 다운로드", uk: "Завантажити Git for Windows", pl: "Pobierz Git for Windows"), Some(Tone::Accent)),
            DialogButton::new(BTN_CANCEL, t!("Закрыть", "Close", ar: "إغلاق", ja: "閉じる", pt: "Fechar", zh: "关闭", cs: "Zavřít", es: "Cerrar", de: "Schließen", fr: "Fermer", tr: "Kapat", tw: "關閉", ko: "닫기", uk: "Закрити", pl: "Zamknij"), None),
        ],
    }
}

pub fn unsigned_install_spec(short_sha: &str, run_number: u64, sha256_short: &str) -> DialogSpec {
    DialogSpec {
        title: "WinRust".into(),
        brand: "WinRust".into(),
        heading: tf!("Установить неподписанную сборку Commit {short_sha}?", "Install unsigned build Commit {short_sha}?", ar: "تثبيت الإصدار غير الموقّع Commit {short_sha}؟", ja: "未署名ビルド Commit {short_sha} をインストールしますか？", pt: "Instalar build não assinada Commit {short_sha}?", zh: "安装未签名构建 Commit {short_sha}？", cs: "Nainstalovat nepodepsané sestavení Commit {short_sha}?", es: "¿Instalar compilación sin firmar Commit {short_sha}?", de: "Unsignierten Build Commit {short_sha} installieren?", fr: "Installer la version non signée Commit {short_sha} ?", tr: "İmzasız derleme Commit {short_sha} yüklensin mi?", tw: "要安裝未簽章建置 Commit {short_sha} 嗎？", ko: "서명되지 않은 빌드 Commit {short_sha}을(를) 설치하시겠습니까?", uk: "Встановити непідписану збірку Commit {short_sha}?", pl: "Zainstalować niepodpisaną kompilację Commit {short_sha}?"),
        body: tf!(
            "Сборка Commit {short_sha} (запуск #{run_number}, SHA-256 {sha256_short}…) не имеет подписи издателя Ed25519.",
            "Build Commit {short_sha} (run #{run_number}, SHA-256 {sha256_short}…) does not carry a publisher Ed25519 signature.",
            ar: "الإصدار Commit {short_sha} (تشغيل #{run_number}، SHA-256 {sha256_short}…) لا يحمل توقيع ناشر Ed25519.",
            ja: "ビルド Commit {short_sha} (実行 #{run_number}、SHA-256 {sha256_short}…) には発行元 Ed25519 署名がありません。",
            pt: "A build Commit {short_sha} (execução #{run_number}, SHA-256 {sha256_short}…) não possui assinatura Ed25519 do editor.",
            zh: "构建 Commit {short_sha}（运行 #{run_number}，SHA-256 {sha256_short}…）没有发布者 Ed25519 签名。",
            cs: "Sestavení Commit {short_sha} (běh #{run_number}, SHA-256 {sha256_short}…) nemá podpis vydavatele Ed25519.",
            es: "La compilación Commit {short_sha} (ejecución #{run_number}, SHA-256 {sha256_short}…) no tiene firma Ed25519 del editor.",
            de: "Build Commit {short_sha} (Lauf #{run_number}, SHA-256 {sha256_short}…) hat keine Ed25519-Herausgebersignatur.",
            fr: "La version Commit {short_sha} (exécution #{run_number}, SHA-256 {sha256_short}…) n’a pas de signature Ed25519.",
            tr: "Commit {short_sha} derlemesi (çalıştırma #{run_number}, SHA-256 {sha256_short}…) yayıncı Ed25519 imzasına sahip değil.",
            tw: "建置 Commit {short_sha}（執行 #{run_number}，SHA-256 {sha256_short}…）沒有發行者 Ed25519 簽章。",
            ko: "빌드 Commit {short_sha}(실행 #{run_number}, SHA-256 {sha256_short}…)에는 게시자 Ed25519 서명이 없습니다.",
            uk: "Збірка Commit {short_sha} (запуск #{run_number}, SHA-256 {sha256_short}…) не має підпису видавця Ed25519.",
            pl: "Kompilacja Commit {short_sha} (przebieg #{run_number}, SHA-256 {sha256_short}…) nie ma podpisu wydawcy Ed25519."
        ),
        bullets: vec![
            t!("Проверены только репозиторий HuhDept/WinRust, main, build.yml, коммит и SHA-256 из GitHub Actions.", "Only HuhDept/WinRust repository, main branch, build.yml, commit, and GitHub Actions SHA-256 integrity were checked.", ar: "تم التحقق فقط من مستودع HuhDept/WinRust وفرع main وbuild.yml وسلامة SHA-256 من GitHub Actions.", ja: "確認されたのは HuhDept/WinRust リポジトリ、main、build.yml、コミット、GitHub Actions の SHA-256 のみです。", pt: "Apenas o repositório HuhDept/WinRust, main, build.yml, commit e integridade SHA-256 do GitHub Actions foram verificados.", zh: "仅校验了 HuhDept/WinRust 仓库、main 分支、build.yml、提交和 GitHub Actions 的 SHA-256 完整性。", cs: "Ověřeny byly pouze repozitář HuhDept/WinRust, main, build.yml, commit a SHA-256 z GitHub Actions.", es: "Solo se comprobaron el repositorio HuhDept/WinRust, main, build.yml, el commit y el SHA-256 de GitHub Actions.", de: "Es wurden nur Repository HuhDept/WinRust, main, build.yml, Commit und SHA-256 aus GitHub Actions geprüft.", fr: "Seuls le dépôt HuhDept/WinRust, main, build.yml, le commit et le SHA-256 GitHub Actions ont été vérifiés.", tr: "Yalnızca HuhDept/WinRust deposu, main, build.yml, commit ve GitHub Actions SHA-256 bütünlüğü doğrulandı.", tw: "僅驗證了 HuhDept/WinRust 儲存庫、main 分支、build.yml、提交與 GitHub Actions 的 SHA-256 完整性。", ko: "HuhDept/WinRust 저장소, main, build.yml, 커밋 및 GitHub Actions SHA-256 무결성만 확인되었습니다.", uk: "Перевірено лише репозиторій HuhDept/WinRust, main, build.yml, коміт і SHA-256 із GitHub Actions.", pl: "Zweryfikowano tylko repozytorium HuhDept/WinRust, main, build.yml, commit i sumę SHA-256 z GitHub Actions.").into(),
            t!("Подтверждение действует только для этой сборки. Компоненты и настройки сохранятся.", "This confirmation applies only to this build. Installed components and settings are preserved.", ar: "يسري هذا التأكيد على هذا الإصدار فقط. سيتم الاحتفاظ بالمكونات والإعدادات.", ja: "この確認はこのビルドにのみ適用されます。インストール済みコンポーネントと設定は保持されます。", pt: "Esta confirmação vale apenas para esta build. Componentes e configurações são preservados.", zh: "此确认仅适用于该构建。已安装的组件和设置将被保留。", cs: "Toto potvrzení platí pouze pro toto sestavení. Nainstalované součásti a nastavení zůstanou zachovány.", es: "Esta confirmación solo aplica a esta compilación. Se conservarán los componentes y ajustes.", de: "Diese Bestätigung gilt nur für diesen Build. Komponenten und Einstellungen bleiben erhalten.", fr: "Cette confirmation s’applique uniquement à ce build. Vos composants et paramètres seront conservés.", tr: "Bu onay yalnızca bu derleme için geçerlidir. Kurulu bileşenler ve ayarlar korunur.", tw: "此確認僅適用於此建置，已安裝的元件與設定將會保留。", ko: "이 확인은 이 빌드에만 적용됩니다. 설치된 구성 요소와 설정은 유지됩니다.", uk: "Це підтвердження діє лише для цієї збірки. Встановлені компоненти та налаштування збережуться.", pl: "To potwierdzenie dotyczy tylko tej kompilacji. Zainstalowane składniki i ustawienia zostaną zachowane.").into(),
        ],
        icon: "\u{E7BA}",
        icon_tone: Tone::Warn,
        layout: ButtonLayout::Row,
        default_id: BTN_CANCEL,
        buttons: vec![
            DialogButton::new(BTN_PRIMARY, t!("Всё равно установить", "Install anyway", ar: "التثبيت على أي حال", ja: "そのままインストール", pt: "Instalar mesmo assim", zh: "仍然安装", cs: "Přesto nainstalovat", es: "Instalar de todos modos", de: "Trotzdem installieren", fr: "Installer quand même", tr: "Yine de yükle", tw: "仍然安裝", ko: "계속 설치", uk: "Все одно встановити", pl: "Zainstaluj mimo to"), Some(Tone::Warn)),
            DialogButton::new(BTN_CANCEL, t!("Отмена", "Cancel", ar: "إلغاء", ja: "キャンセル", pt: "Cancelar", zh: "取消", cs: "Zrušit", es: "Cancelar", de: "Abbrechen", fr: "Annuler", tr: "İptal", tw: "取消", ko: "취소", uk: "Скасувати", pl: "Anuluj"), None),
        ],
    }
}
