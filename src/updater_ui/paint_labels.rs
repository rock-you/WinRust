pub(super) fn fmt_age(secs: Option<u64>) -> String {
    let Some(ts) = secs else {
        return t!("Не проверялось", "Never checked", ar: "لم يُتحقق قط", ja: "未確認", pt: "Nunca verificado", zh: "从未检查", cs: "Dosud nekontrolováno", es: "Nunca comprobado", de: "Nie geprüft", fr: "Jamais vérifié", tr: "Hiç denetlenmedi", tw: "從未檢查", ko: "확인한 적 없음", uk: "Ще не перевірялося", pl: "Nigdy nie sprawdzano").into();
    };
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(ts, |d| d.as_secs());
    let diff = now.saturating_sub(ts);
    if diff < 60 {
        t!("только что", "just now", ar: "الآن", ja: "たった今", pt: "agora mesmo", zh: "刚刚", cs: "právě teď", es: "justo ahora", de: "gerade eben", fr: "à l’instant", tr: "az önce", tw: "剛剛", ko: "방금", uk: "щойно", pl: "przed chwilą").into()
    } else if diff < 3600 {
        tf!("{} мин назад", "{} min ago", ar: "قبل {} دقيقة", ja: "{} 分前", pt: "há {} min", zh: "{} 分钟前", cs: "před {} min", es: "hace {} min", de: "vor {} Min.", fr: "il y a {} min", tr: "{} dk önce", tw: "{} 分鐘前", ko: "{}분 전", uk: "{} хв тому", pl: "{} min temu", diff / 60)
    } else {
        tf!("{} ч назад", "{} hr ago", ar: "قبل {} ساعة", ja: "{} 時間前", pt: "há {} h", zh: "{} 小时前", cs: "před {} h", es: "hace {} h", de: "vor {} Std.", fr: "il y a {} h", tr: "{} sa önce", tw: "{} 小時前", ko: "{}시간 전", uk: "{} год тому", pl: "{} godz. temu", diff / 3600)
    }
}

pub(crate) fn restart_banner(count: usize) -> String {
    if count == 1 {
        t!(
            "1 приложение нужно перезапустить, чтобы применить обновление. Выберите ниже или нажмите «Перезапустить все».",
            "1 running app needs to restart to apply the update. Select it below or click Restart all.", ar: "يحتاج تطبيق واحد قيد التشغيل إلى إعادة التشغيل لتطبيق التحديث. حدّده أدناه أو انقر على إعادة تشغيل الكل.",
            ja: "更新を適用するには、実行中のアプリ 1 件の再起動が必要です。下で選択するか「すべて再起動」を押してください。",
            pt: "1 app em execução precisa reiniciar para aplicar a atualização. Selecione abaixo ou clique em Reiniciar tudo.",
            zh: "有 1 个正在运行的应用需要重启以应用更新。请在下方选择或点击“全部重启”。",
            cs: "Aktualizace vyžaduje restart jedné spuštěné aplikace. Vyberte ji níže nebo klikněte na Restartovat vše.", es: "1 aplicación en ejecución debe reiniciarse para aplicar la actualización. Selecciónala abajo o pulsa Reiniciar todo.",
            de: "1 laufende App muss neu gestartet werden, um das Update anzuwenden. Unten auswählen oder „Alle neu starten“ klicken.",
            fr: "1 application en cours doit redémarrer pour appliquer la mise à jour. Sélectionnez-la ci-dessous ou cliquez sur Tout redémarrer.",
            tr: "Güncellemeyi uygulamak için çalışan 1 uygulamanın yeniden başlatılması gerekiyor. Aşağıdan seçin veya Tümünü yeniden başlat’a tıklayın.",
            tw: "有 1 個正在執行的應用程式需要重新啟動才能套用更新。請在下方勾選，或按一下「全部重新啟動」。",
            ko: "업데이트를 적용하려면 실행 중인 앱 1개를 다시 시작해야 합니다. 아래에서 선택하거나 ‘모두 다시 시작’을 클릭하세요.", uk: "1 запущену програму потрібно перезапустити, щоб застосувати оновлення. Виберіть її нижче або натисніть «Перезапустити всі».", pl: "1 uruchomiona aplikacja wymaga ponownego uruchomienia, aby zastosować aktualizację. Zaznacz ją poniżej lub kliknij Uruchom ponownie wszystkie."
        ).into()
    } else {
        tf!(
            "Нужно перезапустить приложений: {count}, чтобы применить обновление. Выберите ниже или нажмите «Перезапустить все».",
            "{count} running apps need to restart to apply the update. Select which to restart below or click Restart all.", ar: "تحتاج {count} تطبيقات قيد التشغيل إلى إعادة التشغيل لتطبيق التحديث. حدّد ما تريد إعادة تشغيله أدناه أو انقر على إعادة تشغيل الكل.",
            ja: "更新を適用するには、実行中のアプリ {count} 件の再起動が必要です。下で選択するか「すべて再起動」を押してください。",
            pt: "{count} apps em execução precisam reiniciar para aplicar a atualização. Escolha abaixo ou clique em Reiniciar tudo.",
            zh: "有 {count} 个正在运行的应用需要重启以应用更新。请在下方选择或点击“全部重启”。",
            cs: "Počet aplikací, které je nutné restartovat kvůli aktualizaci: {count}. Vyberte je níže nebo klikněte na Restartovat vše.", es: "{count} aplicaciones en ejecución deben reiniciarse para aplicar la actualización. Selecciónalas abajo o pulsa Reiniciar todo.",
            de: "{count} laufende Apps müssen neu gestartet werden, um das Update anzuwenden. Unten auswählen oder „Alle neu starten“ klicken.",
            fr: "{count} applications en cours doivent redémarrer pour appliquer la mise à jour. Sélectionnez-les ci-dessous ou cliquez sur Tout redémarrer.",
            tr: "Güncellemeyi uygulamak için çalışan {count} uygulamanın yeniden başlatılması gerekiyor. Aşağıdan seçin veya Tümünü yeniden başlat’a tıklayın.",
            tw: "有 {count} 個正在執行的應用程式需要重新啟動才能套用更新。請在下方勾選，或按一下「全部重新啟動」。",
            ko: "업데이트를 적용하려면 실행 중인 앱 {count}개를 다시 시작해야 합니다. 아래에서 선택하거나 ‘모두 다시 시작’을 클릭하세요.", uk: "Потрібно перезапустити програм: {count}, щоб застосувати оновлення. Виберіть нижче або натисніть «Перезапустити всі».", pl: "Aplikacje wymagające ponownego uruchomienia, aby zastosować aktualizację: {count}. Zaznacz je poniżej lub kliknij Uruchom ponownie wszystkie."
        )
    }
}
