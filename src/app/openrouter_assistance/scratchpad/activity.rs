//! A running SSH check and its notice own one Activity row. The diagnostics
//! drawer never sees commands, captured output or remote error messages.
use super::*;
use crate::app::diagnostics::ScratchpadActivity;

pub(super) struct Batch {
    ticket: Arc<()>,
    pane: u64,
    first: usize,
    count: usize,
    seen: bool,
}

impl PageState {
    pub(super) fn track_checks(&mut self, pane: u64, count: usize) {
        self.scratchpad.activity = self.pending.as_ref().map(|pending| Batch {
            ticket: pending.ticket.clone(),
            pane,
            first: self.scratchpad.results.entries.len(),
            count,
            seen: false,
        });
    }

    pub(in crate::app::openrouter_assistance) fn acknowledge_checks(&mut self) {
        let pad = &mut self.scratchpad;
        if pad.running.is_none()
            && let Some(batch) = &mut pad.activity
        {
            batch.seen = true;
        }
    }

    fn tracked_checks(&self) -> Option<(&Batch, Checks<'_>)> {
        let pad = &self.scratchpad;
        let batch = pad.activity.as_ref()?;
        if let Some(running) = &pad.running {
            return Arc::ptr_eq(&batch.ticket, &self.pending.as_ref()?.ticket)
                .then_some((batch, Checks::Running(running)));
        }
        if !self.conversation_visible() {
            return None;
        }
        // The notice disappears on dismissal or edits. Never use an
        // older check as the result of a failed or discarded group.
        let notice = pad.notice.as_ref()?;
        let ready = pad.results.entries.get(batch.first..)?;
        if ready.len() > batch.count
            || ready
                .first()
                .is_some_and(|r| !Arc::ptr_eq(&r.ticket, &notice.ticket))
        {
            return None;
        }
        Some((batch, Checks::Finished(ready)))
    }

    pub(in crate::app::openrouter_assistance) fn check_tab_activity(
        &self,
    ) -> Option<taskbar::Activity> {
        use taskbar::ActivityKind::{Done, Error, Working};
        let (batch, checks) = self.tracked_checks()?;
        if batch.seen {
            return None;
        }
        let (kind, label) = match checks {
            Checks::Running(running) => (Working, running.tab_label()),
            Checks::Finished([]) => (Error, "No results".into()),
            Checks::Finished(rows)
                if rows.len() < batch.count || rows.iter().any(results::Entry::partial) =>
            {
                (Error, "Partial results".into())
            }
            Checks::Finished(rows) if rows.iter().any(|r| r.failed) => {
                (Error, "Nonzero exit".into())
            }
            Checks::Finished(rows) if rows.iter().any(|r| r.truncated) => {
                (Error, "Output limited".into())
            }
            Checks::Finished([_]) => (Done, "Result ready".into()),
            Checks::Finished(rows) => (Done, format!("{} results ready", rows.len())),
        };
        Some(taskbar::Activity { kind, label })
    }

    pub(in crate::app) fn scratchpad_activity(&self) -> Option<ScratchpadActivity> {
        let (batch, checks) = self.tracked_checks()?;
        let summary = match checks {
            Checks::Running(running) => running.activity_summary(),
            Checks::Finished([]) => "No results · Review in scratchpad".to_owned(),
            Checks::Finished(ready) => {
                let statuses = ready
                    .iter()
                    .map(results::Entry::activity_status)
                    .collect::<Vec<_>>()
                    .join(", ");
                if batch.count == 1 {
                    format!("Result ready · {statuses}")
                } else {
                    format!("{} of {} ready · {statuses}", ready.len(), batch.count)
                }
            }
        };
        Some(ScratchpadActivity {
            ticket: batch.ticket.clone(),
            pane: batch.pane,
            finished: matches!(checks, Checks::Finished(_)),
            summary,
        })
    }
}

