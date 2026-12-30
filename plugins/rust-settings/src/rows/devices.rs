//! Row builders for network, display, sound, power, and Bluetooth pages.

use super::pages::{drive_name, topbar_installed};
use super::*;

/// Lit bars (1..=4) for a WLAN signal quality (0..=100).
pub(crate) fn bars(q: u32) -> u32 {
    match q {
        0..=19 => 1,
        20..=44 => 2,
        45..=69 => 3,
        _ => 4,
    }
}

pub(crate) fn wifi_note(n: &wifi::Net) -> String {
    use wifi::Sec::*;
    match (n.connected, &n.profile, n.sec) {
        (true, ..) => t!("Подключено  ·  правый клик: отключить, забыть", "Connected  ·  right click: disconnect, forget", ar: "متصل  ·  النقر بزر الماوس الأيمن: قطع الاتصال، النسيان", ja: "接続済み  ·  右クリック: 切断、削除", pt: "Conectado  ·  botão direito: desconectar, esquecer", zh: "已连接  ·  右键：断开、忘记", es: "Conectado  ·  clic derecho: desconectar, olvidar", de: "Verbunden  ·  Rechtsklick: trennen, entfernen", fr: "Connecté  ·  clic droit\u{00a0}: déconnecter ou oublier", tr: "Bağlı · sağ tık: bağlantıyı kes, unut", tw: "已連線  ·  按右鍵：中斷連線、忘記網路", uk: "Підключено  ·  правий клік: відключити, забути", pl: "Połączono  ·  prawy przycisk: rozłącz, zapomnij").into(),
        (_, Some(_), _) => t!("Сохранена", "Saved", ar: "محفوظة", ja: "保存済み", pt: "Salva", zh: "已保存", es: "Guardada", de: "Gespeichert", fr: "Enregistré", tr: "Kaydedildi", tw: "已儲存", uk: "Збережено", pl: "Zapisana").into(),
        (_, _, None) if n.eap.is_some() => t!("Корпоративная (802.1X)  ·  имя и пароль", "Enterprise (802.1X)  ·  user name and password", ar: "المؤسسة (802.1X)  ·  اسم المستخدم وكلمة المرور", ja: "エンタープライズ (802.1X)  ·  ユーザー名とパスワード", pt: "Empresarial (802.1X)  ·  nome de usuário e senha", zh: "企业级 (802.1X)  ·  用户名和密码", es: "Empresarial (802.1X)  ·  nombre de usuario y contraseña", de: "Unternehmensnetzwerk (802.1X)  ·  Benutzername und Kennwort", fr: "Entreprise (802.1X)  ·  nom d’utilisateur et mot de passe", tr: "Kurumsal (802.1X) · kullanıcı adı ve parola", tw: "企業版 (802.1X)  ·  使用者名稱與密碼", uk: "Корпоративна (802.1X)  ·  ім'я та пароль", pl: "Firmowa (802.1X)  ·  nazwa użytkownika i hasło").into(),
        (_, _, None) => t!("Корпоративная, сертификатом: не поддерживается", "Enterprise with certificates: not supported", ar: "شبكة المؤسسة بالشهادات: غير مدعومة", ja: "証明書を使うエンタープライズ: 非対応", pt: "Empresarial com certificados: sem suporte", zh: "证书认证的企业级网络：不支持", es: "Empresarial con certificados: no compatible", de: "Unternehmensnetzwerk mit Zertifikaten: nicht unterstützt", fr: "Entreprise avec certificats\u{00a0}: non pris en charge", tr: "Sertifikalı kurumsal ağ: desteklenmiyor", tw: "不支援使用憑證的企業網路", uk: "Корпоративна, із сертифікатом: не підтримується", pl: "Firmowa z certyfikatami: nieobsługiwana").into(),
        (_, _, Some(Open | Owe)) => t!("Открытая сеть", "Open network", ar: "شبكة مفتوحة", ja: "オープン ネットワーク", pt: "Rede aberta", zh: "开放网络", es: "Red abierta", de: "Offenes Netzwerk", fr: "Réseau ouvert", tr: "Açık ağ", tw: "開放式網路", uk: "Відкрита мережа", pl: "Sieć otwarta").into(),
        (_, _, Some(s)) => {
            let kind = match s {
                Wep { .. } => "WEP",
                Wpa { .. } => "WPA",
                Wpa3 => "WPA3",
                _ => "WPA2",
            };
            tf!("Защищена  ·  {}", "Secured  ·  {}", ar: "مؤمّنة  ·  {}", ja: "セキュリティ保護あり  ·  {}", pt: "Protegida  ·  {}", zh: "已加密  ·  {}", es: "Protegida  ·  {}", de: "Gesichert  ·  {}", fr: "Sécurisé  ·  {}", tr: "Güvenli · {}", tw: "已加密  ·  {}", uk: "Захищена  ·  {}", pl: "Zabezpieczona  ·  {}", kind)
        }
    }
}

pub(crate) fn wifi_offline(adapters: &[net::Adapter], networks: &[wifi::Net]) -> bool {
    networks.iter().any(|n| n.connected) && adapters.iter().any(|a| a.wifi && a.up && a.internet == Some(false))
}

fn portal_row() -> Row {
    Row::Item(
        t!("Требуется вход", "Sign in required", ar: "يلزم تسجيل الدخول", ja: "サインインが必要です", pt: "Login necessário", zh: "需要登录", cs: "Vyžaduje přihlášení", es: "Inicio de sesión requerido", de: "Anmeldung erforderlich", fr: "Connexion requise", tr: "Oturum açma gerekli", tw: "需要登入", ko: "로그인 필요", uk: "Потрібен вхід", pl: "Wymagane logowanie").into(),
        t!("Открыть страницу входа", "Open login page", ar: "فتح صفحة تسجيل الدخول", ja: "ログイン ページを開く", pt: "Abrir página de login", zh: "打开登录页面", cs: "Otevřít přihlašovací stránku", es: "Abrir página de inicio de sesión", de: "Anmeldeseite öffnen", fr: "Ouvrir la page de connexion", tr: "Giriş sayfasını aç", tw: "開啟登入頁面", ko: "로그인 페이지 열기", uk: "Відкрити сторінку входу", pl: "Otwórz stronę logowania").into(),
        Cmd::Portal,
    )
}

fn connection_status_label() -> String {
    t!(
        "Состояние подключения…",
        "Connection status…",
        ar: "حالة الاتصال…",
        ja: "接続の状態…",
        pt: "Status da conexão…",
        zh: "连接状态…",
        cs: "Stav připojení…",
        es: "Estado de la conexión…",
        de: "Verbindungsstatus …",
        fr: "État de la connexion…",
        tr: "Bağlantı durumu…",
        tw: "連線狀態…",
        ko: "연결 상태…",
        uk: "Стан підключення…",
        pl: "Stan połączenia…"
    )
    .into()
}

fn adapter_status_row(guid: String, up: bool) -> Row {
    let label = if up {
        connection_status_label()
    } else {
        t!(
            "Свойства адаптера…",
            "Adapter properties…",
            ar: "خصائص المحوّل…",
            ja: "アダプターのプロパティ…",
            pt: "Propriedades do adaptador…",
            zh: "适配器属性…",
            cs: "Vlastnosti adaptéru…",
            es: "Propiedades del adaptador…",
            de: "Adaptereigenschaften …",
            fr: "Propriétés de la carte…",
            tr: "Bağdaştırıcı özellikleri…",
            tw: "介面卡內容…",
            ko: "어댑터 속성…",
            uk: "Властивості адаптера…",
            pl: "Właściwości karty…"
        )
        .into()
    };
    Row::Item(label, String::new(), Cmd::AdapterStatus(guid, up))
}

fn push_adapter_rows(rows: &mut Vec<Row>, adapters: Vec<net::Adapter>, expanded: Option<&str>) {
    for a in adapters {
        let open = expanded == Some(a.name.as_str());
        let details = if open { a.details() } else { vec![] };
        let guid = a.guid.clone();
        let up = a.up;
        rows.push(Row::Adapter(a, open));
        if open {
            rows.extend(details.into_iter().map(|(l, v)| Row::Info(l, v)));
            if net::status::is_braced_guid(&guid) {
                rows.push(adapter_status_row(guid, up));
            }
        }
    }
}

fn push_wifi_rows(rows: &mut Vec<Row>, networks: Vec<wifi::Net>, has_portal: bool) {
    for n in networks.into_iter().take(12) {
        let connected = n.connected;
        let note = wifi_note(&n);
        rows.push(Row::Wifi(n, note));
        if connected && has_portal {
            rows.push(portal_row());
        }
    }
}

/// The direct action for the active connection: Disconnect for each connected Wi-Fi network, otherwise the native
/// connection status/properties dialog of the first connected Ethernet adapter (it has Disable and Properties).
fn push_connection_rows(rows: &mut Vec<Row>, adapters: &[net::Adapter], networks: &[wifi::Net]) {
    let connected: Vec<&wifi::Net> = networks.iter().filter(|n| n.connected).collect();
    if !connected.is_empty() {
        for n in connected {
            rows.push(Row::Item(
                t!("Отключиться от сети", "Disconnect from network", ar: "قطع الاتصال بالشبكة", ja: "ネットワークから切断", pt: "Desconectar da rede", zh: "断开网络连接", cs: "Odpojit od sítě", es: "Desconectarse de la red", de: "Vom Netzwerk trennen", fr: "Se déconnecter du réseau", tr: "Ağ bağlantısını kes", tw: "中斷網路連線", ko: "네트워크 연결 끊기", uk: "Відключитися від мережі", pl: "Rozłącz się z siecią").into(),
                n.ssid.clone(),
                Cmd::DisconnectWifi(n.clone()),
            ));
        }
    } else if let Some(a) = adapters.iter().find(|a| !a.wifi && a.up && net::status::is_braced_guid(&a.guid)) {
        rows.push(Row::Item(connection_status_label(), a.name.clone(), Cmd::AdapterStatus(a.guid.clone(), a.up)));
    }
}

