//! What the butler says to its owner, in the UI language (`t!` / `tf!`). The ledger and the model work in English
//! (`Finding::what`); a toast, `--status` and a rule error are translated here.
use crate::{detect::{Finding, Kind, Level}, rules::{ErrKind, ParseErr}};
use winrust_common::{t, tf};

/// The toasts' sender, as Windows' notification settings list it.
pub const AUMID: &str = "WinRust.Butler";

pub fn title() -> &'static str {
    t!("AI-дворецкий", "AI butler", ja: "AI バトラー", pt: "Mordomo de IA", zh: "AI 管家", cs: "AI komorník", es: "Mayordomo de IA", de: "KI-Butler", fr: "Majordome IA", tr: "Yapay zekâ uşak", tw: "AI 管家", ko: "AI 집사", uk: "AI-дворецький", ar: "الخادم الذكي", pl: "AI kamerdyner")
}

fn attention() -> &'static str {
    t!("требует внимания", "needs attention", ja: "要注意", pt: "precisa de atenção", zh: "需要关注", cs: "vyžaduje pozornost", es: "requiere atención", de: "braucht Aufmerksamkeit", fr: "demande attention", tr: "ilgi istiyor", tw: "需要關注", ko: "주의가 필요함", uk: "потребує уваги", ar: "يحتاج انتباهك", pl: "wymaga uwagi")
}

pub fn back_to_normal() -> &'static str {
    t!("Снова в порядке", "Back to normal", ja: "正常に戻りました", pt: "De volta ao normal", zh: "已恢复正常", cs: "Zase v pořádku", es: "Vuelve a la normalidad", de: "Wieder normal", fr: "Retour à la normale", tr: "Yine normal", tw: "已恢復正常", ko: "정상으로 돌아왔습니다", uk: "Знову в порядку", ar: "عاد إلى طبيعته", pl: "Znowu w porządku")
}

pub fn review_title() -> &'static str {
    t!("Отчёт за сутки", "Daily review", ja: "1日分のレポート", pt: "Resumo do dia", zh: "每日巡检", cs: "Denní přehled", es: "Resumen del día", de: "Tagesbericht", fr: "Bilan de la journée", tr: "Günlük özet", tw: "每日巡檢", ko: "일일 점검", uk: "Підсумок за добу", ar: "مراجعة اليوم", pl: "Podsumowanie dnia")
}

// ---------- the short labels of --once, --status and --set ----------

pub fn nothing_to_report() -> &'static str {
    t!("Нечего сообщать: всё в порядке", "Nothing to report: all is well", ja: "報告することはありません：すべて正常です", pt: "Nada a relatar: está tudo bem", zh: "无可报告：一切正常", cs: "Nic k hlášení: vše je v pořádku", es: "Nada que informar: todo está bien", de: "Nichts zu berichten: alles in Ordnung", fr: "Rien à signaler : tout va bien", tr: "Raporlanacak bir şey yok: her şey yolunda", tw: "無可回報：一切正常", ko: "보고할 내역 없음: 모두 정상입니다", uk: "Немає що доповідати: все в порядку", ar: "لا شيء للإبلاغ: كل شيء على ما يرام", pl: "Nic do zgłoszenia: wszystko w porządku")
}

pub fn no_state() -> &'static str {
    t!("Файла состояния ещё нет: резидентный процесс ещё не писал его", "No state file yet: the resident butler has not written one", ja: "状態ファイルはまだありません：常駐プロセスがまだ書いていません", pt: "Ainda sem arquivo de estado: o processo residente ainda não escreveu um", zh: "还没有状态文件：常驻进程尚未写过", cs: "Stavový soubor ještě není: rezidentní proces jej ještě neopsal", es: "Aún no hay archivo de estado: el proceso residente aún no lo ha escrito", de: "Noch keine Zustandsdatei: der residente Prozess hat noch keine geschrieben", fr: "Pas encore de fichier d'état : le processus résident n'en a pas écrit", tr: "Henüz durum dosyası yok: yerleşik süreç henüz yazmadı", tw: "尚無狀態檔案：常駐行程尚未寫入", ko: "상태 파일이 아직 없습니다: 상주 프로세스가 아직 쓰지 않았습니다", uk: "Файла стану ще немає: резидентний процес ще не писав його", ar: "لا يوجد ملف حالة بعد: العملية المقيمة لم تكتبه بعد", pl: "Brak pliku stanu: proces rezydentny jeszcze go nie zapisał")
}

pub fn snapshot_age(age: u64) -> String {
    tf!("снимок {age} с назад", "snapshot {age} s ago", ja: "{age} 秒前のスナップショット", pt: "instantâneo de há {age} s", zh: "{age} 秒前的快照", cs: "snímek před {age} s", es: "instante de hace {age} s", de: "Stand vor {age} s", fr: "instantané il y a {age} s", tr: "{age} sn önceki anlık görüntü", tw: "{age} 秒前的快照", ko: "{age}초 전 스냅샷", uk: "знімок {age} с тому", ar: "لقطة قبل {age} ث", pl: "migawka sprzed {age} s")
}

