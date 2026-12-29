//! Short labels shared by the mixer tabs and endpoint rows.

pub(in crate::fly) fn apps() -> &'static str {
    t!("Приложения", "Apps", ja: "アプリ", pt: "Apps", zh: "应用", cs: "Aplikace", es: "Apps", de: "Apps", fr: "Applis", tr: "Uygulamalar", tw: "應用程式", ko: "앱", uk: "Програми", ar: "التطبيقات", pl: "Aplikacje")
}

pub(in crate::fly) fn output() -> &'static str {
    t!("Вывод", "Output", ja: "出力", pt: "Saída", zh: "输出", cs: "Výstup", es: "Salida", de: "Ausgabe", fr: "Sortie", tr: "Çıkış", tw: "輸出", ko: "출력", uk: "Вивід", ar: "الإخراج", pl: "Wyjście")
}

pub(in crate::fly) fn input() -> &'static str {
    t!("Ввод", "Input", ja: "入力", pt: "Entrada", zh: "输入", cs: "Vstup", es: "Entrada", de: "Eingabe", fr: "Entrée", tr: "Giriş", tw: "輸入", ko: "입력", uk: "Ввід", ar: "الإدخال", pl: "Wejście")
}

pub(in crate::fly) fn follow() -> &'static str {
    t!("Как в системе", "System default", ja: "システムの既定", pt: "Padrão do sistema", zh: "系统默认", cs: "Výchozí systémové", es: "Predeterminado del sistema", de: "Systemstandard", fr: "Par défaut du système", tr: "Sistem varsayılanı", tw: "系統預設", ko: "시스템 기본값", uk: "Системний пристрій", ar: "إعداد النظام الافتراضي", pl: "Domyślne systemowe")
}

pub(in crate::fly) fn default() -> &'static str {
    t!("По умолчанию", "Default", ja: "既定", pt: "Padrão", zh: "默认", cs: "Výchozí", es: "Predeterminado", de: "Standard", fr: "Par défaut", tr: "Varsayılan", tw: "預設", ko: "기본값", uk: "Типово", ar: "افتراضي", pl: "Domyślne")
}

pub(in crate::fly) fn make_default() -> &'static str {
    t!("Сделать основным", "Set default", ja: "既定にする", pt: "Definir padrão", zh: "设为默认", cs: "Nastavit jako výchozí", es: "Establecer predeterminado", de: "Als Standard festlegen", fr: "Définir par défaut", tr: "Varsayılan yap", tw: "設為預設", ko: "기본값으로 설정", uk: "Зробити типовим", ar: "تعيين كافتراضي", pl: "Ustaw jako domyślne")
}

pub(in crate::fly) fn enable() -> &'static str {
    t!("Включить", "Enable", ja: "有効化", pt: "Ativar", zh: "启用", cs: "Povolit", es: "Activar", de: "Aktivieren", fr: "Activer", tr: "Etkinleştir", tw: "啟用", ko: "사용", uk: "Увімкнути", ar: "تمكين", pl: "Włącz")
}

pub(in crate::fly) fn disable() -> &'static str {
    t!("Отключить", "Disable", ja: "無効化", pt: "Desativar", zh: "禁用", cs: "Zakázat", es: "Desactivar", de: "Deaktivieren", fr: "Désactiver", tr: "Devre dışı", tw: "停用", ko: "사용 안 함", uk: "Вимкнути", ar: "تعطيل", pl: "Wyłącz")
}

pub(in crate::fly) fn confirm() -> &'static str {
    t!("Отключить?", "Disable?", ja: "無効化？", pt: "Desativar?", zh: "确认禁用？", cs: "Zakázat?", es: "¿Desactivar?", de: "Deaktivieren?", fr: "Désactiver ?", tr: "Kapatılsın mı?", tw: "確定停用？", ko: "사용 안 함?", uk: "Вимкнути?", ar: "تعطيل؟", pl: "Wyłączyć?")
}

pub(in crate::fly) fn disabled() -> &'static str {
    t!("Отключено", "Disabled", ja: "無効", pt: "Desativado", zh: "已禁用", cs: "Zakázáno", es: "Desactivado", de: "Deaktiviert", fr: "Désactivé", tr: "Devre dışı", tw: "已停用", ko: "사용 안 함", uk: "Вимкнено", ar: "معطّل", pl: "Wyłączone")
}

pub(in crate::fly) fn unplugged() -> &'static str {
    t!("Не подключено", "Unplugged", ja: "未接続", pt: "Desconectado", zh: "未连接", cs: "Odpojeno", es: "Desconectado", de: "Nicht verbunden", fr: "Débranché", tr: "Bağlı değil", tw: "未連接", ko: "연결 안 됨", uk: "Не підключено", ar: "غير متصل", pl: "Odłączone")
}

