use super::*;
use w11term::diagnostic_text::bytes;

pub(super) fn view(
    summary: &victims::Summary,
    visit: &Arc<()>,
    enabled: bool,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let counts = [
        Some(format!(
            "Recognized kill records · {}",
            summary.recognized_kill_records
        )),
        (summary.omitted_records != 0).then(|| {
            format!(
                "Additional records in the journal · {}",
                summary.omitted_records
            )
        }),
        (summary.oversized_lines != 0)
            .then(|| format!("Oversized lines skipped · {}", summary.oversized_lines)),
    ];
    let rows = summary.victims.iter().map(|victim| {
        let scope = victim.scope.label();
        let info = [
            Some(format!("{} · PID {} · {scope}", victim.task, victim.pid)),
            victim
                .timestamp
                .as_ref()
                .map(|time| time.replacen('T', " ", 1)),
            victim.rss_bytes.map(|rss| format!("RSS {}", bytes(rss))),
            victim.uid.map(|uid| format!("UID {uid}")),
            victim
                .limit_cgroup
                .as_ref()
                .map(|path| format!("OOM limit cgroup {path}")),
            victim
                .task_cgroup
                .as_ref()
                .map(|path| format!("Task cgroup {path}")),
        ];
        let limits = victim.cgroup_limits.iter().map(|limit| {
            let line = limit.line;
            let visit = visit.clone();
            KeyedView::new(
                format!("limit-{line}"),
                StackPanel::new().spacing(2.0).children((
                    caption(&crate::app::health::oom::limit_label(limit)),
                    saved::comparison_button(
                        &format!("Open OOM limit journal line {line}"),
                        "\u{e7c3}",
                        enabled,
                        ctx.callback(move |_| {
                            Message::Health(Action::OpenOomBundleJournal(visit.clone(), Some(line)))
                        }),
                    ),
                )),
            )
        });
        let line = victim.line;
        let visit = visit.clone();
        KeyedView::new(
            format!("kill-{line}"),
            StackPanel::new().spacing(3.0).keyed_children(
                info.into_iter()
                    .enumerate()
                    .filter_map(|(index, text)| {
                        text.map(|text| KeyedView::new(format!("detail-{index}"), caption(&text)))
                    })
                    .chain(limits)
                    .chain([KeyedView::new(
                        "open-line",
                        saved::comparison_button(
                            &format!("Open OOM journal line {line}"),
                            "\u{e7c3}",
                            enabled,
                            ctx.callback(move |_| {
                                Message::Health(Action::OpenOomBundleJournal(
                                    visit.clone(),
                                    Some(line),
                                ))
                            }),
                        ),
                    )]),
            ),
        )
    });
    StackPanel::new().spacing(8.0).keyed_children(
        counts
            .into_iter()
            .enumerate()
            .filter_map(|(index, text)| {
                text.map(|text| KeyedView::new(format!("count-{index}"), caption(&text)))
            })
            .chain(rows),
    )
}
