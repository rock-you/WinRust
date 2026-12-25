use crate::{data::*, model::*, ui::*};
use std::collections::{HashMap, VecDeque};
use super::{GLayout, GraphSpec, PerfItem, PerfKind, mem_dimm_facts, perf_kinds, ru_date, series_color};

pub(super) fn gb(b: u64) -> String {
    tf!("{} ГБ", "{} GB", ja: "{} GB", pt: "{} GB", zh: "{} GB", es: "{} GB", fr: "{} Go", tw: "{} GB", uk: "{} ГБ", dec(b as f64 / 1_073_741_824.0, 1))
}

fn mb_cache(b: u64) -> String {
    if b >= 1 << 20 { tf!("{} МБ", "{} MB", ja: "{} MB", pt: "{} MB", zh: "{} MB", es: "{} MB", fr: "{} Mo", tw: "{} MB", uk: "{} МБ", dec(b as f64 / 1_048_576.0, 1)) } else { tf!("{} КБ", "{} KB", ja: "{} KB", pt: "{} KB", zh: "{} KB", es: "{} KB", fr: "{} Ko", tw: "{} KB", uk: "{} КБ", b >> 10) }
}

/// A network rate as Windows' Task Manager writes it: Kbps below 1000, then Mbps, then Gbps. "530544 Kbps" on a gigabit
/// link was hard to hold against its speed (#457).
pub(super) fn rate(kbps: f32) -> String {
    let (v, k) = if kbps >= 1e6 { (kbps / 1e6, 2) } else if kbps >= 1e3 { (kbps / 1e3, 1) } else { (kbps, 0) };
    let n = if k == 0 && v < 1.0 { "0".to_string() } else { dec(v as f64, if v < 100.0 { 1 } else { 0 }) };
    match k {
        0 => tf!("{} Кбит/с", "{} Kbps", ja: "{} Kbps", pt: "{} Kbps", zh: "{} Kbps", es: "{} Kbps", de: "{} Kbit/s", tw: "{} Kbps", uk: "{} Кбіт/с", n),
        1 => tf!("{} Мбит/с", "{} Mbps", ja: "{} Mbps", pt: "{} Mbps", zh: "{} Mbps", es: "{} Mbps", de: "{} Mbit/s", fr: "{} Mbit/s", tw: "{} Mbps", uk: "{} Мбіт/с", n),
        _ => tf!("{} Гбит/с", "{} Gbps", ja: "{} Gbps", pt: "{} Gbps", zh: "{} Gbps", es: "{} Gbps", de: "{} Gbit/s", fr: "{} Gbit/s", tw: "{} Gbps", uk: "{} Гбіт/с", n),
    }
}

/// Название подключения по имени адаптера: «Wi-Fi», «Ethernet», «Bluetooth» …
pub fn conn_name(adapter: &str) -> &'static str {
    let l = adapter.to_lowercase();
    if l.contains("wi-fi") || l.contains("wireless") || l.contains("wlan") || l.contains("802.11") {
        "Wi-Fi"
    } else if l.contains("bluetooth") {
        "Bluetooth"
    } else if l.contains("vmware") || l.contains("virtual") || l.contains("hyper-v") || l.contains("vethernet") || l.contains("vpn") || l.contains("tap-") {
        t!("Виртуальный адаптер", "Virtual adapter", ja: "仮想アダプター", pt: "Adaptador virtual", zh: "虚拟适配器", es: "Adaptador virtual", de: "Virtueller Adapter", fr: "Adaptateur virtuel", tr: "Sanal bağdaştırıcı", tw: "虛擬介面卡", uk: "Віртуальний адаптер")
    } else {
        "Ethernet"
    }
}