/// Adapters with their addresses, Wi-Fi on/off, the visible networks, then the system pages for VPN and proxy.
pub(crate) fn network_rows() -> Vec<Row> {
    let Some(data) = netdata::get() else {
        return vec![Row::Header(t!("Загрузка…", "Loading…", ja: "読み込み中…", pt: "Carregando…", zh: "正在加载…", es: "Cargando…", de: "Wird geladen …", fr: "Chargement…", tr: "Yükleniyor…", tw: "載入中…", ko: "불러오는 중…", uk: "Завантаження…", ar: "جارٍ التحميل…", pl: "Ładowanie…").into())];
    };
    let portal = if wifi_offline(&data.adapters, &data.networks) { winrust_common::portal::current() } else { None };
    let mut rows = vec![];
    let adapters = data.adapters;
    if !adapters.is_empty() {
        rows.push(Row::Header(t!("Подключения", "Connections", ar: "الاتصالات", ja: "接続", pt: "Conexões", zh: "连接", es: "Conexiones", de: "Verbindungen", fr: "Connexions", tr: "Bağlantılar", tw: "連線", uk: "Підключення", pl: "Połączenia").into()));
        push_connection_rows(&mut rows, &adapters, &data.networks);
    }
    let multi_ad = adapters.len() > 1;
    let dns_hint = net::dns::selected_adapter_from(&adapters).map(|ad| net::dns::preset_hint(ad, !multi_ad));
    let expanded = EXPANDED.with_borrow(|e| e.clone());
    push_adapter_rows(&mut rows, adapters, expanded.as_deref());
    if let Some(hint) = dns_hint {
        rows.push(Row::Header(t!("IP и DNS", "IP & DNS", ar: "IP وDNS", ja: "IP と DNS", pt: "IP e DNS", zh: "IP 与 DNS", cs: "IP a DNS", es: "IP y DNS", de: "IP & DNS", fr: "IP et DNS", tr: "IP ve DNS", tw: "IP 與 DNS", ko: "IP 및 DNS", uk: "IP та DNS", pl: "IP i DNS").into()));
        if multi_ad {
            rows.push(Row::Cycle(t!("Адаптер", "Adapter", ar: "المحوّل", ja: "アダプター", pt: "Adaptador", zh: "适配器", cs: "Adaptér", es: "Adaptador", de: "Adapter", fr: "Carte réseau", tr: "Bağdaştırıcı", tw: "介面卡", ko: "어댑터", uk: "Адаптер", pl: "Karta").into(), net::dns::adapter_text, Op::DnsAdapter));
        }
        rows.push(Row::Cycle(t!("Адрес IP", "IP assignment", ar: "تعيين IP", ja: "IP の割り当て", pt: "Atribuição de IP", zh: "IP 分配", cs: "Přiřazení IP", es: "Asignación de IP", de: "IP-Zuweisung", fr: "Attribution IP", tr: "IP ataması", tw: "IP 指派", ko: "IP 할당", uk: "Призначення IP", pl: "Przypisanie IP").into(), net::ip::mode_text, Op::IpMode));
        rows.push(Row::Cycle(t!("Адрес IPv4", "IPv4 address", ar: "عنوان IPv4", ja: "IPv4 アドレス", pt: "Endereço IPv4", zh: "IPv4 地址", cs: "Adresa IPv4", es: "Dirección IPv4", de: "IPv4-Adresse", fr: "Adresse IPv4", tr: "IPv4 adresi", tw: "IPv4 位址", ko: "IPv4 주소", uk: "Адреса IPv4", pl: "Adres IPv4").into(), net::ip::address_text, Op::IpCustom));
        let preset_row = Row::Cycle(t!("DNS-сервер", "DNS server", ar: "خادم DNS", ja: "DNS サーバー", pt: "Servidor DNS", zh: "DNS 服务器", cs: "Server DNS", es: "Servidor DNS", de: "DNS-Server", fr: "Serveur DNS", tr: "DNS sunucusu", tw: "DNS 伺服器", ko: "DNS 서버", uk: "DNS-сервер", pl: "Serwer DNS").into(), net::dns::preset_text, Op::DnsPreset);
        rows.push(Row::Hint(Box::new(preset_row), hint));
        rows.push(Row::Cycle(t!("Адреса DNS", "DNS addresses", ar: "عناوين DNS", ja: "DNS アドレス", pt: "Endereços DNS", zh: "DNS 地址", cs: "Adresy DNS", es: "Direcciones DNS", de: "DNS-Adressen", fr: "Adresses DNS", tr: "DNS adresleri", tw: "DNS 位址", ko: "DNS 주소", uk: "Адреси DNS", pl: "Adresy DNS").into(), net::dns::addresses_text, Op::DnsCustom));
    }
    let radio = data.radio;
    RADIO.set(radio);
    if let Some((_, hw)) = radio {
        rows.push(Row::Header("Wi-Fi".into()));
        let label = if hw { "Wi-Fi".into() } else { t!("Wi-Fi выключен кнопкой на устройстве", "Wi-Fi is off by the hardware switch", ar: "Wi-Fi متوقف بمفتاح الأجهزة", ja: "Wi-Fi がハードウェア スイッチでオフになっています", pt: "O Wi-Fi está desligado pela chave de hardware", zh: "Wi-Fi 已被硬件开关关闭", es: "El Wi-Fi está apagado con el interruptor físico", de: "Wi-Fi ist über den Hardwareschalter ausgeschaltet", fr: "Le Wi-Fi est désactivé par le commutateur matériel", tr: "Wi-Fi donanım anahtarıyla kapalı", tw: "Wi-Fi 已被硬體開關關閉", uk: "Wi-Fi вимкнено апаратним перемикачем на пристрої", pl: "Wi-Fi jest wyłączone przełącznikiem sprzętowym").into() };
        rows.push(Row::Switch(label, radio_on, Op::Radio));
        push_wifi_rows(&mut rows, data.networks, portal.is_some());
        if wifi::DENIED.load(std::sync::atomic::Ordering::Relaxed) {
            rows.push(Row::Info(t!("Список сетей скрыт Windows", "Windows hides the networks", ar: "يُخفي Windows الشبكات", ja: "Windows がネットワークを非表示にしています", pt: "O Windows oculta as redes", zh: "Windows 隐藏了网络列表", es: "Windows oculta las redes", de: "Windows blendet die Netzwerke aus", fr: "Windows masque les réseaux", tr: "Windows ağları gizliyor", tw: "Windows 已隱藏網路清單", uk: "Список мереж приховано Windows", pl: "Windows ukrywa sieci").into(), t!("включите геолокацию для приложений", "turn on location for desktop apps", ar: "تشغيل الموقع لتطبيقات سطح المكتب", ja: "アプリの位置情報を有効にしてください", pt: "ative a localização para aplicativos", zh: "请为桌面应用开启定位", es: "activa la ubicación para las aplicaciones de escritorio", de: "Standort für Desktop-Apps aktivieren", fr: "activez la localisation pour les applications de bureau", tr: "masaüstü uygulamaları için konumu aç", tw: "請為桌面應用程式開啟位置權限", uk: "увімкніть геолокацію для програм", pl: "włącz lokalizację dla aplikacji klasycznych").into()));
        }
        if radio.is_some_and(|r| r.0 && r.1) {
            rows.push(Row::Cycle(t!("Другая сеть…", "Other network…", ar: "شبكة أخرى…", ja: "その他のネットワーク…", pt: "Outra rede…", zh: "其他网络…", es: "Otra red…", de: "Anderes Netzwerk …", fr: "Autre réseau…", tr: "Diğer ağ…", tw: "其他網路…", uk: "Інша мережа…", pl: "Inna sieć…").into(), String::new, Op::Hidden));
        }
    }
    rows.push(Row::Header(t!("Мобильная точка доступа", "Mobile hotspot", ar: "نقطة اتصال محمولة", ja: "モバイル ホットスポット", pt: "Hotspot móvel", zh: "移动热点", es: "Punto de acceso móvil", de: "Mobiler Hotspot", fr: "Point d’accès mobile", tr: "Mobil erişim noktası", tw: "行動熱點", uk: "Мобільна точка доступу", pl: "Hotspot mobilny").into()));
    let hs = hotspot::state();
    let label = if hs.on.is_some() { t!("Раздавать интернет по Wi-Fi", "Share the internet over Wi-Fi", ar: "مشاركة الإنترنت عبر Wi-Fi", ja: "Wi-Fi でインターネットを共有", pt: "Compartilhar a internet por Wi-Fi", zh: "通过 Wi-Fi 共享网络", es: "Compartir internet por Wi-Fi", de: "Internet über Wi-Fi teilen", fr: "Partager la connexion Internet via le Wi-Fi", tr: "İnterneti Wi-Fi üzerinden paylaş", tw: "透過 Wi-Fi 分享網路", uk: "Роздавати інтернет через Wi-Fi", pl: "Udostępniaj internet przez Wi-Fi") } else { t!("Точка доступа: нет подключения к интернету для раздачи", "Hotspot: no internet connection to share", ar: "نقطة الاتصال: لا يوجد اتصال بالإنترنت لمشاركته", ja: "ホットスポット: 共有できるインターネット接続がありません", pt: "Hotspot: sem conexão com a internet para compartilhar", zh: "移动热点：没有可共享的互联网连接", es: "Punto de acceso: no hay conexión a internet para compartir", de: "Hotspot: keine Internetverbindung zum Teilen", fr: "Point d’accès\u{00a0}: aucune connexion Internet à partager", tr: "Erişim noktası: paylaşılacak internet bağlantısı yok", tw: "行動熱點：沒有可分享的網際網路連線", uk: "Точка доступу: немає підключення до інтернету для роздачі", pl: "Hotspot: brak połączenia z internetem do udostępnienia") };
    rows.push(Row::Switch(label.into(), hot_on, Op::Hot));
    if hs.on.is_some() {
        rows.push(Row::Cycle(t!("Имя сети", "Network name", ar: "اسم الشبكة", ja: "ネットワーク名", pt: "Nome da rede", zh: "网络名称", es: "Nombre de red", de: "Netzwerkname", fr: "Nom du réseau", tr: "Ağ adı", tw: "網路名稱", uk: "Назва мережі", pl: "Nazwa sieci").into(), hot_name, Op::HotName));
        rows.push(Row::Cycle(t!("Пароль сети", "Network password", ar: "كلمة مرور الشبكة", ja: "ネットワーク パスワード", pt: "Senha da rede", zh: "网络密码", es: "Contraseña de red", de: "Netzwerkkennwort", fr: "Mot de passe du réseau", tr: "Ağ parolası", tw: "網路密碼", uk: "Пароль мережі", pl: "Hasło sieci").into(), hot_pass, Op::HotPass));
    }
    if !hs.note.is_empty() {
        rows.push(Row::Info(t!("Последняя ошибка", "Last error", ar: "آخر خطأ", ja: "最後のエラー", pt: "Último erro", zh: "上次错误", es: "Último error", de: "Letzter Fehler", fr: "Dernière erreur", tr: "Son hata", tw: "上次錯誤", uk: "Остання помилка", pl: "Ostatni błąd").into(), hs.note));
    }
    rows.push(Row::Header("VPN".into()));
    let vpns = data.vpns;
    if vpns.is_empty() {
        rows.push(Row::Info(t!("VPN-подключения", "VPN connections", ar: "اتصالات VPN", ja: "VPN 接続", pt: "Conexões VPN", zh: "VPN 连接", es: "Conexiones VPN", de: "VPN-Verbindungen", fr: "Connexions VPN", tr: "VPN bağlantıları", tw: "VPN 連線", uk: "VPN-підключення", pl: "Połączenia VPN").into(), t!("не настроены", "none set up", ar: "لم يُعدّ أي شيء", ja: "未設定", pt: "nenhuma configurada", zh: "尚未设置", es: "ninguna configurada", de: "keine eingerichtet", fr: "aucune configuration", tr: "henüz ayarlanmamış", tw: "尚未設定", uk: "не налаштовано", pl: "brak skonfigurowanych").into()));
    }
    for v in vpns {
        let state = if v.on { t!("Подключено", "Connected", ar: "متصل", ja: "接続済み", pt: "Conectado", zh: "已连接", cs: "Připojeno", es: "Conectado", de: "Verbunden", fr: "Connecté", tr: "Bağlı", tw: "已連線", ko: "연결됨", uk: "Підключено", pl: "Połączono") } else { t!("Отключено", "Disconnected", ar: "منقطع الاتصال", ja: "切断", pt: "Desconectado", zh: "已断开", es: "Desconectado", de: "Getrennt", fr: "Déconnecté", tr: "Bağlı değil", tw: "已中斷連線", uk: "Відключено", pl: "Rozłączono") };
        rows.push(Row::Item(v.name.clone(), state.into(), Cmd::Vpn(v)));
    }
    rows.push(Row::Header(t!("Прокси-сервер", "Proxy", ar: "الوكيل", ja: "プロキシ", pt: "Proxy", zh: "代理", es: "Proxy", tw: "Proxy", uk: "Проксі-сервер", fr: "Proxy", de: "Proxy", tr: "Proxy", pl: "Serwer proxy").into()));
    rows.push(hinted(toggle_row(t!("Использовать прокси-сервер", "Use a proxy server", ar: "استخدام خادم وكيل", ja: "プロキシ サーバーを使う", pt: "Usar um servidor proxy", zh: "使用代理服务器", es: "Usar un servidor proxy", de: "Proxyserver verwenden", fr: "Utiliser un serveur proxy", tr: "Proxy sunucusu kullan", tw: "使用 Proxy 伺服器", uk: "Використовувати проксі-сервер", pl: "Używaj serwera proxy"), ext::INET, "ProxyEnable", 1, 0), t!("Направляет веб-трафик через указанный прокси-сервер", "Routes web traffic through a manual proxy address", ar: "يوجّه حركة الويب عبر عنوان وكيل يدوي", ja: "Web 通信を手動指定のプロキシ経由で送ります", pt: "Encaminha o tráfego da web por um endereço proxy manual", zh: "通过手动指定的代理地址路由网页流量", cs: "Směruje webový provoz přes ručně zadanou adresu proxy", es: "Dirige el tráfico web mediante una dirección proxy manual", de: "Leitet Webverkehr über eine manuelle Proxyadresse", fr: "Achemine le trafic web via une adresse proxy manuelle", tr: "Web trafiğini elle girilen proxy adresinden yönlendirir", tw: "透過手動指定的 Proxy 位址路由網頁流量", ko: "웹 트래픽을 수동 프록시 주소로 전달합니다", uk: "Спрямовує вебтрафік через указану адресу проксі", pl: "Kieruje ruch sieciowy przez ręcznie podany adres proxy")));
    rows.push(Row::Cycle(t!("Адрес прокси-сервера", "Proxy address", ar: "عنوان الوكيل", ja: "プロキシ アドレス", pt: "Endereço do proxy", zh: "代理地址", es: "Dirección del proxy", de: "Proxyadresse", fr: "Adresse du proxy", tr: "Proxy adresi", tw: "Proxy 位址", uk: "Адреса проксі-сервера", pl: "Adres proxy").into(), ext::proxy_text, Op::Proxy));
    rows.push(hinted(Row::Cycle(t!("Скрипт настройки (PAC)", "Setup script (PAC)", ar: "برنامج الإعداد النصي (PAC)", ja: "セットアップ スクリプト (PAC)", pt: "Script de configuração (PAC)", zh: "设置脚本 (PAC)", es: "Script de configuración (PAC)", de: "Konfigurationsskript (PAC)", fr: "Script de configuration (PAC)", tr: "Kurulum betiği (PAC)", tw: "設定指令碼 (PAC)", uk: "Скрипт налаштування (PAC)", pl: "Skrypt konfiguracji (PAC)").into(), ext::pac_text, Op::Pac), t!("URL скрипта, который автоматически выбирает прокси для каждого сайта", "URL of a script that chooses a proxy per site automatically", ar: "رابط نص برمجي يختار الوكيل تلقائياً لكل موقع", ja: "サイトごとにプロキシを自動で選ぶスクリプトの URL", pt: "URL de um script que escolhe um proxy por site automaticamente", zh: "按网站自动选择代理的脚本网址", cs: "URL skriptu, který automaticky vybere proxy pro každý web", es: "URL de un script que elige un proxy por sitio automáticamente", de: "URL eines Skripts, das je Website automatisch einen Proxy wählt", fr: "URL d’un script qui choisit automatiquement un proxy par site", tr: "Her site için proxy'yi otomatik seçen betik URL'si", tw: "依網站自動選擇 Proxy 的指令碼網址", ko: "사이트마다 프록시를 자동으로 선택하는 스크립트 URL", uk: "URL скрипта, який автоматично вибирає проксі для кожного сайту", pl: "Adres URL skryptu automatycznie dobierającego proxy dla stron")));
    rows
}

