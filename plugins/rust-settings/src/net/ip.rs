//! Pure IPv4 assignment parsing, validation, CLI encoding, and netsh planning.

use super::Adapter;
pub(crate) use super::ip_apply::{
    address_text, choose_mode, manual_prefill, mode_choices, mode_text, run_cli, submit_manual,
};
use std::net::{Ipv4Addr, Ipv6Addr};
use winrust_common::ipv4_backup::{SavedIpv4Mode, netsh_set_address_args, prefix_to_mask};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IpMode {
    Automatic,
    Manual,
}

impl IpMode {
    pub const ALL: [Self; 2] = [Self::Automatic, Self::Manual];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ipv4Config {
    Dhcp,
    Static { addr: Ipv4Addr, prefix: u8, gateway: Option<Ipv4Addr> },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IpError {
    Empty,
    Ipv6Unsupported,
    InvalidAddress,
    MissingPrefix,
    NetmaskNotPrefix,
    InvalidPrefix,
    ReservedAddress,
    NotHostAddress,
    InvalidGateway,
    ReservedGateway,
    GatewayEqualsIp,
    GatewayOutsideSubnet,
    TooManyGateways,
}

impl IpError {
    pub fn message(self) -> &'static str {
        match self {
            Self::Empty => t!("Введите IPv4/префикс (например, 192.168.1.50/24)", "Enter IPv4/prefix (e.g. 192.168.1.50/24)", ar: "أدخل IPv4/البادئة (مثل 192.168.1.50/24)", ja: "IPv4/プレフィックスを入力してください (例: 192.168.1.50/24)", pt: "Digite IPv4/prefixo (ex.: 192.168.1.50/24)", zh: "请输入 IPv4/前缀长度（例如 192.168.1.50/24）", cs: "Zadejte IPv4/prefix (např. 192.168.1.50/24)", es: "Escribe IPv4/prefijo (p. ej. 192.168.1.50/24)", de: "IPv4/Präfix eingeben (z. B. 192.168.1.50/24)", fr: "Saisissez IPv4/préfixe (ex. 192.168.1.50/24)", tr: "IPv4/önek girin (ör. 192.168.1.50/24)", tw: "請輸入 IPv4/首碼長度（例如 192.168.1.50/24）", ko: "IPv4/접두사를 입력하세요 (예: 192.168.1.50/24)", uk: "Введіть IPv4/префікс (наприклад, 192.168.1.50/24)", pl: "Wpisz IPv4/prefiks (np. 192.168.1.50/24)"),
            Self::Ipv6Unsupported => t!("Поддерживается только IPv4", "IPv4 only; manual IPv6 is not supported", ar: "IPv4 فقط؛ لا يُدعم IPv6 اليدوي", ja: "IPv4 のみ対応しています (手動 IPv6 は非対応)", pt: "Apenas IPv4; IPv6 manual não é suportado", zh: "仅支持 IPv4，不支持手动配置 IPv6", cs: "Pouze IPv4; ruční IPv6 není podporováno", es: "Solo IPv4; IPv6 manual no es compatible", de: "Nur IPv4; manuelles IPv6 wird nicht unterstützt", fr: "IPv4 uniquement ; IPv6 manuel non pris en charge", tr: "Yalnızca IPv4; elle IPv6 desteklenmez", tw: "僅支援 IPv4，不支援手動設定 IPv6", ko: "IPv4만 지원됩니다 (수동 IPv6 미지원)", uk: "Підтримується лише IPv4", pl: "Tylko IPv4; ręczne IPv6 nie jest obsługiwane"),
            Self::InvalidAddress => t!("Неверный адрес IPv4", "Not a valid IPv4 address", ar: "عنوان IPv4 غير صالح", ja: "無効な IPv4 アドレスです", pt: "Endereço IPv4 inválido", zh: "无效的 IPv4 地址", cs: "Neplatná adresa IPv4", es: "Dirección IPv4 no válida", de: "Ungültige IPv4-Adresse", fr: "Adresse IPv4 non valide", tr: "Geçerli bir IPv4 adresi değil", tw: "無效的 IPv4 位址", ko: "올바르지 않은 IPv4 주소입니다", uk: "Некоректна адреса IPv4", pl: "Nieprawidłowy adres IPv4"),
            Self::MissingPrefix => t!("Укажите длину префикса, например 192.168.1.50/24", "Include a prefix length, e.g. 192.168.1.50/24", ar: "أضف طول البادئة، مثل 192.168.1.50/24", ja: "プレフィックス長を指定してください (例: 192.168.1.50/24)", pt: "Informe o comprimento do prefixo, ex.: 192.168.1.50/24", zh: "请指定前缀长度，例如 192.168.1.50/24", cs: "Uveďte délku prefixu, např. 192.168.1.50/24", es: "Incluye la longitud de prefijo, p. ej. 192.168.1.50/24", de: "Präfixlänge angeben, z. B. 192.168.1.50/24", fr: "Indiquez la longueur de préfixe, ex. 192.168.1.50/24", tr: "Önek uzunluğunu ekleyin, ör. 192.168.1.50/24", tw: "請指定首碼長度，例如 192.168.1.50/24", ko: "접두사 길이를 포함하세요 (예: 192.168.1.50/24)", uk: "Вкажіть довжину префікса, наприклад 192.168.1.50/24", pl: "Podaj długość prefiksu, np. 192.168.1.50/24"),
            Self::NetmaskNotPrefix => t!("Укажите длину префикса (например, /24), а не маску подсети", "Use a prefix length (like /24), not a subnet mask", ar: "استخدم طول البادئة (مثل /24) بدلاً من قناع الشبكة", ja: "サブネット マスクではなくプレフィックス長 (例: /24) を指定してください", pt: "Use o comprimento do prefixo (como /24), não a máscara de sub-rede", zh: "请使用前缀长度（如 /24），不要输入子网掩码", cs: "Použijte délku prefixu (např. /24), ne masku podsítě", es: "Usa una longitud de prefijo (como /24), no una máscara de subred", de: "Präfixlänge (z. B. /24) statt Subnetzmaske verwenden", fr: "Utilisez une longueur de préfixe (comme /24), pas un masque de sous-réseau", tr: "Alt ağ maskesi değil önek uzunluğu (ör. /24) kullanın", tw: "請使用首碼長度（如 /24），不要輸入子網路遮罩", ko: "서브넷 마스크 대신 접두사 길이(예: /24)를 입력하세요", uk: "Використовуйте довжину префікса (наприклад, /24), а не маску підмережі", pl: "Użyj długości prefiksu (np. /24), a nie maski podsieci"),
            Self::InvalidPrefix => t!("Длина префикса должна быть от 1 до 30", "Prefix length must be between 1 and 30", ar: "يجب أن يكون طول البادئة بين 1 و30", ja: "プレフィックス長は 1 から 30 の間で指定してください", pt: "O comprimento do prefixo deve estar entre 1 e 30", zh: "前缀长度必须介于 1 和 30 之间", cs: "Délka prefixu musí být mezi 1 a 30", es: "La longitud de prefijo debe estar entre 1 y 30", de: "Präfixlänge muss zwischen 1 und 30 liegen", fr: "La longueur de préfixe doit être comprise entre 1 et 30", tr: "Önek uzunluğu 1 ile 30 arasında olmalıdır", tw: "首碼長度必須介於 1 與 30 之間", ko: "접두사 길이는 1에서 30 사이여야 합니다", uk: "Довжина префікса має бути від 1 до 30", pl: "Długość prefiksu musi być z zakresu od 1 do 30"),
            Self::ReservedAddress => t!("Зарезервированный адрес IPv4 нельзя назначить", "Reserved, loopback, link-local, or multicast IPv4 is not allowed", ar: "لا يُسمح بعنوان IPv4 محجوز أو محلي أو بث متعدد", ja: "予約済み・ループバック・リンクローカル・マルチキャストの IPv4 は使えません", pt: "IPv4 reservado, loopback, link-local ou multicast não é permitido", zh: "不允许使用保留、回环、链路本地或多播 IPv4 地址", cs: "Vyhrazená, loopback, link-local nebo multicast IPv4 není povolena", es: "No se permite IPv4 reservada, loopback, link-local o multidifusión", de: "Reservierte, Loopback-, Link-Local- oder Multicast-IPv4 ist unzulässig", fr: "Adresse IPv4 réservée, locale, boucle ou multidiffusion interdite", tr: "Ayrılmış, geri döngü, bağlantı yerel veya çoklu yayın IPv4 kullanılamaz", tw: "不允許使用保留、迴路、連結本機或群播 IPv4 位址", ko: "예약됨, 루프백, 링크 로컬 또는 멀티캐스트 IPv4는 사용할 수 없습니다", uk: "Зарезервовану адресу IPv4 не можна призначити", pl: "Zarezerwowany, lokalny, loopback lub multicast IPv4 jest niedozwolony"),
            Self::NotHostAddress => t!("Адрес не может быть адресом сети или широковещательным", "Address cannot be the network or broadcast address", ar: "لا يمكن أن يكون العنوان عنوان الشبكة أو البث", ja: "ネットワーク アドレスまたはブロードキャスト アドレスは指定できません", pt: "O endereço não pode ser o endereço de rede ou de broadcast", zh: "地址不能是网络地址或广播地址", cs: "Adresa nesmí být adresa sítě ani broadcast", es: "La dirección no puede ser la de red ni la de difusión", de: "Adresse darf weder Netzwerk- noch Broadcast-Adresse sein", fr: "L’adresse ne peut pas être l’adresse réseau ou de diffusion", tr: "Adres ağ veya yayın adresi olamaz", tw: "位址不能是網路位址或廣播位址", ko: "네트워크 주소나 브로드캐스트 주소는 사용할 수 없습니다", uk: "Адреса не може бути адресою мережі або широкомовною", pl: "Adres nie może być adresem sieci ani rozgłoszeniowym"),
            Self::InvalidGateway => t!("Неверный адрес шлюза IPv4", "Not a valid IPv4 gateway address", ar: "عنوان بوابة IPv4 غير صالح", ja: "無効な IPv4 ゲートウェイ アドレスです", pt: "Endereço de gateway IPv4 inválido", zh: "无效的 IPv4 网关地址", cs: "Neplatná adresa brány IPv4", es: "Dirección de puerta de enlace IPv4 no válida", de: "Ungültige IPv4-Gateway-Adresse", fr: "Adresse de passerelle IPv4 non valide", tr: "Geçerli bir IPv4 ağ geçidi adresi değil", tw: "無效的 IPv4 閘道位址", ko: "올바르지 않은 IPv4 게이트웨이 주소입니다", uk: "Некоректна адреса шлюзу IPv4", pl: "Nieprawidłowy adres bramy IPv4"),
            Self::ReservedGateway => t!("Зарезервированный адрес нельзя указать как шлюз", "Gateway cannot be a reserved, loopback, link-local, or multicast address", ar: "لا يمكن أن تكون البوابة عنوانًا محجوزًا أو محليًا أو بثًا متعددًا", ja: "ゲートウェイに予約済み・ループバック・リンクローカル・マルチキャストは使えません", pt: "O gateway não pode ser um endereço reservado, loopback, link-local ou multicast", zh: "网关不能是保留、回环、链路本地或多播地址", cs: "Brána nesmí být vyhrazená, loopback, link-local ani multicast adresa", es: "La puerta de enlace no puede ser reservada, loopback, link-local ni multidifusión", de: "Gateway darf keine reservierte, Loopback-, Link-Local- oder Multicast-Adresse sein", fr: "La passerelle ne peut pas être une adresse réservée, locale, boucle ou multidiffusion", tr: "Ağ geçidi ayrılmış, geri döngü, bağlantı yerel veya çoklu yayın olamaz", tw: "閘道不能是保留、迴路、連結本機或群播位址", ko: "게이트웨이는 예약됨, 루프백, 링크 로컬 또는 멀티캐스트 주소일 수 없습니다", uk: "Зарезервовану адресу не можна вказати як шлюз", pl: "Brama nie może być adresem zarezerwowanym, lokalnym, loopback ani multicast"),
            Self::GatewayEqualsIp => t!("Шлюз не может совпадать с адресом IPv4", "Gateway cannot be the same as the IPv4 address", ar: "لا يمكن أن تتطابق البوابة مع عنوان IPv4", ja: "ゲートウェイは IPv4 アドレスと同じにできません", pt: "O gateway não pode ser igual ao endereço IPv4", zh: "网关不能与 IPv4 地址相同", cs: "Brána nemůže být stejná jako adresa IPv4", es: "La puerta de enlace no puede coincidir con la dirección IPv4", de: "Gateway darf nicht mit der IPv4-Adresse identisch sein", fr: "La passerelle ne peut pas être identique à l’adresse IPv4", tr: "Ağ geçidi IPv4 adresiyle aynı olamaz", tw: "閘道不能與 IPv4 位址相同", ko: "게이트웨이는 IPv4 주소와 같을 수 없습니다", uk: "Шлюз не може збігатися з адресою IPv4", pl: "Brama nie może być taka sama jak adres IPv4"),
            Self::GatewayOutsideSubnet => t!("Шлюз должен находиться в той же подсети", "Gateway must be a host address in the same subnet", ar: "يجب أن تكون البوابة عنوان مضيف في نفس الشبكة الفرعية", ja: "ゲートウェイは同じサブネット内のホスト アドレスである必要があります", pt: "O gateway deve ser um endereço de host na mesma sub-rede", zh: "网关必须是同一子网内的主机地址", cs: "Brána musí být adresa hostitele ve stejné podsíti", es: "La puerta de enlace debe pertenecer a la misma subred", de: "Gateway muss eine Host-Adresse im selben Subnetz sein", fr: "La passerelle doit appartenir au même sous-réseau", tr: "Ağ geçidi aynı alt ağdaki bir ana bilgisayar adresi olmalıdır", tw: "閘道必須是同一子網路內的主機位址", ko: "게이트웨이는 같은 서브넷의 호스트 주소여야 합니다", uk: "Шлюз має бути адресою вузла в тій самій підмережі", pl: "Brama musi być adresem hosta w tej samej podsieci"),
            Self::TooManyGateways => t!("Укажите не более одного шлюза", "Specify at most one gateway", ar: "حدد بوابة واحدة على الأكثر", ja: "ゲートウェイは 1 つまで指定できます", pt: "Informe no máximo um gateway", zh: "最多只能指定一个网关", cs: "Zadejte nejvýše jednu bránu", es: "Especifica como máximo una puerta de enlace", de: "Höchstens ein Gateway angeben", fr: "Indiquez au plus une passerelle", tr: "En fazla bir ağ geçidi belirtin", tw: "最多只能指定一個閘道", ko: "게이트웨이는 하나만 지정할 수 있습니다", uk: "Вкажіть не більше одного шлюзу", pl: "Podaj co najwyżej jedną bramę"),
        }
    }
}

pub fn mode_label(mode: IpMode) -> &'static str {
    match mode {
        IpMode::Automatic => t!("Автоматически (DHCP)", "Automatic (DHCP)", ar: "تلقائي (DHCP)", ja: "自動 (DHCP)", pt: "Automática (DHCP)", zh: "自动 (DHCP)", cs: "Automaticky (DHCP)", es: "Automática (DHCP)", de: "Automatisch (DHCP)", fr: "Automatique (DHCP)", tr: "Otomatik (DHCP)", tw: "自動 (DHCP)", ko: "자동 (DHCP)", uk: "Автоматично (DHCP)", pl: "Automatycznie (DHCP)"),
        IpMode::Manual => t!("Вручную", "Manual", ar: "يدوي", ja: "手動", pt: "Manual", zh: "手动", cs: "Ručně", es: "Manual", de: "Manuell", fr: "Manuelle", tr: "Elle", tw: "手動", ko: "수동", uk: "Вручну", pl: "Ręcznie"),
    }
}

