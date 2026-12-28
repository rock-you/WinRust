use winrust_common::{t, tf};

pub(super) fn reinstall() -> &'static str {
    t!("Переустановите rust-search", "Reinstall rust-search", ar: "أعد تثبيت rust-search", ja: "rust-search を再インストールしてください",
        pt: "Reinstale o rust-search", zh: "请重新安装 rust-search", tw: "請重新安裝 rust-search", ko: "rust-search를 다시 설치하세요",
        cs: "Přeinstalujte rust-search", de: "rust-search neu installieren", es: "Reinstala rust-search", fr: "Réinstallez rust-search",
        tr: "rust-search uygulamasını yeniden yükleyin", uk: "Перевстановіть rust-search", pl: "Zainstaluj ponownie rust-search")
}

pub(super) fn missing(drives: &str) -> String {
    tf!("Нет индекса для {drives}", "Not indexed: {drives}",
        ar: "غير مفهرس: {drives}", ja: "インデックス未作成のドライブ {drives}", pt: "Sem índice: {drives}",
        zh: "尚未建立索引的驱动器：{drives}", tw: "尚未建立索引的磁碟機：{drives}", ko: "인덱스 없음: {drives}",
        cs: "Bez indexu: {drives}", de: "Nicht indiziert: {drives}", es: "Sin índice: {drives}", fr: "Sans index : {drives}",
        tr: "Dizine eklenmedi: {drives}", uk: "Без індексу: {drives}", pl: "Brak indeksu: {drives}")
}

pub(super) fn confirm(d: char) -> String {
    tf!("Создать системную задачу для индексации имён файлов на {d}: сейчас и при каждом запуске Windows?",
        "Create a system task to index file names on {d}: now and at every Windows startup?",
        ar: "هل تريد إنشاء مهمة نظام لفهرسة أسماء الملفات على {d}: الآن وعند كل بدء تشغيل لـ Windows؟",
        ja: "今すぐ、また Windows の起動時に毎回、{d}: のファイル名を索引化するシステムタスクを作成しますか？",
        pt: "Criar uma tarefa do sistema para indexar os nomes dos arquivos de {d}: agora e a cada inicialização do Windows?",
        zh: "要创建系统任务，现在及每次 Windows 启动时为 {d}: 上的文件名建立索引吗？",
        tw: "要新增系統排程，現在及每次 Windows 開機時為 {d}: 的檔名建立索引嗎？",
        ko: "지금과 Windows 시작 시마다 {d}:의 파일 이름을 인덱싱하는 시스템 작업을 만드시겠습니까?",
        cs: "Vytvořit systémovou úlohu pro indexování názvů souborů na {d}: nyní a při každém spuštění Windows?",
        de: "Systemaufgabe erstellen, um Dateinamen auf {d}: jetzt und bei jedem Windows-Start zu indizieren?",
        es: "¿Crear una tarea del sistema para indexar los nombres de archivo de {d}: ahora y en cada inicio de Windows?",
        fr: "Créer une tâche système pour indexer les noms de fichiers sur {d}: maintenant et à chaque démarrage de Windows ?",
        tr: "{d}: üzerindeki dosya adlarını şimdi ve her Windows başlangıcında dizine eklemek için sistem görevi oluşturulsun mu?",
        uk: "Створити системне завдання для індексації назв файлів на {d}: зараз і під час кожного запуску Windows?",
        pl: "Utworzyć zadanie systemowe indeksujące nazwy plików na {d}: teraz i przy każdym uruchomieniu systemu Windows?")
}

pub(super) fn outcome(ok: bool) -> &'static str {
    if ok {
        t!("Задача запущена. Повторите поиск через несколько минут.", "Task started. Search again in a few minutes.",
            ar: "بدأت المهمة. أعد البحث بعد بضع دقائق.", ja: "タスクを開始しました。数分後にもう一度検索してください。", pt: "Tarefa iniciada. Pesquise novamente em alguns minutos.",
            zh: "任务已启动。请在几分钟后重新搜索。", tw: "已啟動索引排程，請稍候幾分鐘再搜尋。", ko: "작업을 시작했습니다. 몇 분 후에 다시 검색하세요.",
            cs: "Úloha byla spuštěna. Zkuste hledat znovu za několik minut.", de: "Aufgabe gestartet. In einigen Minuten erneut suchen.",
            es: "Tarea iniciada. Vuelve a buscar en unos minutos.", fr: "Tâche démarrée. Relancez la recherche dans quelques minutes.",
            tr: "Görev başlatıldı. Birkaç dakika sonra tekrar arayın.", uk: "Завдання запущено. Повторіть пошук за кілька хвилин.", pl: "Zadanie uruchomione. Wyszukaj ponownie za kilka minut.")
    } else {
        t!("Не удалось запустить индексацию. Проверьте установку rust-search и планировщик заданий.", "Could not start indexing. Check the rust-search installation and Task Scheduler.",
            ar: "تعذر بدء الفهرسة. تحقق من تثبيت rust-search وجدولة المهام.", ja: "インデックス作成を開始できません。rust-search のインストールとタスク スケジューラを確認してください。",
            pt: "Falha ao iniciar a indexação. Verifique a instalação do rust-search e o Agendador de Tarefas.",
            zh: "无法启动索引。请检查 rust-search 的安装和任务计划程序。", tw: "無法啟動索引。請檢查 rust-search 安裝狀態和工作排程器。", ko: "인덱싱을 시작할 수 없습니다. rust-search 설치와 작업 스케줄러를 확인하세요.",
            cs: "Nelze spustit indexaci. Zkontrolujte instalaci rust-search a Plánovač úloh.", de: "Indizierung fehlgeschlagen. Installation von rust-search und Aufgabenplanung prüfen.",
            es: "No se pudo iniciar la indexación. Revisa la instalación de rust-search y el Programador de tareas.", fr: "Impossible de démarrer l’indexation. Vérifiez l’installation de rust-search et le Planificateur de tâches.",
            tr: "Dizin oluşturma başlatılamadı. rust-search kurulumunu ve Görev Zamanlayıcı’yı denetleyin.", uk: "Не вдалося запустити індексацію. Перевірте встановлення rust-search і планувальник завдань.",
            pl: "Nie udało się rozpocząć indeksowania. Sprawdź instalację rust-search i Harmonogram zadań.")
    }
}
