//! One sample slot per SSH check. Live text is never an attachment or a model preview.
use super::*;
use crate::ui_timer::RetryTimer;
use std::{sync::Mutex, time::Instant};
use tokio::sync::oneshot;
use w11term::ssh::ReviewedProgress;

enum Collection {
    Collecting(oneshot::Sender<()>),
    Keeping,
    Discarding,
}

pub(super) struct Running {
    ticket: Arc<()>,
    command: String,
    started: Instant,
    seconds: u64,
    state: Collection,
    pub(super) latest: Arc<Mutex<Option<ReviewedProgress>>>,
    sample: ReviewedProgress,
}

impl Running {
    pub(super) fn new(ticket: Arc<()>, command: &str) -> (Self, oneshot::Receiver<()>) {
        let (send, receive) = oneshot::channel();
        (
            Self {
                ticket,
                command: approval_text_preview(command, 84),
                started: Instant::now(),
                seconds: 0,
                state: Collection::Collecting(send),
                latest: Default::default(),
                sample: Default::default(),
            },
            receive,
        )
    }

    fn collecting(&self) -> bool {
        matches!(self.state, Collection::Collecting(_))
    }

    fn can_keep(&self) -> bool {
        self.collecting() && (self.sample.stdout_bytes != 0 || self.sample.stderr_bytes != 0)
    }

    pub(super) fn timer(
        &self,
        id: TabId,
        ctx: &ComponentContext<TerminalApp>,
    ) -> Option<RetryTimer> {
        let ticket = self.ticket.clone();
        let started = self.started;
        let latest = self.latest.clone();
        let sender = ctx.sender();
        let mut previous = 0;
        RetryTimer::with_next_delay(250, move || {
            let seconds = started.elapsed().as_secs();
            if seconds != previous || latest.lock().unwrap().is_some() {
                previous = seconds;
                // Queued UI notifications only carry an identifier. A busy
                // window takes the newest sample when it handles the tick.
                sender.send(event(id, Edit::Tick(ticket.clone())));
            }
            250
        })
        .ok()
    }

    pub(super) fn view(&self, id: TabId, ctx: &ViewContext<TerminalApp>) -> View {
        let owner = self.ticket.clone();
        let sample = &self.sample;
        let keep = owner.clone();
        let save = Button::new()
            .grid_column(1)
            .is_enabled(self.can_keep())
            .on_click(ctx.callback(move |_| event(id, Edit::Keep(keep.clone()))))
            .content(if matches!(self.state, Collection::Keeping) {
                "Keeping…"
            } else {
                "Keep partial"
            });
        let button = Button::new()
            .grid_column(2)
            .is_enabled(self.collecting())
            .on_click(ctx.callback(move |_| event(id, Edit::Stop(owner.clone()))))
            .content(if matches!(self.state, Collection::Discarding) {
                "Stopping…"
            } else {
                "Stop collecting"
            });
        let counts = counts(
            sample.stdout_bytes,
            sample.stderr_bytes,
            sample.stdout_truncated,
            sample.stderr_truncated,
        );
        let tail = if !self.collecting() {
            View::empty()
        } else if sample.stdout_bytes == 0 && sample.stderr_bytes == 0 {
            TextBlock::new().text("Waiting for SSH output…").into()
        } else {
            let output = stream("stdout", &sample.stdout_tail);
            let error = stream("stderr", &sample.stderr_tail);
            StackPanel::new().spacing(2.0).children((output, error))
        };
        StackPanel::new().spacing(5.0).children((
            Grid::new().columns([GridLength::STAR, GridLength::Auto, GridLength::Auto]).column_spacing(8.0).children((
                StackPanel::new().spacing(2.0).children((
                    TextBlock::new().font_weight(FontWeight::SEMI_BOLD)
                        .text(format!("SSH check · {}", self.command))
                        .text_trimming(TextTrimming::CharacterEllipsis),
                    TextBlock::new().text(format!("{} s / 180 s · {counts}", self.seconds))
                        .text_wrapping(TextWrapping::Wrap),
                )),
                save, button,
            )),
            tail,
            TextBlock::new().font_size(12.0).text_wrapping(TextWrapping::Wrap)
                .text("Keep partial saves output locally. Stop collecting discards it. Either action may leave the command running on the server."),
        ))
    }
}

fn stream(label: &str, raw: &str) -> View {
    if raw.is_empty() {
        return View::empty();
    }
    TextBlock::new()
        .font_size(13.0)
        .text(tail(label, raw))
        .text_trimming(TextTrimming::CharacterEllipsis)
        .into()
}