pub(in crate::fly) fn missing() -> &'static str {
    t!("Недоступно", "Unavailable", ja: "利用不可", pt: "Indisponível", zh: "不可用", cs: "Nedostupné", es: "No disponible", de: "Nicht verfügbar", fr: "Indisponible", tr: "Kullanılamıyor", tw: "無法使用", ko: "사용 불가", uk: "Недоступно", ar: "غير متوفر", pl: "Niedostępne")
}

pub(in crate::fly) fn empty() -> &'static str {
    t!("Нет устройств", "No devices found", ja: "デバイスがありません", pt: "Nenhum dispositivo", zh: "未找到设备", cs: "Žádná zařízení", es: "No hay dispositivos", de: "Keine Geräte gefunden", fr: "Aucun appareil trouvé", tr: "Cihaz bulunamadı", tw: "找不到裝置", ko: "장치 없음", uk: "Немає пристроїв", ar: "لم يتم العثور على أجهزة", pl: "Nie znaleziono urządzeń")
}

pub(in crate::fly) fn error() -> &'static str {
    t!("Проверьте устройство или приложение", "Check the device or app", ja: "デバイスまたはアプリを確認", pt: "Verifique o dispositivo ou app", zh: "请检查设备或应用", cs: "Zkontrolujte zařízení nebo aplikaci", es: "Comprueba el dispositivo o la app", de: "Gerät oder App prüfen", fr: "Vérifiez l’appareil ou l’appli", tr: "Cihazı veya uygulamayı kontrol edin", tw: "請檢查裝置或應用程式", ko: "장치 또는 앱 확인", uk: "Перевірте пристрій або програму", ar: "تحقق من الجهاز أو التطبيق", pl: "Sprawdź urządzenie lub aplikację")
}

pub(super) fn rename() -> &'static str {
    t!("Переименовать", "Rename", ja: "名前の変更", pt: "Renomear", zh: "重命名", cs: "Přejmenovat", es: "Cambiar nombre", de: "Umbenennen", fr: "Renommer", tr: "Yeniden adlandır", tw: "重新命名", ko: "이름 바꾸기", uk: "Перейменувати", ar: "إعادة تسمية", pl: "Zmień nazwę")
}

pub(super) fn properties() -> &'static str {
    t!("Свойства", "Properties", ja: "プロパティ", pt: "Propriedades", zh: "属性", cs: "Vlastnosti", es: "Propiedades", de: "Eigenschaften", fr: "Propriétés", tr: "Özellikler", tw: "內容", ko: "속성", uk: "Властивості", ar: "خصائص", pl: "Właściwości")
}

pub(super) fn rename_failed() -> &'static str {
    t!("Не удалось переименовать устройство. Открыть его свойства в Windows?", "Couldn’t rename the device. Open its Windows properties?", ja: "デバイス名を変更できませんでした。Windows のプロパティを開きますか？", pt: "Não foi possível renomear o dispositivo. Abrir as propriedades no Windows?", zh: "无法重命名设备。打开 Windows 设备属性吗？", cs: "Zařízení se nepodařilo přejmenovat. Otevřít jeho vlastnosti ve Windows?", es: "No se pudo cambiar el nombre del dispositivo. ¿Abrir sus propiedades en Windows?", de: "Das Gerät konnte nicht umbenannt werden. Windows-Eigenschaften öffnen?", fr: "Impossible de renommer l’appareil. Ouvrir ses propriétés Windows ?", tr: "Aygıt yeniden adlandırılamadı. Windows özellikleri açılsın mı?", tw: "無法重新命名裝置。要開啟 Windows 裝置內容嗎？", ko: "장치 이름을 변경할 수 없습니다. Windows 속성을 여시겠습니까?", uk: "Не вдалося перейменувати пристрій. Відкрити його властивості у Windows?", ar: "تعذرت إعادة تسمية الجهاز. هل تريد فتح خصائصه في Windows؟", pl: "Nie udało się zmienić nazwy urządzenia. Otworzyć jego właściwości w systemie Windows?")
}

pub(in crate::fly) fn selected() -> &'static str {
    t!("Выбрано", "Selected", ja: "選択中", pt: "Selecionado", zh: "已选择", cs: "Vybráno", es: "Seleccionado", de: "Ausgewählt", fr: "Sélectionné", tr: "Seçildi", tw: "已選取", ko: "선택됨", uk: "Вибрано", ar: "محدد", pl: "Wybrano")
}