pub fn levels() -> &'static str {
    t!("уровни", "levels", ja: "状態", pt: "níveis", zh: "各指标", cs: "úrovně", es: "niveles", de: "Stufen", fr: "niveaux", tr: "düzeyler", tw: "各指標", ko: "수준", uk: "рівні", ar: "المستويات", pl: "poziomy")
}

pub fn ai_reachable() -> &'static str {
    t!("модель на связи", "model reachable", ja: "モデルに接続できます", pt: "modelo acessível", zh: "模型可连接", cs: "model dostupný", es: "modelo accesible", de: "Modell erreichbar", fr: "modèle joignable", tr: "modele erişilebiliyor", tw: "模型可連線", ko: "모델 연결 가능", uk: "модель доступна", ar: "النموذج متاح", pl: "model dostępny")
}

pub fn ai_unavailable() -> &'static str {
    t!("модель недоступна", "model unavailable", ja: "モデルに接続できません", pt: "modelo indisponível", zh: "模型不可用", cs: "model nedostupný", es: "modelo no disponible", de: "Modell nicht erreichbar", fr: "modèle indisponible", tr: "model kullanılamıyor", tw: "模型無法使用", ko: "모델 사용 불가", uk: "модель недоступна", ar: "النموذج غير متاح", pl: "model niedostępny")
}

pub fn ai_off() -> &'static str {
    t!("модель не настроена", "no model configured", ja: "モデルが設定されていません", pt: "nenhum modelo configurado", zh: "未配置模型", cs: "model není nastaven", es: "sin modelo configurado", de: "kein Modell eingerichtet", fr: "aucun modèle configuré", tr: "model yapılandırılmadı", tw: "未設定模型", ko: "모델이 구성되지 않음", uk: "модель не налаштована", ar: "لم يُضبط نموذج", pl: "brak skonfigurowanego modelu")
}

pub fn did() -> &'static str {
    t!("Сделано:", "Did:", ja: "実行:", pt: "Feito:", zh: "已执行:", cs: "Učiněno:", es: "Hecho:", de: "Getan:", fr: "Fait :", tr: "Yapıldı:", tw: "已執行:", ko: "실행:", uk: "Зроблено:", ar: "تم:", pl: "Zrobiono:")
}

pub fn event_label() -> &'static str {
    t!("журнал", "log", ja: "ログ", pt: "log", zh: "日志", cs: "protokol", es: "registro", de: "Protokoll", fr: "journal", tr: "günlük", tw: "記錄", ko: "로그", uk: "журнал", ar: "السجل", pl: "dziennik")
}

/// The model's answer as `--once --ask` prints it.
pub fn ai_cause(c: &str) -> String {
    tf!("причина: {c}", "cause: {c}", ja: "原因：{c}", pt: "causa: {c}", zh: "原因：{c}", cs: "příčina: {c}", es: "causa: {c}", de: "Ursache: {c}", fr: "cause : {c}", tr: "neden: {c}", tw: "原因：{c}", ko: "원인: {c}", uk: "причина: {c}", ar: "السبب: {c}", pl: "przyczyna: {c}")
}

pub fn ai_advice(a: &str) -> String {
    tf!("что делать: {a}", "what to do: {a}", ja: "対処：{a}", pt: "o que fazer: {a}", zh: "建议：{a}", cs: "co dělat: {a}", es: "qué hacer: {a}", de: "zu tun: {a}", fr: "à faire : {a}", tr: "yapılacak: {a}", tw: "建議：{a}", ko: "조치: {a}", uk: "що робити: {a}", ar: "المطلوب: {a}", pl: "co robić: {a}")
}

/// A proposal, written down and never run.
pub fn ai_proposes(t: &str) -> String {
    tf!("предлагает {t}", "proposes {t}", ja: "{t} を提案", pt: "propõe {t}", zh: "建议执行 {t}", cs: "navrhuje {t}", es: "propone {t}", de: "schlägt {t} vor", fr: "propose {t}", tr: "{t} öneriyor", tw: "建議 {t}", ko: "{t} 제안", uk: "пропонує {t}", ar: "يقترح {t}", pl: "proponuje {t}")
}

pub fn ai_failed(e: &str) -> String {
    tf!("нет ответа: {e}", "no answer: {e}", ja: "応答なし：{e}", pt: "sem resposta: {e}", zh: "没有回答：{e}", cs: "bez odpovědi: {e}", es: "sin respuesta: {e}", de: "keine Antwort: {e}", fr: "pas de réponse : {e}", tr: "yanıt yok: {e}", tw: "沒有回答：{e}", ko: "응답 없음: {e}", uk: "без відповіді: {e}", ar: "لا إجابة: {e}", pl: "bez odpowiedzi: {e}")
}

pub fn boot_label() -> &'static str {
    t!("загрузка", "boot", ja: "起動", pt: "inicialização", zh: "开机", cs: "spuštění", es: "arranque", de: "Start", fr: "démarrage", tr: "açılış", tw: "開機", ko: "부팅", uk: "завантаження", ar: "الإقلاع", pl: "rozruch")
}