// Keep the latest two nonempty lines per stream, including the end of
// a very long line. Escape untrusted controls before displaying any text.
fn tail(label: &str, raw: &str) -> String {
    let mut rows = raw
        .rsplit(['\n', '\r'])
        .filter(|s| !s.is_empty())
        .take(2)
        .map(|row| {
            let start = row.ceil_char_boundary(row.len().saturating_sub(180));
            let prefix = if start == 0 { "" } else { "…" };
            format!("{label}  {prefix}{}", display_safe(&row[start..]))
        })
        .collect::<Vec<_>>();
    rows.reverse();
    rows.join("\n")
}

fn counts(stdout: usize, stderr: usize, out_short: bool, err_short: bool) -> String {
    let mark = |cut| if cut { " (truncated)" } else { "" };
    format!(
        "stdout {stdout} B{} · stderr {stderr} B{}",
        mark(out_short),
        mark(err_short)
    )
}

pub(super) const PARTIAL: &str = "Partial output · collection stopped early · exit status unknown";

pub(super) fn status(check: &ReviewedCheck) -> String {
    if check.partial {
        return PARTIAL.into();
    }
    check.exit_status.map_or_else(
        || "exit status unavailable".to_owned(),
        |n| format!("exit {n}"),
    )
}

pub(super) fn completed(check: &ReviewedCheck) -> String {
    let status = status(check);
    let sizes = counts(
        check.stdout.len(),
        check.stderr.len(),
        check.stdout_truncated,
        check.stderr_truncated,
    );
    format!("{status} · {sizes}")
}

impl State {
    pub(super) fn tick(&mut self, owner: &Arc<()>) {
        if let Some(run) = &mut self.running
            && run.collecting()
            && Arc::ptr_eq(owner, &run.ticket)
        {
            run.seconds = run.started.elapsed().as_secs();
            if let Some(sample) = run.latest.lock().unwrap().take() {
                run.sample = sample;
            }
        }
    }

    pub(in crate::app::openrouter_assistance) fn stopping(&self) -> bool {
        self.running
            .as_ref()
            .is_some_and(|run| matches!(run.state, Collection::Discarding))
    }

    pub(super) fn keeping(&self) -> bool {
        self.running
            .as_ref()
            .is_some_and(|run| matches!(run.state, Collection::Keeping))
    }
}

impl PageState {
    pub(super) fn keep_check(&mut self, owner: &Arc<()>) {
        if let Some(run) = self.scratchpad.running.as_mut()
            && run.can_keep()
            && Arc::ptr_eq(owner, &run.ticket)
            && let Some(job) = self.pending.as_mut()
            && Arc::ptr_eq(owner, &job.ticket)
            && let Collection::Collecting(sender) =
                std::mem::replace(&mut run.state, Collection::Keeping)
        {
            job.preview_timer = None;
            // A closed receiver means completion won the race. Always wait for
            // Ready instead of promoting the lossy preview into a result.
            let _ = sender.send(());
        }
    }

