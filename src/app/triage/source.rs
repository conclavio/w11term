//! Local inspection of one numbered report row. No new collection or network request.
use super::*;
use std::borrow::Cow;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Focus {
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

    fn number(self) -> usize {
        match self {
            Self::Stdout(n) | Self::Finding(n) | Self::Stderr(n) => n,
        }
    }

    fn data(self, report: &TriageReport, index: usize) -> Option<&str> {
        let sample = report.collection.samples.get(index)?;
        Some(if matches!(self, Self::Stderr(_)) {
            &sample.stderr.text
        } else {
            &sample.stdout.text
        })
    }

    pub(in crate::app) fn exists(self, report: &TriageReport, index: usize) -> bool {
        let n = self.number();
        self.data(report, index)
            .is_some_and(|text| n > 0 && n <= text.len() && text.lines().nth(n - 1).is_some())
    }
}

// Build offsets only for the selected stream. The index also ties a queued
// click to this particular opening of the report, check and stream.
pub(super) struct Selection {
    pub(super) focus: Focus,
    starts: Arc<[usize]>,
}

#[derive(Clone)]
pub struct Step {
    owner: Weak<[usize]>,
    from: Focus,
    next: bool,
}

impl Selection {
    fn new(text: &str, focus: Focus) -> Option<Self> {
        let mut offset = 0;
        let starts: Arc<[usize]> = text
            .split_inclusive('\n')
            .map(|line| {
                let start = offset;
                offset += line.len();
                start
            })
            .collect();
        (1..=starts.len())
            .contains(&focus.number())
            .then_some(Self { focus, starts })
    }

    fn reveal(&self, pages: &mut [pages::Pages; 2]) {
        let stream = usize::from(matches!(self.focus, Focus::Stderr(_)));
        pages[stream].reveal(self.starts[self.focus.number() - 1]);
    }

    fn step(&self, next: bool) -> Step {
        Step {
            owner: Arc::downgrade(&self.starts),
            from: self.focus,
            next,
        }
    }

    fn apply(&mut self, step: &Step) -> bool {
        if self.focus != step.from || !step.owner.ptr_eq(&Arc::downgrade(&self.starts)) {
            return false;
        }
        let n = self.focus.number();
        let to = if step.next { n + 1 } else { n - 1 };
        if !(1..=self.starts.len()).contains(&to) {
            return false;
        }
        self.focus = match self.focus {
            Focus::Stderr(_) => Focus::Stderr(to),
            Focus::Stdout(_) => Focus::Stdout(to),
            Focus::Finding(_) => return false,
        };
        true
    }
}

impl Panel {
    pub(super) fn focus_line(&mut self, focus: Option<Focus>) {
        self.source = focus.and_then(|focus| {
            let Content::Report { report, .. } = self.content.as_ref()? else {
                return None;
            };
            let source = Selection::new(focus.data(report, self.sample)?, focus)?;
            source.reveal(&mut self.output_pages);
            Some(source)
        });
    }

    pub(super) fn step_source(&mut self, step: &Step) {
        if self.report_selection().is_some()
            && let Some(source) = &mut self.source
            && source.apply(step)
        {
            source.reveal(&mut self.output_pages);
        }
    }

    pub(in crate::app) fn inspect_source(&mut self, sample: usize, focus: Focus) {
        if let Some((report, ..)) = self.report_selection()
            && focus.exists(report, sample)
        {
            self.select_sample(sample, Some(focus));
        }
    }
}