pub fn usual_label() -> &'static str {
    t!("обычно", "usually", ja: "普段", pt: "o habitual", zh: "平时", cs: "obvykle", es: "lo habitual", de: "sonst", fr: "d'habitude", tr: "normalde", tw: "平常", ko: "보통", uk: "зазвичай", ar: "المعتاد", pl: "zwykle")
}

pub fn no_rules() -> &'static str {
    t!("Файла правил ещё нет: дворецкий напишет его с шаблоном при первом запуске", "No rules file yet: the butler writes one with a template at its first start", ja: "ルールファイルはまだありません：バトラーが最初の起動時にテンプレート付きで書きます", pt: "Ainda sem ficheiro de regras: o mordomo escreve um com um modelo na primeira execução", zh: "还没有规则文件：管家首次运行时会写入一份带模板的", cs: "Soubor pravidel ještě neexistuje: komorní ho při prvním spuštění napíše se šablonou", es: "Aún no hay archivo de reglas: el mayordomo escribe uno con una plantilla al arrancar por primera vez", de: "Noch keine Regeldatei: Der Butler schreibt sie beim ersten Start mit einer Vorlage", fr: "Pas encore de fichier de règles : le majordome en écrit un avec un modèle au premier démarrage", tr: "Henüz kural dosyası yok: uşak ilk çalıştığında bir şablonla yazar", tw: "還沒有規則檔案：管家首次執行時會寫入一份範本", ko: "아직 규칙 파일이 없습니다: 집사가 처음 실행될 때 템플릿과 함께 씁니다", uk: "Файла правил ще немає: дворецький напише його з шаблоном при першому запуску", ar: "لا يوجد ملف قواعد بعد: يكتبه الخادم مع قالب عند أول تشغيل", pl: "Pliku reguł jeszcze nie ma: kamerdyner zapisze go z szablonem przy pierwszym uruchomieniu")
}

pub fn set_usage() -> &'static str {
    t!("ожидалось ключ=значение, получено", "expected key=value, got", ja: "キー=値 を期待しましたが、来たのは", pt: "esperado chave=valor, recebido", zh: "应为 键=值，得到", cs: "očekáváno klíč=hodnota, obdrženo", es: "se esperaba clave=valor, recibido", de: "Schlüssel=Wert erwartet, bekommen", fr: "clé=valeur attendu, reçu", tr: "anahtar=değer bekleniyordu, gelen", tw: "應為 鍵=值，得到", ko: "키=값이 필요하지만 받은 것", uk: "очікувалося ключ=значення, отримано", ar: "المتوقع مفتاح=قيمة، والمستلم", pl: "oczekiwano klucz=wartość, otrzymano")
}

pub fn set_unknown() -> &'static str {
    t!("неизвестный ключ:", "unknown key:", ja: "不明なキー:", pt: "chave desconhecida:", zh: "未知的键:", cs: "neznámý klíč:", es: "clave desconocida:", de: "unbekannter Schlüssel:", fr: "clé inconnue :", tr: "bilinmeyen anahtar:", tw: "未知的鍵:", ko: "알 수 없는 키:", uk: "невідомий ключ:", ar: "مفتاح غير معروف:", pl: "nieznany klucz:")
}

pub fn cleaned(drive: char, mb: u64) -> String {
    tf!("Очистил диск {drive}: освободилось {mb} МБ", "Cleaned drive {drive}: {mb} MB freed", ja: "ドライブ {drive} を掃除しました：{mb} MB 空きました", pt: "Unidade {drive} limpa: {mb} MB liberados", zh: "已清理磁盘 {drive}：释放 {mb} MB", cs: "Disk {drive} vyčištěn: uvolněno {mb} MB", es: "Unidad {drive} limpiada: {mb} MB liberados", de: "Laufwerk {drive} gesäubert: {mb} MB frei", fr: "Disque {drive} nettoyé : {mb} Mo libérés", tr: "{drive} sürücüsü temizlendi: {mb} MB boşaltıldı", tw: "已清理磁碟 {drive}：釋放 {mb} MB", ko: "{drive} 드라이브 정리 완료: {mb} MB 확보", uk: "Очистив диск {drive}: звільнилося {mb} МБ", ar: "تم تنظيف المحرك {drive}: تحرر {mb} ميغابايت", pl: "Wyczyszczono dysk {drive}: zwolniono {mb} MB")
}