    pub(super) fn stop_check(&mut self, owner: &Arc<()>) {
        if let Some(run) = self.scratchpad.running.as_mut()
            && run.collecting()
            && Arc::ptr_eq(owner, &run.ticket)
            && let Some(job) = self.pending.as_mut()
            && Arc::ptr_eq(owner, &job.ticket)
            && let Some(cancel) = &job.cancel
        {
            cancel.store(true, Ordering::Release);
            run.state = Collection::Discarding;
            job.preview_timer = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_uses_final_lines_per_stream_and_escapes_untrusted_text() {
        assert_eq!(
            tail("stdout", "old\r25%\r50%\r\n"),
            "stdout  25%\nstdout  50%"
        );
        assert_eq!(
            tail("stdout", "old\r\nfirst\r\n\nlast\x1b[5m\u{202e}\n"),
            "stdout  first\nstdout  last\\u{1b}[5m\\u{202e}"
        );
        let text = tail("stderr", &format!("{}end", "雪".repeat(2048)));
        assert!(text.starts_with("stderr  …") && text.ends_with("end"));
        assert!(text.len() < 200);
        assert_eq!(
            counts(22, 31, false, true),
            "stdout 22 B · stderr 31 B (truncated)"
        );
    }

    #[test]
    fn keep_requires_visible_output_and_the_matching_pending_check() {
        let mut page = PageState::default();
        let (ticket, cancel) = page.begin("running", true);
        let (run, mut keep) = Running::new(ticket.clone(), "vmstat");
        let latest = run.latest.clone();
        page.scratchpad.running = Some(run);
        page.keep_check(&ticket);
        *latest.lock().unwrap() = Some(ReviewedProgress {
            stderr_bytes: 6,
            stderr_tail: "preview-only".into(),
            ..Default::default()
        });
        page.scratchpad.tick(&ticket);
        page.keep_check(&Arc::new(()));
        assert!(matches!(
            keep.try_recv(),
            Err(oneshot::error::TryRecvError::Empty)
        ));
        page.keep_check(&ticket);
        page.keep_check(&ticket);
        page.stop_check(&ticket);
        keep.try_recv().unwrap();
        assert!(page.pending.is_some() && page.scratchpad.keeping());
        assert!(!cancel.unwrap().load(Ordering::Acquire));
        assert!(page.scratchpad.results.entries.is_empty());
        page.finish(ticket.clone(), Ok(outcome(true)));
        page.finish(ticket, Ok(outcome(false)));
        assert!(page.pending.is_none() && !page.scratchpad.busy());
        let entries = &page.scratchpad.results.entries;
        assert_eq!(entries.len(), 1);
        assert!(!entries[0].included && entries[0].label.contains("Partial"));
        assert!(entries[0].text.contains("retained") && !entries[0].text.contains("preview-only"));
        assert!(page.attachment.is_none());
        assert!(page.scratchpad.results.combined(16384).is_err());
        let id = entries[0].ticket.clone();
        page.edit_scratchpad(Edit::Select(id, true));
        let text = page.scratchpad.results.combined(16384).unwrap();
        assert!(text.starts_with(PARTIAL) && text.contains("Command · vmstat"));
        assert!(text.contains("stdout · truncated") && !text.contains("exit 0"));
    }

    fn outcome(partial: bool) -> Outcome {
        Outcome::Check(Completed {
            source: (2, 3),
            command: "vmstat".into(),
            check: ReviewedCheck {
                stdout: "retained".into(),
                stderr: "warning".into(),
                stdout_truncated: true,
                stderr_truncated: false,
                partial,
                exit_status: (!partial).then_some(0),
            },
        })
    }

    #[test]
    fn keeping_does_not_turn_errors_into_results_or_erase_a_real_exit_status() {
        for (requested, result, saved) in [
            (false, Ok(outcome(true)), false),
            (true, Err("SSH disconnected".into()), false),
            (true, Ok(outcome(false)), true),
        ] {
            let mut page = PageState::default();
            let (ticket, _) = page.begin("running", true);
            let (mut run, _) = Running::new(ticket.clone(), "vmstat");
            run.sample.stdout_bytes = 8;
            page.scratchpad.running = Some(run);
            if requested {
                page.keep_check(&ticket);
            }
            page.finish(ticket, result);
            assert_eq!(page.scratchpad.results.entries.len(), usize::from(saved));
            if saved {
                let entry = &page.scratchpad.results.entries[0];
                assert!(entry.included && entry.text.contains("exit 0"));
            }
        }
    }

    #[test]
    fn progress_and_stop_are_bound_to_the_matching_worker_until_acknowledged() {
        let mut page = PageState::default();
        let stale = Arc::new(());
        let (ticket, cancel) = page.begin("running", true);
        let (run, _) = Running::new(ticket.clone(), "uptime");
        let latest = run.latest.clone();
        page.scratchpad.running = Some(run);
        *latest.lock().unwrap() = Some(ReviewedProgress {
            stdout_bytes: 5,
            ..Default::default()
        });
        page.scratchpad.tick(&stale);
        page.stop_check(&stale);
        assert!(!page.scratchpad.stopping());
        assert_eq!(
            page.scratchpad
                .running
                .as_ref()
                .unwrap()
                .sample
                .stdout_bytes,
            0
        );
        page.scratchpad.tick(&ticket);
        assert_eq!(
            page.scratchpad
                .running
                .as_ref()
                .unwrap()
                .sample
                .stdout_bytes,
            5
        );
        assert!(page.pending.as_ref().unwrap().preview.is_none());
        page.stop_check(&ticket);
        assert!(cancel.unwrap().load(Ordering::Acquire));
        assert!(page.scratchpad.stopping() && page.pending.is_some());
        *latest.lock().unwrap() = Some(ReviewedProgress {
            stdout_bytes: 100,
            ..Default::default()
        });
        page.scratchpad.tick(&ticket);
        assert_eq!(
            page.scratchpad
                .running
                .as_ref()
                .unwrap()
                .sample
                .stdout_bytes,
            5
        );
        page.finish(stale, Err("stale".into()));
        assert!(page.scratchpad.busy());
        page.finish(
            ticket.clone(),
            Ok(Outcome::Check(Completed {
                source: (2, 3),
                command: "uptime".into(),
                check: ReviewedCheck {
                    stdout: "late result".into(),
                    stderr: String::new(),
                    stdout_truncated: false,
                    stderr_truncated: false,
                    partial: false,
                    exit_status: Some(0),
                },
            })),
        );
        page.scratchpad.tick(&ticket);
        assert!(page.pending.is_none() && page.status.is_none());
        assert!(!page.scratchpad.busy());
        assert!(page.scratchpad.results.entries.is_empty() && page.attachment.is_none());
        assert!(
            page.scratchpad
                .notice
                .as_ref()
                .unwrap()
                .message
                .starts_with("Stopped collecting")
        );
    }
}
