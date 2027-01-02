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

impl PageState {
    fn difference_target(&self, id: TabId, captures: [OutputCapture; 2]) -> Option<QuoteTarget> {
        // A conversation bound to a shell can only take evidence from that
        // same session. A detached conversation can compare different hosts.
        let [a, b] = captures.map(|c| (c.pane, c.link.generation));
        self.file_question(id, (a == b).then_some(a))
            .filter(|target| target.turns != 0)
    }
}

impl TerminalApp {
    pub(in crate::app) fn command_difference_target(
        &self,
        captures: [OutputCapture; 2],
    ) -> Option<(QuoteTarget, openrouter::InputLimit)> {
        if !self.can_start_analysis() {
            return None;
        }
        self.tabs.entries().iter().find_map(|tab| {
            let Page::OpenRouter(page) = &tab.value.page else {
                return None;
            };
            Some((page.difference_target(tab.id, captures)?, page.input_limit))
        })
    }

    pub(in crate::app) fn attach_command_differences(
        &mut self,
        source: TabId,
        request: Arc<()>,
        target: QuoteTarget,
        limit: openrouter::InputLimit,
        ctx: &ComponentContext<Self>,
    ) -> Option<()> {
        let (_, captures) = self.history_difference(source, &request)?;
        if self.tabs.active_id() != Some(source)
            || self.command_difference_target(captures) != Some((target, limit))
        {
            return None;
        }
        // Re-read both retained commands with their original generation and
        // the offered timestamp mode. Keep this attachment independent of
        // the conversation's original citation map and command permissions.
        let (command_differences, _) = self.comparison_preview(source, request, limit)?;
        self.openrouter_page(target.id)?
            .stage_excerpt(Attachment::CommandDifferences {
                command_differences,
            });
        self.show_follow_up(target.id, ctx);
        Some(())
    }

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
        let Some(source) = page.source_tab else {
            return;
        };
        let limit = page.input_limit;
        let rebuilt = if let Some(pair) = page.group_difference {
            pair.excerpt(self, source, limit).map(|text| (text, None))
        } else if let Some(comparison) = &page.comparison {
            let request = comparison.request.clone();
            self.comparison_preview(source, request, limit)
                .map(|(text, capture)| (text, Some(capture)))
        } else {
            return;
        };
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
            page.comparison = capture;
            page.review = None;
            page.status = Some(if page.group_difference.is_some() {
                "Updated the preview from the original SSH comparison. Review the changes before sending."
            } else {
                "Updated the comparison from the same two commands. Review the changes before sending."
            }.into());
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
    fn differences_require_an_empty_follow_up_in_the_right_conversation() {
        let [a, b] = comparison().captures;
        let mut second = a;
        second.link.id += 1;
        let mut page = PageState::default();
        page.loaded = true;
        page.task = Some(Task::CommandOutput);
        page.evidence = "original evidence".into();
        page.question = "Why did it slow down?".into();
        assert!(page.difference_target(10, [a, second]).is_none());
        page.turns.push(Turn {
            output: None,
            question: "earlier".into(),
            attachment: None,
            reply: Reply {
                text: "check the timings".into(),
                model: None,
                usage: None,
                truncated: false,
            },
            formatted: Default::default(),
        });
        // A separate history can compare two hosts. Once bound, both sides
        // must belong to the chosen generation, even on the same pane.
        assert!(page.difference_target(10, [a, b]).is_some());
        page.pane = Some((a.pane, a.link.generation));
        let target = page.difference_target(10, [a, second]).unwrap();
        assert!(page.difference_target(10, [a, b]).is_none());
        let mut after_restart = second;
        after_restart.link.generation += 1;
        assert!(page.difference_target(10, [a, after_restart]).is_none());
        assert!(page.difference_target(10, [after_restart; 2]).is_none());
        page.sequence += 1;
        assert_ne!(page.difference_target(10, [a, second]), Some(target));
        page.stage_excerpt(Attachment::CommandDifferences {
            command_differences: "Selected line 1 · sample".into(),
        });
        assert!(page.difference_target(10, [a, second]).is_none());
        assert_eq!(page.question, "Why did it slow down?");
        assert_eq!(page.evidence, "original evidence");
        assert_eq!(page.terminal(), Some((a.pane, a.link.generation)));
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