pub fn mode_choice_labels() -> Vec<String> {
    IpMode::ALL.iter().map(|&m| mode_label(m).into()).collect()
}

pub fn detect_mode(ad: &Adapter) -> IpMode {
    if ad.dhcp { IpMode::Automatic } else { IpMode::Manual }
}

/// Rejects 0.0.0.0/8, loopback 127.0.0.0/8, APIPA 169.254.0.0/16, multicast/reserved/broadcast >= 224.0.0.0.
pub fn is_forbidden_ipv4(ip: Ipv4Addr) -> bool {
    let [a, b, _, _] = ip.octets();
    a == 0 || a == 127 || (a == 169 && b == 254) || a >= 224
}

fn is_dotted_netmask(ip: Ipv4Addr) -> bool {
    let v = u32::from(ip);
    v != 0 && (!v).checked_add(1).is_some_and(u32::is_power_of_two)
}

pub fn validate_static(addr: Ipv4Addr, prefix: u8, gateway: Option<Ipv4Addr>) -> Result<Ipv4Config, IpError> {
    let mask = prefix_to_mask(prefix).ok_or(IpError::InvalidPrefix)?;
    if is_forbidden_ipv4(addr) {
        return Err(IpError::ReservedAddress);
    }
    let (m, ip_u) = (u32::from(mask), u32::from(addr));
    let (net, bcast) = (ip_u & m, (ip_u & m) | !m);
    if ip_u == net || ip_u == bcast {
        return Err(IpError::NotHostAddress);
    }
    if let Some(gw) = gateway {
        if is_forbidden_ipv4(gw) {
            return Err(IpError::ReservedGateway);
        }
        let gw_u = u32::from(gw);
        if gw_u == ip_u {
            return Err(IpError::GatewayEqualsIp);
        }
        if (gw_u & m) != net || gw_u == net || gw_u == bcast {
            return Err(IpError::GatewayOutsideSubnet);
        }
    }
    Ok(Ipv4Config::Static { addr, prefix, gateway })
}