pub(crate) fn hinted(row: Row, hint: &str) -> Row { Row::Hint(Box::new(row), hint.into()) }

pub(crate) fn toggle_row(label: &str, key: &'static str, name: &'static str, on_when: u32, default: u32) -> Row {
    Row::Toggle { label: label.into(), key, name, on_when, default }
}

pub(crate) fn display_rows() -> Vec<Row> {
    bright::probe_light_sensor(ping);
    // One read of the layout per refresh: each read enumerates every display device and its current mode.
    display_rows_for(display::layout().len(), bright::has_light_sensor())
}

/// The Display page for `monitors` attached displays and `sensor` ambient light sensor presence.
pub(super) fn display_rows_for(monitors: usize, sensor: Option<bool>) -> Vec<Row> {
    let head = |s: &str| Row::Header(s.into());
    let multi = monitors > 1;
    let mut rows = vec![head(t!("Дисплеи", "Displays", ar: "الشاشات", ja: "ディスプレイ", pt: "Telas", zh: "显示器", es: "Pantallas", de: "Bildschirme", fr: "Écrans", tr: "Ekranlar", tw: "顯示器", ko: "디스플레이", uk: "Дисплеї", pl: "Ekrany"))];
    if multi {
        rows.extend((0..4).map(Row::Arrange));
    }
    rows.extend([
        Row::Cycle(t!("Дисплей", "Display", ar: "العرض", ja: "ディスプレイ", pt: "Tela", zh: "显示器", es: "Pantalla", de: "Bildschirm", fr: "Écran", tr: "Ekran", tw: "顯示器", ko: "디스플레이", uk: "Дисплей", pl: "Ekran").into(), monitor_text, Op::Monitor),
        Row::Cycle(t!("Несколько экранов", "Multiple displays", ar: "شاشات متعددة", ja: "複数のディスプレイ", pt: "Várias telas", zh: "多显示器", es: "Varias pantallas", de: "Mehrere Bildschirme", fr: "Écrans multiples", tr: "Birden çok ekran", tw: "多個顯示器", ko: "다중 디스플레이", uk: "Кілька екранів", pl: "Wiele ekranów").into(), topo_text, Op::Topology),
        Row::Cycle(t!("Основной дисплей", "Main display", ar: "الشاشة الرئيسية", ja: "メイン ディスプレイ", pt: "Tela principal", zh: "主显示器", es: "Pantalla principal", de: "Hauptbildschirm", fr: "Écran principal", tr: "Ana ekran", tw: "主顯示器", ko: "기본 디스플레이", uk: "Основний дисплей", pl: "Ekran główny").into(), primary_text, Op::Primary),
        head(t!("Выбранный дисплей", "Selected display", ar: "الشاشة المحددة", ja: "選択したディスプレイ", pt: "Tela selecionada", zh: "所选显示器", es: "Pantalla seleccionada", de: "Ausgewählter Bildschirm", fr: "Écran sélectionné", tr: "Seçili ekran", tw: "選取的顯示器", ko: "선택한 디스플레이", uk: "Вибраний дисплей", pl: "Wybrany ekran")),
        Row::Cycle(t!("Разрешение", "Resolution", ar: "الدقة", ja: "解像度", pt: "Resolução", zh: "分辨率", es: "Resolución", de: "Auflösung", fr: "Résolution", tr: "Çözünürlük", tw: "解析度", ko: "해상도", uk: "Роздільна здатність", pl: "Rozdzielczość").into(), res_text, Op::Res),
        hinted(Row::Cycle(t!("Частота обновления", "Refresh rate", ar: "معدل التحديث", ja: "リフレッシュ レート", pt: "Taxa de atualização", zh: "刷新率", es: "Frecuencia de actualización", de: "Bildwiederholrate", fr: "Fréquence de rafraîchissement", tr: "Yenileme hızı", tw: "重新整理率", ko: "새로 고침 빈도", uk: "Частота оновлення", pl: "Częstotliwość odświeżania").into(), hz_text, Op::Hz), t!("Более высокая частота Гц делает движение плавнее, но расходует больше заряда", "Higher Hz makes motion smoother but uses more battery", ar: "التردد الأعلى يجعل الحركة أسلس لكنه يستهلك طاقة أكبر", ja: "Hz が高いほど動きが滑らかになりますがバッテリー消費が増えます", pt: "Mais Hz deixa o movimento mais fluido, mas consome mais bateria", zh: "更高的刷新率画面更流畅，但会消耗更多电量", cs: "Vyšší Hz zajišťují plynulejší pohyb, ale spotřebují více baterie", es: "Más Hz hacen el movimiento más fluido, pero consumen más batería", de: "Höhere Hz sorgen für flüssigere Bewegungen, verbrauchen aber mehr Akku", fr: "Une fréquence en Hz plus élevée rend l’image plus fluide mais consomme plus", tr: "Daha yüksek Hz hareketi akıcılaştırır ancak daha fazla pil harcar", tw: "較高的重新整理率讓畫面更流暢，但會消耗更多電力", ko: "Hz가 높을수록 화면이 부드럽지만 배터리를 더 사용합니다", uk: "Вища частота Гц робить рух плавнішим, але витрачає більше заряду", pl: "Wyższa częstotliwość Hz zapewnia płynniejszy obraz, ale zużywa więcej baterii")),
        Row::Cycle(t!("Масштаб", "Scale", ar: "المقياس", ja: "拡大縮小", pt: "Escala", zh: "缩放", es: "Escala", de: "Skalierung", fr: "Échelle", tr: "Ölçek", tw: "縮放比例", ko: "배율", uk: "Масштаб", pl: "Skala").into(), scale_text, Op::Scale),
        Row::Cycle(t!("Ориентация", "Orientation", ar: "الاتجاه", ja: "向き", pt: "Orientação", zh: "方向", es: "Orientación", de: "Ausrichtung", tr: "Yön", tw: "顯示方向", ko: "화면 방향", uk: "Орієнтація", fr: "Orientation", de: "Ausrichtung", tr: "Yönlendirme", pl: "Orientacja").into(), orient_text, Op::Orient),
        hinted(Row::Switch(t!("HDR", "HDR", ar: "HDR", ja: "HDR", pt: "HDR", zh: "HDR", es: "HDR", tw: "HDR", uk: "HDR", fr: "HDR", de: "HDR", tr: "HDR", pl: "HDR").into(), hdr_on, Op::Hdr), t!("Расширенный диапазон яркости и цвета на поддерживаемых экранах", "Wider brightness and color range on supported displays", ar: "نطاق أوسع للسطوع والألوان على الشاشات المدعومة", ja: "対応ディスプレイでより広い輝度と色域を表示します", pt: "Maior alcance de brilho e cores em telas compatíveis", zh: "在支持的显示器上提供更广的亮度和色彩范围", cs: "Širší rozsah jasu a barev na podporovaných monitorech", es: "Mayor rango de brillo y color en pantallas compatibles", de: "Größerer Helligkeits- und Farbumfang auf unterstützten Bildschirmen", fr: "Plage de luminosité et de couleurs étendue sur les écrans compatibles", tr: "Desteklenen ekranlarda daha geniş parlaklık ve renk aralığı", tw: "在支援的顯示器上呈現更廣的亮度與色彩範圍", ko: "지원되는 디스플레이에서 더 넓은 밝기와 색 영역을 표시합니다", uk: "Ширший діапазон яскравості й кольорів на підтримуваних екранах", pl: "Szerszy zakres jasności i kolorów na obsługiwanych ekranach")),
    ]);
    if bright::level().is_some() {
        rows.push(Row::Slider(brightness_text().into(), Dial::Bright, None));
    }
    let adaptive = Row::Switch(t!("Адаптивная яркость", "Adaptive brightness", ar: "السطوع التكيفي", ja: "自動輝度調整", pt: "Brilho adaptável", zh: "自适应亮度", cs: "Adaptivní jas", es: "Brillo adaptable", de: "Adaptive Helligkeit", fr: "Luminosité adaptative", tr: "Uyarlanabilir parlaklık", tw: "自動調整亮度", ko: "자동 밝기 조절", uk: "Адаптивна яскравість", pl: "Jasność adaptacyjna").into(), adaptive_brightness_on, Op::AdaptiveBrightness);
    let adaptive_hint = if sensor == Some(false) { t!("Датчик освещённости не найден", "No ambient light sensor detected", ar: "لم يتم العثور على مستشعر الإضاءة المحيطة", ja: "環境光センサーが検出されません", pt: "Nenhum sensor de luz ambiente detectado", zh: "未检测到环境光传感器", cs: "Nebyl nalezen senzor okolního světla", es: "No se detectó ningún sensor de luz ambiental", de: "Kein Umgebungslichtsensor erkannt", fr: "Aucun capteur de lumière ambiante détecté", tr: "Ortam ışığı sensörü algılanmadı", tw: "未偵測到環境光感應器", ko: "주변광 센서가 감지되지 않음", uk: "Датчик освітленості не знайдено", pl: "Nie wykryto czujnika światła otoczenia") } else { t!("Автоматически подстраивает яркость экрана под освещение вокруг", "Adjusts screen brightness automatically from ambient light", ar: "يضبط سطوع الشاشة تلقائياً حسب الإضاءة المحيطة", ja: "周囲の明るさに合わせて画面の輝度を自動調整します", pt: "Ajusta o brilho da tela automaticamente conforme a luz ambiente", zh: "根据环境光线自动调节屏幕亮度", cs: "Automaticky upravuje jas obrazovky podle okolního světla", es: "Ajusta el brillo de la pantalla automáticamente según la luz ambiental", de: "Passt die Bildschirmhelligkeit automatisch an das Umgebungslicht an", fr: "Adapte automatiquement la luminosité de l’écran à la lumière ambiante", tr: "Ekran parlaklığını ortam ışığına göre otomatik ayarlar", tw: "依據環境光線自動調整螢幕亮度", ko: "주변 빛에 따라 화면 밝기를 자동으로 조절합니다", uk: "Автоматично підлаштовує яскравість екрана під освітлення навколо", pl: "Automatycznie dopasowuje jasność ekranu do światła otoczenia") };
    rows.push(hinted(adaptive, adaptive_hint));
    // the topbar's bar on a second display, or none there; the main display always keeps its own
    if multi && topbar_installed() {
        rows.push(Row::Switch(t!("Панель задач на этом дисплее", "Taskbar on this display", ar: "شريط المهام على هذه الشاشة", ja: "このディスプレイにタスクバーを表示", pt: "Barra de tarefas nesta tela", zh: "在此显示器上显示任务栏", es: "Barra de tareas en esta pantalla", de: "Taskleiste auf diesem Bildschirm", fr: "Barre des tâches sur cet écran", tr: "Bu ekranda görev çubuğu", tw: "在此顯示器上顯示工作列", ko: "이 디스플레이에 작업 표시줄 표시", uk: "Панель завдань на цьому дисплеї", pl: "Pasek zadań na tym ekranie").into(), bar_here_on, Op::BarHere));
    }
    rows.extend([
        head(t!("Цвет", "Colour", ar: "اللون", ja: "色", pt: "Cor", zh: "颜色", es: "Color", de: "Farbe", fr: "Couleur", tr: "Renk", tw: "色彩", ko: "색상", uk: "Колір", pl: "Kolor")),
        hinted(Row::Switch(t!("Ночной свет", "Night light", cs: "Noční osvětlení", ar: "الإضاءة الليلية", ja: "夜間モード", pt: "Luz noturna", zh: "夜间模式", es: "Luz nocturna", de: "Nachtlicht", fr: "Éclairage nocturne", tr: "Gece ışığı", tw: "夜間光線", ko: "야간 모드", uk: "Нічне світло", pl: "Tryb nocny").into(), ext::night_on, Op::Night), t!("Делает цвета теплее, снижая синий свет вечером", "Uses warmer colors to reduce blue light at night", ar: "يستخدم ألواناً أدفأ لتقليل الضوء الأزرق ليلاً", ja: "暖色にして夜間のブルーライトを抑えます", pt: "Usa cores mais quentes para reduzir a luz azul à noite", zh: "使用更暖的色调以减少夜间蓝光", cs: "Používá teplejší barvy pro omezení modrého světla v noci", es: "Usa colores más cálidos para reducir la luz azul por la noche", de: "Nutzt wärmere Farben, um blaues Licht nachts zu reduzieren", fr: "Utilise des couleurs plus chaudes pour réduire la lumière bleue la nuit", tr: "Gece mavi ışığı azaltmak için daha sıcak renkler kullanır", tw: "使用較暖的色調以減少夜間藍光", ko: "밤에 블루라이트를 줄이기 위해 따뜻한 색상을 사용합니다", uk: "Робить кольори теплішими, зменшуючи синє світло вночі", pl: "Używa cieplejszych kolorów, aby ograniczyć niebieskie światło w nocy")),
        night_strength_row(),
    ]);
    if winrust_common::night_light::winrust_schedule() {
        rows.push(Row::Cycle(t!("Расписание ночного света", "Night light schedule", ar: "جدولة الإضاءة الليلية", ja: "夜間モードのスケジュール", pt: "Horário da luz noturna", zh: "夜间模式定时", cs: "Plán nočního světla", es: "Programación de la luz nocturna", de: "Nachtlicht-Zeitplan", fr: "Programmation de l’éclairage nocturne", tr: "Gece ışığı zamanlaması", tw: "夜間光線排程", ko: "야간 모드 일정", uk: "Розклад нічного світла", pl: "Harmonogram trybu nocnego").into(), ext::schedule_text, Op::NightSchedule));
    }
    rows
}