/// One line for a toast: the finding in the UI language, with its numbers.
pub fn headline(f: &Finding) -> String {
    let num = |n: &str| f.detail(n).unwrap_or("0").to_string();
    match f.kind {
        Kind::DiskFree => {
            let d = f.key.rsplit(':').next().unwrap_or("?");
            tf!("Диск {d}: заканчивается место", "Drive {d}: low on space", ja: "ドライブ {d}：空き容量が少なくなっています", pt: "Unidade {d}: pouco espaço", zh: "磁盘 {d}：空间不足", cs: "Disk {d}: dochází místo", es: "Unidad {d}: poco espacio", de: "Laufwerk {d}: wenig Platz", fr: "Disque {d} : espace insuffisant", tr: "{d} sürücüsü: alan azalıyor", tw: "磁碟 {d}：空間不足", ko: "{d} 드라이브: 공간 부족", uk: "Диск {d}: закінчується місце", ar: "المحرك {d}: المساحة на وشك النفاد", pl: "Dysk {d}: mało miejsca")
        }
        Kind::DiskTrend => {
            let h = num("hours_to_crit").parse::<i64>().unwrap_or(0);
            let d = f.key.rsplit(':').next().unwrap_or("?");
            tf!("Диск {d} заполнится примерно через {h} ч", "Drive {d} will be full in about {h} h", ja: "ドライブ {d} は約 {h} 時間後に満杯になります", pt: "A unidade {d} ficará cheia em cerca de {h} h", zh: "磁盘 {d} 大约 {h} 小时后将满", cs: "Disk {d} se zaplní přibližně za {h} h", es: "La unidad {d} se llenará en unas {h} h", de: "Laufwerk {d} ist in etwa {h} h voll", fr: "Disque {d} : plein dans environ {h} h", tr: "{d} sürücüsü yaklaşık {h} saat içinde dolacak", tw: "磁碟 {d} 約 {h} 小時後將滿", ko: "{d} 드라이브가 약 {h}시간 후 가득 찹니다", uk: "Диск {d} заповниться приблизно через {h} год", ar: "المحرك {d} سيمتلئ خلال {h} ساعة تقريبًا", pl: "Dysk {d} zapełni się za ok. {h} godz.")
        }
        Kind::Mem => {
            let pct = num("mem_pct");
            tf!("Память почти заполнена: {pct}%", "Memory is nearly full: {pct}%", ja: "メモリがほぼ満杯です：{pct}%", pt: "A memória está quase cheia: {pct}%", zh: "内存几乎用满：{pct}%", cs: "Paměť je téměř plná: {pct} %", es: "La memoria está casi llena: {pct} %", de: "Der Arbeitsspeicher ist fast voll: {pct} %", fr: "La mémoire est presque pleine : {pct} %", tr: "Bellek neredeyse dolu: %{pct}", tw: "記憶體幾乎已滿：{pct}%", ko: "메모리가 거의 찼습니다: {pct}%", uk: "Пам'ять майже заповнена: {pct}%", ar: "الذاكرة شبه ممتلئة: {pct}٪", pl: "Pamięć jest prawie pełna: {pct}%")
        }
        Kind::Cpu => {
            let pct = num("cpu_mean_10m");
            tf!("Процессор загружен на {pct}% уже десять минут", "The CPU has been at {pct}% for ten minutes", ja: "CPU が10分間 {pct}% で稼働しています", pt: "A CPU está em {pct}% há dez minutos", zh: "CPU 已连续十分钟占用 {pct}%", cs: "Procesor je deset minut na {pct} %", es: "La CPU lleva diez minutos al {pct} %", de: "Die CPU ist seit zehn Minuten bei {pct} %", fr: "Le processeur est à {pct} % depuis dix minutes", tr: "CPU on dakikadır %{pct}'de", tw: "CPU 已十分鐘維持在 {pct}%", ko: "CPU가 10분째 {pct}%입니다", uk: "Процесор завантажений на {pct}% вже десять хвилин", ar: "المعالج عند {pct}٪ منذ عشر دقائق", pl: "Procesor od dziesięciu minut na {pct}%")
        }
        Kind::Anomaly if f.key.ends_with("cpu") => {
            let pct = num("cpu_pct");
            tf!("Процессор занят больше обычного для этого времени ({pct}%)", "The CPU is busier than usual for this time of week ({pct}%)", ja: "CPU がこの時間帯としては珍しく高負荷です（{pct}%）", pt: "A CPU está mais ocupada do que o normal para esta hora ({pct}%)", zh: "CPU 比本周此时通常情况更忙（{pct}%）", cs: "Procesor je pro tuto dobu neobvykle vytížený ({pct} %)", es: "La CPU está más ocupada de lo habitual a esta hora ({pct} %)", de: "Die CPU ist für diese Zeit ungewöhnlich beschäftigt ({pct} %)", fr: "Le processeur est plus chargé qu'à l'habitude à cette heure ({pct} %)", tr: "CPU bu saat için alışılmadık şekilde meşgul (%{pct})", tw: "CPU 比本週此時通常情況更忙（{pct}%）", ko: "CPU가 이 시간대치고 바쁩니다 ({pct}%)", uk: "Процесор зайнятий більше звичайного для цього часу ({pct}%)", ar: "المعالج أكثر انشغالًا من المعتاد في هذا الوقت ({pct}٪)", pl: "Procesor jest bardziej zajęty niż zwykle o tej porze ({pct}%)")
        }
        Kind::Anomaly => {
            let mb = num("net_kb").parse::<u64>().unwrap_or(0) / 1024;
            tf!("Сетевой трафик необычно велик для этого времени ({mb} МБ/мин)", "Network traffic is unusually heavy for this time of week ({mb} MB/min)", ja: "この時間帯としては珍しく通信量が多いです（{mb} MB/分）", pt: "O tráfego de rede está incomumente alto para esta hora ({mb} MB/min)", zh: "网络流量比本周此时通常情况高得多（{mb} MB/分钟）", cs: "Síťový provoz je pro tuto dobu neobvykle vysoký ({mb} MB/min)", es: "El tráfico de red es inusualmente alto a esta hora ({mb} MB/min)", de: "Der Netzwerkverkehr ist für diese Zeit ungewöhnlich hoch ({mb} MB/min)", fr: "Le trafic réseau est inhabituellement élevé pour cette heure ({mb} Mo/min)", tr: "Ağ trafiği bu saat için alışılmadık şekilde yüksek ({mb} MB/dk)", tw: "網路流量比本週此時通常情況高得多（{mb} MB/分）", ko: "네트워크 트래픽이 이 시간대치고 많습니다 ({mb} MB/분)", uk: "Мережевий трафік незвично великий для цього часу ({mb} МБ/хв)", ar: "حركة الشبكة أعلى من المعتاد في هذا الوقت ({mb} ميغابايت/دقيقة)", pl: "Ruch sieciowy jest nietypowo duży jak na tę porę ({mb} MB/min)")
        }
        Kind::Event => {
            let (p, id) = event_name(f);
            tf!("Системный журнал: {p}, событие {id}", "Event log: {p}, event {id}", ja: "イベント ログ: {p}、イベント {id}", pt: "Log de eventos: {p}, evento {id}", zh: "系统事件日志：{p}，事件 {id}", cs: "Protokol událostí: {p}, událost {id}", es: "Registro de eventos: {p}, evento {id}", de: "Ereignisprotokoll: {p}, Ereignis {id}", fr: "Journal des événements : {p}, événement {id}", tr: "Olay günlüğü: {p}, olay {id}", tw: "事件記錄檔：{p}，事件 {id}", ko: "이벤트 로그: {p}, 이벤트 {id}", uk: "Журнал подій: {p}, подія {id}", ar: "سجل الأحداث: {p}، الحدث {id}", pl: "Dziennik zdarzeń: {p}, zdarzenie {id}")
        }
        Kind::Burst => {
            let n = num("count");
            let p = f.key.trim_start_matches("burst:").rsplit_once(':').map_or(f.key.as_str(), |(a, _)| a).to_string();
            tf!("{n} ошибок от {p} за пятнадцать минут", "{n} errors from {p} in fifteen minutes", ja: "15分間で {p} のエラーが {n} 件", pt: "{n} erros de {p} em quinze minutos", zh: "{p} 在十五分钟内报错 {n} 次", cs: "{n} chyb od {p} za patnáct minut", es: "{n} errores de {p} en quince minutos", de: "{n} Fehler von {p} in fünfzehn Minuten", fr: "{n} erreurs de {p} en quinze minutes", tr: "On beş dakikada {p} kaynağından {n} hata", tw: "{p} 在十五分鐘內出現 {n} 個錯誤", ko: "15분 동안 {p} 오류 {n}건", uk: "{n} помилок від {p} за п'ятнадцять хвилин", ar: "{n} أخطاء من {p} خلال خمس عشرة دقيقة", pl: "{n} błędów od {p} w ciągu kwadransa")
        }
        Kind::Crash => {
            let app = f.key.trim_start_matches("crash:").to_string();
            if f.what.contains("stopped answering") {
                tf!("{app} (программа WinRust) перестал отвечать и был закрыт", "{app}, a WinRust program, stopped answering and was closed", ja: "{app}（WinRust のプログラム）が応答しなくなり、終了されました", pt: "{app}, um programa do WinRust, parou de responder e foi fechado", zh: "WinRust 程序 {app} 无响应并被关闭", cs: "{app} (program WinRust) přestal odpovídat a byl zavřen", es: "{app}, un programa de WinRust, dejó de responder y se cerró", de: "{app}, ein WinRust-Programm, reagierte nicht mehr und wurde geschlossen", fr: "{app}, un programme WinRust, ne répondait plus et a été fermé", tr: "WinRust programı {app} yanıt vermedi ve kapatıldı", tw: "WinRust 程式 {app} 沒有回應並被關閉", ko: "WinRust 프로그램 {app}이(가) 응답하지 않아 종료되었습니다", uk: "{app} (програма WinRust) перестала відповідати і була закрита", ar: "{app}، أحد برامج WinRust، توقف عن الاستجابة وأُغلق", pl: "{app}, program WinRust, przestał odpowiadać i został zamknięty")
            } else {
                tf!("{app} (программа WinRust) упала", "{app}, a WinRust program, crashed", ja: "{app}（WinRust のプログラム）がクラッシュしました", pt: "{app}, um programa do WinRust, travou", zh: "WinRust 程序 {app} 崩溃了", cs: "{app} (program WinRust) spadl", es: "{app}, un programa de WinRust, se bloqueó", de: "{app}, ein WinRust-Programm, ist abgestürzt", fr: "{app}, un programme WinRust, a planté", tr: "WinRust programı {app} çöktü", tw: "WinRust 程式 {app} 當機了", ko: "WinRust 프로그램 {app}이(가) 충돌했습니다", uk: "{app} (програма WinRust) впала", ar: "{app}، أحد برامج WinRust، تعطّل", pl: "{app}, program WinRust, uległ awarii")
            }
        }
        Kind::Runaway => {
            let name = f.key.trim_start_matches("runaway:").to_string();
            let pct = num("cpu_pct");
            tf!("{name} держит {pct}% процессора уже десять минут", "{name} has kept {pct}% of the CPU for ten minutes", ja: "{name} が10分間 CPU を {pct}% 占有しています", pt: "{name} está usando {pct}% da CPU há dez minutos", zh: "{name} 已连续十分钟占用 {pct}% 的 CPU", cs: "{name} drží {pct} % procesoru už deset minut", es: "{name} lleva diez minutos al {pct} % de la CPU", de: "{name} hält die CPU seit zehn Minuten bei {pct} %", fr: "{name} occupe {pct} % du processeur depuis dix minutes", tr: "{name} on dakikadır CPU'nun %{pct}'ini kullanıyor", tw: "{name} 已十分鐘佔用 {pct}% 的 CPU", ko: "{name}이(가) 10분째 CPU를 {pct}% 점유 중입니다", uk: "{name} утримує {pct}% процесора вже десять хвилин", ar: "{name} يشغل {pct}٪ من المعالج منذ عشر دقائق", pl: "{name} od dziesięciu minut zajmuje {pct}% procesora")
        }
        Kind::Boot => {
            let s = num("secs");
            let u = num("usual");
            tf!("Последняя загрузка дошла до входа за {s} с (обычно {u})", "The last boot took {s} s to reach logon (usually {u})", ja: "前回の起動はログオンまで {s} 秒かかりました（普段は {u}）", pt: "A última inicialização levou {s} s até o início de sessão (o habitual é {u})", zh: "上次开机到登录用了 {s} 秒（平时 {u}）", cs: "Poslední spuštění trvalo do přihlášení {s} s (obvykle {u})", es: "El último arranque tardó {s} s en llegar al inicio de sesión (lo habitual: {u})", de: "Der letzte Start brauchte {s} s bis zur Anmeldung (sonst {u})", fr: "Le dernier démarrage a mis {s} s jusqu'à la connexion (d'habitude {u})", tr: "Son açılış oturum açmaya {s} s sürdü (normalde {u})", tw: "上次開機到登入用了 {s} 秒（平常 {u}）", ko: "마지막 부팅이 로그온까지 {s}초 걸렸습니다 (보통 {u}초)", uk: "Останнє завантаження дійшло до входу за {s} с (зазвичай {u})", ar: "استغرق آخر إقلاع {s} ثانية حتى تسجيل الدخول (المعتاد {u})", pl: "Ostatni rozruch trwał do logowania {s} s (zwykle {u})")
        }
        Kind::Leak => {
            let name = f.key.trim_start_matches("leak:").to_string();
            let mb = num("grew_mb");
            // a line of the first rule (before iteration 3) names no window: that rule looked at ten minutes
            let mins = f.detail("minutes").unwrap_or("10").to_string();
            tf!("{name} продолжает расти: +{mb} МБ за {mins} минут, ничего не отдавая", "{name} keeps growing: +{mb} MB in {mins} minutes, nothing given back", ja: "{name} が成長し続けています：{mins}分で +{mb} MB", pt: "{name} continua crescendo: +{mb} MB em {mins} minutos", zh: "{name} 持续增长：{mins} 分钟内增加 {mb} MB，只增不减", cs: "{name} dál roste: +{mb} MB za {mins} minut", es: "{name} sigue creciendo: +{mb} MB en {mins} minutos", de: "{name} wächst weiter: +{mb} MB in {mins} Minuten", fr: "{name} ne cesse de grandir : +{mb} Mo en {mins} minutes", tr: "{name} büyümeye devam ediyor: {mins} dakikada +{mb} MB", tw: "{name} 持續成長：{mins} 分鐘內增加 {mb} MB，只增不減", ko: "{name}이(가) 계속 커지고 있습니다: {mins}분에 +{mb} MB", uk: "{name} продовжує зростати: +{mb} МБ за {mins} хвилин, нічого не віддаючи", ar: "{name} لا يزال ينمو: +{mb} ميغابايت في {mins} دقيقة", pl: "{name} dalej rośnie: +{mb} MB w ciągu {mins} minut")
        }
    }
}