fn parse_gateway(token: &str) -> Result<Ipv4Addr, IpError> {
    if token.parse::<Ipv6Addr>().is_ok() {
        return Err(IpError::Ipv6Unsupported);
    }
    token.parse::<Ipv4Addr>().map_err(|_| IpError::InvalidGateway)
}

/// Parses manual IPv4 prompt input: `IP/prefix[, gateway]` (or `IP prefix [gateway]`).
pub fn parse_ip_input(raw: &str) -> Result<Ipv4Config, IpError> {
    let tokens: Vec<&str> = raw.split(|c: char| c.is_whitespace() || c == ',' || c == ';').filter(|s| !s.is_empty()).collect();
    if tokens.is_empty() {
        return Err(IpError::Empty);
    }
    if let Some((ip_s, pfx_s)) = tokens[0].split_once('/') {
        if tokens.len() > 2 {
            return Err(IpError::TooManyGateways);
        }
        if ip_s.parse::<Ipv6Addr>().is_ok() {
            return Err(IpError::Ipv6Unsupported);
        }
        let addr: Ipv4Addr = ip_s.parse().map_err(|_| IpError::InvalidAddress)?;
        if pfx_s.is_empty() {
            return Err(IpError::MissingPrefix);
        }
        if let Ok(mask_ip) = pfx_s.parse::<Ipv4Addr>() {
            return Err(if is_dotted_netmask(mask_ip) { IpError::NetmaskNotPrefix } else { IpError::InvalidPrefix });
        }
        let prefix: u8 = pfx_s.parse().map_err(|_| IpError::InvalidPrefix)?;
        let gateway = tokens.get(1).map(|g| parse_gateway(g)).transpose()?;
        return validate_static(addr, prefix, gateway);
    }
    if tokens[0].parse::<Ipv6Addr>().is_ok() {
        return Err(IpError::Ipv6Unsupported);
    }
    let addr: Ipv4Addr = tokens[0].parse().map_err(|_| IpError::InvalidAddress)?;
    match tokens.len() {
        1 => Err(IpError::MissingPrefix),
        2 | 3 => {
            let pfx_s = tokens[1].strip_prefix('/').unwrap_or(tokens[1]);
            if let Ok(second_ip) = pfx_s.parse::<Ipv4Addr>() {
                return Err(if is_dotted_netmask(second_ip) {
                    IpError::NetmaskNotPrefix
                } else {
                    IpError::MissingPrefix
                });
            }
            let prefix: u8 = pfx_s.parse().map_err(|_| IpError::InvalidPrefix)?;
            let gateway = tokens.get(2).map(|g| parse_gateway(g)).transpose()?;
            validate_static(addr, prefix, gateway)
        }
        _ => Err(IpError::TooManyGateways),
    }
}