fn night_strength_row() -> Row {
    Row::Slider(t!("Интенсивность", "Strength", ar: "الشدة", ja: "強さ", pt: "Intensidade", zh: "强度", cs: "Intenzita", es: "Intensidad", de: "Stärke", fr: "Intensité", tr: "Yoğunluk", tw: "強度", ko: "강도", uk: "Інтенсивність", pl: "Intensywność").into(), Dial::Night, None)
}

pub(crate) fn sound_rows() -> Vec<Row> {
    let head = |s: &str| Row::Header(s.into());
    let mut rows = vec![
        head(t!("Вывод", "Output", ar: "الإخراج", ja: "出力", pt: "Saída", zh: "输出", es: "Salida", de: "Ausgabe", fr: "Sortie", tr: "Çıkış", tw: "輸出", ko: "출력", uk: "Вивід", pl: "Wyjście")),
        Row::Cycle(t!("Устройство вывода", "Output device", ar: "جهاز الإخراج", ja: "出力デバイス", pt: "Dispositivo de saída", zh: "输出设备", es: "Dispositivo de salida", de: "Ausgabegerät", fr: "Périphérique de sortie", tr: "Çıkış aygıtı", tw: "輸出裝置", ko: "출력 장치", uk: "Пристрій виводу", pl: "Urządzenie wyjściowe").into(), out_dev_text, Op::OutDev),
        Row::Slider(t!("Громкость", "Volume", ar: "مستوى الصوت", ja: "音量", pt: "Volume", zh: "音量", es: "Volumen", de: "Lautstärke", tr: "Ses düzeyi", tw: "音量", ko: "볼륨", uk: "Гучність", fr: "Volume", de: "Lautstärke", tr: "Ses", pl: "Głośność").into(), Dial::Sound(audio::Src::Out), None),
        Row::Switch(t!("Без звука", "Mute", ar: "كتم الصوت", ja: "ミュート", pt: "Silenciar", zh: "静音", es: "Silenciar", de: "Stumm", fr: "Muet", tr: "Sessize al", tw: "靜音", ko: "음소거", uk: "Вимкнути звук", pl: "Wycisz").into(), sound_muted, Op::Mute),
        head(t!("Ввод", "Input", ar: "الإدخال", ja: "入力", pt: "Entrada", zh: "输入", es: "Entrada", de: "Eingabe", fr: "Entrée", tr: "Giriş", tw: "輸入", ko: "입력", uk: "Введення", pl: "Wejście")),
        Row::Cycle(t!("Устройство ввода", "Input device", ar: "جهاز الإدخال", ja: "入力デバイス", pt: "Dispositivo de entrada", zh: "输入设备", es: "Dispositivo de entrada", de: "Eingabegerät", fr: "Périphérique d’entrée", tr: "Giriş aygıtı", tw: "輸入裝置", ko: "입력 장치", uk: "Пристрій вводу", pl: "Urządzenie wejściowe").into(), in_dev_text, Op::InDev),
        Row::Slider(t!("Микрофон", "Microphone", ar: "الميكروفون", ja: "マイク", pt: "Microfone", zh: "麦克风", es: "Micrófono", de: "Mikrofon", tr: "Mikrofon", tw: "麥克風", ko: "마이크", uk: "Мікрофон", fr: "Microphone", de: "Mikrofon", tr: "Mikrofon", pl: "Mikrofon").into(), Dial::Sound(audio::Src::Mic), None),
        Row::Switch(t!("Микрофон выключен", "Microphone muted", ar: "الميكروفون مكتوم", ja: "マイクをミュート中", pt: "Microfone silenciado", zh: "麦克风已静音", es: "Micrófono silenciado", de: "Mikrofon stummgeschaltet", fr: "Microphone coupé", tr: "Mikrofon sessizde", tw: "麥克風已靜音", ko: "마이크 음소거", uk: "Мікрофон вимкнено", pl: "Mikrofon wyciszony").into(), mic_muted, Op::MicMute),
        head(t!("Громкость приложений", "Volume per app", ar: "مستوى الصوت لكل تطبيق", ja: "アプリごとの音量", pt: "Volume por app", zh: "应用音量", es: "Volumen por aplicación", de: "Lautstärke pro App", fr: "Volume par application", tr: "Uygulama başına ses düzeyi", tw: "應用程式音量", ko: "앱별 볼륨", uk: "Гучність програм", pl: "Głośność aplikacji")),
    ];
    audio::forget(); // read again: the timer asks before anything marked the values stale
    let apps = audio::apps();
    if apps.is_empty() {
        rows.push(Row::Info(t!("Приложения со звуком", "Apps with sound", ar: "التطبيقات ذات الصوت", ja: "音を出しているアプリ", pt: "Apps com som", zh: "正在发声的应用", es: "Aplicaciones con sonido", de: "Apps mit Ton", fr: "Applications avec du son", tr: "Ses kullanan uygulamalar", tw: "正在播放音效的應用程式", uk: "Програми зі звуком", pl: "Aplikacje odtwarzające dźwięk").into(), t!("сейчас нет", "none right now", ar: "لا شيء الآن", ja: "現在なし", pt: "nenhum no momento", zh: "当前没有", es: "ninguna por ahora", de: "derzeit keine", fr: "aucune pour le moment", tr: "şu anda yok", tw: "目前無項目", uk: "зараз немає", pl: "teraz brak").into()));
    }
    for (pid, name, path) in apps {
        rows.push(Row::Slider(name, Dial::Sound(audio::Src::App(pid)), path.map(|p| (p, 0))));
        if audio::app_out::offered(pid) {
            rows.push(Row::Cycle(t!("Устройство вывода", "Output device", ja: "出力デバイス", pt: "Dispositivo de saída", zh: "输出设备", es: "Dispositivo de salida", de: "Ausgabegerät", fr: "Périphérique de sortie", tr: "Çıkış aygıtı", tw: "輸出裝置", ko: "출력 장치", uk: "Пристрій виводу", ar: "جهاز الإخراج", pl: "Urządzenie wyjściowe").into(), String::new, Op::AppOut(pid)));
        }
    }
    push_advanced_sound_rows(&mut rows);
    rows
}

