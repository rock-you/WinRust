//! Context menus and row/process/service/startup/boost actions for `App`.
use super::*;

impl App {
    // ================= меню =================
    fn selected_row(&self) -> Option<Row> {
        let ui = self.ui.borrow();
        ui.sel.as_ref().and_then(|k| ui.rows.iter().find(|r| &r.key == k).cloned())
    }

    pub(super) fn row_menu(&self) -> Vec<MI> {
        let page = self.ui.borrow().page;
        match page {
            Page::Processes | Page::Users | Page::Details => {
                let mut v = vec![];
                if let Some(r) = self.selected_row()
                    && r.expandable {
                        v.push(MI::Item(if r.expanded { t!("Свернуть", "Collapse", ja: "折りたたむ", pt: "Recolher", zh: "折叠", es: "Contraer", de: "Zuklappen", fr: "Réduire", tr: "Daralt", tw: "摺疊") } else { t!("Развернуть", "Expand", ja: "展開", pt: "Expandir", zh: "展开", es: "Expandir", de: "Aufklappen", fr: "Développer", tr: "Genişlet", tw: "展開") }, Act::Toggle));
                        v.push(MI::Sep);
                    }
                v.push(MI::Item(t!("Инспектор процесса", "Process inspector", zh: "进程深度检视", tw: "處理程序深度檢視"), Act::InspectProc));
                v.push(MI::Item(t!("Перейти к родителю", "Go to parent", zh: "转到父进程", tw: "前往父處理程序"), Act::GoToParent));
                v.push(MI::Item(t!("Отслеживать процесс", "Watch process", zh: "追踪此进程", tw: "追蹤此處理程序"), Act::WatchProc));
                v.push(MI::Sep);
                v.extend([
                    MI::Item(t!("Снять задачу", "End task", ja: "タスクの終了", pt: "Finalizar tarefa", zh: "结束任务", es: "Finalizar tarea", de: "Task beenden", fr: "Terminer la tâche", tr: "Görevi sonlandır", tw: "結束工作"), Act::EndTask),
                    MI::Item(t!("Завершить дерево процессов", "End process tree", ja: "プロセス ツリーの終了", pt: "Finalizar árvore de processos", zh: "结束进程树", es: "Finalizar árbol de procesos", de: "Prozessstruktur beenden", fr: "Terminer l’arborescence des processus", tr: "İşlem ağacını sonlandır", tw: "結束處理程序樹狀目錄"), Act::EndTree),
                    MI::Item(t!("Режим эффективности", "Efficiency mode", ja: "効率モード", pt: "Modo de eficiência", zh: "能效模式", es: "Modo de eficiencia", de: "Effizienzmodus", fr: "Mode d’efficacité", tr: "Verimlilik modu", tw: "效率模式"), Act::Efficiency),
                    MI::Item(t!("Очистить рабочий набор (память)", "Trim working set (memory)", ja: "ワーキング セットを整理 (メモリ)", pt: "Reduzir conjunto de trabalho (memória)", zh: "整理内存工作集"), Act::TrimMemory),
                    MI::Item(t!("Приостановить", "Suspend", ja: "中断", pt: "Suspender", zh: "挂起", es: "Suspender", de: "Anhalten", fr: "Suspendre", tr: "Askıya al", tw: "暫停"), Act::Suspend(true)),
                    MI::Item(t!("Возобновить", "Resume", ja: "再開", pt: "Retomar", zh: "继续", es: "Reanudar", de: "Fortsetzen", fr: "Reprendre", tr: "Devam ettir", tw: "繼續"), Act::Suspend(false)),
                    MI::Sep,
                    MI::Sub(t!("Приоритет", "Priority", ja: "優先度", pt: "Prioridade", zh: "优先级", es: "Prioridad", de: "Priorität", fr: "Priorité", tr: "Öncelik", tw: "優先順序"), sys::PRIORITIES.iter().map(|p| MI::Item(p.0, Act::Prio(p.1))).collect()),
                    MI::Sub(t!("Приоритет ввода-вывода", "I/O priority", zh: "I/O 优先级", tw: "I/O 優先順序"), sys::IO_PRIORITIES.iter().map(|p| MI::Item(p.0, Act::IoPrio(p.1))).collect()),
                    MI::Sub(t!("Ядра процессора", "CPU cores", ja: "CPU コア", pt: "Núcleos da CPU", zh: "CPU 核心", es: "Núcleos de CPU", de: "CPU-Kerne", fr: "Cœurs du processeur", tr: "CPU çekirdekleri", tw: "CPU 核心"), vec![MI::Item(t!("Все ядра", "All cores", ja: "すべてのコア", pt: "Todos os núcleos", zh: "所有核心", es: "Todos los núcleos", de: "Alle Kerne", fr: "Tous les cœurs", tr: "Tüm çekirdekler", tw: "所有核心"), Act::Affinity(false)), MI::Item(t!("Только половина ядер", "Half of the cores only", ja: "コアの半分のみ", pt: "Apenas metade dos núcleos", zh: "仅一半核心", es: "Solo la mitad de los núcleos", de: "Nur die Hälfte der Kerne", fr: "La moitié des cœurs uniquement", tr: "Çekirdeklerin yalnızca yarısı", tw: "僅使用一半核心"), Act::Affinity(true))]),
                    MI::Sep,
                    MI::Sub(t!("Окно", "Window", ja: "ウィンドウ", pt: "Janela", zh: "窗口", es: "Ventana", de: "Fenster", fr: "Fenêtre", tr: "Pencere", tw: "視窗"), vec![
                        MI::Item(t!("На передний план", "Bring to front", zh: "置前显示", tw: "移至最前"), Act::Win(sys::WinOp::BringFront)),
                        MI::Item(t!("Свернуть", "Minimize", zh: "最小化", tw: "最小化"), Act::Win(sys::WinOp::Minimize)),
                        MI::Item(t!("Развернуть", "Maximize", zh: "最大化", tw: "最大化"), Act::Win(sys::WinOp::Maximize)),
                        MI::Item(t!("Восстановить", "Restore", zh: "还原", tw: "還原"), Act::Win(sys::WinOp::Restore)),
                        MI::Item(t!("Поверх всех окон", "Toggle always on top", zh: "切换窗口置顶", tw: "切換視窗置頂"), Act::Win(sys::WinOp::ToggleTopmost)),
                        MI::Item(t!("Закрыть окно", "Close window", zh: "关闭窗口", tw: "關閉視窗"), Act::Win(sys::WinOp::Close)),
                    ]),
                    MI::Sep,
                    MI::Item(t!("Открыть расположение файла", "Open file location", ja: "ファイルの場所を開く", pt: "Abrir local do arquivo", zh: "打开文件所在位置", es: "Abrir ubicación del archivo", de: "Dateispeicherort öffnen", fr: "Ouvrir l’emplacement du fichier", tr: "Dosya konumunu aç", tw: "開啟檔案位置"), Act::OpenDir),
                    MI::Item(t!("Свойства файла", "File properties", zh: "文件属性", tw: "檔案內容"), Act::FileProps),
                    MI::Item(t!("Создать дамп памяти (.dmp)", "Create memory dump (.dmp)", zh: "创建内存转储 (.dmp)", tw: "建立記憶體傾印 (.dmp)"), Act::DumpProc),
                    MI::Item(t!("Копировать командную строку", "Copy command line", ja: "コマンド ラインをコピー", pt: "Copiar linha de comando", zh: "复制命令行", es: "Copiar línea de comandos", de: "Befehlszeile kopieren", fr: "Copier la ligne de commande", tr: "Komut satırını kopyala", tw: "複製命令列"), Act::CopyCmd),
                    MI::Sep,
                    MI::Sub(t!("Автоправила", "Auto rules", zh: "自动规则", tw: "自動規則"), vec![
                        MI::Sub(t!("Всегда задавать приоритет", "Always set priority", zh: "启动时固定优先级", tw: "啟動時固定優先順序"), sys::PRIORITIES.iter().map(|p| MI::Item(p.0, Act::RulePersistPrio(p.1))).collect()),
                        MI::Item(t!("Всегда включать режим эффективности", "Always enable Efficiency mode", zh: "启动时启用能效模式", tw: "啟動時啟用效率模式"), Act::RulePersistEco),
                        MI::Item(t!("Всегда ограничивать половиной ядер", "Always limit to half cores", zh: "启动时限制为一半核心", tw: "啟動時限制為一半核心"), Act::RulePersistHalf),
                        MI::Sep,
                        MI::Item(t!("При ЦП > 25% дольше 60 с: понижать приоритет", "CPU > 25% for > 60 s: lower priority", zh: "CPU > 25% 持续 60 秒：降低优先级", tw: "CPU > 25% 持續 60 秒：降低優先順序"), Act::RuleLower),
                        MI::Item(t!("При ЦП > 25% дольше 60 с: уведомлять", "CPU > 25% for > 60 s: notify", zh: "CPU > 25% 持续 60 秒：通知", tw: "CPU > 25% 持續 60 秒：通知"), Act::RuleNotify),
                    ]),
                ]);
                v
            }
            Page::Services => vec![
                MI::Item(t!("Запустить службу", "Start service", ja: "サービスを開始", pt: "Iniciar serviço", zh: "启动服务", es: "Iniciar servicio", de: "Dienst starten", fr: "Démarrer le service", tr: "Hizmeti başlat", tw: "啟動服務"), Act::SvcStart),
                MI::Item(t!("Остановить службу", "Stop service", ja: "サービスを停止", pt: "Parar serviço", zh: "停止服务", es: "Detener servicio", de: "Dienst beenden", fr: "Arrêter le service", tr: "Hizmeti durdur", tw: "停止服務"), Act::SvcStop),
                MI::Item(t!("Перезапустить службу", "Restart service", zh: "重启服务", tw: "重新啟動服務"), Act::SvcRestart),
                MI::Sep,
                MI::Item(t!("Перейти к процессу", "Go to process", ja: "プロセスへ移動", pt: "Ir para o processo", zh: "转到进程", tw: "前往處理程序"), Act::GoToProc),
                MI::Sub(t!("Тип запуска", "Startup type", zh: "启动类型", tw: "啟動類型"), vec![
                    MI::Item(sys::SvcStartType::Auto.label(), Act::SvcStartType(sys::SvcStartType::Auto)),
                    MI::Item(sys::SvcStartType::Manual.label(), Act::SvcStartType(sys::SvcStartType::Manual)),
                    MI::Item(sys::SvcStartType::Disabled.label(), Act::SvcStartType(sys::SvcStartType::Disabled)),
                ]),
                MI::Item(t!("Открыть расположение файла", "Open file location", ja: "ファイルの場所を開く", pt: "Abrir local do arquivo", zh: "打开文件所在位置", es: "Abrir ubicación del archivo", de: "Dateispeicherort öffnen", fr: "Ouvrir l’emplacement du fichier", tr: "Dosya konumunu aç", tw: "開啟檔案位置"), Act::OpenDir),
            ],
            Page::Startup => vec![MI::Item(t!("Включить", "Enable", ja: "有効にする", pt: "Ativar", zh: "启用", es: "Habilitar", de: "Aktivieren", fr: "Activer", tr: "Etkinleştir", tw: "啟用"), Act::StartEnable), MI::Item(t!("Отключить", "Disable", ja: "無効にする", pt: "Desativar", zh: "禁用", es: "Deshabilitar", de: "Deaktivieren", fr: "Désactiver", tr: "Devre dışı bırak", tw: "停用"), Act::StartDisable), MI::Sep, MI::Item(t!("Открыть расположение файла", "Open file location", ja: "ファイルの場所を開く", pt: "Abrir local do arquivo", zh: "打开文件所在位置", es: "Abrir ubicación del archivo", de: "Dateispeicherort öffnen", fr: "Ouvrir l’emplacement du fichier", tr: "Dosya konumunu aç", tw: "開啟檔案位置"), Act::OpenDir)],
            Page::Rules => vec![MI::Item(t!("Удалить правило", "Delete rule", ja: "ルールを削除", pt: "Excluir regra", zh: "删除规则", es: "Eliminar regla", de: "Regel löschen", fr: "Supprimer la règle", tr: "Kuralı sil", tw: "刪除規則"), Act::RuleDelete)],
            Page::Boost => vec![MI::Item(t!("Включить", "Enable", ja: "有効にする", pt: "Ativar", zh: "启用", es: "Habilitar", de: "Aktivieren", fr: "Activer", tr: "Etkinleştir", tw: "啟用"), Act::BoostOn), MI::Item(t!("Выключить", "Disable", ja: "無効にする", pt: "Desativar", zh: "禁用", es: "Deshabilitar", de: "Deaktivieren", fr: "Désactiver", tr: "Devre dışı bırak", tw: "停用"), Act::BoostOff)],
            Page::Connections => vec![
                MI::Item(t!("Перейти к процессу", "Go to process", ja: "プロセスへ移動", pt: "Ir para o processo", zh: "转到进程", tw: "前往處理程序"), Act::GoToProc),
                MI::Item(t!("Разорвать TCP-соединение", "Disconnect TCP", ja: "TCP 接続を切断", pt: "Desconectar TCP", zh: "断开 TCP 连接", tw: "中斷 TCP 連線"), Act::ConnClose),
                MI::Item(t!("Копировать адрес", "Copy address", ja: "アドレスをコピー", pt: "Copiar endereço", zh: "复制地址", tw: "複製位址"), Act::CopyConn),
                MI::Sep,
                MI::Item(t!("Снять задачу", "End task", ja: "タスクの終了", pt: "Finalizar tarefa", zh: "结束任务", es: "Finalizar tarea", de: "Task beenden", fr: "Terminer la tâche", tr: "Görevi sonlandır", tw: "結束工作"), Act::EndTask),
            ],
            _ => vec![],
        }
    }

