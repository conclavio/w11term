//! Search retained alerts without invoking remote actions or acknowledging them.
use super::*;
use command_palette::{CommandId, Row, query::Query};
use w11term::diagnostic_text::approval_text_preview;
use w11term::events::{Inbox, NoticeSource};

fn destination(tabs: &Tabs<AppTab>, target: NoticeTarget) -> Option<TabId> {
    match target.source() {
        NoticeSource::Pane(pane) => tabs
            .entries()
            .iter()
            .find(|entry| entry.value.pane_id() == Some(pane))
            .map(|entry| entry.id),
        NoticeSource::Group(tab) => {
            matches!(tabs.get(tab)?.page, Page::HostGroup(_)).then_some(tab)
        }
    }
}

fn rows(tabs: &Tabs<AppTab>, inbox: &Inbox, input: &str) -> Vec<Row> {
    let query = Query::alerts(input);
    let today = chrono::Local::now().date_naive();
    inbox
        .rows()
        .into_iter()
        .filter_map(|row| {
            let source = &tabs.get(destination(tabs, row.target)?)?.label;
            if !query.matches_alert(&row, source) {
                return None;
            }
            let detail = match row.target {
                NoticeTarget::Pane { pane, .. } | NoticeTarget::SftpTransfer { pane, .. } => {
                    format!("Pane {pane}")
                }
                NoticeTarget::GroupCanary { submission, .. }
                | NoticeTarget::GroupRun { submission, .. }
                | NoticeTarget::GroupOutput { submission, .. }
                | NoticeTarget::GroupOutputMissing { submission, .. } => {
                    format!("Run {submission}")
                }
                NoticeTarget::GroupLogins { .. } => "Group logins".into(),
                NoticeTarget::GroupHealthWatch { watch, .. } => format!("Watch {watch}"),
            };
            let status = if row.unread { "Unread" } else { "Read" };
            let local = row.received_at.with_timezone(&chrono::Local).fixed_offset();
            let time = timestamp::captions(local, today).0;
            Some(Row {
                id: CommandId::FocusAlert(row.arrival_id(), row.target),
                label: format!("{status} · {}", approval_text_preview(&row.message, 680)),
                chord: format!("{time} · {detail} · {}", approval_text_preview(source, 200)),
                enabled: true,
            })
        })
        .collect()
}

// Bound the scan before looking for line breaks. A single output line can
// otherwise be as large as the full captured command.
fn output_tail(text: &str) -> String {
    const ROWS: usize = 6;
    const BYTES: usize = 4096;
    let start = text.ceil_char_boundary(text.len().saturating_sub(BYTES));
    let tail = text[start..].trim_end_matches(['\r', '\n']);
    if tail.is_empty() {
        return if start == 0 {
            "No output"
        } else {
            "Earlier output omitted"
        }
        .into();
    }
    let mut lines = tail.lines().rev();
    let mut last = lines.by_ref().take(ROWS).collect::<Vec<_>>();
    last.reverse();
    let mut preview = String::new();
    if start > 0 || lines.next().is_some() {
        preview.push_str("… Earlier output omitted\n");
    }
    preview.push_str(&w11term::diagnostic_text::approval_multiline_text(
        &last.join("\n"),
    ));
    preview
}

impl TerminalApp {
    pub(in crate::app) fn alert_command(
        &self,
        id: &CommandId,
    ) -> Option<Arc<wezterm_term::CompletedCommand>> {
        let CommandId::FocusAlert(arrival, target @ NoticeTarget::Pane { pane, .. }) = id else {
            return None;
        };
        let link = self.inbox.arrival_command(*arrival, *target)?;
        self.history_frame(*pane)?.command_for_link(link).cloned()
    }