fn push_advanced_sound_rows(rows: &mut Vec<Row>) {
    rows.extend([
        Row::Header(t!("Дополнительно", "Advanced", ar: "متقدم", ja: "詳細設定", pt: "Avançado", zh: "高级", cs: "Pokročilé", es: "Avanzado", de: "Erweitert", fr: "Avancé", tr: "Gelişmiş", tw: "進階", ko: "고급", uk: "Додатково", pl: "Zaawansowane").into()),
        hinted(Row::Item(t!("Дополнительные параметры звука…", "More sound settings…", ar: "المزيد من إعدادات الصوت…", ja: "サウンドの詳細設定…", pt: "Mais configurações de som…", zh: "更多声音设置…", cs: "Další nastavení zvuku…", es: "Más opciones de configuración de sonido…", de: "Weitere Soundeinstellungen …", fr: "Autres paramètres audio…", tr: "Diğer ses ayarları…", tw: "更多音效設定…", ko: "기타 소리 설정…", uk: "Додаткові параметри звуку…", pl: "Więcej ustawień dźwięku…").into(), "mmsys.cpl".into(), Cmd::ControlApplet("mmsys.cpl")), t!("Классическая панель «Звук»: свойства устройств, форматы и улучшения", "Classic Sound panel: device properties, formats and enhancements", ar: "لوحة الصوت الكلاسيكية: خصائص الأجهزة والتنسيقات والتحسينات", ja: "従来のサウンド設定: デバイスのプロパティ、形式、拡張機能", pt: "Painel clássico de Som: propriedades, formatos e aprimoramentos", zh: "经典声音面板：设备属性、采样格式和音效增强", cs: "Klasický panel Zvuk: vlastnosti zařízení, formáty a vylepšení", es: "Panel clásico de Sonido: propiedades, formatos y mejoras", de: "Klassisches Sound-Fenster: Geräteeigenschaften, Formate und Verbesserungen", fr: "Panneau Son classique : propriétés des périphériques, formats et améliorations", tr: "Klasik Ses paneli: aygıt özellikleri, biçimler ve geliştirmeler", tw: "傳統音效控制台：裝置內容、格式與音訊增強", ko: "기존 소리 제어판: 장치 속성, 형식 및 오디오 향상 기능", uk: "Класична панель «Звук»: властивості пристроїв, формати й покращення", pl: "Klasyczny panel Dźwięk: właściwości urządzeń, formaty i ulepszenia")),
        hinted(Row::Item(t!("Параметры звука Windows…", "Windows sound settings…", ar: "إعدادات الصوت في Windows…", ja: "Windows のサウンド設定…", pt: "Configurações de som do Windows…", zh: "Windows 声音设置…", cs: "Nastavení zvuku Windows…", es: "Configuración de sonido de Windows…", de: "Windows-Soundeinstellungen …", fr: "Paramètres audio de Windows…", tr: "Windows ses ayarları…", tw: "Windows 音效設定…", ko: "Windows 소리 설정…", uk: "Параметри звуку Windows…", pl: "Ustawienia dźwięku Windows…").into(), String::new(), Cmd::NativeSettings(winrust_common::settings::native_uri("sound"))), t!("Системная страница звука: пространственный звук, диагностика и микшер", "System Sound page: spatial sound, troubleshooting and mixer", ar: "صفحة صوت النظام: الصوت المكاني واستكشاف الأخطاء والمازج", ja: "システム サウンド画面: 立体音響、トラブルシューティング、ミキサー", pt: "Página de Som do sistema: áudio espacial, solução de problemas e mixer", zh: "系统声音页面：空间音效、疑难解答和音量合成器", cs: "Systémová stránka Zvuk: prostorový zvuk, řešení potíží a směšovač", es: "Página de Sonido del sistema: audio espacial, diagnóstico y mezclador", de: "Systemseite Sound: Raumklang, Problembehandlung und Mixer", fr: "Page Son système : son spatial, dépannage et mélangeur", tr: "Sistem Ses sayfası: uzamsal ses, sorun giderme ve karıştırıcı", tw: "系統音效頁面：空間音效、疑難排解與音量混音程式", ko: "시스템 소리 페이지: 공간 음향, 문제 해결 및 볼륨 믹서", uk: "Системна сторінка звуку: просторовий звук, діагностика та мікшер", pl: "Systemowa strona Dźwięk: dźwięk przestrzenny, diagnostyka i mikser")),
    ]);
}

