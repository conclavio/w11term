use super::*;
use std::io::{self, Write};
use w11term::openrouter::InputLimit;

#[derive(Clone, Copy)]
pub(in crate::app) enum DifferenceScope {
    Hosts,
    Runs,
}

// A local handle to the displayed pair. Opening another diff or toggling
// timestamps changes the revision. An analysis never owns the raw captures.
#[derive(Clone, Copy)]
pub(in crate::app) struct GroupDifference {
    pub(in crate::app) scope: DifferenceScope,
    submission: u64,
    revision: u64,
}

impl GroupDifference {
    pub(super) fn hosts(submission: u64, revision: u64) -> Self {
        Self {
            scope: DifferenceScope::Hosts,
            submission,
            revision,
        }
    }

    pub(super) fn runs(submission: u64, revision: u64) -> Self {
        Self {
            scope: DifferenceScope::Runs,
            submission,
            revision,
        }
    }

    fn panel(self, page: &HostGroup) -> Option<(&Panel, &text_diff::OutputComparison)> {
        page.viewed_submission(self.submission)?;
        let state = &page.comparison;
        let open = state.open.as_ref()?;
        if state.revision != self.revision || open.submission != self.submission || open.updating {
            return None;
        }
        let panel = open.diff.as_ref()?;
        Some((panel, panel.result.as_ref()?.as_ref().ok()?))
    }

    fn data(self, page: &HostGroup) -> Option<ReviewData<'_>> {
        match self.scope {
            DifferenceScope::Hosts => {
                let (panel, result) = self.panel(page)?;
                Some(ReviewData {
                    diff: &result.shown,
                    exits: [panel.reference.exit_code, panel.selected.exit_code],
                    outputs: [
                        panel.reference.output.complete()?,
                        panel.selected.output.complete()?,
                    ],
                })
            }
            DifferenceScope::Runs => runs::review_data(page, self.submission, self.revision),
        }
    }

    pub(in crate::app) fn current(self, app: &TerminalApp, id: TabId) -> bool {
        matches!(app.tabs.get(id).map(|tab| &tab.page), Some(Page::HostGroup(page)) if self.data(page).is_some())
    }

    pub(in crate::app) fn excerpt(
        self,
        app: &TerminalApp,
        id: TabId,
        limit: InputLimit,
    ) -> Option<String> {
        let Page::HostGroup(page) = &app.tabs.get(id)?.page else {
            return None;
        };
        let data = self.data(page)?;
        Some(command_history::group_comparison_excerpt(
            self.scope,
            data.diff,
            data.exits,
            data.outputs,
            limit,
        ))
    }
}

pub(super) struct ReviewData<'a> {
    pub(super) diff: &'a text_diff::Difference,
    pub(super) exits: [i32; 2],
    pub(super) outputs: [&'a str; 2],
}

pub(super) struct Panel {
    reference: Side,
    selected: Side,
    pub(super) result: Option<Result<text_diff::OutputComparison, &'static str>>,
}

#[derive(Clone)]
struct Side {
    pane: u64,
    heading: String,
    exit_code: i32,
    output: report::Output,
}

impl Panel {
    fn identical(&self, ignore_timestamps: bool) -> &'static str {
        runs::identical(
            self.reference.exit_code,
            self.selected.exit_code,
            ignore_timestamps,
        )
    }

    pub(super) fn view(
        &self,
        command: &str,
        revision: u64,
        can_save: bool,
        can_review: bool,
        action: impl Fn(Action) -> Message + Copy + 'static,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let text = |value: &str| {
            TextBlock::new()
                .text(value)
                .text_wrapping(TextWrapping::Wrap)
        };
        let result = self.result.as_ref().and_then(|r| r.as_ref().ok());
        let content = text_diff::command_output_view(
            self.result.as_ref(),
            self.identical(result.is_some_and(|r| r.shown.ignore_timestamps)),
        );
        Grid::new()
            .margin(16.0)
            .row_spacing(8.0)
            .rows([GridLength::Auto, GridLength::STAR])
            .children((
                StackPanel::new().spacing(6.0).children((
                    TextBlock::new()
                        .font_size(24.0)
                        .text("SSH group output differences"),
                    TextBlock::new()
                        .text(format!("Submitted · {command}"))
                        .text_trimming(TextTrimming::CharacterEllipsis),
                    text(&self.reference.heading),
                    text(&self.selected.heading),
                    if let Some(ignore) =
                        result.and_then(text_diff::OutputComparison::timestamp_option)
                    {
                        CheckBox::new()
                            .automation_name("Ignore timestamps")
                            .is_checked(ignore)
                            .on_is_checked_changed(ctx.callback(move |ignore| {
                                action(Action::IgnoreDiffTimestamps { revision, ignore })
                            }))
                            .content("Ignore timestamps")
                    } else {
                        View::empty()
                    },
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(8.0)
                        .children((
                            Button::new()
                                .on_click(ctx.callback(move |_| action(Action::CloseDiff)))
                                .content("Back to comparison"),
                            Button::new()
                                .is_enabled(can_save && result.is_some())
                                .on_click(
                                    ctx.callback(move |_| action(Action::SaveDiff { revision })),
                                )
                                .content("Save full differences…"),
                            title_tools::button("Review SSH group differences")
                                .is_enabled(can_review && result.is_some())
                                .on_click(
                                    ctx.callback(move |_| action(Action::ReviewDiff { revision })),
                                )
                                .content(FontIcon::new().glyph("\u{e897}"))
                                .tooltip_with(title_tools::below(
                                    "Review SSH group differences with your model…",
                                )),
                        )),
                )),
                ScrollViewer::new().grid_row(1).content(content),
            ))
    }
}