fn event_name(f: &Finding) -> (String, String) {
    let rest = f.key.trim_start_matches("event:");
    let (p, id) = rest.rsplit_once(':').unwrap_or((rest, ""));
    (p.to_string(), id.to_string())
}

/// The second line of a toast: the numbers, the event's own message.
pub fn detail(f: &Finding) -> String {
    match f.kind {
        Kind::DiskFree | Kind::DiskTrend => {
            let gb = |n: &str| f.detail(n).and_then(|v| v.parse::<u64>().ok()).map_or(String::new(), |mb| format!("{:.1}", mb as f64 / 1024.0));
            format!("{} GB / {} GB · {}%", gb("free_mb"), gb("total_mb"), f.detail("pct_free").unwrap_or("?"))
        }
        Kind::Event | Kind::Burst => f.detail("message").filter(|m| !m.is_empty()).map_or_else(|| f.what.clone(), |m| m.chars().take(160).collect()),
        Kind::Crash => f.detail.iter().filter(|(k, _)| k != "log" && k != "message").map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(" "),
        _ => f.what.clone(),
    }
}

/// A toast's title: the alarm word first for what cannot wait.
pub fn toast_title(f: &Finding) -> String {
    if f.level == Level::Crit {
        format!("{}: {}", attention(), title())
    } else {
        title().to_string()
    }
}

