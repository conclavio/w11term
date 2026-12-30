use super::*;
use std::io::{self, Write};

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
        if page.comparison.revision != revision {
            return;
        }
        let Some(submission) = page.viewed_submission(submission_id) else {
            return;
        };
        let Some(panel) = page
            .comparison
            .open
            .as_ref()
            .filter(|open| open.submission == submission_id)
            .and_then(|open| open.diff.as_ref())
        else {
            return;
        };
        let Some(Ok(result)) = &panel.result else {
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
