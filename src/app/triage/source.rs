//! Local inspection of one numbered report row. No new collection or network request.
use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::app) enum Focus {
    Finding(usize),
    Stdout(usize),
    Stderr(usize),
}

impl Focus {
    pub(in crate::app) fn label(self) -> String {
        match self {
            Self::Finding(n) | Self::Stdout(n) => format!("stdout line {n}"),
            Self::Stderr(n) => format!("stderr line {n}"),
        }
    }

    fn data(self, report: &TriageReport, index: usize) -> Option<(&str, usize)> {
        let sample = report.collection.samples.get(index)?;
        match self {
            Self::Stdout(n) | Self::Finding(n) => Some((&sample.stdout.text, n)),
            Self::Stderr(n) => Some((&sample.stderr.text, n)),
        }
    }

    pub(in crate::app) fn exists(self, report: &TriageReport, index: usize) -> bool {
        self.data(report, index)
            .is_some_and(|(text, n)| n > 0 && n <= text.len() && text.lines().nth(n - 1).is_some())
    }
}

impl Panel {
    pub(in crate::app) fn inspect_source(&mut self, sample: usize, focus: Focus) {
        if let Some((report, ..)) = self.report_selection()
            && focus.exists(report, sample)
        {
            self.sample = sample;
            self.evidence_line = Some(focus);
        }
    }
}

pub(super) fn view(
    report: &TriageReport,
    index: usize,
    focus: Focus,
    attach: View,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let sample = &report.collection.samples[index];
    let probe = &report.target.probes[index];
    let (text, number) = focus.data(report, index).unwrap();
    let back = ctx.callback(|_| message(Action::BackToSample));
    let title = format!("{} · {}", sample.id, focus.label());
    let start = number.saturating_sub(3);
    let rows = text
        .lines()
        .enumerate()
        .skip(start)
        .take(number + 2 - start)
        .map(|(i, row)| {
            let active = i + 1 == number;
            let row = display_output(row).replace('\r', "\\r");
            let label = format!("{}: {row}", i + 1);
            let content = TextBlock::new()
                .text(label)
                .text_wrapping(TextWrapping::Wrap)
                .is_text_selection_enabled(true);
            let frame = Border::new().padding(Thickness::uniform(8.0));
            KeyedView::new(
                i,
                if active {
                    frame
                        .background(Color::rgb(36, 66, 89))
                        .content(content.font_weight(FontWeight::SEMI_BOLD))
                } else {
                    frame.content(content)
                },
            )
        });
    Grid::new()
        .rows([GridLength::Auto, GridLength::STAR])
        .children((
            Border::new()
                .margin(12.0)
                .content(diagnostics::header_with_action(
                    "Cited source",
                    "Close performance triage",
                    ctx.callback(|_| message(Action::Close)),
                    None,
                    Some(("Back to triage report", back)),
                    ctx,
                )),
            Border::new().grid_row(1).padding(12.0).content(
                ScrollViewer::new().content(
                    StackPanel::new().spacing(8.0).children((
                        Grid::new()
                            .columns([GridLength::STAR, GridLength::Auto])
                            .children((
                                TextBlock::new()
                                    .text(title)
                                    .font_weight(FontWeight::SEMI_BOLD)
                                    .vertical_alignment(VerticalAlignment::Center)
                                    .text_wrapping(TextWrapping::Wrap),
                                attach,
                            )),
                        TextBlock::new()
                            .text(display_output(&probe.command))
                            .text_wrapping(TextWrapping::Wrap)
                            .is_text_selection_enabled(true),
                        TextBlock::new()
                            .text("Original local output · May include redacted values")
                            .text_wrapping(TextWrapping::Wrap),
                        StackPanel::new().spacing(2.0).keyed_children(rows),
                    )),
                ),
            ),
        ))
}
