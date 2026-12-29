//! Translated text of the Caelestia bar and dashboard.

use winrust_common::t;

pub(crate) fn desktop() -> &'static str {
    t!("Рабочий стол", "Desktop", ar: "سطح المكتب", ja: "デスクトップ", pt: "Área de trabalho", zh: "桌面", cs: "Plocha", es: "Escritorio", tw: "桌面", uk: "Робочий стіл", fr: "Bureau", de: "Desktop", tr: "Masaüstü", ko: "바탕 화면", pl: "Pulpit")
}
pub(crate) fn nothing_playing() -> &'static str {
    t!("Ничего не играет", "Nothing playing", ar: "لا يوجد تشغيل", ja: "再生中の曲はありません", pt: "Nada tocando", zh: "未在播放", cs: "Nic nehraje", es: "No se reproduce nada", tw: "未在播放", uk: "Нічого не грає", fr: "Aucune lecture", de: "Keine Wiedergabe", tr: "Çalan bir şey yok", ko: "재생 중인 항목 없음", pl: "Nic nie gra")
}
pub(crate) fn up() -> &'static str {
    t!("В работе", "up", ar: "مدة التشغيل", ja: "稼働時間", pt: "ativo há", zh: "已运行", cs: "běží", es: "activo", tw: "已執行", uk: "Працює", fr: "actif depuis", de: "aktiv seit", tr: "açık kalma", ko: "가동 시간", pl: "działa")
}
pub(crate) fn hours() -> &'static str {
    t!("ч", "hours", ar: "ساعة", ja: "時間", pt: "h", zh: "小时", cs: "h", es: "h", tw: "小時", uk: "год", fr: "h", de: "Std.", tr: "sa", ko: "시간", pl: "godz.")
}
pub(crate) fn minutes() -> &'static str {
    t!("мин", "minutes", ar: "دقيقة", ja: "分", pt: "min", zh: "分钟", cs: "min", es: "min", tw: "分鐘", uk: "хв", fr: "min", de: "Min.", tr: "dk", ko: "분", pl: "min")
}
pub(crate) fn mon() -> &'static str {
    t!("Пн", "Mon", ar: "الإثنين", ja: "月", pt: "Seg", zh: "一", cs: "Po", es: "Lun", tw: "一", uk: "Пн", fr: "Lun", de: "Mo", tr: "Pzt", ko: "월", pl: "Pn")
}
pub(crate) fn tue() -> &'static str {
    t!("Вт", "Tue", ar: "الثلاثاء", ja: "火", pt: "Ter", zh: "二", cs: "Út", es: "Mar", tw: "二", uk: "Вт", fr: "Mar", de: "Di", tr: "Sal", ko: "화", pl: "Wt")
}
pub(crate) fn wed() -> &'static str {
    t!("Ср", "Wed", ar: "الأربعاء", ja: "水", pt: "Qua", zh: "三", cs: "St", es: "Mié", tw: "三", uk: "Ср", fr: "Mer", de: "Mi", tr: "Çar", ko: "수", pl: "Śr")
}
pub(crate) fn thu() -> &'static str {
    t!("Чт", "Thu", ar: "الخميس", ja: "木", pt: "Qui", zh: "四", cs: "Čt", es: "Jue", tw: "四", uk: "Чт", fr: "Jeu", de: "Do", tr: "Per", ko: "목", pl: "Cz")
}
pub(crate) fn fri() -> &'static str {
    t!("Пт", "Fri", ar: "الجمعة", ja: "金", pt: "Sex", zh: "五", cs: "Pá", es: "Vie", tw: "五", uk: "Пт", fr: "Ven", de: "Fr", tr: "Cum", ko: "금", pl: "Pt")
}
pub(crate) fn sat() -> &'static str {
    t!("Сб", "Sat", ar: "السبت", ja: "土", pt: "Sáb", zh: "六", cs: "So", es: "Sáb", tw: "六", uk: "Сб", fr: "Sam", de: "Sa", tr: "Cmt", ko: "토", pl: "So")
}
pub(crate) fn sun() -> &'static str {
    t!("Вс", "Sun", ar: "الأحد", ja: "日", pt: "Dom", zh: "日", cs: "Ne", es: "Dom", tw: "日", uk: "Нд", fr: "Dim", de: "So", tr: "Paz", ko: "일", pl: "Nd")
}
/// Monday first.
pub(crate) fn days() -> [&'static str; 7] {
    [mon(), tue(), wed(), thu(), fri(), sat(), sun()]
}
