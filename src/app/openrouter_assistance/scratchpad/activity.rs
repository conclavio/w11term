//! A running SSH check and its notice own one Activity row. The diagnostics
//! drawer never sees commands, captured output or remote error messages.
use super::*;
use crate::app::diagnostics::ScratchpadActivity;

pub(super) struct Batch {
    ticket: Arc<()>,
    pane: u64,
    first: usize,
    count: usize,
}

impl PageState {
    pub(super) fn track_checks(&mut self, pane: u64, count: usize) {
        self.scratchpad.activity = self.pending.as_ref().map(|pending| Batch {
            ticket: pending.ticket.clone(),
            pane,
            first: self.scratchpad.results.entries.len(),
            count,
        });
    }

    pub(in crate::app) fn scratchpad_activity(&self) -> Option<ScratchpadActivity> {
        let pad = &self.scratchpad;
        let batch = pad.activity.as_ref()?;
        let summary = if let Some(running) = &pad.running {
            if !Arc::ptr_eq(&batch.ticket, &self.pending.as_ref()?.ticket) {
                return None;
            }
            running.activity_summary()
        } else {
            if !self.conversation_visible() {
                return None;
            }
            // The notice disappears on dismissal or edits. Never use an
            // older check as the result of a failed or discarded group.
            let notice = pad.notice.as_ref()?;
            let ready = pad.results.entries.get(batch.first..)?;
            if ready.is_empty() {
                "No results · Review in scratchpad".to_owned()
            } else {
                if !Arc::ptr_eq(&ready[0].ticket, &notice.ticket) || ready.len() > batch.count {
                    return None;
                }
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
            finished: pad.running.is_none(),
            summary,
        })
    }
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
        let notice = page.scratchpad.notice.as_ref().unwrap().ticket.clone();
        page.edit_scratchpad(Edit::Dismiss(notice));
        assert!(page.scratchpad_activity().is_none());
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
