//! Follow the current state of the last checked set. Store only pane IDs in
//! the originating window. Closed panes release their session and history.
use super::*;

pub(super) const QUERY: &str = "ssh:batch";

pub(super) struct Report {
    pub(super) summary: String,
    back: Option<(String, Option<u64>)>,
}

fn summary(total: usize, rows: impl Iterator<Item = ssh_status::Status>) -> String {
    use ssh_status::{Filter, Phase};
    let (mut prompts, mut offline, mut queued, mut connecting, mut connected) = (0, 0, 0, 0, 0);
    for status in rows {
        if Filter::Prompt.matches(status) {
            prompts += 1;
            continue;
        }
        match status.phase {
            Phase::Failed | Phase::Stopped | Phase::Disconnected => offline += 1,
            Phase::Queued => queued += 1,
            Phase::Connecting | Phase::Reconnecting => connecting += 1,
            Phase::Connected => connected += 1,
        }
    }
    let missing = total.saturating_sub(prompts + offline + queued + connecting + connected);
    let mut label = String::from("Last reconnect");
    for (count, state) in [
        (prompts, "awaiting input"),
        (offline, "offline"),
        (queued, "queued"),
        (connecting, "connecting"),
        (connected, "connected"),
        (missing, "unavailable"),
    ] {
        if count != 0 {
            label.push_str(&format!(" · {count} {state}"));
        }
    }
    label
}

impl Picker {
    pub(super) fn reconnect_status(&self, ctx: &ViewContext<TerminalApp>) -> View {
        let Some(report) = self.reconnect_report.as_ref() else {
            return View::empty();
        };
        let summary = &report.summary;
        let (name, label) = if report.back.is_some() {
            ("Back to previous pane filter", format!("←  {summary}"))
        } else if self.query.trim().eq_ignore_ascii_case(QUERY) {
            return TextBlock::new()
                .text(summary)
                .text_trimming(TextTrimming::CharacterEllipsis)
                .tooltip_with(title_tools::below(summary.clone()));
        } else {
            ("Show last SSH reconnect", format!("{summary}  ›"))
        };
        let launch = self.launch.clone();
        let query = self.query.clone();
        Button::new()
            .style(ButtonStyle::Subtle)
            .automation_name(name)
            .automation_help_text(summary)
            .on_click(
                ctx.callback(move |_| {
                    Message::PickerReconnectReport(launch.clone(), query.clone())
                }),
            )
            .content(
                TextBlock::new()
                    .text(label)
                    .text_trimming(TextTrimming::CharacterEllipsis),
            )
            .tooltip_with(title_tools::below(format!("{name}\n{summary}")))
    }
}

impl TerminalApp {
    pub(super) fn reconnect_summary(&self) -> String {
        let rows = self.picker_choices(Mode::Focus, QUERY);
        summary(
            self.last_picker_reconnect.len(),
            rows.iter().filter_map(|row| row.connection),
        )
    }

    pub(super) fn reconnect_report(&self, mode: Mode, query: &str) -> Option<Report> {
        if self.last_picker_reconnect.is_empty() || !PaneFilters::parse(mode, query).0.batch {
            return None;
        }
        Some(Report {
            summary: self.reconnect_summary(),
            back: None,
        })
    }

    pub(super) fn show_reconnect_report(&mut self) {
        let summary = self.reconnect_summary();
        if let Some(picker) = &mut self.picker {
            picker.reconnect_report = Some(Report {
                summary,
                back: None,
            });
        }
    }

    pub(in crate::app) fn toggle_reconnect_report(
        &mut self,
        launch: &Arc<()>,
        query: String,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(picker) = self.picker.as_ref().filter(|p| {
            p.mode == Mode::Focus && Arc::ptr_eq(&p.launch, launch) && p.query == query
        }) else {
            return;
        };
        let Some(report) = &picker.reconnect_report else {
            return;
        };
        if let Some((previous, pane)) = report.back.clone() {
            self.filter_picker(previous, ctx);
            self.show_reconnect_report();
            self.load_window_panes(pane, ctx);
        } else if !query.trim().eq_ignore_ascii_case(QUERY) {
            let selected = picker.matches.get(picker.selected).map(|row| row.pane);
            self.filter_picker(QUERY.into(), ctx);
            if let Some(report) = self
                .picker
                .as_mut()
                .and_then(|p| p.reconnect_report.as_mut())
            {
                report.back = Some((query, selected));
            }
        }
        self.focus_picker_input(0, ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use w11term::events::SshConnectionPhase::*;
    use w11term::prompts::{Prompt, Question};

    #[test]
    fn batch_query_composes_with_address_and_status_without_matching_lookalikes() {
        let batch = PaneQuery::new(Mode::Focus, "SSH:BATCH west").unwrap();
        assert!(batch.filters.batch);
        assert_eq!(batch.needle, "west");
        assert!(matches!(
            batch.status,
            Some(StatusFilter::Ssh(ssh_status::Filter::All))
        ));
        assert!(PaneQuery::uses_activity(Mode::Focus, QUERY));
        let prompts = PaneQuery::new(Mode::Focus, "addr:here ssh:batch ssh:prompt").unwrap();
        assert!(prompts.filters.batch && prompts.filters.here.address);
        assert!(matches!(
            prompts.status,
            Some(StatusFilter::Ssh(ssh_status::Filter::Prompt))
        ));
        assert!(!PaneQuery::uses_activity(Mode::Focus, "ssh:batch-host"));
        assert!(!PaneQuery::uses_activity(Mode::Focus, "'ssh:batch"));
        assert!(!PaneQuery::uses_activity(Mode::Text, QUERY));
    }

    #[test]
    fn report_counts_each_pane_once_and_never_includes_prompt_or_failure_text() {
        let rows = [
            ssh_status::Status::new(
                Connecting,
                Some(&Prompt {
                    id: 1,
                    question: Question::IdentityPassphrase {
                        identity: "private path".into(),
                        retry: false,
                    },
                }),
            ),
            ssh_status::Status::new(Queued, None),
            ssh_status::Status::new(Reconnecting { attempt: None }, None),
            ssh_status::Status::new(Connected, None),
            ssh_status::Status::new(Stopped, None),
            ssh_status::Status::new(Failed("private failure".into()), None),
        ];
        assert_eq!(
            summary(7, rows.into_iter()),
            "Last reconnect · 1 awaiting input · 2 offline · 1 queued · 1 connecting · 1 connected · 1 unavailable"
        );
        assert_eq!(
            summary(2, std::iter::empty()),
            "Last reconnect · 2 unavailable"
        );
    }
}