/// Extracts the adapter's current valid IPv4 host address, prefix, and in-subnet gateway.
pub fn current_ipv4_tuple(ad: &Adapter) -> Option<(Ipv4Addr, u8, Option<Ipv4Addr>)> {
    let &(addr, prefix) = ad.ipv4.iter().find(|&&(ip, p)| prefix_to_mask(p).is_some() && !is_forbidden_ipv4(ip))?;
    let gateway = ad
        .gateway
        .iter()
        .filter_map(|g| g.parse::<Ipv4Addr>().ok())
        .find(|&gw| validate_static(addr, prefix, Some(gw)).is_ok());
    Some((addr, prefix, gateway))
}

/// Formats prefill text for the Manual IPv4 prompt from the adapter's current IPv4 and gateway.
pub fn format_ip_input(ad: &Adapter) -> String {
    let Some((addr, prefix, gateway)) = current_ipv4_tuple(ad) else {
        return String::new();
    };
    match gateway {
        Some(gw) => format!("{addr}/{prefix}, {gw}"),
        None => format!("{addr}/{prefix}"),
    }
}

pub fn to_saved_mode(config: &Ipv4Config) -> SavedIpv4Mode {
    match *config {
        Ipv4Config::Dhcp => SavedIpv4Mode::Dhcp,
        Ipv4Config::Static { addr, prefix, gateway } => SavedIpv4Mode::Static { addr, prefix, gateway },
    }
}

