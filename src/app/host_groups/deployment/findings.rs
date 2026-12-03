use super::*;

pub(super) fn view(
    id: TabId,
    revision: u64,
    policy: &str,
    member: &SftpRosterMember,
    row: &SftpDeploymentTarget,
    ctx: &ViewContext<TerminalApp>,
) -> Option<View> {
    let check = row.check.as_ref()?;
    let findings = check.findings.as_ref()?;
    let pane = row.pane;
    let lines = findings
        .lines
        .iter()
        .enumerate()
        .map(|(index, line)| KeyedView::new(index.to_string(), text(line)));
    Some(
        Grid::new()
            .margin(16.0)
            .row_spacing(12.0)
            .rows([GridLength::Auto, GridLength::STAR])
            .children((
                StackPanel::new().spacing(8.0).children((
                    TextBlock::new().font_size(24.0).text("Deployment findings"),
                    text(&member.label),
                    text(format!("{} · {policy}", status_label(&check.status))),
                    text(&findings.summary),
                    row.error.as_ref().map_or_else(View::empty, text),
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(8.0)
                        .children((
                            Button::new()
                                .on_click(ctx.callback(move |_| {
                                    message(id, Action::BackToResults(revision))
                                }))
                                .content("Back to deployment results"),
                            row.report_path.as_ref().map_or_else(View::empty, |_| {
                                Button::new()
                                    .on_click(ctx.callback(move |_| {
                                        message(id, Action::OpenEvidence(revision, pane))
                                    }))
                                    .content("Open saved evidence")
                            }),
                        )),
                    row.report_path.as_ref().map_or_else(View::empty, |path| {
                        text(format!("Evidence  {}", path.display()))
                    }),
                    if findings.has_more {
                        text(format!(
                            "Showing the first {} findings.",
                            findings.lines.len()
                        ))
                    } else {
                        View::empty()
                    },
                )),
                ScrollViewer::new()
                    .grid_row(1)
                    .content(if findings.lines.is_empty() {
                        text("No policy findings")
                    } else {
                        StackPanel::new().spacing(8.0).keyed_children(lines)
                    }),
            )),
    )
}