    pub(super) fn more_menu(&self) -> Vec<MI> {
        let d = self.data.borrow();
        let paused = self.ui.borrow().paused;
        vec![
            MI::Item(t!("Запустить новую задачу", "Run new task", ja: "新しいタスクの実行", pt: "Executar nova tarefa", zh: "运行新任务", es: "Ejecutar nueva tarea", de: "Neuen Task ausführen", fr: "Exécuter une nouvelle tâche", tr: "Yeni görev çalıştır", tw: "執行新工作"), Act::RunTask),
            MI::Item(t!("Проверить блокировку файла…", "Check file lock…", zh: "检查文件占用…", tw: "檢查檔案佔用…"), Act::CheckFileLock),
            MI::Item(t!("Экспорт в CSV", "Export to CSV", ja: "CSV にエクスポート", pt: "Exportar para CSV", zh: "导出为 CSV", es: "Exportar a CSV", de: "Als CSV exportieren", fr: "Exporter au format CSV", tr: "CSV'ye aktar", tw: "匯出為 CSV"), Act::Export),
            MI::Sep,
            MI::Check(t!("Пауза обновления", "Pause refresh", zh: "暂停刷新", tw: "暫停重新整理"), Act::TogglePause, paused),
            MI::Check(t!("Скрывать системные процессы", "Hide system processes", zh: "隐藏系统进程", tw: "隱藏系統處理程序"), Act::ToggleHideSys, d.cfg.hide_system),
            MI::Check(t!("Дерево процессов", "Process tree", zh: "进程树视图", tw: "處理程序樹狀檢視"), Act::ToggleTree, d.cfg.tree_view),
            MI::Check(t!("Панель сведений", "Details panel", zh: "详情面板", tw: "詳細資料面板"), Act::TogglePanel, d.cfg.details_panel),
            MI::Sep,
            MI::Sub(t!("Тема", "Theme", ja: "テーマ", pt: "Tema", zh: "主题", es: "Tema", de: "Design", fr: "Thème", tr: "Tema", tw: "佈景主題", ko: "테마"), vec![MI::Check(t!("Светлая", "Light", ja: "ライト", pt: "Claro", zh: "浅色", es: "Claro", de: "Hell", fr: "Clair", tr: "Açık", tw: "淺色"), Act::SetTheme(0), d.cfg.theme == 0), MI::Check(t!("Тёмная", "Dark", ja: "ダーク", pt: "Escuro", zh: "深色", es: "Oscuro", de: "Dunkel", fr: "Sombre", tr: "Koyu", tw: "深色"), Act::SetTheme(1), d.cfg.theme == 1), MI::Check(t!("Системная", "System", ja: "システム", pt: "Sistema", zh: "系统", es: "Sistema", fr: "Système", tr: "Sistem", tw: "系統"), Act::SetTheme(2), d.cfg.theme == 2)]),
            MI::Item(t!("Параметры", "Settings", ja: "設定", pt: "Configurações", zh: "设置", es: "Configuración", de: "Einstellungen", fr: "Paramètres", tr: "Ayarlar", tw: "設定"), Act::Go(Page::Settings)),
        ]
        .into_iter()
        .chain((!d.is_admin).then_some([MI::Sep, MI::Item(t!("Перезапустить от имени администратора", "Restart as administrator", ja: "管理者として再起動", pt: "Reiniciar como administrador", zh: "以管理员身份重启", es: "Reiniciar como administrador", de: "Als Administrator neu starten", fr: "Redémarrer en tant qu’administrateur", tr: "Yönetici olarak yeniden başlat", tw: "以系統管理員身分重新啟動"), Act::RelaunchAdmin)]).into_iter().flatten())
        .collect()
    }