impl TerminalApp {
    pub(super) fn save_group_diff(
        &mut self,
        id: TabId,
        submission_id: u64,
        revision: u64,
        ctx: &ComponentContext<Self>,
    ) {
        if self.export.pending.is_some() {
            return;
        }
        let Some(page) = self.host_group_mut(id) else {
            return;
        };
        let Some(submission) = page.viewed_submission(submission_id) else {
            return;
        };
        let Some((panel, result)) = GroupDifference::hosts(submission_id, revision).panel(page)
        else {
            return;
        };
        let ignore = result.shown.ignore_timestamps;
        let identical = panel.identical(ignore);
        let (reference, selected) = (panel.reference.clone(), panel.selected.clone());
        let command = submission.content.display_label();
        self.begin_text_export(
            text_export::Subject::HostGroupDiff {
                submission: submission_id,
                reference: reference.pane,
                selected: selected.pane,
            },
            move |file| {
                let mut file = io::BufWriter::new(file);
                writeln!(file, "Submitted · {command}\r")?;
                writeln!(file, "{}\r\n{}\r", reference.heading, selected.heading)?;
                text_diff::write_command_changes(
                    &mut file,
                    reference.output.text(),
                    selected.output.text(),
                    ignore,
                    identical,
                )?;
                file.flush()
            },
            ctx,
        );
    }

    pub(super) fn open_group_diff(
        &mut self,
        id: TabId,
        submission: u64,
        revision: u64,
        pane: u64,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(page) = self.host_group_mut(id) else {
            return;
        };
        let state = &mut page.comparison;
        if state.revision != revision {
            return;
        }
        let Some(open) = state
            .open
            .as_mut()
            .filter(|open| open.submission == submission && open.diff.is_none() && !open.updating)
        else {
            return;
        };
        let Some(Ok(comparison)) = &open.comparison else {
            return;
        };
        let Some(reference) = comparison.reference.filter(|&reference| reference != pane) else {
            return;
        };
        let (Some(before), Some(after)) = (comparison.group(reference), comparison.group(pane))
        else {
            return;
        };
        let reference_member = comparison
            .preferred
            .and_then(|pane| before.members.iter().find(|member| member.pane == pane))
            .unwrap_or(&before.members[0]);
        open.diff = Some(Panel {
            reference: Side {
                pane: reference_member.pane,
                heading: format!(
                    "Reference · {} · Exit {}",
                    reference_member.name, before.exit_code
                ),
                exit_code: before.exit_code,
                output: before.output.clone(),
            },
            selected: Side {
                pane,
                heading: format!(
                    "Selected · {} · Exit {}",
                    after.members[0].name, after.exit_code
                ),
                exit_code: after.exit_code,
                output: after.output.clone(),
            },
            result: None,
        });
        let ignore = comparison.ignore_timestamps;
        let before = before.output.clone();
        let after = after.output.clone();
        state.revision += 1;
        let revision = state.revision;
        let ready = move |result| {
            Message::HostGroup(super::super::Action::Compare(
                id,
                submission,
                Action::DiffReady { revision, result },
            ))
        };
        ctx.spawn_background_with_rejection(
            move |cancel| {
                let result = if cancel.is_cancelled() {
                    Err("Output comparison cancelled.")
                } else {
                    let mut result = text_diff::OutputComparison::new(before.text(), after.text());
                    result.set_ignore_timestamps(ignore);
                    Ok(result)
                };
                ready(result)
            },
            ready(Err("Could not start the output comparison.")),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn group_comparison_review_only_resolves_the_original_ready_detail() {
        let deliveries = [1, 2].map(|pane| {
            super::super::tests::completed(
                pane,
                Some(0),
                GroupOutput::Captured {
                    text: format!("host {pane}\n"),
                    truncated: false,
                },
            )
        });
        let [reference, selected] = deliveries.each_ref().map(|delivery| {
            let (exit_code, _, output) = capture_output(delivery, |_| None).unwrap();
            Side {
                pane: delivery.target.pane,
                heading: delivery.target.name.clone(),
                exit_code,
                output,
            }
        });
        let diff =
            text_diff::OutputComparison::new(reference.output.text(), selected.output.text());
        let mut page = HostGroup::default();
        page.submit(
            SubmissionContent::Command("check".into()),
            deliveries.into(),
            GroupTranscript::default(),
        );
        let request = GroupDifference::hosts(page.viewing, 3);
        page.comparison.revision = 3;
        page.comparison.open = Some(Box::new(Open {
            submission: page.viewing,
            comparison: None,
            feedback: None,
            diff: Some(Panel {
                reference,
                selected,
                result: None,
            }),
            updating: false,
        }));
        assert!(request.panel(&page).is_none());
        page.comparison
            .open
            .as_mut()
            .unwrap()
            .diff
            .as_mut()
            .unwrap()
            .result = Some(Ok(diff));
        assert!(request.panel(&page).is_some());
        assert!(GroupDifference::runs(page.viewing, 3).data(&page).is_none());
        assert!(
            GroupDifference::hosts(page.viewing + 1, 3)
                .panel(&page)
                .is_none()
        );
        page.comparison.revision += 1;
        assert!(request.panel(&page).is_none());
        let fresh = GroupDifference::hosts(page.viewing, 4);
        assert!(fresh.panel(&page).is_some());
        page.comparison.close();
        assert!(fresh.panel(&page).is_none());
    }
}