    pub(in crate::app) fn alert_output_view(
        &self,
        id: Option<&CommandId>,
        entry: Option<&wezterm_term::CompletedCommand>,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let (Some(id @ CommandId::FocusAlert(_, NoticeTarget::Pane { pane, .. })), Some(entry)) =
            (id, entry)
        else {
            return TextBlock::new()
                .text("Select a command alert with retained output.")
                .into();
        };
        let saving = self.has_pending_history_save(*pane);
        let id = id.clone();
        let title = entry.command.as_deref().map_or_else(
            || format!("Command {}", entry.id),
            |line| approval_text_preview(line, 180),
        );
        let text = match &entry.output {
            Ok(output) => output_tail(output),
            Err(reason) => (*reason).to_owned(),
        };
        StackPanel::new().spacing(4.0).children((
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto])
                .children((
                    TextBlock::new()
                        .automation_id("alert-command-title")
                        .text(format!(
                            "{} · {title}",
                            command_history::command_status(entry)
                        ))
                        .text_trimming(TextTrimming::CharacterEllipsis),
                    title_tools::button("Open full command output")
                        .grid_column(1)
                        .height(28.0)
                        .width(28.0)
                        .is_enabled(!saving)
                        .on_click(ctx.callback(move |_| {
                            Message::PaletteChoose(
                                id.clone(),
                                pane_picker::CommandAction::ViewAlertCommand,
                            )
                        }))
                        .content(FontIcon::new().glyph("\u{e8a7}"))
                        .tooltip_with(title_tools::below(if saving {
                            "Finish saving the command in History first"
                        } else {
                            "Open full command output · Ctrl+Enter"
                        })),
                )),
            ScrollViewer::new()
                .max_height(92.0)
                .horizontal_scroll_bar_visibility(ScrollBarVisibility::Auto)
                .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto)
                .content(
                    TextBlock::new()
                        .automation_id("alert-command-output")
                        .text(text)
                        .text_wrapping(TextWrapping::NoWrap)
                        .is_text_selection_enabled(true),
                ),
        ))
    }

    pub(in crate::app) fn alert_rows(&self, query: &str) -> Vec<Row> {
        rows(&self.tabs, &self.inbox, query)
    }

    pub(in crate::app) fn focus_alert(
        &mut self,
        arrival: u64,
        target: NoticeTarget,
        ctx: &ComponentContext<Self>,
    ) {
        if let Some(id) = destination(&self.tabs, target)
            && self
                .inbox
                .rows()
                .iter()
                .any(|row| row.arrival_id() == arrival && row.target == target)
            && self.tabs.select(id)
        {
            self.sync_selection(ctx);
            self.activate(ctx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use w11term::events::Events;

    #[test]
    fn alert_preview_limits_lines_and_bytes_and_escapes_directional_controls() {
        assert_eq!(output_tail("\r\n"), "No output");
        assert_eq!(output_tail("one\r\ntwo\r\n"), "one\ntwo");
        assert_eq!(output_tail("1\n2\n3\n4\n5\n6\n"), "1\n2\n3\n4\n5\n6");
        assert_eq!(
            output_tail("1\n2\n3\n4\n5\n6\n7"),
            "… Earlier output omitted\n2\n3\n4\n5\n6\n7"
        );
        let preview = output_tail(&format!("{}end\u{202e}", "雪".repeat(4000)));
        assert!(preview.starts_with("… Earlier output omitted\n雪"));
        assert!(preview.ends_with(r"end\u{202e}"));
        assert!(preview.len() < 4200);
    }

    #[test]
    fn results_follow_live_sessions_and_keep_repeated_messages_distinct() {
        let mut tabs = Tabs::default();
        let first = tabs.insert(live_tab("Fleet".into(), Source::Demo, false));
        let pane = tabs.get(first).unwrap().pane_id().unwrap();
        let inbox = Inbox::new(|| {});
        let events = Events::default();
        events.connect_inbox(pane, "previous", &inbox);
        events.push("bell", serde_json::Value::Null);
        events.push("bell", serde_json::Value::Null);
        let hits = rows(&tabs, &inbox, &format!("flt pane:{pane} is:unread"));
        assert_eq!(hits.len(), 2);
        assert_ne!(hits[0].id, hits[1].id);
        assert!(hits[0].chord.ends_with("Fleet"));
        assert!(rows(&tabs, &inbox, "type:notification").is_empty());
        assert_eq!(inbox.unread_count(), 2);
        inbox.mark_read(pane, 2);
        assert_eq!(rows(&tabs, &inbox, "is:unread")[0].id, hits[1].id);
        assert_eq!(rows(&tabs, &inbox, "is:read")[0].id, hits[0].id);
        *tabs.get_mut(first).unwrap() = live_tab("Fleet".into(), Source::Demo, false);
        assert!(rows(&tabs, &inbox, "").is_empty());
    }
}