pub fn rule_error(e: &ParseErr) -> String {
    let w = e.token.as_str();
    match e.kind {
        ErrKind::UnknownTrigger => tf!("не знаю слова «{w}»: правило начинается с every, at или on", "unknown word '{w}': a rule starts with every, at or on", ja: "「{w}」は不明です：ルールは every、at、on で始まります", pt: "palavra desconhecida '{w}': uma regra começa com every, at ou on", zh: "不认识的词「{w}」：规则以 every、at 或 on 开头", cs: "neznámé slovo „{w}“: pravidlo začíná every, at nebo on", es: "palabra desconocida '{w}': una regla empieza por every, at u on", de: "unbekanntes Wort „{w}“: eine Regel beginnt mit every, at oder on", fr: "mot inconnu « {w} » : une règle commence par every, at ou on", tr: "bilinmeyen kelime '{w}': bir kural every, at veya on ile başlar", tw: "不認識的字「{w}」：規則以 every、at 或 on 開頭", ko: "알 수 없는 단어 '{w}': 규칙은 every, at 또는 on으로 시작합니다", uk: "невідоме слово «{w}»: правило починається з every, at або on", ar: "كلمة غير معروفة '{w}': تبدأ القاعدة بـ every أو at أو on", pl: "nieznane słowo „{w}”: reguła zaczyna się od every, at lub on"),
        ErrKind::BadDuration => tf!("«{w}» — не интервал (30s, 10m, 6h, 1d, 1w)", "'{w}' is not an interval (30s, 10m, 6h, 1d, 1w)", ja: "「{w}」は間隔ではありません（30s、10m、6h、1d、1w）", pt: "'{w}' não é um intervalo (30s, 10m, 6h, 1d, 1w)", zh: "「{w}」不是时间间隔（30s、10m、6h、1d、1w）", cs: "„{w}“ není interval (30s, 10m, 6h, 1d, 1w)", es: "'{w}' no es un intervalo (30s, 10m, 6h, 1d, 1w)", de: "„{w}“ ist kein Intervall (30s, 10m, 6h, 1d, 1w)", fr: "« {w} » n'est pas un intervalle (30s, 10m, 6h, 1d, 1w)", tr: "'{w}' bir aralık değil (30s, 10m, 6h, 1d, 1w)", tw: "「{w}」不是時間間隔（30s、10m、6h、1d、1w）", ko: "'{w}'은(는) 간격이 아닙니다 (30s, 10m, 6h, 1d, 1w)", uk: "«{w}» — не інтервал (30s, 10m, 6h, 1d, 1w)", ar: "'{w}' ليس فترة زمنية (30s، 10m، 6h، 1d، 1w)", pl: "„{w}” nie jest interwałem (30s, 10m, 6h, 1d, 1w)"),
        ErrKind::BadTime => tf!("«{w}» — не время (09:00)", "'{w}' is not a time (09:00)", ja: "「{w}」は時刻ではありません（09:00）", pt: "'{w}' não é um horário (09:00)", zh: "「{w}」不是时间（09:00）", cs: "„{w}“ není čas (09:00)", es: "'{w}' no es una hora (09:00)", de: "„{w}“ ist keine Uhrzeit (09:00)", fr: "« {w} » n'est pas une heure (09:00)", tr: "'{w}' bir saat değil (09:00)", tw: "「{w}」不是時間（09:00）", ko: "'{w}'은(는) 시각이 아닙니다 (09:00)", uk: "«{w}» — не час (09:00)", ar: "'{w}' ليس وقتًا (09:00)", pl: "„{w}” nie jest godziną (09:00)"),
        ErrKind::UnknownEvent => tf!("не знаю события «{w}»", "unknown event '{w}'", ja: "不明なイベント「{w}」", pt: "evento desconhecido '{w}'", zh: "不认识的事件「{w}」", cs: "neznámá událost „{w}“", es: "evento desconocido '{w}'", de: "unbekanntes Ereignis „{w}“", fr: "événement inconnu « {w} »", tr: "bilinmeyen olay '{w}'", tw: "不認識的事件「{w}」", ko: "알 수 없는 이벤트 '{w}'", uk: "невідома подія «{w}»", ar: "حدث غير معروف '{w}'", pl: "nieznane zdarzenie „{w}”"),
        ErrKind::UnknownStep => tf!("не знаю шага «{w}»", "unknown step '{w}'", ja: "不明な手順「{w}」", pt: "passo desconhecido '{w}'", zh: "不认识的步骤「{w}」", cs: "neznámý krok „{w}“", es: "paso desconocido '{w}'", de: "unbekannter Schritt „{w}“", fr: "étape inconnue « {w} »", tr: "bilinmeyen adım '{w}'", tw: "不認識的步驟「{w}」", ko: "알 수 없는 단계 '{w}'", uk: "невідомий крок «{w}»", ar: "خطوة غير معروفة '{w}'", pl: "nieznany krok „{w}”"),
        ErrKind::NeedsText => tf!("«{w}» нужен текст в кавычках", "'{w}' needs a text in quotes", ja: "「{w}」には引用符で囲んだテキストが必要です", pt: "'{w}' precisa de um texto entre aspas", zh: "「{w}」需要引号里的文本", cs: "„{w}“ potřebuje text v uvozovkách", es: "'{w}' necesita un texto entre comillas", de: "„{w}“ braucht einen Text in Anführungszeichen", fr: "« {w} » a besoin d'un texte entre guillemets", tr: "'{w}' için tırnak içinde bir metin gerekli", tw: "「{w}」需要引號內的文字", ko: "'{w}'에는 따옴표로 묶은 텍스트가 필요합니다", uk: "«{w}» потрібен текст у лапках", ar: "'{w}' يحتاج نصًا بين علامات اقتباس", pl: "„{w}” wymaga tekstu w cudzysłowie"),
        ErrKind::NoSteps => t!("у правила нет шагов", "a rule has no steps", ja: "ルールに手順がありません", pt: "a regra não tem passos", zh: "规则没有步骤", cs: "pravidlo nemá žádný krok", es: "la regla no tiene pasos", de: "die Regel hat keine Schritte", fr: "la règle n'a aucune étape", tr: "kuralın adımı yok", tw: "規則沒有步驟", ko: "규칙에 단계가 없습니다", uk: "у правила немає кроків", ar: "القاعدة بلا خطوات", pl: "reguła nie ma kroków").to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(kind: Kind, key: &str, detail: &[(&str, &str)]) -> Finding {
        Finding { kind, key: key.into(), level: Level::Warn, what: "what".into(), detail: detail.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(), quiet: false }
    }

    #[test]
    fn headlines_carry_their_numbers_and_the_alarm_word() {
        // Russian under test: the arms are checked by the compiler for their placeholders
        let d = f(Kind::DiskFree, "disk_free:C", &[("free_mb", "9000"), ("total_mb", "100000"), ("pct_free", "9")]);
        assert_eq!(headline(&d), "Диск C: заканчивается место");
        assert_eq!(headline(&f(Kind::DiskTrend, "disk_trend:D", &[("hours_to_crit", "40")])), "Диск D заполнится примерно через 40 ч");
        assert_eq!(headline(&f(Kind::Mem, "mem", &[("mem_pct", "95")])), "Память почти заполнена: 95%");
        assert_eq!(headline(&f(Kind::Anomaly, "anomaly:net", &[("net_kb", "4096")])), "Сетевой трафик необычно велик для этого времени (4 МБ/мин)");
        assert_eq!(headline(&f(Kind::Event, "event:disk:153", &[])), "Системный журнал: disk, событие 153");
        assert_eq!(headline(&f(Kind::Burst, "burst:foo:5001", &[("count", "5")])), "5 ошибок от foo за пятнадцать минут");
        assert_eq!(headline(&f(Kind::Crash, "crash:topbar.exe", &[])), "topbar.exe (программа WinRust) упала");
        assert_eq!(headline(&f(Kind::Runaway, "runaway:chrome.exe", &[("cpu_pct", "80")])), "chrome.exe держит 80% процессора уже десять минут");
        assert_eq!(headline(&f(Kind::Leak, "leak:kline.exe", &[("grew_mb", "1500"), ("minutes", "60")])), "kline.exe продолжает расти: +1500 МБ за 60 минут, ничего не отдавая");
        assert_eq!(headline(&f(Kind::Leak, "leak:kline.exe", &[("grew_mb", "335")])), "kline.exe продолжает расти: +335 МБ за 10 минут, ничего не отдавая", "a line of the first rule still reads right");
        assert_eq!(toast_title(&Finding { level: Level::Crit, ..d.clone() }), format!("{}: {}", attention(), title()));
        assert_eq!(cleaned('C', 12), "Очистил диск C: освободилось 12 МБ");
    }

    #[test]
    fn rule_errors_name_the_word() {
        let e = |kind, w: &str| rule_error(&ParseErr { line: 1, kind, token: w.into() });
        assert_eq!(e(ErrKind::UnknownStep, "fly"), "не знаю шага «fly»");
        assert_eq!(e(ErrKind::NoSteps, "at"), "у правила нет шагов");
        assert_eq!(detail(&f(Kind::Event, "event:x:1", &[("message", "The service died")])), "The service died");
        assert_eq!(detail(&f(Kind::Crash, "crash:a.exe", &[("ExceptionCode", "c0000005"), ("log", "x")])), "ExceptionCode=c0000005");
    }
}