pub(crate) fn power_rows() -> Vec<Row> {
    let head = |s: &str| Row::Header(s.into());
    [
        vec![
            head(t!("Питание", "Power", ar: "الطاقة", ja: "電源", pt: "Energia", zh: "电源", es: "Energía", de: "Energie", fr: "Alimentation", tr: "Güç", tw: "電源", ko: "전원", uk: "Живлення", pl: "Zasilanie")),
            Row::Cycle(t!("Батарея", "Battery", ar: "البطارية", ja: "バッテリー", pt: "Bateria", zh: "电池", es: "Batería", de: "Akku", fr: "Batterie", tr: "Pil", tw: "電池", ko: "배터리", uk: "Батарея", pl: "Bateria").into(), power::battery_text, Op::Nop),
            hinted(Row::Cycle(t!("Схема питания", "Power plan", ar: "خطة الطاقة", ja: "電源プラン", pt: "Plano de energia", zh: "电源计划", es: "Plan de energía", de: "Energiesparplan", fr: "Mode de gestion de l’alimentation", tr: "Güç planı", tw: "電源計畫", ko: "전원 관리 옵션", uk: "Схема живлення", pl: "Plan zasilania").into(), power::plan_text, Op::Plan), t!("Классический профиль Windows для сна и лимитов энергопотребления", "Classic Windows profile controlling sleep and hardware power limits", ar: "ملف تعريف Windows الكلاسيكي للتحكم في السكون وحدود طاقة العتاد", ja: "スリープやハードウェアの電力制限を管理する従来のプロファイル", pt: "Perfil clássico do Windows para suspensão e limites de energia do hardware", zh: "控制睡眠和硬件功耗限制的经典 Windows 配置", cs: "Klasický profil Windows řídící spánek a limity napájení hardwaru", es: "Perfil clásico de Windows que controla la suspensión y los límites de energía", de: "Klassisches Windows-Profil für Energiesparmodus und Hardware-Leistungslimits", fr: "Profil Windows classique gérant la veille et les limites d’énergie", tr: "Uyku ve donanım güç sınırlarını yöneten klasik Windows profili", tw: "控制睡眠與硬體耗電限制的傳統 Windows 設定檔", ko: "절전 및 하드웨어 전력 제한을 제어하는 기존 Windows 프로필", uk: "Класичний профіль Windows для сну й обмежень живлення обладнання", pl: "Klasyczny profil Windows zarządzający uśpieniem i limitami zasilania")),
            hinted(Row::Cycle(t!("Режим питания", "Power mode", ar: "وضع الطاقة", ja: "電源モード", pt: "Modo de energia", zh: "电源模式", cs: "Režim napájení", es: "Modo de energía", de: "Energiemodus", fr: "Mode d’alimentation", tr: "Güç modu", tw: "電源模式", ko: "전원 모드", uk: "Режим живлення", pl: "Tryb zasilania").into(), power_mode::text, if power_mode::choosable() { Op::PowerMode } else { Op::Nop }), t!("Баланс производительности и времени от батареи внутри текущей схемы", "Balances performance and battery life on the active plan", ar: "يوازن بين الأداء وعمر البطارية ضمن الخطة النشطة", ja: "現在のプラン内でパフォーマンスとバッテリー持ちを調整します", pt: "Equilibra desempenho e duração da bateria no plano ativo", zh: "在当前电源计划下平衡性能与续航", cs: "Vyvažuje výkon a výdrž baterie v rámci aktivního plánu", es: "Equilibra el rendimiento y la duración de la batería en el plan activo", de: "Wägt Leistung und Akkulaufzeit im aktiven Plan ab", fr: "Équilibre les performances et l’autonomie dans le mode actif", tr: "Etkin planda performans ve pil ömrünü dengeler", tw: "在目前電源計畫下平衡效能與電池續航力", ko: "활성 전원 관리 옵션에서 성능과 배터리 수명의 균형을 맞춥니다", uk: "Балансує продуктивність і час роботи від батареї в активній схемі", pl: "Równoważy wydajność i czas pracy na baterii w aktywnym planie")),
            Row::Cycle(t!("Отключать экран через", "Turn screen off after", ar: "إيقاف تشغيل الشاشة بعد", ja: "ディスプレイの電源を切るまでの時間", pt: "Desligar a tela após", zh: "在此时间后关闭屏幕", es: "Apagar la pantalla después de", de: "Bildschirm ausschalten nach", fr: "Éteindre l’écran après", tr: "Ekranı şu süre sonra kapat", tw: "關閉螢幕時間", ko: "화면 끄기", uk: "Вимикати екран через", pl: "Wyłącz ekran po").into(), screen_text, Op::Screen),
            Row::Cycle(t!("Переходить в сон через", "Sleep after", ar: "السكون بعد", ja: "スリープするまでの時間", pt: "Suspender após", zh: "在此时间后进入睡眠", es: "Suspender después de", de: "Energiesparmodus nach", fr: "Mise en veille après", tr: "Şu süre sonra uykuya geç", tw: "進入睡眠時間", ko: "절전 모드 전환", uk: "Переходити в сон через", pl: "Uśpij po").into(), sleep_text, Op::Sleep),
        ],
        power::saver_at().map_or_else(Vec::new, |_| vec![
            Row::Cycle(t!("Включать экономию энергии при заряде", "Turn energy saver on at battery level", ar: "تشغيل موفّر الطاقة عند مستوى بطارية", ja: "省エネを自動的にオンにするバッテリー残量", pt: "Ativar a economia de energia com a bateria em", cs: "Zapnout spořič energie při úrovni baterie", es: "Activar el modo ahorro con la batería al", de: "Energiesparmodus einschalten bei Akkustand", tr: "Enerji tasarrufunu şu pil düzeyinde aç", tw: "電量低於此值時開啟省電模式", ko: "에너지 절약 모드를 켤 배터리 수준", zh: "电量低于此值时开启节能模式", fr: "Activer l’économiseur d’énergie à partir de", uk: "Вмикати енергозбереження за рівня заряду", pl: "Włącz oszczędzanie energii przy poziomie baterii").into(), power::saver_text, Op::SaverAt),
        ]),
        power::lid_actions().map_or_else(Vec::new, |actions| vec![
            Row::Cycle(t!("Действие при закрытии крышки (от батареи)", "Lid close action (on battery)", ar: "إجراء إغلاق الغطاء (على البطارية)", ja: "カバーを閉じたときの動作（バッテリー使用時）", pt: "Ação ao fechar a tampa (na bateria)", cs: "Akce při zavření víka (na baterii)", es: "Acción al cerrar la tapa (con batería)", de: "Aktion beim Zuklappen (Akkubetrieb)", tr: "Kapak kapatma eylemi (pilde)", tw: "闔上蓋子時的動作（使用電池）", ko: "덮개를 닫을 때 수행할 작업(배터리 사용)", zh: "合上盖子时的操作（使用电池）", fr: "Action à la fermeture du capot (sur batterie)", uk: "Дія під час закриття кришки (від батареї)", pl: "Działanie po zamknięciu pokrywy (bateria)").into(), || power::lid_text(true), Op::Lid { battery: true, actions }),
            Row::Cycle(t!("Действие при закрытии крышки (от сети)", "Lid close action (plugged in)", ar: "إجراء إغلاق الغطاء (عند التوصيل بالكهرباء)", ja: "カバーを閉じたときの動作（電源接続時）", pt: "Ação ao fechar a tampa (na tomada)", cs: "Akce při zavření víka (při napájení ze sítě)", es: "Acción al cerrar la tapa (con corriente)", de: "Aktion beim Zuklappen (Netzbetrieb)", tr: "Kapak kapatma eylemi (prize takılı)", tw: "闔上蓋子時的動作（接通電源）", ko: "덮개를 닫을 때 수행할 작업(전원 연결)", zh: "合上盖子时的操作（接通电源）", fr: "Action à la fermeture du capot (sur secteur)", uk: "Дія під час закриття кришки (від мережі)", pl: "Działanie po zamknięciu pokrywy (zasilacz)").into(), || power::lid_text(false), Op::Lid { battery: false, actions }),
        ]),
        vec![
            head(t!("Хранилище", "Storage", ar: "التخزين", ja: "ストレージ", pt: "Armazenamento", zh: "存储", es: "Almacenamiento", de: "Speicher", fr: "Stockage", tr: "Depolama", tw: "儲存空間", uk: "Сховище", pl: "Pamięć masowa")),
            hinted(toggle_row(t!("Контроль памяти (автоочистка)", "Storage Sense (auto cleanup)", ar: "مستشعر التخزين (التنظيف التلقائي)", ja: "ストレージ センサー (自動クリーンアップ)", pt: "Sensor de Armazenamento (limpeza automática)", zh: "存储感知（自动清理）", es: "Sensor de almacenamiento (limpieza automática)", de: "Speicheroptimierung (automatische Bereinigung)", fr: "Storage Sense (nettoyage automatique)", tr: "Akıllı Depolama (otomatik temizlik)", tw: "儲存空間感知器（自動清理）", uk: "Контроль пам'яті (автоочищення)", pl: "Czujnik pamięci (automatyczne czyszczenie)"), STORAGE_SENSE, "01", 1, 0), t!("Автоматически удаляет временные файлы и старые элементы из корзины", "Automatically deletes temporary files and old Recycle Bin items", ar: "يحذف الملفات المؤقتة وعناصر سلة المحذوفات القديمة تلقائياً", ja: "一時ファイルや古いごみ箱の項目を自動的に削除します", pt: "Exclui automaticamente arquivos temporários e itens antigos da Lixeira", zh: "自动删除临时文件和回收站中的旧项目", cs: "Automaticky maže dočasné soubory a staré položky v Koši", es: "Elimina automáticamente archivos temporales y elementos antiguos de la papelera", de: "Löscht automatisch temporäre Dateien und alte Papierkorb-Elemente", fr: "Supprime automatiquement les fichiers temporaires et anciens éléments de la corbeille", tr: "Geçici dosyaları ve eski Geri Dönüşüm Kutusu öğelerini otomatik siler", tw: "自動刪除暫存檔案與資源回收筒中的舊項目", ko: "임시 파일과 오래된 휴지통 항목을 자동으로 삭제합니다", uk: "Автоматично видаляє тимчасові файли та старі елементи з кошика", pl: "Automatycznie usuwa pliki tymczasowe i stare elementy z Kosza")),
        ],
        power::drives()
            .into_iter()
            .map(|(l, free, total)| {
                // "Drive C: · Samsung SSD 990 PRO 2TB · SSD": the disk's model and type when Windows reports them
                let drive = drive_name(l);
                let label = match disk::text(l, total) {
                    Some(d) => format!("{drive} · {d}"),
                    None => drive,
                };
                Row::Info(label, tf!("{} свободно из {}", "{} free of {}", ar: "{} حرة من {}", ja: "{} 空き / {}", pt: "{} livres de {}", zh: "{} 可用，共 {}", es: "{} libres de {}", de: "{} frei von {}", fr: "{} libres sur {}", tr: "{} boş / {} toplam", tw: "可用 {}，共 {}", uk: "{} вільно з {}", pl: "{} wolne z {}", power::size(free), power::size(total)))
            })
            .collect(),
        vec![
            head(t!("Очистка диска", "Disk cleanup", ar: "تنظيف القرص", ja: "ディスク クリーンアップ", pt: "Limpeza de disco", zh: "磁盘清理", es: "Limpieza de disco", de: "Datenträgerbereinigung", fr: "Nettoyage de disque", tr: "Disk temizleme", tw: "磁碟清理", uk: "Очищення диска", pl: "Oczyszczanie dysku")),
            Row::Item(t!("Временные файлы (старше суток)", "Temporary files (older than a day)", ar: "الملفات المؤقتة (الأقدم من يوم)", ja: "一時ファイル (1 日以上前)", pt: "Arquivos temporários (com mais de um dia)", zh: "临时文件（超过一天）", es: "Archivos temporales (de más de un día)", de: "Temporäre Dateien (älter als ein Tag)", fr: "Fichiers temporaires (de plus d’un jour)", tr: "Geçici dosyalar (bir günden eski)", tw: "暫存檔案（超過一天）", uk: "Тимчасові файли (старші за добу)", pl: "Pliki tymczasowe (starsze niż dzień)").into(), ext::temp_text(), Cmd::CleanTemp),
            Row::Item(t!("Корзина", "Recycle Bin", ar: "سلة المحذوفات", ja: "ごみ箱", pt: "Lixeira", zh: "回收站", es: "Papelera de reciclaje", de: "Papierkorb", fr: "Corbeille", tr: "Geri Dönüşüm Kutusu", tw: "資源回收筒", ko: "휴지통", uk: "Кошик", pl: "Kosz").into(), ext::bin_text(), Cmd::EmptyBin),
        ],
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// What a row says while something runs for its device.
fn doing_text(what: bt::Doing) -> &'static str {
    match what {
        bt::Doing::Pairing => t!("Сопряжение…", "Pairing…", ar: "جارٍ الاقتران…", ja: "ペアリング中…", pt: "Pareando…", zh: "正在配对…", cs: "Párování…", es: "Emparejando…", de: "Koppeln …", fr: "Association…", tr: "Eşleştiriliyor…", tw: "正在配對…", ko: "페어링 중…", uk: "Сполучення…", pl: "Parowanie…"),
        bt::Doing::Connecting => t!("Подключение…", "Connecting…", ar: "جارٍ الاتصال…", ja: "接続中…", pt: "Conectando…", zh: "正在连接…", cs: "Připojování…", es: "Conectando…", de: "Verbindung wird hergestellt …", fr: "Connexion…", tr: "Bağlanıyor…", tw: "正在連線…", ko: "연결 중…", uk: "Підключення…", pl: "Łączenie…"),
        bt::Doing::Disconnecting => t!("Отключение…", "Disconnecting…", ar: "جارٍ قطع الاتصال…", ja: "切断中…", pt: "Desconectando…", zh: "正在断开…", cs: "Odpojování…", es: "Desconectando…", de: "Wird getrennt …", fr: "Déconnexion…", tr: "Bağlantı kesiliyor…", tw: "正在中斷連線…", ko: "연결 끊는 중…", uk: "Відключення…", pl: "Rozłączanie…"),
        bt::Doing::Removing => t!("Удаление…", "Removing…", ar: "جارٍ الإزالة…", ja: "削除中…", pt: "Removendo…", zh: "正在移除…", cs: "Odebírání…", es: "Quitando…", de: "Wird entfernt …", fr: "Suppression…", tr: "Kaldırılıyor…", tw: "正在移除…", ko: "제거 중…", uk: "Видалення…", pl: "Usuwanie…"),
    }
}

pub(crate) fn bt_rows() -> Vec<Row> {
    let s = bt::state();
    let head = |x: &str| Row::Header(x.into());
    let label = if s.bt.is_some() { "Bluetooth".into() } else { t!("Bluetooth: адаптера нет", "Bluetooth: no adapter", ar: "Bluetooth: لا يوجد محوّل", ja: "Bluetooth: アダプターなし", pt: "Bluetooth: sem adaptador", zh: "蓝牙：没有适配器", es: "Bluetooth: no hay adaptador", de: "Bluetooth: kein Adapter", fr: "Bluetooth\u{00a0}: aucun adaptateur", tr: "Bluetooth: bağdaştırıcı yok", tw: "藍牙：找不到介面卡", uk: "Bluetooth: адаптера немає", pl: "Bluetooth: brak karty").into() };
    let mut rows = vec![head("Bluetooth"), Row::Switch(label, bt_on, Op::Bt), Row::Switch(t!("Режим «в самолёте»", "Airplane mode", ar: "وضع الطيران", ja: "機内モード", pt: "Modo avião", zh: "飞行模式", es: "Modo avión", de: "Flugzeugmodus", fr: "Mode avion", tr: "Uçak modu", tw: "飛航模式", uk: "Режим польоту", pl: "Tryb samolotowy").into(), air_on, Op::Air)];
    if s.bt == Some(true) {
        rows.push(head(t!("Сопряжённые устройства", "Paired devices", ar: "الأجهزة المقترنة", ja: "ペアリング済みデバイス", pt: "Dispositivos pareados", zh: "已配对设备", es: "Dispositivos emparejados", de: "Gekoppelte Geräte", fr: "Appareils associés", tr: "Eşleştirilmiş aygıtlar", tw: "已配對裝置", uk: "Сполучені пристрої", pl: "Sparowane urządzenia")));
        if s.paired.is_empty() {
            let title = t!("Пока нет сопряжённых устройств", "No paired devices yet", ar: "لا توجد أجهزة مقترنة بعد", ja: "ペアリング済みのデバイスはまだありません", pt: "Nenhum dispositivo pareado ainda", zh: "尚无已配对的设备", cs: "Zatím žádná spárovaná zařízení", es: "Aún no hay dispositivos emparejados", de: "Noch keine gekoppelten Geräte", fr: "Aucun appareil associé pour l’instant", tr: "Henüz eşleştirilmiş aygıt yok", tw: "尚無已配對的裝置", ko: "아직 페어링된 장치가 없습니다", uk: "Поки немає сполучених пристроїв", pl: "Brak sparowanych urządzeń");
            let how = t!("Наушники, мышь, клавиатура… Откройте «Найти устройства» ниже, чтобы добавить", "Headphones, a mouse, a keyboard… Open \"Find devices\" below to add one", ar: "سماعات أو ماوس أو لوحة مفاتيح… افتح \"البحث عن الأجهزة\" أدناه للإضافة", ja: "ヘッドホン、マウス、キーボードなど。下の「デバイスを検索」を開いて追加します", pt: "Fones, mouse, teclado… Abra \"Procurar dispositivos\" abaixo para adicionar", zh: "耳机、鼠标、键盘……打开下方的“查找设备”即可添加", cs: "Sluchátka, myš, klávesnice… Zařízení přidáte níže přes „Najít zařízení“", es: "Auriculares, ratón, teclado… Abre «Buscar dispositivos» abajo para añadir uno", de: "Kopfhörer, Maus, Tastatur … Zum Hinzufügen unten „Geräte suchen“ öffnen", fr: "Casque, souris, clavier… Ouvrez « Rechercher des appareils » ci-dessous pour en ajouter un", tr: "Kulaklık, fare, klavye… Eklemek için aşağıdaki \"Aygıtları bul\" bölümünü açın", tw: "耳機、滑鼠、鍵盤……開啟下方的「尋找裝置」即可新增", ko: "헤드폰, 마우스, 키보드… 아래의 '장치 찾기'를 열어 추가하세요", uk: "Навушники, миша, клавіатура… Відкрийте «Знайти пристрої» нижче, щоб додати", pl: "Słuchawki, mysz, klawiatura… Otwórz „Znajdź urządzenia” poniżej, aby dodać");
            rows.push(Row::Hint(Box::new(Row::State(title.into(), String::new(), Tone::Off)), how.into()));
        }
        for d in &s.paired {
            let st = if let Some(what) = s.doing(&d.id) { doing_text(what) } else if d.connected { t!("Подключено", "Connected", ar: "متصل", ja: "接続済み", pt: "Conectado", zh: "已连接", cs: "Připojeno", es: "Conectado", de: "Verbunden", fr: "Connecté", tr: "Bağlı", tw: "已連線", ko: "연결됨", uk: "Підключено", pl: "Połączono") } else { t!("Сопряжено", "Paired", ar: "مقترن", ja: "ペアリング済み", pt: "Pareado", zh: "已配对", cs: "Spárováno", es: "Emparejado", de: "Gekoppelt", fr: "Associé", tr: "Eşleştirildi", tw: "已配對", ko: "페어링됨", uk: "Сполучено", pl: "Sparowano") };
            rows.push(Row::Item(d.name.clone(), st.into(), Cmd::BtDevice(d.id.clone())));
        }
        rows.push(head(t!("Устройства поблизости", "Nearby devices", ar: "الأجهزة القريبة", ja: "近くのデバイス", pt: "Dispositivos próximos", zh: "附近的设备", es: "Dispositivos cercanos", de: "Geräte in der Nähe", fr: "Appareils à proximité", tr: "Yakındaki aygıtlar", tw: "附近的裝置", uk: "Пристрої поблизу", pl: "Urządzenia w pobliżu")));
        let fresh: Vec<_> = bt::unpaired(&s.nearby, &s.paired).collect();
        let found = if s.search == bt::Search::Running { t!("поиск…", "searching…", ar: "جارٍ البحث…", ja: "検索中…", pt: "procurando…", zh: "正在搜索…", cs: "vyhledávání…", es: "buscando…", de: "Suche läuft …", fr: "recherche…", tr: "aranıyor…", tw: "正在搜尋…", ko: "검색 중…", uk: "пошук…", pl: "wyszukiwanie…").into() } else if s.search == bt::Search::Ended && fresh.is_empty() { t!("ничего не найдено", "nothing found", ar: "لم يُعثر على شيء", ja: "見つかりませんでした", pt: "nada encontrado", zh: "未找到设备", cs: "nic nenalezeno", es: "no se encontró nada", de: "nichts gefunden", fr: "aucun résultat", tr: "bir şey bulunamadı", tw: "找不到裝置", ko: "찾은 장치 없음", uk: "нічого не знайдено", pl: "nic nie znaleziono").into() } else { String::new() };
        let find = Row::Item(t!("Найти устройства", "Find devices", ar: "البحث عن الأجهزة", ja: "デバイスを検索", pt: "Procurar dispositivos", zh: "查找设备", cs: "Najít zařízení", es: "Buscar dispositivos", de: "Geräte suchen", fr: "Rechercher des appareils", tr: "Aygıtları bul", tw: "尋找裝置", ko: "장치 찾기", uk: "Знайти пристрої", pl: "Znajdź urządzenia").into(), found, Cmd::BtScan(s.search != bt::Search::Folded));
        rows.push(Row::Hint(Box::new(find), t!("Сначала включите на устройстве режим сопряжения", "Put the device in pairing mode first", ar: "ضع الجهاز في وضع الاقتران أولاً", ja: "先にデバイスをペアリング モードにしてください", pt: "Primeiro coloque o dispositivo no modo de pareamento", zh: "请先让设备进入配对模式", cs: "Nejprve přepněte zařízení do režimu párování", es: "Primero pon el dispositivo en modo de emparejamiento", de: "Versetzen Sie das Gerät zuerst in den Kopplungsmodus", fr: "Mettez d’abord l’appareil en mode association", tr: "Önce aygıtı eşleştirme moduna alın", tw: "請先讓裝置進入配對模式", ko: "먼저 장치를 페어링 모드로 전환하세요", uk: "Спершу увімкніть на пристрої режим сполучення", pl: "Najpierw włącz w urządzeniu tryb parowania").into()));
        for d in fresh {
            let st = s.doing(&d.id).map_or(t!("Сопрячь", "Pair", ar: "إقران", ja: "ペアリング", pt: "Parear", zh: "配对", cs: "Spárovat", es: "Emparejar", de: "Koppeln", fr: "Associer", tr: "Eşleştir", tw: "配對", ko: "페어링", uk: "Сполучити", pl: "Sparuj"), doing_text);
            rows.push(Row::Item(d.name.clone(), st.into(), Cmd::BtPair(d.id.clone())));
        }
        // Explorer's tray icon for this is gone without Explorer (#341)
        rows.push(head(t!("Передача файлов", "File transfer", ar: "نقل الملفات", ja: "ファイル転送", pt: "Transferência de arquivos", zh: "文件传输", es: "Transferencia de archivos", de: "Dateiübertragung", fr: "Transfert de fichiers", tr: "Dosya aktarımı", tw: "檔案傳輸", uk: "Передача файлів", pl: "Transfer plików")));
        rows.push(Row::Item(t!("Отправить файлы", "Send files", ar: "إرسال الملفات", ja: "ファイルを送信", pt: "Enviar arquivos", zh: "发送文件", es: "Enviar archivos", de: "Dateien senden", fr: "Envoyer des fichiers", tr: "Dosya gönder", tw: "傳送檔案", uk: "Надіслати файли", pl: "Wyślij pliki").into(), String::new(), Cmd::BtFiles("-send")));
        rows.push(Row::Item(t!("Получить файлы", "Receive files", ar: "تلقّي الملفات", ja: "ファイルを受信", pt: "Receber arquivos", zh: "接收文件", es: "Recibir archivos", de: "Dateien empfangen", fr: "Recevoir des fichiers", tr: "Dosya al", tw: "接收檔案", uk: "Отримати файли", pl: "Odbierz pliki").into(), String::new(), Cmd::BtFiles("-receive")));
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn adapter(wifi: bool, up: bool, internet: Option<bool>) -> net::Adapter {
        net::Adapter {
            name: "Net".into(), desc: String::new(), guid: "{00000000-0000-0000-0000-000000000001}".into(),
            if_index: 1, ipv6_if_index: 1, wifi, up, speed: 0,
            ipv4: vec![], ipv6: vec![], gateway: vec![], dns: vec![], static_dns: vec![],
            mac: String::new(), traffic: (0, 0), dhcp: true, internet,
        }
    }

    fn wifi_net_on(connected: bool, iface: u128) -> wifi::Net {
        wifi::Net { ssid: "Campus".into(), raw: b"Campus".to_vec(), quality: 80, connected, profile: Some("Campus".into()), sec: Some(wifi::Sec::Open), eap: None, iface: windows_sys::core::GUID::from_u128(iface) }
    }

    fn wifi_net(connected: bool) -> wifi::Net {
        wifi_net_on(connected, 1)
    }

    #[test]
    fn wifi_offline_requires_connected_wifi_adapter_without_internet() {
        assert!(wifi_offline(&[adapter(true, true, Some(false))], &[wifi_net(true)]));
        assert!(!wifi_offline(&[adapter(true, true, Some(true))], &[wifi_net(true)]));
        assert!(!wifi_offline(&[adapter(true, true, None)], &[wifi_net(true)]));
        assert!(!wifi_offline(&[adapter(true, false, Some(false))], &[wifi_net(true)]));
        assert!(!wifi_offline(&[adapter(false, true, Some(false))], &[wifi_net(true)]));
        assert!(!wifi_offline(&[adapter(true, true, Some(false))], &[wifi_net(false)]));
    }

    #[test]
    fn push_wifi_rows_places_portal_only_under_connected_network() {
        let mut with_portal = vec![];
        push_wifi_rows(&mut with_portal, vec![wifi_net(true), wifi_net(false)], true);
        assert_eq!(with_portal.len(), 3);
        assert!(matches!(with_portal[0], Row::Wifi(ref n, _) if n.connected));
        assert!(matches!(with_portal[1], Row::Item(_, _, Cmd::Portal)));
        assert!(matches!(with_portal[2], Row::Wifi(ref n, _) if !n.connected));

        let mut without_portal = vec![];
        push_wifi_rows(&mut without_portal, vec![wifi_net(true), wifi_net(false)], false);
        assert_eq!(without_portal.len(), 2);
        assert!(without_portal.iter().all(|r| !matches!(r, Row::Item(_, _, Cmd::Portal))));
    }

    #[test]
    fn night_light_strength_uses_a_slider() {
        assert!(matches!(night_strength_row(), Row::Slider(_, Dial::Night, ..)));
    }

    #[test]
    fn push_advanced_sound_rows_exposes_control_panel_and_native_sound_settings() {
        let mut rows = vec![];
        push_advanced_sound_rows(&mut rows);
        assert_eq!(rows.len(), 3);
        assert!(matches!(rows[0], Row::Header(_)));
        assert!(matches!(rows[1], Row::Hint(ref inner, ref h) if !h.is_empty() && matches!(inner.as_ref(), Row::Item(_, val, Cmd::ControlApplet("mmsys.cpl")) if val == "mmsys.cpl")));
        assert!(matches!(rows[2], Row::Hint(ref inner, ref h) if !h.is_empty() && matches!(inner.as_ref(), Row::Item(_, _, Cmd::NativeSettings("ms-settings:sound")))));
    }

    #[test]
    fn push_adapter_rows_adds_status_action_only_when_expanded_with_valid_guid() {
        let mut collapsed = vec![];
        push_adapter_rows(&mut collapsed, vec![adapter(false, true, Some(true))], None);
        assert_eq!(collapsed.len(), 1);
        assert!(matches!(collapsed[0], Row::Adapter(_, false)));

        let mut expanded_up = vec![];
        push_adapter_rows(&mut expanded_up, vec![adapter(false, true, Some(true))], Some("Net"));
        assert!(matches!(
            expanded_up.last(),
            Some(Row::Item(_, v, Cmd::AdapterStatus(g, true))) if v.is_empty() && g == "{00000000-0000-0000-0000-000000000001}"
        ));

        let mut expanded_down = vec![];
        push_adapter_rows(&mut expanded_down, vec![adapter(false, false, None)], Some("Net"));
        assert!(matches!(
            expanded_down.last(),
            Some(Row::Item(_, v, Cmd::AdapterStatus(g, false))) if v.is_empty() && g == "{00000000-0000-0000-0000-000000000001}"
        ));

        let mut bad_guid = adapter(false, true, Some(true));
        bad_guid.guid = "not-a-guid".into();
        let mut expanded_bad = vec![];
        push_adapter_rows(&mut expanded_bad, vec![bad_guid], Some("Net"));
        assert!(expanded_bad.iter().all(|r| !matches!(r, Row::Item(_, _, Cmd::AdapterStatus(..)))));
    }

    #[test]
    fn connection_rows_disconnect_wifi_else_open_ethernet_status() {
        // A connected Wi-Fi network gets a Disconnect row with its SSID and that adapter's GUID, even with Ethernet up.
        let mut rows = vec![];
        push_connection_rows(&mut rows, &[adapter(true, true, Some(true)), adapter(false, true, Some(true))], &[wifi_net_on(true, 7)]);
        assert_eq!(rows.len(), 1);
        let want7 = windows_sys::core::GUID::from_u128(7);
        assert!(matches!(&rows[0], Row::Item(_, ssid, Cmd::DisconnectWifi(n)) if ssid == "Campus" && n.connected && n.ssid == "Campus" && wifi::same_iface(&n.iface, &want7)));

        // Two adapters connected to the same SSID give one row per adapter, each with its own GUID.
        let (want1, want2) = (windows_sys::core::GUID::from_u128(1), windows_sys::core::GUID::from_u128(2));
        let mut rows = vec![];
        push_connection_rows(&mut rows, &[adapter(true, true, Some(true))], &[wifi_net_on(true, 1), wifi_net_on(true, 2)]);
        assert_eq!(rows.len(), 2);
        assert!(matches!(&rows[0], Row::Item(_, _, Cmd::DisconnectWifi(n)) if wifi::same_iface(&n.iface, &want1)));
        assert!(matches!(&rows[1], Row::Item(_, _, Cmd::DisconnectWifi(n)) if wifi::same_iface(&n.iface, &want2)));

        // Without connected Wi-Fi, a wired connection opens the native status/properties dialog.
        let mut rows = vec![];
        push_connection_rows(&mut rows, &[adapter(false, true, Some(true))], &[wifi_net(false)]);
        assert_eq!(rows.len(), 1);
        assert!(matches!(&rows[0], Row::Item(label, name, Cmd::AdapterStatus(g, true)) if label == "Состояние подключения…" && name == "Net" && g == "{00000000-0000-0000-0000-000000000001}"));

        // Ethernet with a non-GUID adapter id is not offered as a dead status row.
        let mut bad = adapter(false, true, Some(true));
        bad.guid = "not-a-guid".into();
        let mut rows = vec![];
        push_connection_rows(&mut rows, &[bad], &[]);
        assert!(rows.is_empty());

        // No active connection: no action rows.
        let mut rows = vec![];
        push_connection_rows(&mut rows, &[adapter(false, false, None)], &[wifi_net(false)]);
        assert!(rows.is_empty());
    }
}