pub fn plan_netsh_args(if_index: u32, config: &Ipv4Config) -> Option<Vec<String>> {
    if if_index == 0 {
        return None;
    }
    netsh_set_address_args(&if_index.to_string(), to_saved_mode(config))
}

/// Encodes `--set-ip` helper CLI arguments: `--set-ip <if_index> dhcp|<ip>/<prefix> [gateway]`.
pub fn encode_cli(if_index: u32, config: &Ipv4Config) -> Vec<String> {
    let mut out = vec!["--set-ip".into(), if_index.to_string()];
    match config {
        Ipv4Config::Dhcp => out.push("dhcp".into()),
        Ipv4Config::Static { addr, prefix, gateway } => {
            out.push(format!("{addr}/{prefix}"));
            if let Some(gw) = gateway {
                out.push(gw.to_string());
            }
        }
    }
    out
}

/// Validates and parses `--set-ip` helper CLI arguments (`args` after `--set-ip`).
pub fn parse_cli(args: &[String]) -> Option<(u32, Ipv4Config)> {
    let if_index: u32 = args.first()?.parse().ok().filter(|&n| n > 0)?;
    if args.len() == 2 && args[1] == "dhcp" {
        return Some((if_index, Ipv4Config::Dhcp));
    }
    if matches!(args.len(), 2 | 3) && args[1].contains('/') {
        let joined = args[1..].join(" ");
        return parse_ip_input(&joined).ok().map(|cfg| (if_index, cfg));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_adapter(dhcp: bool, ipv4: Vec<(Ipv4Addr, u8)>, gateway: Vec<&str>) -> Adapter {
        Adapter {
            name: "Ethernet".into(), desc: String::new(), guid: "{00000000-0000-0000-0000-000000000001}".into(),
            if_index: 5, ipv6_if_index: 5, wifi: false, up: true, speed: 1_000_000_000,
            ipv4, ipv6: vec![], gateway: gateway.into_iter().map(str::to_string).collect(),
            dns: vec![], static_dns: vec![], mac: String::new(), traffic: (0, 0), dhcp, internet: Some(true),
        }
    }

    #[test]
    fn parse_valid_static_with_and_without_gateway() {
        assert_eq!(
            parse_ip_input("192.168.1.50/24, 192.168.1.1"),
            Ok(Ipv4Config::Static { addr: Ipv4Addr::new(192, 168, 1, 50), prefix: 24, gateway: Some(Ipv4Addr::new(192, 168, 1, 1)) })
        );
        assert_eq!(
            parse_ip_input("10.0.0.10/16"),
            Ok(Ipv4Config::Static { addr: Ipv4Addr::new(10, 0, 0, 10), prefix: 16, gateway: None })
        );
        assert_eq!(
            parse_ip_input("172.16.0.5 24 172.16.0.1"),
            Ok(Ipv4Config::Static { addr: Ipv4Addr::new(172, 16, 0, 5), prefix: 24, gateway: Some(Ipv4Addr::new(172, 16, 0, 1)) })
        );
        assert_eq!(
            parse_ip_input("192.168.1.50 /24 192.168.1.1"),
            Ok(Ipv4Config::Static { addr: Ipv4Addr::new(192, 168, 1, 50), prefix: 24, gateway: Some(Ipv4Addr::new(192, 168, 1, 1)) })
        );
    }

    #[test]
    fn rejects_netmask_and_invalid_prefix() {
        assert_eq!(parse_ip_input("192.168.1.50/255.255.255.0"), Err(IpError::NetmaskNotPrefix));
        assert_eq!(parse_ip_input("192.168.1.50 255.255.255.0"), Err(IpError::NetmaskNotPrefix));
        assert_eq!(parse_ip_input("192.168.1.50, 255.255.255.0, 192.168.1.1"), Err(IpError::NetmaskNotPrefix));
        assert_eq!(parse_ip_input("192.168.1.50/192.168.1.1"), Err(IpError::InvalidPrefix));
        assert_eq!(parse_ip_input("192.168.1.50/"), Err(IpError::MissingPrefix));
        assert_eq!(parse_ip_input("192.168.1.50/0"), Err(IpError::InvalidPrefix));
        assert_eq!(parse_ip_input("192.168.1.50/31"), Err(IpError::InvalidPrefix));
        assert_eq!(parse_ip_input("192.168.1.50/32"), Err(IpError::InvalidPrefix));
        assert_eq!(parse_ip_input("192.168.1.50"), Err(IpError::MissingPrefix));
        assert_eq!(parse_ip_input("192.168.1.50 192.168.1.1"), Err(IpError::MissingPrefix));
        assert_eq!(parse_ip_input("192.168.1.50 192.168.1.1 192.168.1.2"), Err(IpError::MissingPrefix));
    }

    #[test]
    fn rejects_forbidden_network_broadcast_and_bad_gateway() {
        assert_eq!(parse_ip_input("0.0.0.0/24"), Err(IpError::ReservedAddress));
        assert_eq!(parse_ip_input("0.1.2.3/24"), Err(IpError::ReservedAddress));
        assert_eq!(parse_ip_input("127.0.0.1/8"), Err(IpError::ReservedAddress));
        assert_eq!(parse_ip_input("169.254.1.2/16"), Err(IpError::ReservedAddress));
        assert_eq!(parse_ip_input("224.0.0.1/24"), Err(IpError::ReservedAddress));
        assert_eq!(parse_ip_input("255.255.255.255/24"), Err(IpError::ReservedAddress));
        assert_eq!(parse_ip_input("192.168.1.0/24"), Err(IpError::NotHostAddress));
        assert_eq!(parse_ip_input("192.168.1.255/24"), Err(IpError::NotHostAddress));
        assert_eq!(parse_ip_input("192.168.1.50/24, 192.168.1.50"), Err(IpError::GatewayEqualsIp));
        assert_eq!(parse_ip_input("192.168.1.50/24, 192.168.2.1"), Err(IpError::GatewayOutsideSubnet));
        assert_eq!(parse_ip_input("192.168.1.50/24, 192.168.1.0"), Err(IpError::GatewayOutsideSubnet));
        assert_eq!(parse_ip_input("192.168.1.50/24, 192.168.1.255"), Err(IpError::GatewayOutsideSubnet));
        assert_eq!(parse_ip_input("192.168.1.50/24, 192.168.1.1, 192.168.1.2"), Err(IpError::TooManyGateways));
        assert_eq!(parse_ip_input("2001:db8::1/64"), Err(IpError::Ipv6Unsupported));
        assert_eq!(parse_ip_input("192.168.1.50/24, fe80::1"), Err(IpError::Ipv6Unsupported));
    }

    #[test]
    fn cli_roundtrip_and_strict_validation() {
        let dhcp = encode_cli(5, &Ipv4Config::Dhcp);
        assert_eq!(parse_cli(&dhcp[1..]), Some((5, Ipv4Config::Dhcp)));

        let cfg = Ipv4Config::Static { addr: Ipv4Addr::new(192, 168, 1, 50), prefix: 24, gateway: Some(Ipv4Addr::new(192, 168, 1, 1)) };
        let stat = encode_cli(5, &cfg);
        assert_eq!(parse_cli(&stat[1..]), Some((5, cfg)));

        assert_eq!(parse_cli(&["0".into(), "dhcp".into()]), None);
        assert_eq!(parse_cli(&["5".into(), "192.168.1.0/24".into()]), None);
        assert_eq!(parse_cli(&["5".into(), "192.168.1.50/24".into(), "10.0.0.1".into()]), None);
        assert_eq!(parse_cli(&["5".into(), "dhcp".into(), "extra".into()]), None);
    }

    #[test]
    fn format_ip_input_prefills_ipv4_and_matching_gateway() {
        let ad = mk_adapter(true, vec![(Ipv4Addr::new(192, 168, 1, 42), 24)], vec!["fe80::1", "192.168.1.1"]);
        assert_eq!(format_ip_input(&ad), "192.168.1.42/24, 192.168.1.1");

        let apipa = mk_adapter(true, vec![(Ipv4Addr::new(169, 254, 1, 5), 16)], vec![]);
        assert_eq!(format_ip_input(&apipa), "");
    }
}