#[derive(Clone, Copy)]
enum Checks<'a> {
    Running(&'a progress::Running),
    Finished(&'a [results::Entry]),
}

#[cfg(test)]
mod tests {
    use super::*;

    fn start(page: &mut PageState, count: usize) -> Arc<()> {
        page.scratchpad.dismiss();
        let (ticket, _) = page.begin("running", true);
        let commands = vec![Arc::<str>::from("private command"); count];
        let (running, _) = progress::Running::new(ticket.clone(), &commands);
        page.scratchpad.running = Some(running);
        page.track_checks(42, count);
        ticket
    }

    fn result() -> Completed {
        Completed {
            source: (42, 7),
            command: "private command".into(),
            check: ReviewedCheck {
                collected_unix_ms: 1_788_888_888_000,
                elapsed_ms: 125,
                stdout: "private output".into(),
                stderr: "private warning".into(),
                stdout_truncated: false,
                stderr_truncated: false,
                partial: false,
                exit_status: Some(7),
            },
        }
    }

    #[test]
    fn activity_tracks_the_approved_batch_without_exposing_command_output_or_diagnostics() {
        let mut page = PageState::default();
        let first = start(&mut page, 2);
        let running = page.scratchpad_activity().unwrap();
        assert_eq!(running.pane, 42);
        assert_eq!(running.summary, "0 of 2 checks finished · 0 s");
        assert!(!running.finished);
        assert_eq!(page.background_activity().unwrap().label, "0 of 2 finished");
        page.finish(
            first.clone(),
            Ok(Outcome::Group(vec![
                Ok(result()),
                Err("private error".into()),
            ])),
        );
        let ready = page.scratchpad_activity().unwrap();
        assert!(ready.finished && Arc::ptr_eq(&first, &ready.ticket));
        assert_eq!(ready.summary, "1 of 2 ready · exit 7");
        assert_eq!(page.background_activity().unwrap().label, "Partial results");

        let second = start(&mut page, 1);
        assert!(!Arc::ptr_eq(
            &first,
            &page.scratchpad_activity().unwrap().ticket
        ));
        page.finish(first, Err("late".into()));
        assert!(!page.scratchpad_activity().unwrap().finished);
        page.finish(second, Err("private error".into()));
        let failure = page.scratchpad_activity().unwrap();
        assert!(failure.finished);
        assert_eq!(failure.summary, "No results · Review in scratchpad");
        assert_eq!(page.background_activity().unwrap().label, "No results");
        page.acknowledge_analysis_activity();
        assert!(page.background_activity().is_none());
        assert!(page.scratchpad_activity().is_some());
        let notice = page.scratchpad.notice.as_ref().unwrap().ticket.clone();
        page.edit_scratchpad(Edit::Dismiss(notice));
        assert!(page.scratchpad_activity().is_none());
    }

    #[test]
    fn tab_checks_report_only_the_current_collection_and_stay_visible_until_return() {
        use taskbar::ActivityKind::{Done, Error, Working};
        let mut page = PageState::default();
        let status = |p: &PageState| p.background_activity().map(|a| (a.kind, a.label));
        let first = start(&mut page, 1);
        page.acknowledge_analysis_activity();
        assert_eq!(status(&page), Some((Working, "Running check".into())));
        page.finish(first, Ok(Outcome::Check(result())));
        assert_eq!(status(&page), Some((Error, "Nonzero exit".into())));
        let next = start(&mut page, 1);
        let mut ok = result();
        ok.check.exit_status = Some(0);
        ok.check.stdout_truncated = true;
        page.finish(next, Ok(Outcome::Check(ok)));
        assert_eq!(status(&page), Some((Error, "Output limited".into())));
        let last = start(&mut page, 1);
        let mut ok = result();
        ok.check.exit_status = Some(0);
        page.finish(last, Ok(Outcome::Check(ok)));
        assert_eq!(status(&page), Some((Done, "Result ready".into())));
        page.acknowledge_analysis_activity();
        assert_eq!(status(&page), None);
        assert_eq!(
            page.scratchpad_activity().unwrap().summary,
            "Result ready · exit 0"
        );
    }

    #[test]
    fn a_discarded_check_does_not_publish_late_data_or_reuse_an_earlier_result() {
        let mut page = PageState::default();
        let first = start(&mut page, 1);
        page.finish(first, Ok(Outcome::Check(result())));
        assert_eq!(
            page.scratchpad_activity().unwrap().summary,
            "Result ready · exit 7"
        );
        let second = start(&mut page, 1);
        page.stop_check(&second);
        assert_eq!(
            page.scratchpad_activity().unwrap().summary,
            "Discarding results…"
        );
        page.finish(second, Ok(Outcome::Check(result())));
        assert_eq!(
            page.scratchpad_activity().unwrap().summary,
            "No results · Review in scratchpad"
        );
        assert_eq!(page.scratchpad.results.entries.len(), 1);
    }
}
