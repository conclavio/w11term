//! References in a command comparison can belong to different panes.
//! Resolve each side independently against its capture and reviewed rows.
use super::*;
use command_history::OutputCapture;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum Side {
    Reference,
    Selected,
}

impl Side {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Reference => "reference",
            Self::Selected => "selected",
        }
    }
}

#[derive(Clone)]
pub(in crate::app::openrouter_assistance) struct Comparison {
    request: Arc<()>,
    captures: [OutputCapture; 2],
    offsets: BTreeMap<(Side, usize), usize>,
}

fn rows(text: &str) -> impl Iterator<Item = (Side, usize)> + '_ {
    text.split(['\n', '\r']).filter_map(|line| {
        let (side, line) = if let Some(line) = line.strip_prefix("Reference line ") {
            (Side::Reference, line)
        } else {
            (Side::Selected, line.strip_prefix("Selected line ")?)
        };
        Some((side, citations::number(line.split_once(" · ")?.0)?))
    })
}

impl TerminalApp {
    pub(in crate::app::openrouter_assistance) fn comparison_preview(
        &self,
        source: TabId,
        request: Arc<()>,
        limit: openrouter::InputLimit,
    ) -> Option<(String, Arc<Comparison>)> {
        let (diff, captures) = self.history_difference(source, &request)?;
        let before = self.capture_output(captures[0])?;
        let after = self.capture_output(captures[1])?;
        let outputs = [
            before.output.as_ref().ok()?.as_str(),
            after.output.as_ref().ok()?.as_str(),
        ];
        let text = command_history::comparison_excerpt(
            diff,
            [
                &command_history::command_status(&before),
                &command_history::command_status(&after),
            ],
            [before.timing.duration_ms, after.timing.duration_ms],
            outputs,
            limit,
        );
        let capture = Comparison::new(request, captures, outputs, &text);
        Some((text, Arc::new(capture)))
    }

    pub(super) fn resize_comparison_preview(&mut self, id: TabId) {
        let Some(page) = self.openrouter_page(id) else {
            return;
        };
        if !page.turns.is_empty() || page.redaction_pending() {
            return;
        }
        if page.input_edited {
            page.status = Some("Kept your comparison edits and redactions.".into());
            return;
        }
        let (Some(source), Some(comparison)) = (page.source_tab, &page.comparison) else {
            return;
        };
        let request = comparison.request.clone();
        let limit = page.input_limit;
        let rebuilt = self.comparison_preview(source, request, limit);
        let Some(page) = self.openrouter_page(id) else {
            return;
        };
        let Some((text, capture)) = rebuilt else {
            page.status =
                Some("The original comparison is unavailable. Kept the current preview.".into());
            return;
        };
        let updated = page.prepare_text(&text);
        if updated != page.evidence {
            // Retire the old editor and queued events with the old citation map.
            page.sequence += 1;
            page.evidence = updated;
            page.comparison = Some(capture);
            page.review = None;
            page.status = Some("Updated the comparison from the same two commands. Review the changes before sending.".into());
        }
    }
}

impl Comparison {
    fn new(request: Arc<()>, captures: [OutputCapture; 2], outputs: [&str; 2], text: &str) -> Self {
        let mut offsets = BTreeMap::new();
        // Match text_diff's LF numbering. Walk once per side and stop at
        // the final shared change, storing no unshared rows or output text.
        for (side, output) in [Side::Reference, Side::Selected].into_iter().zip(outputs) {
            let mut wanted = rows(text)
                .filter_map(|(s, n)| (s == side).then_some(n))
                .collect::<BTreeSet<_>>();
            let mut offset = 0;
            for (i, row) in output.split_inclusive('\n').enumerate() {
                if wanted.is_empty() {
                    break;
                }
                if wanted.remove(&(i + 1)) {
                    offsets.insert((side, i + 1), offset);
                }
                offset += row.len();
            }
        }
        Self {
            request,
            captures,
            offsets,
        }
    }

    pub(super) fn retain_reviewed(&mut self, evidence: &str) {
        let reviewed = rows(evidence).collect::<BTreeSet<_>>();
        self.offsets.retain(|key, _| reviewed.contains(key));
    }

    fn cited(&self, answer: &str) -> impl Iterator<Item = (Side, usize, usize)> {
        let mut seen = BTreeSet::new();
        answer.split('[').skip(1).filter_map(move |part| {
            let token = clip(part, 32).split_once(']')?.0;
            let (name, row) = token.split_once(':')?;
            let side = match name {
                "reference" => Side::Reference,
                "selected" => Side::Selected,
                _ => return None,
            };
            let n = citations::number(row)?;
            let offset = *self.offsets.get(&(side, n))?;
            seen.insert((side, n)).then_some((side, n, offset))
        })
    }

    pub(super) fn targets(
        &self,
        page: &PageState,
        tab: TabId,
        app: &TerminalApp,
        answer: &str,
    ) -> Vec<Target> {
        if !answer.contains("[reference:") && !answer.contains("[selected:") {
            return Vec::new();
        }
        let live = self.captures.map(|capture| {
            let (_, frame) = app.analysis_source(capture.pane, capture.link.generation)?;
            frame.has_command(capture.link).then_some(capture)
        });
        self.cited(answer)
            .filter_map(|(side, number, offset)| {
                let capture = match side {
                    Side::Reference => live[0]?,
                    Side::Selected => live[1]?,
                };
                Some(Target {
                    tab,
                    sequence: page.sequence,
                    turns: page.turns.len(),
                    pane: capture.pane,
                    link: capture.link,
                    kind: Kind::Comparison(side),
                    number,
                    offset,
                })
            })
            .take(8)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn comparison() -> Comparison {
        let capture = |pane| OutputCapture {
            pane,
            link: CommandLink {
                generation: 1,
                id: 7,
            },
        };
        Comparison::new(
            Arc::new(()),
            [capture(1), capture(2)],
            ["雪\r\nA\rB\r\nshared", "new\nC\nshared"],
            "Reference line 2 · A\\rB\nSelected line 1 · new\nSelected line 2 · C\n",
        )
    }

    #[test]
    fn only_offered_and_reviewed_rows_can_link_to_their_own_side() {
        let mut comparison = comparison();
        comparison.retain_reviewed(
            "Reference line 2 · [redacted]\rSelected line 2 · C\rSelected line 3 · injected\r",
        );
        let answer = "[reference:2] [selected:2] [selected:1] [selected:3] [reference:1] [reference:02] [reference:2] [output:2] [selected:2";
        assert_eq!(
            comparison.cited(answer).collect::<Vec<_>>(),
            [(Side::Reference, 2, 5), (Side::Selected, 2, 4)]
        );
    }
}