    /// Меню по правой кнопке на странице «Производительность», как в диспетчере задач Windows.
    /// «Изменить график на» и «Показать время ядра» относятся только к ЦП.
    pub(super) fn perf_menu(&self) -> Vec<MI> {
        let d = self.data.borrow();
        let cpu = self.ui.borrow().perf_sel == PerfKind::Cpu;
        let g = d.cfg.cpu_graph;
        let mut v: Vec<MI> = vec![];
        if cpu {
            v.push(MI::Sub(t!("Изменить график на", "Change graph to", ja: "グラフの変更", pt: "Alterar gráfico para", zh: "将图形更改为", es: "Cambiar gráfico a", de: "Diagramm ändern in", fr: "Modifier le graphique en", tr: "Grafiği şuna değiştir", tw: "變更圖表為"), vec![
                MI::Radio(t!("Общая загрузка", "Overall utilization", ja: "全体の使用率", pt: "Utilização geral", zh: "总体利用率", es: "Uso general", de: "Gesamtauslastung", fr: "Utilisation globale", tr: "Genel kullanım", tw: "整體使用率"), Act::CpuGraph(0), g == 0),
                MI::Radio(t!("Логические процессоры", "Logical processors", ja: "論理プロセッサ", pt: "Processadores lógicos", zh: "逻辑处理器", es: "Procesadores lógicos", de: "Logische Prozessoren", fr: "Processeurs logiques", tr: "Mantıksal işlemciler", tw: "邏輯處理器"), Act::CpuGraph(1), g == 1),
                // вида по узлам NUMA пока нет: пункт серый на любой машине, а не включённый, но рисующий общую загрузку
                MI::Dim(t!("Узлы NUMA", "NUMA nodes", ja: "NUMA ノード", pt: "Nós NUMA", zh: "NUMA 节点", es: "Nodos NUMA", de: "NUMA-Knoten", fr: "Nœuds NUMA", tr: "NUMA düğümleri", tw: "NUMA 節點")),
            ]));
            v.push(MI::Check(t!("Показать время ядра", "Show kernel times", ja: "カーネル時間を表示", pt: "Mostrar tempos de kernel", zh: "显示内核时间", es: "Mostrar tiempos de kernel", de: "Kernelzeiten anzeigen", fr: "Afficher les temps du noyau", tr: "Çekirdek sürelerini göster", tw: "顯示核心時間"), Act::ToggleKernelTimes, d.cfg.kernel_times));
            v.push(MI::Sep);
        }
        v.push(MI::Check(t!("Сводка графиков", "Graph summary view", ja: "グラフ概要ビュー", pt: "Exibição de resumo do gráfico", zh: "图表摘要视图", es: "Vista de resumen de gráficos", de: "Diagrammzusammenfassung", fr: "Vue résumée du graphique", tr: "Grafik özeti görünümü", tw: "圖表摘要檢視"), Act::ToggleSummary, d.cfg.summary));
        v.push(MI::Sub(t!("Вид", "View", ja: "表示", pt: "Exibir", zh: "查看", es: "Ver", de: "Ansicht", fr: "Affichage", tr: "Görünüm", tw: "檢視"), vec![
            MI::Item(t!("Обновить сейчас", "Refresh now", ja: "今すぐ更新", pt: "Atualizar agora", zh: "立即刷新", es: "Actualizar ahora", de: "Jetzt aktualisieren", fr: "Actualiser maintenant", tr: "Şimdi yenile", tw: "立即重新整理"), Act::RefreshNow),
            MI::Sub(t!("Частота обновления", "Update speed", ja: "更新頻度", pt: "Velocidade de atualização", zh: "更新速度", es: "Velocidad de actualización", de: "Aktualisierungsgeschwindigkeit", fr: "Vitesse de mise à jour", tr: "Güncelleme hızı", tw: "更新速度"), vec![
                MI::Radio(t!("Высокая", "High", ja: "高", pt: "Alta", zh: "高", es: "Alta", de: "Hoch", fr: "Élevée", tr: "Yüksek", tw: "高"), Act::SetSpeed(0), d.cfg.speed == 0),
                MI::Radio(t!("Обычная", "Normal", ja: "標準", pt: "Normal", zh: "正常", es: "Normal", de: "Normal", fr: "Normale", tr: "Normal", tw: "一般"), Act::SetSpeed(1), d.cfg.speed == 1),
                MI::Radio(t!("Низкая", "Low", ja: "低", pt: "Baixa", zh: "低", es: "Baja", de: "Niedrig", fr: "Faible", tr: "Düşük", tw: "低"), Act::SetSpeed(2), d.cfg.speed == 2),
                MI::Radio(t!("Приостановлено", "Paused", ja: "一時停止", pt: "Pausado", zh: "已暂停", es: "En pausa", de: "Angehalten", fr: "Suspendu", tr: "Duraklatıldı", tw: "已暫停"), Act::SetSpeed(3), d.cfg.speed == 3),
            ]),
        ]));
        v.push(MI::Sep);
        v.push(MI::Item(t!("Копировать\tCtrl+C", "Copy\tCtrl+C", ja: "コピー\tCtrl+C", pt: "Copiar\tCtrl+C", zh: "复制\tCtrl+C", es: "Copiar\tCtrl+C", de: "Kopieren\tStrg+C", fr: "Copier\tCtrl+C", tr: "Kopyala\tCtrl+C", tw: "複製\tCtrl+C"), Act::CopyPerf));
        v
    }

    /// Текст выбранного ресурса для буфера обмена: заголовок, устройство, показатели и сведения.
    fn perf_text(&self) -> String {
        let d = self.data.borrow();
        let sel = self.ui.borrow().perf_sel;
        let items = perf_items(&d);
        let Some(it) = items.iter().find(|i| i.kind == sel).or_else(|| items.first()) else { return String::new() };
        let mut out = it.big_title.clone();
        if !it.device.is_empty() {
            out += &format!("\t{}", it.device);
        }
        out.push('\n');
        for (k, v) in it.stats.iter().chain(it.facts.iter()) {
            // подписи кончаются на «:», «：» (китайский, японский) или « :» (французский)
            out += &format!("{}\t{}\n", k.trim_end_matches([':', '：']).trim_end(), v);
        }
        out
    }

    pub fn tray_menu(&self) -> Vec<MI> {
        let d = self.data.borrow();
        vec![
            MI::Item(t!("Показать окно", "Show window", ja: "ウィンドウを表示", pt: "Mostrar janela", zh: "显示窗口", es: "Mostrar ventana", de: "Fenster anzeigen", fr: "Afficher la fenêtre", tr: "Pencereyi göster", tw: "顯示視窗"), Act::ShowWindow),
            MI::Sep,
            MI::Check(t!("Закрытие окна сворачивает в трей", "Closing the window minimizes to tray", ja: "ウィンドウを閉じるとトレイに最小化", pt: "Fechar a janela minimiza para a bandeja", zh: "关闭窗口时最小化到托盘", es: "Cerrar la ventana la minimiza a la bandeja", de: "Beim Schließen des Fensters in den Infobereich minimieren", fr: "La fermeture de la fenêtre réduit l’application dans la zone de notification", tr: "Pencereyi kapatınca tepsiye küçült", tw: "關閉視窗時最小化至系統匣"), Act::ToggleTray, d.cfg.to_tray),
            MI::Check(t!("Запускать при входе в Windows", "Start with Windows", ja: "Windows と同時に起動", pt: "Iniciar com o Windows", zh: "随 Windows 启动", es: "Iniciar con Windows", de: "Mit Windows starten", fr: "Démarrer avec Windows", tr: "Windows ile başlat", tw: "隨 Windows 啟動"), Act::ToggleAutostart, startup::self_autostart()),
            MI::Check(t!("Сеть по процессам (ETW, администратор)", "Per-process network (ETW, administrator)", ja: "プロセスごとのネットワーク (ETW、管理者)", pt: "Rede por processo (ETW, administrador)", zh: "按进程统计网络（ETW，管理员）", es: "Red por proceso (ETW, administrador)", de: "Netzwerk pro Prozess (ETW, Administrator)", fr: "Réseau par processus (ETW, administrateur)", tr: "İşlem başına ağ (ETW, yönetici)", tw: "個別處理程序網路流量（ETW，系統管理員）"), Act::ToggleEtw, d.etw.is_some()),
            MI::Sep,
        ]
        .into_iter()
        .chain((!d.is_admin).then_some(MI::Item(t!("Перезапустить от имени администратора", "Restart as administrator", ja: "管理者として再起動", pt: "Reiniciar como administrador", zh: "以管理员身份重启", es: "Reiniciar como administrador", de: "Als Administrator neu starten", fr: "Redémarrer en tant qu’administrateur", tr: "Yönetici olarak yeniden başlat", tw: "以系統管理員身分重新啟動"), Act::RelaunchAdmin)))
        .chain([MI::Item(t!("Выход", "Exit", ja: "終了", pt: "Sair", zh: "退出", es: "Salir", de: "Beenden", fr: "Quitter", tr: "Çıkış", tw: "結束"), Act::Exit)])
        .collect()
    }

    pub fn show_menu(&self, hwnd: HWND, items: &[MI], x: i32, y: i32) -> Option<Act> {
        if items.is_empty() {
            return None;
        }
        set_menu_theme(self.ui.borrow().th.dark);
        let mut acts: Vec<Act> = vec![];
        let menu = build_menu(items, &mut acts);
        let id = unsafe {
            SetForegroundWindow(hwnd);
            TrackPopupMenuEx(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY, x, y, hwnd, null_mut())
        };
        unsafe { DestroyMenu(menu) };
        (id > 0).then(|| acts[id as usize - 1])
    }