pub(super) fn view(
    report: &TriageReport,
    index: usize,
    selection: &Selection,
    attach: View,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let sample = &report.collection.samples[index];
    let probe = &report.target.probes[index];
    let focus = selection.focus;
    let text = focus.data(report, index).unwrap();
    let number = focus.number();
    let button = |name: &'static str, glyph: &'static str, next: bool| {
        let step = selection.step(next);
        title_tools::button(name)
            .is_enabled(if next {
                number < selection.starts.len()
            } else {
                number > 1
            })
            .on_click(ctx.callback(move |_| message(Action::StepSource(step.clone()))))
            .content(FontIcon::new().glyph(glyph))
            .tooltip_with(title_tools::below(name))
    };
    let back = ctx.callback(|_| message(Action::BackToSample));
    let title = format!("{} · {}", sample.id, focus.label());
    let start = number.saturating_sub(3);
    let mut shortened = false;
    let rows: Vec<_> = text[selection.starts[start]..]
        .lines()
        .take(number + 2 - start)
        .enumerate()
        .map(|(i, row)| {
            let i = start + i;
            let active = i + 1 == number;
            let preview = log_text::preview(row.into(), None);
            shortened |= matches!(preview, Cow::Owned(_));
            let row = display_output(&preview).replace('\r', "\\r");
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
        })
        .collect();
    let notice = if shortened {
        "Original local output · May include redacted values\nLong rows shortened · Return to the report for full output"
    } else {
        "Original local output · May include redacted values"
    };
    Grid::new()
        .rows([GridLength::Auto, GridLength::STAR])
        .children((
            Border::new()
                .margin(12.0)
                .content(diagnostics::header_with_action(
                    "Triage source",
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
                            .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
                            .children((
                                TextBlock::new()
                                    .text(title)
                                    .font_weight(FontWeight::SEMI_BOLD)
                                    .vertical_alignment(VerticalAlignment::Center)
                                    .text_wrapping(TextWrapping::Wrap),
                                attach,
                                StackPanel::new()
                                    .grid_column(2)
                                    .orientation(Orientation::Horizontal)
                                    .children((
                                        button("Previous source line", "\u{e70e}", false),
                                        button("Next source line", "\u{e70d}", true),
                                    )),
                            )),
                        TextBlock::new()
                            .text(display_output(&probe.command))
                            .text_wrapping(TextWrapping::Wrap)
                            .is_text_selection_enabled(true),
                        TextBlock::new()
                            .text(notice)
                            .text_wrapping(TextWrapping::Wrap),
                        StackPanel::new().spacing(2.0).keyed_children(rows),
                    )),
                ),
            ),
        ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stepping_follows_physical_lines_in_one_stream_and_rejects_stale_clicks() {
        let text = "α\r\n\nβ\n";
        let mut selection = Selection::new(text, Focus::Stderr(1)).unwrap();
        assert_eq!(&*selection.starts, &[0, 4, 5]);
        assert!(Selection::new("", Focus::Stdout(1)).is_none());
        assert!(Selection::new(text, Focus::Stderr(0)).is_none());
        assert!(Selection::new(text, Focus::Stderr(4)).is_none());
        assert!(!selection.apply(&selection.step(false)));
        let next = selection.step(true);
        let mut reopened = Selection::new(text, Focus::Stderr(1)).unwrap();
        assert!(!reopened.apply(&next));
        assert!(selection.apply(&next));
        assert!(!selection.apply(&next));
        assert_eq!(selection.focus, Focus::Stderr(2));
        assert!(selection.apply(&selection.step(true)));
        assert_eq!(selection.focus, Focus::Stderr(3));
        assert!(!selection.apply(&selection.step(true)));
        assert!(selection.apply(&selection.step(false)));
        assert_eq!(selection.focus, Focus::Stderr(2));
    }

    #[test]
    fn crossing_a_page_boundary_keeps_back_on_the_selected_line() {
        let text = "line\n".repeat(150) + "last";
        let mut selected = Selection::new(&text, Focus::Stdout(150)).unwrap();
        let mut pages = [pages::Pages::new(&text), pages::Pages::new(&text)];
        assert!(selected.apply(&selected.step(true)));
        selected.reveal(&mut pages);
        assert_eq!(pages[0].render(&text, str::to_owned), "last");
        assert!(pages[1].render(&text, str::to_owned).starts_with("line"));
        assert!(selected.apply(&selected.step(false)));
        selected.reveal(&mut pages);
        assert!(pages[0].render(&text, str::to_owned).starts_with("line"));
    }
}
