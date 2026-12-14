//! Only offsets belong to the live conversation. Reading original text requires
//! the same pane, connection generation and retained OSC 133 command.
use super::*;
use std::collections::{BTreeMap, BTreeSet};
use w11term::events::CommandLink;

#[derive(Clone)]
pub(super) struct Source {
    id: u64,
    offsets: Arc<BTreeMap<usize, usize>>,
}

impl Source {
    pub(super) fn new(id: u64, offsets: BTreeMap<usize, usize>) -> Self {
        Self {
            id,
            offsets: Arc::new(offsets),
        }
    }

    fn cited(&self, evidence: &str, answer: &str) -> Vec<(usize, usize)> {
        // Neither extra numbers in model prose nor rows inserted by hand can
        // link to output outside the original capture window.
        let mut reviewed = BTreeSet::new();
        let mut body = false;
        for line in evidence.split(['\r', '\n']) {
            if line == "Captured output"
                || line.starts_with("Filtered output excerpts with original line numbers.")
            {
                body = true;
                reviewed.clear();
            } else if body
                && let Some((prefix, _)) = line.split_once(": ")
                && let Some(number) = citations::number(prefix)
            {
                reviewed.insert(number);
            }
        }
        answer
            .split("[output:")
            .skip(1)
            .filter_map(|part| {
                let n = citations::number(clip(part, 21).split_once(']')?.0)?;
                reviewed.remove(&n).then_some((n, *self.offsets.get(&n)?))
            })
            .take(8)
            .collect()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Target {
    tab: TabId,
    sequence: u64,
    turns: usize,
    pane: u64,
    link: CommandLink,
    pub(super) number: usize,
    offset: usize,
}

impl PageState {
    pub(super) fn output_citations(&self, tab: TabId, app: &TerminalApp) -> Vec<Target> {
        let (Some(source), Some((pane, generation)), Some(last)) =
            (&self.output_source, self.pane, self.turns.last())
        else {
            return Vec::new();
        };
        let link = CommandLink {
            generation,
            id: source.id,
        };
        if self.task != Some(Task::CommandOutput)
            || !self.conversation_visible()
            || !last.reply.text.contains("[output:")
            || !app
                .analysis_source(pane, generation)
                .is_some_and(|(_, frame)| frame.has_command(link))
        {
            return Vec::new();
        }
        source
            .cited(&self.evidence, &last.reply.text)
            .into_iter()
            .map(|(number, offset)| Target {
                tab,
                sequence: self.sequence,
                turns: self.turns.len(),
                pane,
                link,
                number,
                offset,
            })
            .collect()
    }
}

impl TerminalApp {
    pub(super) fn inspect_command_citation(&mut self, target: Target) {
        if self.tabs.active_id() == Some(target.tab)
            && let Some(Page::OpenRouter(page)) = self.tabs.active().map(|tab| &tab.page)
            && page.output_citations(target.tab, self).contains(&target)
            && let Some(page) = self.openrouter_page(target.tab)
        {
            page.output_focus = (page.output_focus != Some(target)).then_some(target);
        }
    }
}

// A hard break is CR, LF or CRLF. Start from the stored byte position rather
// than walking up to a million earlier rows on every view update.
fn nearby(text: &str, number: usize, offset: usize) -> Vec<(usize, String)> {
    let Some(prefix) = text.get(..offset) else {
        return vec![];
    };
    let mut start = prefix.rfind(['\r', '\n']).map_or(0, |i| i + 1);
    let mut first = number;
    for _ in 0..2 {
        if start == 0 || first <= 1 {
            break;
        }
        let end = start
            - if text[..start].ends_with("\r\n") {
                2
            } else {
                1
            };
        start = text[..end].rfind(['\r', '\n']).map_or(0, |i| i + 1);
        first -= 1;
    }
    let mut rows = Vec::new();
    for n in first..=number.saturating_add(2) {
        let rest = &text[start..];
        let end = rest.find(['\r', '\n']).unwrap_or(rest.len());
        let focus = (n == number).then(|| offset - start);
        let line = log_text::preview((&rest[..end]).into(), focus);
        rows.push((n, w11term::diagnostic_text::approval_multiline_text(&line)));
        if end == rest.len() {
            break;
        }
        start += end
            + if rest[end..].starts_with("\r\n") {
                2
            } else {
                1
            };
        if start == text.len() {
            break;
        }
    }
    rows
}

impl Target {
    pub(super) fn view(self, app: &TerminalApp, ctx: &ViewContext<TerminalApp>) -> View {
        let Some((_, frame)) = app.analysis_source(self.pane, self.link.generation) else {
            return View::empty();
        };
        let Some(text) = frame
            .command_for_link(self.link)
            .and_then(|entry| entry.output.as_deref().ok())
        else {
            return View::empty();
        };
        let rows = log_text::numbered_view(
            "Original command output",
            "openrouter-original-output",
            nearby(text, self.number, self.offset)
                .into_iter()
                .map(|(n, text)| (n - 1, text)),
            Some(self.number - 1),
        )
        .text_wrapping(TextWrapping::Wrap);
        Border::new()
            .padding(12.0)
            .background(Color::rgb(35, 37, 41))
            .content(
                StackPanel::new().spacing(6.0).children((
                    Grid::new()
                        .columns([GridLength::STAR, GridLength::Auto])
                        .children((
                            TextBlock::new()
                                .text(format!("Original output · line {}", self.number))
                                .vertical_alignment(VerticalAlignment::Center),
                            title_tools::button("Hide original output")
                                .grid_column(1)
                                .on_click(
                                    ctx.callback(move |_| message(Action::InspectOutput(self))),
                                )
                                .content(FontIcon::new().glyph("\u{e8bb}")),
                        )),
                    ScrollViewer::new().max_height(240.0).content(rows),
                )),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_only_exist_for_supplied_rows_left_in_the_reviewed_body() {
        let source = Source::new(40, BTreeMap::from([(2, 30), (4, 51), (5, 88)]));
        let text =
            "Command line (quoted)\r2: shell\rCaptured output\r3: extra\r4: [redacted]\r5: ok";
        assert_eq!(source.cited(text, "[output:2] [output:3] [output:05] [output:5] [output:4] [output:5] [log:2] [output:4"),
            [(5,88), (4,51)]);
        assert!(source.cited("5: changed", "[output:5]").is_empty());
    }

    #[test]
    fn local_context_handles_empty_rows_unicode_and_mixed_hard_breaks() {
        let text = "skip\rfirst\r\n\r\n雪 α\nlast\rlater\nskip";
        let rows = nearby(text, 4, text.find('α').unwrap());
        assert_eq!(
            rows,
            [
                (2, "first".into()),
                (3, "".into()),
                (4, "雪 α".into()),
                (5, "last".into()),
                (6, "later".into())
            ]
        );
        assert_eq!(nearby(text, 1, 0).len(), 3);
        assert!(nearby(text, 1, text.find('雪').unwrap() + 1).is_empty());
        let long = format!("{}late hit", "雪".repeat(8000));
        assert!(nearby(&long, 1, long.len() - 8)[0].1.ends_with("late hit"));
    }
}
