//! One sample slot per SSH check. Live text is never an attachment or a model preview.
use super::*;
use crate::ui_timer::RetryTimer;
use std::{sync::Mutex, time::Instant};
use w11term::ssh::ReviewedProgress;

pub(super) struct Running {
    ticket: Arc<()>,
    command: String,
    started: Instant,
    seconds: u64,
    stopping: bool,
    pub(super) latest: Arc<Mutex<Option<ReviewedProgress>>>,
    sample: ReviewedProgress,
}

impl Running {
    pub(super) fn new(ticket: Arc<()>, command: &str) -> Self {
        Self {
            ticket,
            command: approval_text_preview(command, 84),
            started: Instant::now(),
            seconds: 0,
            stopping: false,
            latest: Default::default(),
            sample: Default::default(),
        }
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
        let button = Button::new()
            .grid_column(1)
            .is_enabled(!self.stopping)
            .on_click(ctx.callback(move |_| event(id, Edit::Stop(owner.clone()))))
            .content(if self.stopping {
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
        let tail = if self.stopping {
            View::empty()
        } else if sample.stdout_bytes == 0 && sample.stderr_bytes == 0 {
            TextBlock::new().text("Waiting for SSH output…").into()
        } else {
            let output = stream("stdout", &sample.stdout_tail);
            let error = stream("stderr", &sample.stderr_tail);
            StackPanel::new().spacing(2.0).children((output, error))
        };
        StackPanel::new().spacing(5.0).children((
            Grid::new().columns([GridLength::STAR, GridLength::Auto]).column_spacing(8.0).children((
                StackPanel::new().spacing(2.0).children((
                    TextBlock::new().font_weight(FontWeight::SEMI_BOLD)
                        .text(format!("SSH check · {}", self.command))
                        .text_trimming(TextTrimming::CharacterEllipsis),
                    TextBlock::new().text(format!("{} s / 180 s · {counts}", self.seconds))
                        .text_wrapping(TextWrapping::Wrap),
                )),
                button,
            )),
            tail,
            TextBlock::new().font_size(12.0).text_wrapping(TextWrapping::Wrap)
                .text("Only the latest lines are shown. Stopping discards this sample and may leave the command running on the server."),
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

pub(super) fn completed(check: &ReviewedCheck) -> String {
    let status = check.exit_status.map_or_else(
        || "exit status unavailable".to_owned(),
        |n| format!("exit {n}"),
    );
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
            && !run.stopping
            && Arc::ptr_eq(owner, &run.ticket)
        {
            run.seconds = run.started.elapsed().as_secs();
            if let Some(sample) = run.latest.lock().unwrap().take() {
                run.sample = sample;
            }
        }
    }

    pub(in crate::app::openrouter_assistance) fn stopping(&self) -> bool {
        self.running.as_ref().is_some_and(|run| run.stopping)
    }
}

impl PageState {
    pub(super) fn stop_check(&mut self, owner: &Arc<()>) {
        if let Some(run) = self.scratchpad.running.as_mut()
            && Arc::ptr_eq(owner, &run.ticket)
            && let Some(job) = self.pending.as_mut()
            && Arc::ptr_eq(owner, &job.ticket)
            && let Some(cancel) = &job.cancel
        {
            cancel.store(true, Ordering::Release);
            run.stopping = true;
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
    fn progress_and_stop_are_bound_to_the_matching_worker_until_acknowledged() {
        let mut page = PageState::default();
        let stale = Arc::new(());
        let (ticket, cancel) = page.begin("running", true);
        let run = Running::new(ticket.clone(), "uptime");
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