/// One item per `perf_kinds`. `Some(kind)` builds stats, facts and composition for that item only: the list on the left draws the rest.
pub fn perf_items_for<'a>(d: &'a Data, only: Option<PerfKind>) -> Vec<PerfItem<'a>> {
    let dark = crate::ui::current_theme(d.cfg.theme != 0 && (d.cfg.theme == 1 || crate::sys::system_dark())).dark;
    let col = |i| series_color(i, dark);
    let s = &d.series;
    let last = |q: &VecDeque<f32>| q.back().copied().unwrap_or(0.0);
    let si = &d.sysinfo;
    let speed = si.base_mhz as f32 * d.sample.cpu_perf.max(1.0) / 100.0 / 1000.0;
    let total = d.mem_total;
    let used = d.mem_used;
    let cpu_brand = d.cpu_brand.clone();
    let m = &d.meminfo;
    let ms = |x: f64| tf!("{} МБ/с", "{} MB/s", ja: "{} MB/秒", pt: "{} MB/s", zh: "{} MB/s", es: "{} MB/s", fr: "{} Mo/s", tr: "{} MB/sn", tw: "{} MB/s", uk: "{} МБ/с", dec(x / 1_048_576.0, 1));
    let gspec = |label: &str, right: &str, q, color, ymax| GraphSpec { label: label.into(), right: right.into(), series: vec![(q, color)], shade: None, ymax };
    // «Показать время ядра»: тёмная заливка под линией загрузки, без своей линии, как в диспетчере задач Windows
    let kernel_col = col(0).lerp(Rgb(0, 0, 0), if dark { 0.45 } else { 0.30 });
    let with_kernel = |mut gs: GraphSpec<'a>, k: Option<&'a VecDeque<f32>>| {
        gs.shade = k.filter(|k| d.cfg.kernel_times && !k.is_empty()).map(|k| (k, kernel_col));
        gs
    };
    let kinds = perf_kinds(d);
    let only = only.map(|k| if kinds.contains(&k) { k } else { PerfKind::Cpu }); // a kind that is gone shows the CPU, as the painter does
    let logical_cpu = d.cfg.cpu_graph == 1 && !s.cores.is_empty();
    let mut v = vec![];

    // для одинаковых названий подключений добавляем номер: «Wi-Fi», «Wi-Fi 2»
    let nic_titles: Vec<String> = {
        let mut seen: HashMap<&str, usize> = HashMap::new();
        d.nics
            .iter()
            .map(|n| {
                let c = conn_name(&n.name);
                let k = seen.entry(c).or_insert(0);
                *k += 1;
                if *k > 1 { format!("{c} {k}") } else { c.to_string() }
            })
            .collect()
    };

    for kind in kinds {
        let full = only.is_none_or(|k| k == kind);
        match kind {
            PerfKind::Cpu => v.push(PerfItem {
                kind,
                title: t!("ЦП", "CPU", ja: "CPU", pt: "CPU", zh: "CPU", es: "CPU", fr: "Processeur", tw: "CPU", uk: "ЦП").into(),
                line1: tf!("{:.0}%  {} ГГц", "{:.0}%  {} GHz", ja: "{:.0}%  {} GHz", pt: "{:.0}%  {} GHz", zh: "{:.0}%  {} GHz", es: "{:.0}%  {} GHz", de: "{:.0} %  {} GHz", fr: "{ :.0} %  {} GHz", tr: "%{:.0}  {} GHz", tw: "{:.0}%  {} GHz", uk: "{:.0}%  {} ГГц", last(&s.cpu), dec(speed as f64, 2)),
                line2: String::new(),
                graphs: {
                    let util = t!("% использования", "% utilization", ja: "使用率 (%)", pt: "% de utilização", zh: "% 利用率", es: "% de uso", de: "% Auslastung", fr: " % d’utilisation", tr: "% kullanım", tw: "% 使用率", uk: "% використання");
                    // узлы NUMA показываем как общую загрузку, пока узел в системе один
                    if logical_cpu {
                        s.cores.iter().enumerate().take(if full { usize::MAX } else { 1 }).map(|(i, q)| with_kernel(GraphSpec { label: util.into(), right: "100%".into(), series: vec![(q, col(0))], shade: None, ymax: 100.0 }, s.core_kernel.get(i))).collect()
                    } else {
                        vec![with_kernel(gspec(util, "100%", &s.cpu, col(0), 100.0), Some(&s.kernel))]
                    }
                },
                layout: if logical_cpu { GLayout::Tiles } else { GLayout::Single },
                big_title: t!("ЦП", "CPU", ja: "CPU", pt: "CPU", zh: "CPU", es: "CPU", fr: "Processeur", tw: "CPU", uk: "ЦП").into(),
                device: cpu_brand.clone(),
                stats: if !full { vec![] } else { vec![
                    (t!("Использование", "Utilization", ja: "使用率", pt: "Utilização", zh: "利用率", es: "Uso", de: "Auslastung", fr: "Utilisation", tr: "Kullanım", tw: "使用率", uk: "Використання").into(), format!("{:.0}%", last(&s.cpu))),
                    (t!("Скорость", "Speed", ja: "速度", pt: "Velocidade", zh: "速度", es: "Velocidad", de: "Geschwindigkeit", fr: "Vitesse", tr: "Hız", tw: "速度", uk: "Швидкість").into(), tf!("{} ГГц", "{} GHz", ja: "{} GHz", pt: "{} GHz", zh: "{} GHz", es: "{} GHz", tw: "{} GHz", uk: "{} ГГц", dec(speed as f64, 2))),
                    (t!("Процессы", "Processes", ja: "プロセス", pt: "Processos", zh: "进程", es: "Procesos", de: "Prozesse", fr: "Processus", tr: "İşlemler", tw: "處理程序", uk: "Процеси").into(), m.processes.to_string()),
                    (t!("Потоки", "Threads", ja: "スレッド", pt: "Threads", zh: "线程", es: "Subprocesos", tr: "İş parçacıkları", tw: "執行緒", uk: "Потоки").into(), m.threads.to_string()),
                    (t!("Дескрипторы", "Handles", ja: "ハンドル", pt: "Identificadores", zh: "句柄", es: "Identificadores", tr: "Tanıtıcılar", tw: "控制代碼", uk: "Дескриптори").into(), m.handles.to_string()),
                    (t!("Время работы", "Up time", ja: "稼働時間", pt: "Tempo de atividade", zh: "运行时间", es: "Tiempo activo", de: "Betriebszeit", fr: "Durée de fonctionnement", tr: "Çalışma süresi", tw: "運作時間", uk: "Час роботи").into(), fmt_uptime(crate::perf::uptime_secs())),
                ] },
                stat_cols: 2,
                facts: if !full { vec![] } else { vec![
                    (t!("Базовая скорость:", "Base speed:", ja: "基本速度:", pt: "Velocidade base:", zh: "基准速度：", es: "Velocidad base:", de: "Basisgeschwindigkeit:", fr: "Vitesse de base :", tr: "Temel hız:", tw: "基本速度：", uk: "Базова швидкість:").into(), tf!("{} ГГц", "{} GHz", ja: "{} GHz", pt: "{} GHz", zh: "{} GHz", es: "{} GHz", tw: "{} GHz", uk: "{} ГГц", dec(si.base_mhz as f64 / 1000.0, 2))),
                    (t!("Сокетов:", "Sockets:", ja: "ソケット:", pt: "Soquetes:", zh: "插槽：", es: "Sockets:", de: "Sockel:", fr: "Sockets :", tr: "Yuva sayısı:", tw: "通訊端：", uk: "Сокетів:").into(), si.sockets.to_string()),
                    (t!("Ядер:", "Cores:", ja: "コア:", pt: "Núcleos:", zh: "核心数：", es: "Núcleos:", de: "Kerne:", fr: "Cœurs :", tr: "Çekirdek sayısı:", tw: "核心：", uk: "Ядер:").into(), sysinfo::System::physical_core_count().unwrap_or(0).to_string()),
                    (t!("Логических процессоров:", "Logical processors:", ja: "論理プロセッサ:", pt: "Processadores lógicos:", zh: "逻辑处理器：", es: "Procesadores lógicos:", de: "Logische Prozessoren:", fr: "Processeurs logiques :", tr: "Mantıksal işlemciler:", tw: "邏輯處理器：", uk: "Логічних процесорів:").into(), d.cpu_count.to_string()),
                    (t!("Виртуализация:", "Virtualization:", ja: "仮想化:", pt: "Virtualização:", zh: "虚拟化：", es: "Virtualización:", de: "Virtualisierung:", fr: "Virtualisation :", tr: "Sanallaştırma:", tw: "虛擬化：", uk: "Віртуалізація:").into(), if si.virt { t!("Включено", "Enabled", ja: "有効", pt: "Ativada", zh: "已启用", es: "Habilitada", de: "Aktiviert", fr: "Activé", tr: "Etkin", tw: "已啟用", uk: "Увімкнено") } else { t!("Отключено", "Disabled", ja: "無効", pt: "Desativada", zh: "已禁用", es: "Deshabilitada", de: "Deaktiviert", fr: "Désactivé", tr: "Devre dışı", tw: "已停用", uk: "Вимкнено") }.into()),
                    (t!("Кэш L1:", "L1 cache:", ja: "L1 キャッシュ:", pt: "Cache L1:", zh: "L1 缓存：", es: "Caché L1:", de: "L1-Cache:", fr: "Cache L1 :", tr: "L1 önbellek:", tw: "L1 快取：", uk: "Кеш L1:").into(), mb_cache(si.l1)),
                    (t!("Кэш L2:", "L2 cache:", ja: "L2 キャッシュ:", pt: "Cache L2:", zh: "L2 缓存：", es: "Caché L2:", de: "L2-Cache:", fr: "Cache L2 :", tr: "L2 önbellek:", tw: "L2 快取：", uk: "Кеш L2:").into(), mb_cache(si.l2)),
                    (t!("Кэш L3:", "L3 cache:", ja: "L3 キャッシュ:", pt: "Cache L3:", zh: "L3 缓存：", es: "Caché L3:", de: "L3-Cache:", fr: "Cache L3 :", tr: "L3 önbellek:", tw: "L3 快取：", uk: "Кеш L3:").into(), mb_cache(si.l3)),
                ] },
                thumb: Some(vec![(&s.cpu, col(0))]),
                composition: None,
            }),

            PerfKind::Mem => {
                let avail = total.saturating_sub(used);
                let mh = &d.hw_mem;
                let kind_txt = mh.kind();
                let reserved = (mh.installed_mb() * 1_048_576).saturating_sub(total);
                let compressed = if !full { 0 } else { d.procs.iter().find(|p| p.name.eq_ignore_ascii_case("Memory Compression")).map_or(0, |p| p.mem) };
                let cached = if d.sample.mem_modified + d.sample.mem_standby > 0 { d.sample.mem_modified + d.sample.mem_standby } else { m.cache };
                let mut facts: Vec<(String, String)> = vec![];
                if let Some((kind_txt, mfr)) = mem_dimm_facts(mh).filter(|_| full) {
                    facts.push((t!("Скорость:", "Speed:", ja: "速度:", pt: "Velocidade:", zh: "速度：", es: "Velocidad:", de: "Geschwindigkeit:", fr: "Vitesse :", tr: "Hız:", tw: "速度：", uk: "Швидкість:").into(), tf!("{} МТ/с", "{} MT/s", ja: "{} MT/秒", pt: "{} MT/s", zh: "{} MT/s", es: "{} MT/s", tr: "{} MT/sn", tw: "{} MT/s", uk: "{} МТ/с", mh.speed())));
                    facts.push((t!("Использовано слотов:", "Slots used:", ja: "使用中のスロット:", pt: "Slots usados:", zh: "已用插槽：", es: "Ranuras usadas:", de: "Verwendete Steckplätze:", fr: "Emplacements utilisés :", tr: "Kullanılan yuvalar:", tw: "已使用插槽：", uk: "Використано слотів:").into(), tf!("{} из {}", "{} of {}", ja: "{} / {}", pt: "{} de {}", zh: "{} / {}", es: "{} de {}", de: "{} von {}", fr: "{} sur {}", tr: "{} / {}", tw: "{} / {}", uk: "{} із {}", mh.dimms.len(), mh.slots.max(mh.dimms.len() as u32))));
                    facts.push((t!("Форм-фактор:", "Form factor:", ja: "フォーム ファクター:", pt: "Formato:", zh: "外形规格：", es: "Factor de forma:", de: "Formfaktor:", fr: "Format :", tr: "Biçim faktörü:", tw: "外型規格：", uk: "Формфактор:").into(), mh.form().into()));
                    facts.push((t!("Зарезервировано аппаратурой:", "Hardware reserved:", ja: "ハードウェア予約済み:", pt: "Reservada para hardware:", zh: "硬件保留：", es: "Reservada para hardware:", de: "Von Hardware reserviert:", fr: "Réservée au matériel :", tr: "Donanıma ayrılmış:", tw: "硬體保留：", uk: "Зарезервовано апаратно:").into(), tf!("{} МБ", "{} MB", ja: "{} MB", pt: "{} MB", zh: "{} MB", es: "{} MB", fr: "{} Mo", tw: "{} MB", uk: "{} МБ", dec(reserved as f64 / 1_048_576.0, 0))));
                    if !kind_txt.is_empty() {
                        facts.push((t!("Тип:", "Type:", ja: "種類:", pt: "Tipo:", zh: "类型：", es: "Tipo:", de: "Typ:", fr: "Type :", tr: "Tür:", tw: "類型：", uk: "Тип:").into(), kind_txt.into()));
                    }
                    if let Some(mfr) = mfr {
                        facts.push((t!("Производитель:", "Manufacturer:", ja: "製造元:", pt: "Fabricante:", zh: "制造商：", es: "Fabricante:", de: "Hersteller:", fr: "Fabricant :", tr: "Üretici:", tw: "製造商：", uk: "Виробник:").into(), mfr.into()));
                    }
                }
                let t = total.max(1) as f32;
                let (mut seg, mut parts): (Vec<(f32, Rgb)>, Vec<String>) = (vec![], vec![]);
                seg.push((used as f32 / t, col(1)));
                if full { parts.push(tf!("Используется {}", "In use {}", ja: "使用中 {}", pt: "Em uso {}", zh: "使用中 {}", es: "En uso {}", de: "In Verwendung {}", fr: "Utilisée {}", tr: "Kullanımda {}", tw: "使用中 {}", uk: "Використовується {}", gb(used))) }
                if full && d.sample.mem_modified > 0 {
                    seg.push((d.sample.mem_modified as f32 / t, col(1).lerp(Rgb(255, 255, 255), 0.25)));
                    parts.push(tf!("Изменено {}", "Modified {}", ja: "変更済み {}", pt: "Modificada {}", zh: "已修改 {}", es: "Modificada {}", de: "Geändert {}", fr: "Modifiée {}", tr: "Değiştirildi {}", tw: "已修改 {}", uk: "Змінено {}", gb(d.sample.mem_modified)));
                }
                if full && d.sample.mem_standby > 0 {
                    seg.push(((d.sample.mem_standby.min(avail)) as f32 / t, col(1).lerp(Rgb(128, 128, 128), 0.6)));
                    parts.push(tf!("В режиме ожидания {}", "Standby {}", ja: "スタンバイ {}", pt: "Em espera {}", zh: "备用 {}", es: "En espera {}", fr: "En attente {}", tr: "Beklemede {}", tw: "待命 {}", uk: "В очікуванні {}", gb(d.sample.mem_standby)));
                }
                if full && d.sample.mem_free > 0 {
                    parts.push(tf!("Свободно {}", "Free {}", ja: "空き {}", pt: "Livre {}", zh: "可用 {}", es: "Libre {}", de: "Frei {}", fr: "Libre {}", tr: "Boş {}", tw: "可用 {}", uk: "Вільно {}", gb(d.sample.mem_free)));
                }
                v.push(PerfItem {
                    kind,
                    title: t!("Память", "Memory", ja: "メモリ", pt: "Memória", zh: "内存", es: "Memoria", de: "Arbeitsspeicher", fr: "Mémoire", tr: "Bellek", tw: "記憶體", uk: "Пам'ять").into(),
                    line1: format!("{}/{} ({:.0}%)", dec(used as f64 / 1_073_741_824.0, 1), gb(total), d.mem_pct),
                    line2: String::new(),
                    graphs: vec![gspec(t!("Использование памяти", "Memory usage", ja: "メモリ使用量", pt: "Uso de memória", zh: "内存使用量", es: "Uso de memoria", de: "Arbeitsspeicherauslastung", fr: "Utilisation de la mémoire", tr: "Bellek kullanımı", tw: "記憶體使用量", uk: "Використання пам'яті"), &gb(total), &s.mem, col(1), 100.0)],
                    layout: GLayout::Single,
                    big_title: t!("Память", "Memory", ja: "メモリ", pt: "Memória", zh: "内存", es: "Memoria", de: "Arbeitsspeicher", fr: "Mémoire", tr: "Bellek", tw: "記憶體", uk: "Пам'ять").into(),
                    device: if kind_txt.is_empty() { gb(total) } else { format!("{} {}", gb(total), kind_txt) },
                    stats: if !full { vec![] } else { vec![
                        (if compressed > 0 { t!("Используется (сжато)", "In use (compressed)", ja: "使用中 (圧縮)", pt: "Em uso (comprimida)", zh: "使用中（已压缩）", es: "En uso (comprimida)", de: "In Verwendung (komprimiert)", fr: "Utilisée (compressée)", tr: "Kullanımda (sıkıştırılmış)", tw: "使用中（已壓縮）", uk: "Використовується (стиснуто)") } else { t!("Используется", "In use", ja: "使用中", pt: "Em uso", zh: "使用中", es: "En uso", de: "In Verwendung", fr: "Utilisée", tr: "Kullanımda", tw: "使用中", uk: "Використовується") }.into(), if compressed > 0 { format!("{} ({})", gb(used), gb(compressed)) } else { gb(used) }),
                        (t!("Доступно", "Available", ja: "利用可能", pt: "Disponível", zh: "可用", es: "Disponible", de: "Verfügbar", fr: "Disponible", tr: "Kullanılabilir", tw: "可用", uk: "Доступно").into(), gb(avail)),
                        (t!("Выделено", "Committed", ja: "コミット済み", pt: "Confirmada", zh: "已提交", es: "Confirmada", de: "Zugesichert", fr: "Validée", tr: "Taahhüt edilen", tw: "已認可", uk: "Виділено").into(), format!("{}/{}", dec(m.commit_total as f64 / 1_073_741_824.0, 1), gb(m.commit_limit))),
                        (t!("Кэшировано", "Cached", ja: "キャッシュ済み", pt: "Em cache", zh: "已缓存", es: "En caché", de: "Zwischengespeichert", fr: "En cache", tr: "Önbelleğe alınmış", tw: "已快取", uk: "Кешовано").into(), gb(cached)),
                        (t!("Выгружаемый пул", "Paged pool", ja: "ページ プール", pt: "Pool paginado", zh: "分页池", es: "Grupo paginado", de: "Ausgelagerter Pool", fr: "Pool paginé", tr: "Sayfalanabilir havuz", tw: "分頁集區", uk: "Вивантажуваний пул").into(), tf!("{} МБ", "{} MB", ja: "{} MB", pt: "{} MB", zh: "{} MB", es: "{} MB", fr: "{} Mo", tw: "{} MB", uk: "{} МБ", dec(m.paged as f64 / 1_048_576.0, 0))),
                        (t!("Невыгружаемый пул", "Non-paged pool", ja: "非ページ プール", pt: "Pool não paginado", zh: "非分页池", es: "Grupo no paginado", de: "Nicht ausgelagerter Pool", fr: "Pool non paginé", tr: "Sayfalanamayan havuz", tw: "非分頁集區", uk: "Невивантажуваний пул").into(), tf!("{} МБ", "{} MB", ja: "{} MB", pt: "{} MB", zh: "{} MB", es: "{} MB", fr: "{} Mo", tw: "{} MB", uk: "{} МБ", dec(m.nonpaged as f64 / 1_048_576.0, 0))),
                    ] },
                    stat_cols: 2,
                    facts,
                    thumb: None,
                    composition: full.then(|| (tf!("Состав памяти: {}", "Memory composition: {}", ja: "メモリの構成: {}", pt: "Composição da memória: {}", zh: "内存构成：{}", es: "Composición de la memoria: {}", de: "Speicherzusammensetzung: {}", fr: "Composition de la mémoire : {}", tr: "Bellek bileşimi: {}", tw: "記憶體組成：{}", uk: "Склад пам'яті: {}", parts.join(" · ")), seg)),
                });
            }

            PerfKind::Disk(i) => {
                let dk = &d.disks[i];
                let info = &dk.info;
                let model = info.model.replace('_', " ");
                let kind_txt = match (info.kind.as_str(), info.bus.as_str()) {
                    ("", "") => "—".to_string(),
                    (k, "") => k.to_string(),
                    ("", b) => b.to_string(),
                    (k, b) => format!("{k} ({b})"),
                };
                let title = tf!("Диск {} ({})", "Disk {} ({})", ja: "ディスク {} ({})", pt: "Disco {} ({})", zh: "磁盘 {}（{}）", es: "Disco {} ({})", de: "Datenträger {} ({})", fr: "Disque {} ({})", tw: "磁碟 {}（{}）", uk: "Диск {} ({})", dk.number, dk.letters.trim());
                let xfer_max = dk.s_rd.iter().chain(dk.s_wr.iter()).cloned().fold(1.0f32, f32::max) * 1.15;
                let system = dk.letters.to_uppercase().contains("C:");
                v.push(PerfItem {
                    kind,
                    title: title.clone(),
                    line1: if info.kind.is_empty() { t!("Локальный диск", "Local disk", ja: "ローカル ディスク", pt: "Disco local", zh: "本地磁盘", es: "Disco local", de: "Lokaler Datenträger", fr: "Disque local", tr: "Yerel disk", tw: "本機磁碟", uk: "Локальний диск").into() } else { kind_txt.clone() },
                    line2: format!("{:.0}%", dk.active),
                    graphs: vec![
                        gspec(t!("Время активности", "Active time", ja: "アクティブな時間", pt: "Tempo ativo", zh: "活动时间", es: "Tiempo activo", de: "Aktive Zeit", fr: "Temps d’activité", tr: "Etkin süre", tw: "作用時間", uk: "Час активності"), "100%", &dk.s_active, col(2), 100.0),
                        GraphSpec { label: t!("Скорость передачи данных", "Transfer rate", ja: "転送速度", pt: "Taxa de transferência", zh: "传输速率", es: "Velocidad de transferencia", de: "Übertragungsrate", fr: "Débit de transfert", tr: "Aktarım hızı", tw: "傳輸速率", uk: "Швидкість передавання даних").into(), right: tf!("{} МБ/с", "{} MB/s", ja: "{} MB/秒", pt: "{} MB/s", zh: "{} MB/s", es: "{} MB/s", fr: "{} Mo/s", tr: "{} MB/sn", tw: "{} MB/s", uk: "{} МБ/с", dec(xfer_max as f64, 0)), series: vec![(&dk.s_rd, col(2)), (&dk.s_wr, col(2).lerp(Rgb(255, 255, 255), 0.45))], shade: None, ymax: xfer_max },
                    ],
                    layout: GLayout::Stack,
                    big_title: title,
                    device: model,
                    stats: if !full { vec![] } else { vec![
                        (t!("Время активности", "Active time", ja: "アクティブな時間", pt: "Tempo ativo", zh: "活动时间", es: "Tiempo activo", de: "Aktive Zeit", fr: "Temps d’activité", tr: "Etkin süre", tw: "作用時間", uk: "Час активності").into(), format!("{:.0}%", dk.active)),
                        (t!("Средний отклик", "Average response time", ja: "平均応答時間", pt: "Tempo médio de resposta", zh: "平均响应时间", es: "Tiempo medio de respuesta", de: "Durchschnittliche Antwortzeit", fr: "Temps de réponse moyen", tr: "Ortalama yanıt süresi", tw: "平均回應時間", uk: "Середній час відгуку").into(), tf!("{} мс", "{} ms", ja: "{} ms", pt: "{} ms", zh: "{} ms", es: "{} ms", tw: "{} 毫秒", uk: "{} мс", dec(dk.ms as f64, 1))),
                        (t!("Скорость чтения", "Read speed", ja: "読み取り速度", pt: "Velocidade de leitura", zh: "读取速度", es: "Velocidad de lectura", de: "Lesegeschwindigkeit", fr: "Vitesse de lecture", tr: "Okuma hızı", tw: "讀取速度", uk: "Швидкість читання").into(), ms(dk.rd)),
                        (t!("Скорость записи", "Write speed", ja: "書き込み速度", pt: "Velocidade de gravação", zh: "写入速度", es: "Velocidad de escritura", de: "Schreibgeschwindigkeit", fr: "Vitesse d’écriture", tr: "Yazma hızı", tw: "寫入速度", uk: "Швидкість запису").into(), ms(dk.wr)),
                    ] },
                    stat_cols: 2,
                    facts: if !full { vec![] } else { vec![
                        (t!("Ёмкость:", "Capacity:", ja: "容量:", pt: "Capacidade:", zh: "容量：", es: "Capacidad:", de: "Kapazität:", fr: "Capacité :", tr: "Kapasite:", tw: "容量：", uk: "Ємність:").into(), gb(info.capacity.max(dk.formatted))),
                        (t!("Форматированный объём:", "Formatted:", ja: "フォーマット済み:", pt: "Formatada:", zh: "已格式化：", es: "Formateado:", de: "Formatiert:", fr: "Formaté :", tr: "Biçimlendirilmiş:", tw: "已格式化：", uk: "Відформатований обсяг:").into(), gb(dk.formatted)),
                        (t!("Системный диск:", "System disk:", ja: "システム ディスク:", pt: "Disco do sistema:", zh: "系统盘：", es: "Disco del sistema:", de: "Systemdatenträger:", fr: "Disque système :", tr: "Sistem diski:", tw: "系統磁碟：", uk: "Системний диск:").into(), if system { t!("Да", "Yes", ja: "はい", pt: "Sim", zh: "是", es: "Sí", de: "Ja", fr: "Oui", tr: "Evet", tw: "是", uk: "Так") } else { t!("Нет", "No", ja: "いいえ", pt: "Não", zh: "否", es: "No", de: "Nein", fr: "Non", tr: "Hayır", tw: "否", uk: "Ні") }.into()),
                        (t!("Файл подкачки:", "Page file:", ja: "ページ ファイル:", pt: "Arquivo de paginação:", zh: "页面文件：", es: "Archivo de paginación:", de: "Auslagerungsdatei:", fr: "Fichier d’échange :", tr: "Sayfalama dosyası:", tw: "分頁檔：", uk: "Файл підкачки:").into(), if system { t!("Да", "Yes", ja: "はい", pt: "Sim", zh: "是", es: "Sí", de: "Ja", fr: "Oui", tr: "Evet", tw: "是", uk: "Так") } else { t!("Нет", "No", ja: "いいえ", pt: "Não", zh: "否", es: "No", de: "Nein", fr: "Non", tr: "Hayır", tw: "否", uk: "Ні") }.into()),
                        (t!("Тип:", "Type:", ja: "種類:", pt: "Tipo:", zh: "类型：", es: "Tipo:", de: "Typ:", fr: "Type :", tr: "Tür:", tw: "類型：", uk: "Тип:").into(), kind_txt),
                    ] },
                    thumb: None,
                    composition: None,
                });
            }

            PerfKind::Nic(i) => {
                let n = &d.nics[i];
                let title = nic_titles[i].clone();
                let (rx, tx) = (last(&n.s_rx), last(&n.s_tx));
                let ymax = n.s_rx.iter().chain(n.s_tx.iter()).cloned().fold(1000.0f32, f32::max) * 1.15;
                let conn = conn_name(&n.name);
                v.push(PerfItem {
                    kind,
                    title: title.clone(),
                    line1: conn.into(),
                    line2: tf!("О: {} П: {}", "S: {} R: {}", ja: "送: {} 受: {}", pt: "E: {} R: {}", zh: "发送：{} 接收：{}", es: "Env.: {} Rec.: {}", fr: "E : {} R : {}", tw: "傳送：{} 接收：{}", uk: "В: {} О: {}", rate(tx), rate(rx)),
                    graphs: vec![GraphSpec { label: t!("Пропускная способность", "Throughput", ja: "スループット", pt: "Taxa de transferência", zh: "吞吐量", es: "Rendimiento", de: "Durchsatz", fr: "Débit", tr: "Verim", tw: "輸送量", uk: "Пропускна здатність").into(), right: rate(ymax), series: vec![(&n.s_rx, col(3)), (&n.s_tx, col(3).lerp(Rgb(255, 255, 255), 0.4))], shade: None, ymax }],
                    layout: GLayout::Single,
                    big_title: title,
                    device: n.name.clone(),
                    stats: if !full { vec![] } else { vec![(t!("Отправка", "Send", ja: "送信", pt: "Enviar", zh: "发送", es: "Enviar", de: "Senden", fr: "Envoyés", tr: "Gönder", tw: "傳送", uk: "Надсилання").into(), rate(tx)), (t!("Получение", "Receive", ja: "受信", pt: "Receber", zh: "接收", es: "Recibir", de: "Empfangen", fr: "Reçus", tr: "Al", tw: "接收", uk: "Отримання").into(), rate(rx))] },
                    stat_cols: 2,
                    facts: if !full { vec![] } else { vec![(t!("Имя адаптера:", "Adapter name:", ja: "アダプター名:", pt: "Nome do adaptador:", zh: "适配器名称：", es: "Nombre del adaptador:", de: "Adaptername:", fr: "Nom de l’adaptateur :", tr: "Bağdaştırıcı adı:", tw: "介面卡名稱：", uk: "Назва адаптера:").into(), n.name.clone()), (t!("Тип подключения:", "Connection type:", ja: "接続の種類:", pt: "Tipo de conexão:", zh: "连接类型：", es: "Tipo de conexión:", de: "Verbindungstyp:", fr: "Type de connexion :", tr: "Bağlantı türü:", tw: "連線類型：", uk: "Тип підключення:").into(), conn.into()), (t!("Скорость канала:", "Link speed:", ja: "リンク速度:", pt: "Velocidade do link:", zh: "链接速度：", es: "Velocidad de vínculo:", de: "Verbindungsgeschwindigkeit:", fr: "Vitesse de liaison :", tr: "Bağlantı hızı:", tw: "連結速度：", uk: "Швидкість каналу:").into(), tf!("{:.0} Мбит/с", "{:.0} Mbps", ja: "{:.0} Mbps", pt: "{:.0} Mbps", zh: "{:.0} Mbps", es: "{:.0} Mbps", de: "{:.0} Mbit/s", fr: "{ :.0} Mbps", tw: "{:.0} Mbps", uk: "{:.0} Мбіт/с", n.bw / 1e6))] },
                    thumb: None,
                    composition: None,
                });
            }
            PerfKind::Gpu(i) if d.gpus[i].adapter.npu => v.push(super::perf_npu::item(d, i, col(4), full)),
            PerfKind::Gpu(i) => {
                let g = &d.gpus[i];
                let a = &g.adapter;
                let vram = a.dedicated.max(g.reg.vram);
                let shared_total = a.shared;
                let temp = g.temp.map(|t| format!("{} °C", dec(t as f64, 0)));
                let name = a.name.clone();
                let title = format!("GPU {i}");
                let vram_mb = (vram >> 20).max(1) as f32;
                v.push(PerfItem {
                    kind,
                    title: title.clone(),
                    line1: name.clone(),
                    line2: match &temp {
                        Some(t) => format!("{:.0}% ({t})", g.util),
                        None => format!("{:.0}%", g.util),
                    },
                    graphs: vec![
                        gspec("3D", "100%", &g.series.g3d, col(4), 100.0),
                        gspec(t!("Копирование", "Copy", ja: "コピー", pt: "Copiar", zh: "复制", es: "Copia", de: "Kopieren", fr: "Copie", tr: "Kopyala", tw: "複製", uk: "Копіювання"), "100%", &g.series.gcopy, col(4), 100.0),
                        gspec(t!("Видеокодирование", "Video encode", ja: "ビデオ エンコード", pt: "Codificação de vídeo", zh: "视频编码", es: "Codificación de video", de: "Videocodierung", fr: "Encodage vidéo", tr: "Video kodlama", tw: "視訊編碼", uk: "Кодування відео"), "100%", &g.series.genc, col(4), 100.0),
                        gspec(t!("Видеодекодирование", "Video decode", ja: "ビデオ デコード", pt: "Decodificação de vídeo", zh: "视频解码", es: "Decodificación de video", de: "Videodecodierung", fr: "Décodage vidéo", tr: "Video çözme", tw: "視訊解碼", uk: "Декодування відео"), "100%", &g.series.gdec, col(4), 100.0),
                        gspec(t!("Использование выделенной памяти GPU", "Dedicated GPU memory usage", ja: "専用 GPU メモリ使用量", pt: "Uso de memória dedicada da GPU", zh: "专用 GPU 内存使用量", es: "Uso de memoria de GPU dedicada", de: "Auslastung des dedizierten GPU-Speichers", fr: "Utilisation de la mémoire dédiée du GPU", tr: "Ayrılmış GPU belleği kullanımı", tw: "專用 GPU 記憶體使用量", uk: "Використання виділеної пам'яті GPU"), &gb(vram), &g.series.ded, col(4), vram_mb),
                        gspec(t!("Использование общей памяти GPU", "Shared GPU memory usage", ja: "共有 GPU メモリ使用量", pt: "Uso de memória compartilhada da GPU", zh: "共享 GPU 内存使用量", es: "Uso de memoria de GPU compartida", de: "Auslastung des gemeinsam genutzten GPU-Speichers", fr: "Utilisation de la mémoire partagée du GPU", tr: "Paylaşılan GPU belleği kullanımı", tw: "共用 GPU 記憶體使用量", uk: "Використання спільної пам'яті GPU"), &gb(shared_total), &g.series.shr, col(4), (shared_total >> 20).max(1) as f32),
                    ],
                    layout: GLayout::Grid,
                    big_title: title,
                    device: name.clone(),
                    stats: if !full { vec![] } else { vec![
                        (t!("Использование", "Utilization", ja: "使用率", pt: "Utilização", zh: "利用率", es: "Uso", de: "Auslastung", fr: "Utilisation", tr: "Kullanım", tw: "使用率", uk: "Використання").into(), format!("{:.0}%", g.util)),
                        (t!("Общая память GPU", "Shared GPU memory", ja: "共有 GPU メモリ", pt: "Memória compartilhada da GPU", zh: "共享 GPU 内存", es: "Memoria de GPU compartida", de: "Gemeinsam genutzter GPU-Speicher", fr: "Mémoire partagée du GPU", tr: "Paylaşılan GPU belleği", tw: "共用 GPU 記憶體", uk: "Спільна пам'ять GPU").into(), format!("{}/{}", dec(g.shr_used as f64 / 1_073_741_824.0, 1), gb(shared_total))),
                        (t!("Память GPU", "GPU memory", ja: "GPU メモリ", pt: "Memória da GPU", zh: "GPU 内存", es: "Memoria de GPU", de: "GPU-Speicher", fr: "Mémoire du GPU", tr: "GPU belleği", tw: "GPU 記憶體", uk: "Пам'ять GPU").into(), format!("{}/{}", dec((g.ded_used + g.shr_used) as f64 / 1_073_741_824.0, 1), gb(vram + shared_total))),
                        (t!("Температура GPU", "GPU temperature", ja: "GPU 温度", pt: "Temperatura da GPU", zh: "GPU 温度", es: "Temperatura de la GPU", de: "GPU-Temperatur", fr: "Température du GPU", tr: "GPU sıcaklığı", tw: "GPU 溫度", uk: "Температура GPU").into(), temp.clone().unwrap_or_else(|| "—".into())),
                    ] },
                    stat_cols: 2,
                    facts: if !full { vec![] } else {
                        let dash = |s: &str| if s.is_empty() { "—".to_string() } else { s.to_string() };
                        vec![
                            (t!("Выделенная память GPU:", "Dedicated GPU memory:", ja: "専用 GPU メモリ:", pt: "Memória dedicada da GPU:", zh: "专用 GPU 内存：", es: "Memoria de GPU dedicada:", de: "Dedizierter GPU-Speicher:", fr: "Mémoire dédiée du GPU :", tr: "Ayrılmış GPU belleği:", tw: "專用 GPU 記憶體：", uk: "Виділена пам'ять GPU:").into(), format!("{}/{}", dec(g.ded_used as f64 / 1_073_741_824.0, 1), gb(vram))),
                            (t!("Версия драйвера:", "Driver version:", ja: "ドライバーのバージョン:", pt: "Versão do driver:", zh: "驱动程序版本：", es: "Versión del controlador:", de: "Treiberversion:", fr: "Version du pilote :", tr: "Sürücü sürümü:", tw: "驅動程式版本：", uk: "Версія драйвера:").into(), dash(&g.reg.driver_version)),
                            (t!("Дата разработки:", "Driver date:", ja: "ドライバーの日付:", pt: "Data do driver:", zh: "驱动程序日期：", es: "Fecha del controlador:", de: "Treiberdatum:", fr: "Date du pilote :", tr: "Sürücü tarihi:", tw: "驅動程式日期：", uk: "Дата драйвера:").into(), if g.reg.driver_date.is_empty() { "—".into() } else { ru_date(&g.reg.driver_date) }),
                            (t!("Версия DirectX:", "DirectX version:", ja: "DirectX のバージョン:", pt: "Versão do DirectX:", zh: "DirectX 版本：", es: "Versión de DirectX:", de: "DirectX-Version:", fr: "Version de DirectX :", tr: "DirectX sürümü:", tw: "DirectX 版本：", uk: "Версія DirectX:").into(), dash(&a.dx)),
                            (t!("Физическое расположение:", "Physical location:", ja: "物理的な場所:", pt: "Local físico:", zh: "物理位置：", es: "Ubicación física:", de: "Physischer Standort:", fr: "Emplacement physique :", tr: "Fiziksel konum:", tw: "實體位置：", uk: "Фізичне розташування:").into(), dash(&a.location)),
                        ]
                    },
                    thumb: None,
                    composition: None,
                });
            }
        }
    }
    v
}