    // ================= действия =================
    pub fn do_act(&self, act: Act) {
        match act {
            Act::ShowWindow => return self.show_window(),
            Act::Exit => return self.quit(),
            Act::RelaunchAdmin => {
                self.save_settings(); // the new instance reads them at start: same page, same columns
                if sys::relaunch_as_admin("--restart-admin") {
                    return self.quit();
                }
                return self.toast(t!("Запуск от имени администратора отменён", "Running as administrator was cancelled", ar: "أُلغي التشغيل كمسؤول", ja: "管理者としての実行がキャンセルされました", pt: "A execução como administrador foi cancelada", zh: "已取消以管理员身份运行", es: "Se canceló la ejecución como administrador", de: "Das Ausführen als Administrator wurde abgebrochen", fr: "Le lancement en tant qu’administrateur a été annulé", tr: "Yönetici olarak çalıştırma iptal edildi", tw: "已取消以系統管理員身分執行", uk: "Запуск від імені адміністратора скасовано", pl: "Anulowano uruchamianie jako administrator"));
            }
            Act::Go(p) => return self.go_page(p),
            Act::RunTask => {
                // своё окно ввода: «Выполнить» проводника тянет за собой процесс explorer.exe,
                // который после закрытия диалога живёт ещё десятки секунд (время жизни COM-сервера)
                self.open_run_dialog();
                return;
            }
            Act::SetTheme(t) => {
                self.data.borrow_mut().cfg.theme = t;
                self.apply_theme();
                self.save_settings();
                return;
            }
            Act::ToggleTray => {
                let on = {
                    let mut d = self.data.borrow_mut();
                    d.cfg.to_tray = !d.cfg.to_tray;
                    d.cfg.tray_asked = true;
                    d.cfg.to_tray
                };
                self.toast(if on { t!("Закрытие окна будет сворачивать в трей", "Closing the window will minimize to tray", ar: "إغلاق النافذة سيصغّرها إلى علبة النظام", ja: "ウィンドウを閉じるとトレイに最小化されます", pt: "Fechar a janela vai minimizar para a bandeja", zh: "关闭窗口将最小化到托盘", es: "Cerrar la ventana la minimizará a la bandeja", de: "Beim Schließen wird das Fenster in den Infobereich minimiert", fr: "La fermeture de la fenêtre réduira l’application dans la zone de notification", tr: "Pencereyi kapatınca tepsiye küçülecek", tw: "關閉視窗時將最小化至系統匣", uk: "Закриття вікна згортатиме його в трей", pl: "Zamknięcie okna zminimalizuje program do zasobnika") } else { t!("Закрытие окна завершит программу", "Closing the window will quit the program", ar: "إغلاق النافذة سيُنهي البرنامج", ja: "ウィンドウを閉じるとプログラムが終了します", pt: "Fechar a janela vai encerrar o programa", zh: "关闭窗口将退出程序", es: "Cerrar la ventana cerrará el programa", de: "Beim Schließen des Fensters wird das Programm beendet", fr: "La fermeture de la fenêtre quittera le programme", tr: "Pencereyi kapatınca programdan çıkılacak", tw: "關閉視窗時將結束程式", uk: "Закриття вікна завершить роботу програми", pl: "Zamknięcie okna zakończy program") });
                self.save_settings();
                return;
            }
            Act::ToggleAutostart => {
                let want = !startup::self_autostart();
                let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default();
                let ok = startup::set_self_autostart(want, &exe);
                self.toast(match (ok, startup::self_autostart()) {
                    (true, true) => t!("Программа будет запускаться при входе в Windows (сразу в трей)", "The program will start with Windows (straight to the tray)", ar: "سيبدأ البرنامج مع Windows (مباشرة إلى علبة النظام)", ja: "プログラムは Windows と同時に起動します (トレイに直接)", pt: "O programa vai iniciar com o Windows (direto na bandeja)", zh: "程序将随 Windows 启动（直接进托盘）", es: "El programa se iniciará con Windows (directo a la bandeja)", de: "Das Programm startet mit Windows (direkt im Infobereich)", fr: "Le programme démarrera avec Windows (directement dans la zone de notification)", tr: "Program Windows ile başlayacak (doğrudan tepsiye)", tw: "程式將隨 Windows 啟動（直接進入系統匣）", uk: "Програма запускатиметься під час входу у Windows (одразу в трей)", pl: "Program będzie uruchamiał się z Windows (od razu w zasobniku)"),
                    (true, false) => t!("Автозапуск программы отключён", "Autostart is disabled", ar: "بدء التشغيل التلقائي معطّل", ja: "自動起動は無効です", pt: "A inicialização automática está desativada", zh: "已禁用自动启动", es: "El inicio automático está desactivado", de: "Autostart ist deaktiviert", fr: "Le démarrage automatique est désactivé", tr: "Otomatik başlatma kapalı", tw: "已停用自動啟動", uk: "Автозапуск програми вимкнено", pl: "Autostart jest wyłączony"),
                    _ => t!("Не удалось изменить автозапуск", "Could not change autostart", ar: "تعذّر تغيير بدء التشغيل التلقائي", ja: "自動起動を変更できませんでした", pt: "Não foi possível alterar a inicialização automática", zh: "无法更改自动启动", es: "No se pudo cambiar el inicio automático", de: "Autostart konnte nicht geändert werden", fr: "Impossible de modifier le démarrage automatique", tr: "Otomatik başlatma değiştirilemedi", tw: "無法變更自動啟動設定", uk: "Не вдалося змінити автозапуск", pl: "Nie udało się zmienić autostartu"),
                });
                return;
            }
            Act::ToggleEtw => {
                let msg = {
                    let mut d = self.data.borrow_mut();
                    if !d.is_admin {
                        t!("Сеть по процессам требует прав администратора — запустите программу от имени администратора", "Per-process network needs administrator rights - run the program as administrator", ar: "شبكة كل عملية تحتاج صلاحيات المسؤول - شغّل البرنامج كمسؤول", ja: "プロセスごとのネットワークには管理者権限が必要です。管理者として実行してください", pt: "A rede por processo exige direitos de administrador - execute o programa como administrador", zh: "按进程统计网络需要管理员权限——请以管理员身份运行程序", es: "La red por proceso necesita permisos de administrador: ejecuta el programa como administrador", de: "Netzwerk pro Prozess erfordert Administratorrechte - Programm als Administrator ausführen", fr: "Le réseau par processus nécessite les droits d’administrateur : exécutez le programme en tant qu’administrateur", tr: "İşlem başına ağ için yönetici izni gerekiyor; programı yönetici olarak aç", tw: "個別處理程序網路流量需要系統管理員權限——請以系統管理員身分執行程式", uk: "Мережа за процесами потребує прав адміністратора — запустіть програму від імені адміністратора", pl: "Sieć według procesów wymaga uprawnień administratora – uruchom program jako administrator").to_string()
                    } else if let Some(s) = d.etw.take() {
                        crate::net::stop(s);
                        d.net.clear();
                        d.cfg.etw = false;
                        t!("Сеть по процессам выключена", "Per-process network is off", ar: "شبكة كل عملية متوقفة", ja: "プロセスごとのネットワークはオフです", pt: "A rede por processo está desligada", zh: "按进程统计网络已关闭", es: "La red por proceso está desactivada", de: "Netzwerk pro Prozess ist aus", fr: "Le réseau par processus est désactivé", tr: "İşlem başına ağ kapalı", tw: "已關閉個別處理程序網路流量", uk: "Мережа за процесами вимкнена", pl: "Sieć według procesów jest wyłączona").into()
                    } else {
                        d.etw = crate::net::start();
                        d.cfg.etw = d.etw.is_some();
                        if d.etw.is_some() { t!("Сеть по процессам включена (колонка «Сеть»)", "Per-process network is on ('Network' column)", ar: "شبكة كل عملية تعمل (عمود 'الشبكة')", ja: "プロセスごとのネットワークはオンです (「ネットワーク」列)", pt: "A rede por processo está ligada (coluna 'Rede')", zh: "按进程统计网络已开启（「网络」列）", es: "La red por proceso está activada (columna «Red»)", de: "Netzwerk pro Prozess ist an (Spalte „Netzwerk“)", fr: "Le réseau par processus est activé (colonne « Réseau »)", tr: "İşlem başına ağ açık ('Ağ' sütunu)", tw: "已開啟個別處理程序網路流量（「網路」欄）", uk: "Мережа за процесами увімкнена (колонка «Мережа»)", pl: "Sieć według procesów jest włączona (kolumna „Sieć”)").into() } else { t!("Не удалось запустить ETW", "Could not start ETW", ar: "تعذّر بدء ETW", ja: "ETW を開始できませんでした", pt: "Não foi possível iniciar o ETW", zh: "无法启动 ETW", es: "No se pudo iniciar ETW", de: "ETW konnte nicht gestartet werden", fr: "Impossible de démarrer ETW", tr: "ETW başlatılamadı", tw: "無法啟動 ETW", uk: "Не вдалося запустити ETW", pl: "Nie udało się uruchomić ETW").into() }
                    }
                };
                self.toast(&msg);
                self.save_settings();
                return;
            }
            Act::ToggleGpuTemp => {
                let on = {
                    let mut d = self.data.borrow_mut();
                    d.cfg.gpu_temp_always = !d.cfg.gpu_temp_always;
                    d.cfg.gpu_temp_always
                };
                self.toast(if on { t!("Температура GPU читается постоянно", "GPU temperature is read continuously", ar: "تُقرأ حرارة GPU باستمرار", ja: "GPU 温度を常時読み取ります", pt: "A temperatura da GPU é lida continuamente", zh: "正在持续读取 GPU 温度", es: "La temperatura de la GPU se lee todo el tiempo", de: "Die GPU-Temperatur wird fortlaufend gelesen", fr: "La température du GPU est lue en continu", tr: "GPU sıcaklığı sürekli okunuyor", tw: "正在持續讀取 GPU 溫度", uk: "Температура GPU зчитується постійно", pl: "Temperatura GPU jest odczytywana stale") } else { t!("Температура GPU читается только на странице GPU", "GPU temperature is read only on the GPU page", ar: "تُقرأ حرارة GPU في صفحة GPU فقط", ja: "GPU 温度は GPU ページでのみ読み取ります", pt: "A temperatura da GPU é lida só na página da GPU", zh: "仅在 GPU 页面读取 GPU 温度", es: "La temperatura de la GPU solo se lee en la página de la GPU", de: "Die GPU-Temperatur wird nur auf der GPU-Seite gelesen", fr: "La température du GPU est lue uniquement dans la page GPU", tr: "GPU sıcaklığı yalnızca GPU sayfasında okunuyor", tw: "僅在 GPU 頁面讀取 GPU 溫度", uk: "Температура GPU зчитується лише на сторінці GPU", pl: "Temperatura GPU jest odczytywana tylko na stronie GPU") });
                self.save_settings();
                return;
            }
            Act::Export => return self.export(),
            Act::CheckFileLock => {
                if let Some(path) = self.win.handle.hwnd().and_then(|h| sys::pick_file(h, "")) {
                    self.on_drop_files(vec![std::path::PathBuf::from(path)]);
                }
                return;
            }
            Act::ConnFilter => {
                {
                    let mut ui = self.ui.borrow_mut();
                    ui.conn_filter = ui.conn_filter.next();
                    ui.scroll = 0.0;
                }
                self.rebuild();
                self.invalidate();
                return;
            }
            Act::TogglePause => {
                let paused = {
                    let mut ui = self.ui.borrow_mut();
                    ui.paused = !ui.paused;
                    ui.paused
                };
                if !paused {
                    self.rebuild();
                }
                self.toast(if paused {
                    t!("Обновление списка приостановлено (история и правила продолжают работать)", "List refresh paused (history and rules keep running)", zh: "已暂停列表刷新（历史与规则仍在运行）", tw: "已暫停清單重新整理（歷程與規則仍持續執行）")
                } else {
                    t!("Обновление списка возобновлено", "List refresh resumed", zh: "已恢复列表刷新", tw: "已恢復清單重新整理")
                });
                self.invalidate();
                return;
            }
            Act::ToggleHideSys => {
                let on = {
                    let mut d = self.data.borrow_mut();
                    d.cfg.hide_system = !d.cfg.hide_system;
                    d.cfg.hide_system
                };
                self.save_settings();
                self.rebuild();
                self.toast(if on {
                    t!("Системные процессы скрыты", "System processes hidden", zh: "已隐藏系统进程", tw: "已隱藏系統處理程序")
                } else {
                    t!("Показаны все процессы", "Showing all processes", zh: "已显示全部进程", tw: "已顯示所有處理程序")
                });
                self.invalidate();
                return;
            }
            Act::TogglePanel => {
                let on = {
                    let mut d = self.data.borrow_mut();
                    d.cfg.details_panel = !d.cfg.details_panel;
                    d.cfg.details_panel
                };
                self.save_settings();
                self.toast(if on {
                    t!("Панель сведений показана", "Details panel shown", zh: "已显示详情面板", tw: "已顯示詳細資料面板")
                } else {
                    t!("Панель сведений скрыта", "Details panel hidden", zh: "已隐藏详情面板", tw: "已隱藏詳細資料面板")
                });
                self.invalidate();
                return;
            }
            Act::ToggleTree => {
                let on = {
                    let mut d = self.data.borrow_mut();
                    d.cfg.tree_view = !d.cfg.tree_view;
                    d.cfg.tree_view
                };
                self.ui.borrow_mut().expanded.clear();
                self.save_settings();
                self.rebuild();
                self.toast(if on {
                    t!("Включено дерево процессов", "Process tree view enabled", zh: "已切换为进程树视图", tw: "已切換為處理程序樹狀檢視")
                } else {
                    t!("Включена группировка процессов", "Grouped process view enabled", zh: "已切换为分组视图", tw: "已切換為群組檢視")
                });
                self.invalidate();
                return;
            }
            Act::GoToParent => {
                let rows = self.ui.borrow().selected_rows();
                let ppid = {
                    let d = self.data.borrow();
                    rows.first()
                        .and_then(|r| r.pids.first())
                        .and_then(|&pid| d.procs.iter().find(|p| p.pid == pid))
                        .map(|p| p.ppid)
                        .filter(|&pp| pp > 0)
                        .filter(|&pp| d.procs.iter().any(|p| p.pid == pp))
                };
                if let Some(pp) = ppid {
                    self.jump_to_pid(pp);
                } else {
                    self.toast(t!("Родительский процесс уже завершился или недоступен", "Parent process has exited or is unavailable", zh: "父进程已退出或不可达", tw: "父處理程序已結束或無法取得"));
                }
                return;
            }
            Act::InspectProc => {
                self.data.borrow_mut().cfg.details_panel = true;
                {
                    let mut ui = self.ui.borrow_mut();
                    if ui.inspect_tab == crate::inspector::InspectTab::Overview {
                        ui.inspect_tab = crate::inspector::InspectTab::Modules;
                    }
                    ui.detail_scroll = 0.0;
                }
                self.save_settings();
                self.ensure_inspect_cache();
                self.invalidate();
                return;
            }
            Act::CopyInspect => {
                let report = self.build_inspect_report();
                nwg::Clipboard::set_data_text(&self.win, &report);
                self.toast(t!("Сводка скопирована в буфер", "Summary copied to clipboard", zh: "已复制详情摘要", tw: "已複製詳細資料摘要"));
                return;
            }
            Act::HistMode => {
                let mode = {
                    let mut ui = self.ui.borrow_mut();
                    ui.hist_mode = ui.hist_mode.next();
                    ui.hist_hover = None;
                    ui.scroll = 0.0;
                    ui.hist_mode
                };
                if mode == HistMode::Table {
                    self.data.borrow_mut().load_history();
                    self.rebuild();
                } else {
                    self.data.borrow_mut().load_history();
                }
                self.invalidate();
                return;
            }
            Act::HistRange => {
                {
                    let mut ui = self.ui.borrow_mut();
                    ui.hist_range = ui.hist_range.next();
                    ui.hist_hover = None;
                }
                self.invalidate();
                return;
            }
            Act::WatchStop => {
                self.data.borrow_mut().watch = None;
                self.ui.borrow_mut().hist_hover = None;
                self.toast(t!("Отслеживание остановлено", "Process watch stopped", zh: "已停止进程追踪", tw: "已停止追蹤處理程序"));
                self.invalidate();
                return;
            }
            Act::WatchProc => {
                let rows = self.ui.borrow().selected_rows();
                let target = {
                    let d = self.data.borrow();
                    rows.first().and_then(|r| {
                        r.pids
                            .iter()
                            .find_map(|&pid| d.procs.iter().find(|p| p.pid == pid).map(|p| (p.name.clone(), p.exe.clone())))
                    })
                };
                let Some((name, exe)) = target else {
                    self.toast(t!("Сначала выберите процесс в списке", "Select a process row first", zh: "请先在列表中选择进程", tw: "請先在清單中選取處理程序"));
                    return;
                };
                {
                    let mut d = self.data.borrow_mut();
                    let mut w = crate::history::ProcessWatch::new(&name, exe.as_deref());
                    w.record(crate::history::unix_now(), &d.procs);
                    d.watch = Some(w);
                }
                {
                    let mut ui = self.ui.borrow_mut();
                    ui.hist_mode = HistMode::Watch;
                    ui.hist_hover = None;
                }
                self.go_page(Page::History);
                self.toast(&tf!("Отслеживание «{name}» запущено", "Watching '{name}'", zh: "已开始追踪「{name}」", tw: "已開始追蹤「{name}」"));
                self.invalidate();
                return;
            }
            Act::PickWin => {
                if let Some(h) = self.win.handle.hwnd() {
                    self.ui.borrow_mut().picking_window = true;
                    unsafe {
                        SetCapture(h);
                        SetCursor(LoadCursorW(null_mut(), IDC_CROSS));
                    }
                    self.toast(t!("Наведите на окно и нажмите (Esc — отмена)", "Point to a window and click (Esc to cancel)", zh: "将准星移至目标窗口并点击（Esc 取消）", tw: "將準心移至目標視窗並點擊（Esc 取消）"));
                    self.invalidate();
                }
                return;
            }
            Act::CpuGraph(v) => {
                self.data.borrow_mut().cfg.cpu_graph = v;
                let mut ui = self.ui.borrow_mut();
                ui.scroll = 0.0;
                ui.drag = None;
                drop(ui);
                self.save_settings();
                return self.invalidate();
            }
            Act::ToggleKernelTimes => {
                let mut d = self.data.borrow_mut();
                d.cfg.kernel_times = !d.cfg.kernel_times;
                drop(d);
                self.save_settings();
                return self.invalidate();
            }
            Act::ToggleSummary => {
                let mut d = self.data.borrow_mut();
                d.cfg.summary = !d.cfg.summary;
                drop(d);
                let mut ui = self.ui.borrow_mut();
                ui.lay = None; // раскладка другая: список ресурсов появляется или исчезает
                ui.scroll = 0.0;
                ui.drag = None;
                drop(ui);
                self.save_settings();
                return self.invalidate();
            }
            // целый такт, а не только сбор данных: и сообщения правил, и таблицы, и перерисовка (в том числе на паузе)
            Act::RefreshNow => return self.tick(),
            Act::SetSpeed(v) => {
                self.data.borrow_mut().cfg.speed = v;
                self.apply_speed();
                self.save_settings();
                return;
            }
            Act::CopyPerf => {
                let text = self.perf_text();
                nwg::Clipboard::set_data_text(&self.win, &text);
                return self.toast(t!("Скопировано", "Copied", ar: "نُسخ", ja: "コピーしました", pt: "Copiado", zh: "已复制", es: "Copiado", de: "Kopiert", fr: "Copié", tr: "Kopyalandı", tw: "已複製", uk: "Скопійовано", pl: "Skopiowano"));
            }
            _ => {}
        }
        let page = self.ui.borrow().page;
        let rows = self.ui.borrow().selected_rows();
        let Some(row) = rows.first().cloned().or_else(|| self.selected_row()) else {
            self.toast(t!("Сначала выберите строку в списке", "Select a row in the list first", ja: "先にリストで行を選択してください", pt: "Selecione primeiro uma linha na lista", zh: "请先在列表中选择一行", es: "Primero selecciona una fila de la lista", de: "Wählen Sie zuerst eine Zeile in der Liste aus", fr: "Sélectionnez d’abord une ligne dans la liste", tr: "Önce listeden bir satır seçin", tw: "請先在清單中選取一列", uk: "Спочатку виберіть рядок у списку", ar: "حدّد صفًا في القائمة أولًا", pl: "Najpierw zaznacz wiersz na liście"));
            return;
        };
        if act == Act::Toggle {
            return self.toggle_expand(&row.key);
        }
        match page {
            Page::Services => return self.act_service(&row, act),
            Page::Startup => return self.act_startup(&row, act),
            Page::Boost => return self.act_boost(&row, act),
            Page::Rules => {
                if act == Act::RuleDelete {
                    if let Ok(i) = row.key.parse::<usize>() {
                        let mut d = self.data.borrow_mut();
                        if i < d.rules.len() {
                            d.rules.remove(i);
                            d.rule_applied.clear();
                            d.rule_cnt.clear();
                        }
                    }
                    self.save_settings();
                    self.toast(t!("Правило удалено", "Rule deleted", ja: "ルールを削除しました", pt: "Regra excluída", zh: "已删除规则", es: "Regla eliminada", de: "Regel gelöscht", fr: "Règle supprimée", tr: "Kural silindi", tw: "已刪除規則"));
                    self.rebuild();
                }
                return;
            }
            Page::Connections => {
                match act {
                    Act::GoToProc => {
                        if let Some(&pid) = row.pids.first()
                            && pid > 0
                        {
                            self.jump_to_pid(pid);
                        }
                        return;
                    }
                    Act::CopyConn => {
                        let text = format!("{} -> {} ({})", row.cells.get(3).map(String::as_str).unwrap_or(""), row.cells.get(4).map(String::as_str).unwrap_or(""), row.cells.get(2).map(String::as_str).unwrap_or(""));
                        nwg::Clipboard::set_data_text(&self.win, &text);
                        self.toast(t!("Адрес скопирован", "Address copied", zh: "已复制地址", tw: "已複製位址"));
                        return;
                    }
                    Act::ConnClose => {
                        let res = row.aux.parse::<usize>().ok().and_then(|idx| {
                            let d = self.data.borrow();
                            d.conns.get(idx).map(sys::close_tcp4_connection)
                        });
                        match res {
                            Some(Ok(())) => {
                                self.data.borrow_mut().load_connections();
                                self.rebuild();
                                self.invalidate();
                                self.toast(t!("Соединение разорвано", "Connection closed", zh: "已断开连接", tw: "已中斷連線"));
                            }
                            Some(Err(5)) => self.toast(t!("Нужны права администратора для разрыва соединения", "Administrator rights needed to close connection", zh: "需要管理员权限才能断开连接", tw: "需要系統管理員權限才能中斷連線")),
                            Some(Err(87)) | None => self.toast(t!("Можно разорвать только активное IPv4 TCP-соединение", "Only active IPv4 TCP connections can be closed", zh: "仅支持断开活跃的 IPv4 TCP 连接", tw: "僅支援中斷使用中的 IPv4 TCP 連線")),
                            Some(Err(e)) => self.toast(&tf!("Ошибка Win32 {e}", "Win32 error {e}", zh: "Win32 错误 {e}", tw: "Win32 錯誤 {e}")),
                        }
                        return;
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        let mut pids: Vec<u32> = Vec::new();
        for r in &rows {
            for &p in &r.pids {
                if p != 0 && !pids.contains(&p) {
                    pids.push(p);
                }
            }
        }
        self.act_process_pids(&pids, act);
    }

    fn act_process_pids(&self, pids: &[u32], act: Act) {
        let mut pids: Vec<u32> = pids.iter().copied().filter(|&p| p != 0).collect();
        if pids.is_empty() {
            return;
        }
        if matches!(act, Act::EndTask | Act::EndTree | Act::Suspend(true)) {
            let d = self.data.borrow();
            let total = pids.len();
            pids.retain(|&p| d.sys.process(sysinfo::Pid::from_u32(p)).is_none_or(|x| !CRITICAL.contains(&x.name().to_string_lossy().to_lowercase().as_str())));
            if pids.len() < total {
                drop(d);
                self.toast(t!("Критичные системные процессы (csrss, lsass, smss и т.п.) защищены и пропущены", "Critical system processes (csrss, lsass, smss, etc.) are protected and skipped", ja: "重要なシステム プロセス (csrss、lsass、smss など) は保護されているためスキップされます", pt: "Processos críticos do sistema (csrss, lsass, smss etc.) são protegidos e ignorados", zh: "关键系统进程（csrss、lsass、smss 等）受保护，将被跳过", es: "Los procesos críticos del sistema (csrss, lsass, smss, etc.) están protegidos y se omiten", de: "Kritische Systemprozesse (csrss, lsass, smss usw.) sind geschützt und werden übersprungen", fr: "Les processus système critiques (csrss, lsass, smss, etc.) sont protégés et ignorés", tr: "Kritik sistem işlemleri (csrss, lsass, smss vb.) korunur ve atlanır", tw: "關鍵系統處理程序（csrss、lsass、smss 等）受到保護，已予略過"));
                if pids.is_empty() {
                    return;
                }
            }
        }
        if (act == Act::EndTask && pids.len() > 1 || act == Act::EndTree) && !self.confirm(&tf!("Завершить процессов: {} (для дерева — вместе с потомками)?", "End {} processes (for a tree, together with their children)?", ja: "{} 個のプロセスを終了しますか (ツリーの場合は子プロセスも含む)?", pt: "Finalizar {} processos (no caso de árvore, junto com os filhos)?", zh: "结束 {} 个进程（若是进程树，将连同子进程一起结束）？", es: "¿Finalizar {} procesos (en un árbol, junto con sus procesos hijos)?", de: "{} Prozesse beenden (bei einer Struktur zusammen mit ihren untergeordneten Prozessen)?", fr: "Terminer {} processus (avec leurs enfants pour une arborescence) ?", tr: "{} işlem sonlandırılsın mı (ağaçsa alt işlemleriyle birlikte)?", tw: "確定要結束 {} 個處理程序（若為樹狀目錄，將連同子處理程序一併結束）？", pids.len())) {
            return;
        }
        let report = |what: &str, ok: usize| {
            self.toast(&if ok == pids.len() { tf!("{what}: готово ({ok})", "{what}: done ({ok})", ja: "{what}: 完了 ({ok})", pt: "{what}: concluído ({ok})", zh: "{what}：完成（{ok}）", es: "{what}: listo ({ok})", de: "{what}: erledigt ({ok})", fr: "{what} : terminé ({ok})", tr: "{what}: tamamlandı ({ok})", tw: "{what}：已完成（{ok}）") } else { tf!("{what}: удалось {ok} из {} — для остальных нужны права администратора{}", "{what}: {ok} of {} succeeded - the rest need administrator rights{}", ja: "{what}: {} 件中 {ok} 件が成功しました。残りは管理者権限が必要です{}", pt: "{what}: {ok} de {} concluídos - o restante exige direitos de administrador{}", zh: "{what}：{ok} 个成功，共 {} 个——其余需要管理员权限{}", es: "{what}: {ok} de {} correctos; el resto necesita permisos de administrador{}", de: "{what}: {ok} von {} erfolgreich - für den Rest sind Administratorrechte nötig{}", fr: "{what} : {ok} sur {} ont réussi ; les autres nécessitent les droits d’administrateur{}", tr: "{what}: {ok} / {} başarılı; kalanlar için yönetici izni gerekiyor{}", tw: "{what}：已完成 {ok}/{} 個——其餘需要系統管理員權限{}", pids.len(), if self.data.borrow().is_admin { "" } else { t!(" (меню «…» → «Перезапустить от имени администратора»)", " (menu '…' → 'Restart as administrator')", ja: " (メニュー「…」→「管理者として再起動」)", pt: " (menu '…' → 'Reiniciar como administrador')", zh: " （菜单「…」→「以管理员身份重启」）", es: " (menú «…» → «Reiniciar como administrador»)", de: " (Menü „…“ → „Als Administrator neu starten“)", fr: " (menu « … » → « Redémarrer en tant qu’administrateur »)", tr: " (menü '…' → 'Yönetici olarak yeniden başlat')", tw: " （選單「…」→「以系統管理員身分重新啟動」）") }) });
        };
        let births: HashMap<u32, Option<u64>> = {
            let d = self.data.borrow();
            pids.iter().map(|&p| (p, d.birth_of(p))).collect()
        };
        let birth_of = |p: u32| births.get(&p).copied().flatten();
        match act {
            Act::EndTask => {
                let ok = pids.iter().filter(|&&p| sys::kill_verified(p, birth_of(p))).count();
                report(t!("Завершение", "Ending", ja: "終了中", pt: "Finalizando", zh: "正在结束", es: "Finalizando", de: "Beenden", fr: "Arrêt en cours", tr: "Sonlandırılıyor", tw: "正在結束"), ok);
            }
            Act::EndTree => {
                let d = self.data.borrow();
                // a "parent" that started after its child is a reused pid, and csrss and its like are never part of a tree
                let start = |p: u32| d.sys.process(sysinfo::Pid::from_u32(p)).map_or(0, |x| x.start_time());
                let parents = tree_parents(d.procs.iter().map(|p| (p.pid, p.ppid, p.name.as_str())), start);
                let all = descendants(&parents, &pids);
                let tree_births: Vec<(u32, Option<u64>)> = all.iter().map(|&p| (p, d.birth_of(p))).collect();
                drop(d);
                let ok = tree_births.iter().filter(|&&(p, b)| sys::kill_verified(p, b)).count();
                self.toast(&tf!("Завершено {ok} из {} (с потомками)", "Ended {ok} of {} (with children)", ja: "{} 件中 {ok} 件を終了しました (子プロセス含む)", pt: "Finalizados {ok} de {} (com os filhos)", zh: "已结束 {ok} 个，共 {} 个（含子进程）", es: "Finalizados {ok} de {} (con sus hijos)", de: "{ok} von {} beendet (mit untergeordneten Prozessen)", fr: "{ok} sur {} terminés (avec les enfants)", tr: "{ok} / {} işlem sonlandırıldı (alt işlemleriyle)", tw: "已結束 {ok}/{} 個（含子處理程序）", all.len()));
            }
            Act::Prio(c) => report(t!("Приоритет", "Priority", ja: "優先度", pt: "Prioridade", zh: "优先级", es: "Prioridad", de: "Priorität", fr: "Priorité", tr: "Öncelik", tw: "優先順序"), pids.iter().filter(|&&p| sys::set_priority_verified(p, birth_of(p), c)).count()),
            Act::IoPrio(p) => report(t!("Приоритет ввода-вывода", "I/O priority", zh: "I/O 优先级", tw: "I/O 優先順序"), pids.iter().filter(|&&pid| sys::set_io_priority_verified(pid, birth_of(pid), p)).count()),
            Act::DumpProc => {
                let pid = pids[0];
                let name = {
                    let d = self.data.borrow();
                    d.procs.iter().find(|p| p.pid == pid).map_or_else(|| format!("pid_{pid}"), |p| p.name.clone())
                };
                sys::start_minidump_async(pid, birth_of(pid), name);
                self.toast(t!("Создание дампа памяти…", "Creating memory dump…", zh: "正在创建内存转储…", tw: "正在建立記憶體傾印…"));
            }
            Act::FileProps => {
                let d = self.data.borrow();
                let path = pids.iter().find_map(|&p| d.procs.iter().find(|x| x.pid == p).and_then(|x| x.exe.clone()));
                drop(d);
                match path {
                    Some(p) if sys::open_file_properties(&p) => {}
                    _ => self.toast(t!("Свойства файла недоступны", "File properties unavailable", zh: "无法打开文件属性", tw: "無法開啟檔案內容")),
                }
            }
            Act::Suspend(on) => {
                let ok: Vec<u32> = pids.iter().copied().filter(|&p| sys::suspend_verified(p, birth_of(p), on)).collect();
                {
                    let mut d = self.data.borrow_mut();
                    for p in &ok {
                        if on { d.suspended.insert(*p) } else { d.suspended.remove(p) };
                    }
                }
                report(if on { t!("Приостановка", "Suspending", ja: "中断中", pt: "Suspendendo", zh: "正在挂起", es: "Suspendiendo", de: "Anhalten", fr: "Suspension en cours", tr: "Askıya alınıyor", tw: "正在暫停") } else { t!("Возобновление", "Resuming", ja: "再開中", pt: "Retomando", zh: "正在继续", es: "Reanudando", de: "Fortsetzen", fr: "Reprise en cours", tr: "Devam ettiriliyor", tw: "正在繼續") }, ok.len());
            }
            Act::Efficiency => {
                let on = !pids.iter().all(|p| self.data.borrow().efficiency.contains(p));
                let ok: Vec<u32> = pids.iter().copied().filter(|&p| sys::set_efficiency_verified(p, birth_of(p), on)).collect();
                {
                    let mut d = self.data.borrow_mut();
                    for p in &ok {
                        if on { d.efficiency.insert(*p) } else { d.efficiency.remove(p) };
                    }
                }
                report(if on { t!("Режим эффективности включён", "Efficiency mode on", ja: "効率モードをオンにしました", pt: "Modo de eficiência ligado", zh: "能效模式已开启", es: "Modo de eficiencia activado", de: "Effizienzmodus an", fr: "Mode d’efficacité activé", tr: "Verimlilik modu açık", tw: "已開啟效率模式") } else { t!("Режим эффективности выключен", "Efficiency mode off", ja: "効率モードをオフにしました", pt: "Modo de eficiência desligado", zh: "能效模式已关闭", es: "Modo de eficiencia desactivado", de: "Effizienzmodus aus", fr: "Mode d’efficacité désactivé", tr: "Verimlilik modu kapalı", tw: "已關閉效率模式") }, ok.len());
            }
            Act::TrimMemory => report(t!("Рабочий набор очищен", "Working set trimmed", ja: "ワーキング セットを整理しました", pt: "Conjunto de trabalho reduzido", zh: "已整理内存工作集"), pids.iter().filter(|&&p| sys::trim_working_set_verified(p, birth_of(p))).count()),
            Act::Affinity(half) => report(t!("Привязка к ядрам", "Core affinity", ja: "コア アフィニティ", pt: "Afinidade de núcleos", zh: "CPU 相关性", es: "Afinidad de núcleos", de: "Kernaffinität", fr: "Affinité des cœurs", tr: "Çekirdek ataması", tw: "核心親和性"), pids.iter().filter(|&&p| sys::set_affinity_verified(p, birth_of(p), half)).count()),
            Act::Win(op) => {
                let ok = pids.iter().any(|&p| sys::control_process_window(p, op));
                if !ok {
                    self.toast(t!("У этого процесса нет видимого окна", "No visible window found for this process", zh: "该进程没有可见窗口", tw: "此處理程序沒有可見視窗"));
                }
            }
            Act::OpenDir => {
                let d = self.data.borrow();
                let path = pids.iter().find_map(|&p| d.procs.iter().find(|x| x.pid == p).and_then(|x| x.exe.clone()));
                drop(d);
                match path {
                    Some(p) => winrust_common::reveal(&p.replace("\\..\\", "\\")),
                    None => self.toast(t!("Путь к файлу недоступен (системный или защищённый процесс)", "File path unavailable (system or protected process)", ja: "ファイルのパスを取得できません (システムまたは保護されたプロセス)", pt: "Caminho do arquivo indisponível (processo do sistema ou protegido)", zh: "无法获取文件路径（系统进程或受保护进程）", es: "Ruta del archivo no disponible (proceso del sistema o protegido)", de: "Dateipfad nicht verfügbar (System- oder geschützter Prozess)", fr: "Chemin du fichier indisponible (processus système ou protégé)", tr: "Dosya yolu yok (sistem veya korumalı işlem)", tw: "無法取得檔案路徑（系統或受保護的處理程序）")),
                }
            }
            Act::CopyCmd => {
                let d = self.data.borrow();
                let cmd = process_cmd(&d, pids[0]);
                drop(d);
                if cmd.is_empty() {
                    self.toast(t!("Командная строка недоступна для этого процесса", "Command line unavailable for this process", ja: "このプロセスのコマンド ラインを取得できません", pt: "Linha de comando indisponível para este processo", zh: "此进程无法获取命令行", es: "Línea de comandos no disponible para este proceso", de: "Befehlszeile für diesen Prozess nicht verfügbar", fr: "Ligne de commande indisponible pour ce processus", tr: "Bu işlemin komut satırı alınamıyor", tw: "無法取得此處理程序的命令列"));
                } else {
                    nwg::Clipboard::set_data_text(&self.win, &cmd);
                    self.toast(t!("Командная строка скопирована", "Command line copied", ja: "コマンド ラインをコピーしました", pt: "Linha de comando copiada", zh: "已复制命令行", es: "Línea de comandos copiada", de: "Befehlszeile kopiert", fr: "Ligne de commande copiée", tr: "Komut satırı kopyalandı", tw: "已複製命令列"));
                }
            }
            Act::RuleLower | Act::RuleNotify | Act::RulePersistPrio(_) | Act::RulePersistEco | Act::RulePersistHalf => {
                let name = {
                    let d = self.data.borrow();
                    d.procs.iter().find(|p| p.pid == pids[0]).map(|p| p.name.to_lowercase())
                };
                let Some(name) = name else { return };
                let (rule_act, cpu, secs) = match act {
                    Act::RuleLower => (store::RuleAct::Lower, 25.0, 60),
                    Act::RuleNotify => (store::RuleAct::Notify, 25.0, 60),
                    Act::RulePersistPrio(c) => (store::RuleAct::SetPrio(c), 0.0, 0),
                    Act::RulePersistEco => (store::RuleAct::Efficiency, 0.0, 0),
                    Act::RulePersistHalf => (store::RuleAct::AffinityHalf, 0.0, 0),
                    _ => return,
                };
                let msg = {
                    let mut d = self.data.borrow_mut();
                    if d.rules.iter().any(|r| r.proc == name && r.act == rule_act) {
                        t!("Такое правило уже есть (страница «Правила»)", "This rule already exists ('Rules' page)", ja: "このルールはすでに存在します (「ルール」ページ)", pt: "Esta regra já existe (página 'Regras')", zh: "该规则已存在（「规则」页面）", es: "Esta regla ya existe (página «Reglas»)", de: "Diese Regel gibt es bereits (Seite „Regeln“)", fr: "Cette règle existe déjà (page « Règles »)", tr: "Bu kural zaten var ('Kurallar' sayfası)", tw: "此規則已存在（「規則」頁面）").to_string()
                    } else {
                        d.rules.push(store::Rule { proc: name.clone(), cpu, secs, act: rule_act, hits: 0 });
                        if rule_act.is_persistent() {
                            tf!("Добавлено постоянное правило для «{name}»", "Persistent launch rule added for '{name}'", zh: "已为「{name}」添加启动持久化规则", tw: "已為「{name}」新增啟動持久化規則")
                        } else {
                            tf!("Правило добавлено: «{name}» — ЦП > 25% дольше 60 с", "Rule added: '{name}' - CPU > 25% for over 60 s", ja: "ルールを追加しました: '{name}' - CPU が 60 秒を超えて 25% 超", pt: "Regra adicionada: '{name}' - CPU > 25% por mais de 60 s", zh: "已添加规则：「{name}」——CPU 超过 25% 持续 60 秒以上", es: "Regla añadida: «{name}»: CPU > 25% durante más de 60 s", de: "Regel hinzugefügt: „{name}“ - CPU > 25 % länger als 60 s", fr: "Règle ajoutée : « {name} » — processeur > 25 % pendant plus de 60 s", tr: "Kural eklendi: '{name}' - CPU 60 saniyeden uzun süre %25'i aştı", tw: "已新增規則：「{name}」——CPU > 25% 持續超過 60 秒")
                        }
                    }
                };
                self.save_settings();
                self.toast(&msg);
            }
            _ => {}
        }
    }

    fn act_service(&self, row: &Row, act: Act) {
        let n = row.aux.clone();
        match act {
            Act::SvcStart | Act::SvcStop => {
                let start = act == Act::SvcStart;
                self.toast(&match sys::service_ctl(&n, start) {
                    Ok(()) => tf!("Служба {n}: команда отправлена", "Service {n}: command sent", ja: "サービス {n}: コマンドを送信しました", pt: "Serviço {n}: comando enviado", zh: "服务 {n}：命令已发送", es: "Servicio {n}: orden enviada", de: "Dienst {n}: Befehl gesendet", fr: "Service {n} : commande envoyée", tr: "Hizmet {n}: komut gönderildi", tw: "服務 {n}：已傳送命令"),
                    Err(5) => tf!("Служба {n}: отказано в доступе — запустите от администратора", "Service {n}: access denied - run as administrator", ja: "サービス {n}: アクセスが拒否されました。管理者として実行してください", pt: "Serviço {n}: acesso negado - execute como administrador", zh: "服务 {n}：拒绝访问——请以管理员身份运行", es: "Servicio {n}: acceso denegado; ejecuta como administrador", de: "Dienst {n}: Zugriff verweigert - als Administrator ausführen", fr: "Service {n} : accès refusé — exécutez en tant qu’administrateur", tr: "Hizmet {n}: erişim reddedildi; yönetici olarak aç", tw: "服務 {n}：存取被拒——請以系統管理員身分執行"),
                    Err(e) => tf!("Служба {n}: ошибка Win32 {e}", "Service {n}: Win32 error {e}", ja: "サービス {n}: Win32 エラー {e}", pt: "Serviço {n}: erro Win32 {e}", zh: "服务 {n}：Win32 错误 {e}", es: "Servicio {n}: error de Win32 {e}", de: "Dienst {n}: Win32-Fehler {e}", fr: "Service {n} : erreur Win32 {e}", tr: "Hizmet {n}: Win32 hatası {e}", tw: "服務 {n}：Win32 錯誤 {e}"),
                });
            }
            Act::SvcRestart => {
                sys::start_service_restart_async(n.clone());
                self.toast(&tf!("Служба {n}: перезапуск…", "Service {n}: restarting…", zh: "服务 {n}：正在重启…", tw: "服務 {n}：正在重新啟動…"));
            }
            Act::GoToProc => {
                if let Some(&pid) = row.pids.first()
                    && pid > 0
                {
                    self.jump_to_pid(pid);
                } else {
                    self.toast(t!("Служба сейчас не запущена", "Service is not running", zh: "该服务当前未运行", tw: "此服務目前未執行"));
                }
            }
            Act::SvcStartType(st) => {
                self.toast(&match sys::service_set_start_type(&n, st) {
                    Ok(()) => tf!("Служба {n}: тип запуска -> {}", "Service {n}: startup type -> {}", zh: "服务 {n}：启动类型 -> {}", tw: "服務 {n}：啟動類型 -> {}", st.label()),
                    Err(5) => tf!("Служба {n}: нужны права администратора", "Service {n}: administrator rights needed", zh: "服务 {n}：需要管理员权限", tw: "服務 {n}：需要系統管理員權限"),
                    Err(e) => tf!("Служба {n}: ошибка Win32 {e}", "Service {n}: Win32 error {e}", zh: "服务 {n}：Win32 错误 {e}", tw: "服務 {n}：Win32 錯誤 {e}"),
                });
            }
            Act::OpenDir => {
                if let Some(p) = sys::service_binary_path(&n) {
                    winrust_common::reveal(&p);
                } else {
                    self.toast(t!("Не удалось определить путь службы", "Could not resolve service executable path", zh: "无法解析服务文件路径", tw: "無法解析服務執行檔路徑"));
                }
            }
            _ => {}
        }
    }

    fn act_startup(&self, row: &Row, act: Act) {
        let on = match act {
            Act::StartEnable => true,
            Act::StartDisable => false,
            Act::OpenDir => {
                if let Some(p) = &row.icon_path { winrust_common::reveal(p); }
                return;
            }
            _ => return,
        };
        let msg = {
            let d = self.data.borrow();
            match d.startup.iter().find(|s| s.key() == row.key) {
                Some(it) => match startup::set_enabled(it, on) {
                    Ok(()) => format!("«{}»: {}", it.name, if on { t!("включено", "enabled", ja: "有効", pt: "ativado", zh: "已启用", es: "habilitado", de: "aktiviert", fr: "activé", tr: "etkin", tw: "已啟用") } else { t!("отключено — не будет запускаться при входе в Windows", "disabled - will not start with Windows", ja: "無効 - Windows と同時に起動しません", pt: "desativado - não vai iniciar com o Windows", zh: "已禁用——不会随 Windows 启动", es: "deshabilitado: no se iniciará con Windows", de: "deaktiviert - startet nicht mit Windows", fr: "désactivé — ne démarrera pas avec Windows", tr: "devre dışı; Windows ile başlamayacak", tw: "已停用——不會隨 Windows 啟動") }),
                    Err(5) => tf!("«{}»: нужны права администратора", "'{}': administrator rights needed", ja: "'{}': 管理者権限が必要です", pt: "'{}': direitos de administrador necessários", zh: "「{}」：需要管理员权限", es: "«{}»: se necesitan permisos de administrador", de: "„{}“: Administratorrechte erforderlich", fr: "« {} » : droits d’administrateur requis", tr: "'{}': yönetici izni gerekiyor", tw: "「{}」：需要系統管理員權限", it.name),
                    Err(e) => tf!("«{}»: ошибка Win32 {e}", "'{}': Win32 error {e}", ja: "'{}': Win32 エラー {e}", pt: "'{}': erro Win32 {e}", zh: "「{}」：Win32 错误 {e}", es: "«{}»: error de Win32 {e}", de: "„{}“: Win32-Fehler {e}", fr: "« {} » : erreur Win32 {e}", tr: "'{}': Win32 hatası {e}", tw: "「{}」：Win32 錯誤 {e}", it.name),
                },
                None => return,
            }
        };
        self.data.borrow_mut().load_startup();
        self.rebuild();
        self.toast(&msg);
    }

    fn act_boost(&self, row: &Row, act: Act) {
        let on = match act {
            Act::BoostOn => true,
            Act::BoostOff => false,
            _ => return,
        };
        let Some(id) = crate::boost::Id::from_key(&row.key) else { return };
        if on && id == crate::boost::Id::Defender && !self.confirm(t!("Defender перестанет проверять кэши сборки и библиотеки игр (cargo, npm, pip, Steam, Epic…). Вредоносный файл в этих папках не будет найден при открытии. Включить?", "Defender will stop scanning build caches and game libraries (cargo, npm, pip, Steam, Epic…). A malicious file in those folders will not be caught when opened. Enable?", ja: "Defender はビルド キャッシュとゲーム ライブラリ (cargo、npm、pip、Steam、Epic…) のスキャンを停止します。これらのフォルダー内の悪意のあるファイルは、開いても検出されません。有効にしますか?", pt: "O Defender vai deixar de verificar caches de compilação e bibliotecas de jogos (cargo, npm, pip, Steam, Epic…). Um arquivo malicioso nessas pastas não será detectado ao ser aberto. Ativar?", zh: "Defender 将不再扫描编译缓存和游戏库（cargo、npm、pip、Steam、Epic…）。这些文件夹中的恶意文件在被打开时不会被拦截。要启用吗？", es: "Defender dejará de analizar las cachés de compilación y las bibliotecas de juegos (cargo, npm, pip, Steam, Epic…). Un archivo malicioso en esas carpetas no se detectará al abrirlo. ¿Activar?", de: "Defender prüft die Caches von Builds und Spielebibliotheken (cargo, npm, pip, Steam, Epic …) nicht mehr. Eine schädliche Datei in diesen Ordnern wird beim Öffnen nicht erkannt. Aktivieren?", fr: "Defender cessera d’analyser les caches de compilation et les bibliothèques de jeux (cargo, npm, pip, Steam, Epic…). Les fichiers malveillants présents dans ces dossiers ne seront pas détectés à leur ouverture. Activer ?", tr: "Defender derleme önbelleklerini ve oyun kitaplıklarını (cargo, npm, pip, Steam, Epic…) taramayı bırakacak. Bu klasörlerdeki kötü amaçlı dosyalar açıldığında yakalanmayabilir. Etkinleştirilsin mi?", tw: "Defender 將停止掃描建置快取與遊戲庫（cargo、npm、pip、Steam、Epic…）。開啟這些資料夾中的惡意檔案時將不會被攔截。確定要啟用嗎？")) {
            return;
        }
        if on && id == crate::boost::Id::Vbs && !self.confirm(t!("Безопасность на основе виртуализации и целостность памяти выключатся после перезагрузки: вредоносному драйверу будет проще попасть в ядро. Включить?", "Virtualization-based security and memory integrity turn off after a reboot: a malicious driver gets into the kernel more easily. Turn on?", ja: "再起動後に仮想化ベースのセキュリティとメモリ整合性がオフになり、悪意のあるドライバーがカーネルに入り込みやすくなります。有効にしますか?", pt: "A segurança baseada em virtualização e a integridade de memória serão desligadas após reiniciar: um driver malicioso entra no kernel com mais facilidade. Ativar?", zh: "重启后将关闭基于虚拟化的安全性和内存完整性：恶意驱动更容易进入内核。要开启吗？", es: "La seguridad basada en virtualización y la integridad de memoria se desactivan tras reiniciar: un controlador malicioso entra en el kernel con más facilidad. ¿Activar?", de: "Die virtualisierungsbasierte Sicherheit und die Speicherintegrität werden nach einem Neustart ausgeschaltet: Ein schädlicher Treiber gelangt leichter in den Kernel. Einschalten?", fr: "La sécurité basée sur la virtualisation et l’intégrité de la mémoire seront désactivées après un redémarrage : un pilote malveillant pourra plus facilement accéder au noyau. Activer ?", tr: "Sanallaştırma tabanlı güvenlik ve bellek bütünlüğü yeniden başlatınca kapanır; kötü amaçlı sürücülerin çekirdeğe erişmesi kolaylaşır. Etkinleştirilsin mi?", tw: "重新啟動後將關閉虛擬化型安全性與記憶體完整性：惡意驅動程式將更容易進入核心。確定要開啟嗎？")) {
            return;
        }
        // донор токена для программ, которые профиль запустит обратно: sihost.exe работает в каждом сеансе без повышения
        let donors: Vec<u32> = self.data.borrow().procs.iter().filter(|p| p.name.eq_ignore_ascii_case("sihost.exe")).map(|p| p.pid).collect();
        match crate::boost::start(id, on, donors) {
            Ok(()) => self.toast(&tf!("{}: выполняется…", "{}: running…", ja: "{}: 実行中…", pt: "{}: executando…", zh: "{}：正在运行…", es: "{}: en curso…", de: "{}: wird ausgeführt …", fr: "{} : en cours d’exécution…", tr: "{}: çalışıyor…", tw: "{}：正在執行…", id.title())),
            Err(e) => self.toast(&format!("{}: {e}", id.title())),
        }
        self.rebuild();
    }

    fn confirm(&self, text: &str) -> bool {
        let p = nwg::MessageParams { title: t!("Подтверждение", "Confirmation", ja: "確認", pt: "Confirmação", zh: "确认", es: "Confirmación", de: "Bestätigung", tr: "Onay", tw: "確認"), content: text, buttons: nwg::MessageButtons::YesNo, icons: nwg::MessageIcons::Warning };
        nwg::modal_message(&self.win, &p) == nwg::MessageChoice::Yes
    }
}
