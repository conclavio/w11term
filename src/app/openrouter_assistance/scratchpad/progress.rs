//! One sample slot per SSH check. Live text is never an attachment or a model preview.
use super::*;
use crate::ui_timer::RetryTimer;
use std::{sync::Mutex, time::Instant};
use tokio::sync::oneshot;
use w11term::ssh::ReviewedProgress;

enum Collection {
    Collecting(Vec<oneshot::Sender<()>>),
    Keeping,
    Discarding,
}

pub(super) struct Running {
    ticket: Arc<()>,
    rows: Vec<Row>,
    started: Instant,
    seconds: u64,
    state: Collection,
    pub(super) latest: Arc<Mutex<Vec<Option<ReviewedProgress>>>>,
}

struct Row {
    command: String,
    sample: ReviewedProgress,
    ended: bool,
}

impl Row {
    fn has_output(&self) -> bool {
        self.sample.stdout_bytes != 0 || self.sample.stderr_bytes != 0
    }

    fn counts(&self) -> String {
        let sample = &self.sample;
        counts(
            sample.stdout_bytes,
            sample.stderr_bytes,
            sample.stdout_truncated,
            sample.stderr_truncated,
        )
    }

    fn preview(&self, collecting: bool, ended: bool, compact: bool) -> View {
        if !collecting {
            return View::empty();
        }
        if !self.has_output() {
            return if ended {
                View::empty()
            } else {
                TextBlock::new().text("Waiting for SSH output…").into()
            };
        }
        let output = stream("stdout", &self.sample.stdout_tail, compact);
        let error = stream("stderr", &self.sample.stderr_tail, compact);
        StackPanel::new().spacing(2.0).children((output, error))
    }

    fn group_view(&self, index: usize, collecting: bool, ended: bool) -> View {
        let status = if ended { " · Collection ended" } else { "" };
        StackPanel::new().spacing(2.0).children((
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto])
                .column_spacing(8.0)
                .children((
                    TextBlock::new()
                        .font_weight(FontWeight::SEMI_BOLD)
                        .text(format!("{}. {}", index + 1, self.command))
                        .text_trimming(TextTrimming::CharacterEllipsis),
                    TextBlock::new()
                        .grid_column(1)
                        .font_size(12.0)
                        .text(format!("{}{status}", self.counts())),
                )),
            self.preview(collecting, ended, true),
        ))
    }
}

impl Running {
    pub(super) fn new(
        ticket: Arc<()>,
        commands: &[Arc<str>],
    ) -> (Self, Vec<oneshot::Receiver<()>>) {
        debug_assert!((1..=ReviewedCheck::MAX_GROUP).contains(&commands.len()));
        let (send, receive) = commands.iter().map(|_| oneshot::channel()).unzip();
        let rows = commands
            .iter()
            .map(|command| Row {
                command: approval_text_preview(command, 84),
                sample: Default::default(),
                ended: false,
            })
            .collect();
        (
            Self {
                ticket,
                rows,
                started: Instant::now(),
                seconds: 0,
                state: Collection::Collecting(send),
                latest: Arc::new(Mutex::new(vec![None; commands.len()])),
            },
            receive,
        )
    }

    fn collecting(&self) -> bool {
        matches!(self.state, Collection::Collecting(_))
    }

    fn finished_count(&self) -> usize {
        self.rows.iter().filter(|row| row.ended).count()
    }

    pub(super) fn tab_label(&self) -> String {
        match self.state {
            Collection::Keeping => "Keeping results".into(),
            Collection::Discarding => "Discarding results".into(),
            Collection::Collecting(_) if self.rows.len() == 1 => "Running check".into(),
            Collection::Collecting(_) => {
                format!("{} of {} finished", self.finished_count(), self.rows.len())
            }
        }
    }

    pub(super) fn activity_summary(&self) -> String {
        match self.state {
            Collection::Keeping => "Keeping results…".to_owned(),
            Collection::Discarding => "Discarding results…".to_owned(),
            Collection::Collecting(_) if self.rows.len() == 1 => {
                format!("Running · {} s", self.seconds)
            }
            Collection::Collecting(_) => {
                let ended = self.finished_count();
                format!(
                    "{ended} of {} checks finished · {} s",
                    self.rows.len(),
                    self.seconds
                )
            }
        }
    }

    fn can_keep(&self) -> bool {
        // A completed check can have just an exit code. Only offer Keep once
        // the corresponding status or stream sample has reached the UI.
        self.collecting() && self.rows.iter().any(|row| row.has_output() || row.ended)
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
            if seconds != previous || latest.lock().unwrap().iter().any(Option::is_some) {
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
        let group = self.rows.len() > 1;
        let keep = owner.clone();
        let save = Button::new()
            .grid_column(1)
            .is_enabled(self.can_keep())
            .on_click(ctx.callback(move |_| event(id, Edit::Keep(keep.clone()))))
            .content(if matches!(self.state, Collection::Keeping) {
                "Keeping…"
            } else if group {
                "Keep results so far"
            } else {
                "Keep partial"
            });
        let button = Button::new()
            .grid_column(2)
            .is_enabled(self.collecting())
            .on_click(ctx.callback(move |_| event(id, Edit::Stop(owner.clone()))))
            .content(if matches!(self.state, Collection::Discarding) {
                "Stopping…"
            } else if group {
                "Discard all"
            } else {
                "Stop collecting"
            });
        let elapsed = format!("{} s / 180 s", self.seconds);
        let (title, detail, tail, note) = if group {
            let rows =
                self.rows.iter().enumerate().map(|(i, row)| {
                    KeyedView::new(i, row.group_view(i, self.collecting(), row.ended))
                });
            (
                format!("{} parallel SSH checks", self.rows.len()),
                elapsed,
                StackPanel::new().spacing(4.0).keyed_children(rows),
                "Keep saves completed and partial results locally. Discard all drops every result from this run. Remote commands may keep running.",
            )
        } else {
            let row = &self.rows[0];
            (
                format!("SSH check · {}", row.command),
                format!("{elapsed} · {}", row.counts()),
                row.preview(self.collecting(), false, false),
                "Keep partial saves output locally. Stop collecting discards it. Either action may leave the command running on the server.",
            )
        };
        StackPanel::new().spacing(5.0).children((
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
                .column_spacing(8.0)
                .children((
                    StackPanel::new().spacing(2.0).children((
                        TextBlock::new()
                            .font_weight(FontWeight::SEMI_BOLD)
                            .text(title)
                            .text_trimming(TextTrimming::CharacterEllipsis),
                        TextBlock::new()
                            .text(detail)
                            .text_wrapping(TextWrapping::Wrap),
                    )),
                    save,
                    button,
                )),
            tail,
            TextBlock::new()
                .font_size(12.0)
                .text_wrapping(TextWrapping::Wrap)
                .text(note),
        ))
    }
}

fn stream(label: &str, raw: &str, compact: bool) -> View {
    if raw.is_empty() {
        return View::empty();
    }
    let text = tail(label, raw);
    TextBlock::new()
        .font_size(13.0)
        .text(if compact {
            text.lines().next_back().unwrap_or("")
        } else {
            &text
        })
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
            && let Collection::Collecting(senders) = &run.state
            && Arc::ptr_eq(owner, &run.ticket)
        {
            run.seconds = run.started.elapsed().as_secs();
            for ((row, slot), sender) in run
                .rows
                .iter_mut()
                .zip(run.latest.lock().unwrap().iter_mut())
                .zip(senders)
            {
                row.ended = senders.len() > 1 && sender.is_closed();
                if let Some(sample) = slot.take() {
                    row.sample = sample;
                }
            }
        }
    }

    pub(in crate::app::openrouter_assistance) fn running_group(&self) -> bool {
        self.running.as_ref().is_some_and(|run| run.rows.len() > 1)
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
            && let Collection::Collecting(senders) =
                std::mem::replace(&mut run.state, Collection::Keeping)
        {
            job.preview_timer = None;
            // A closed receiver means completion won the race. Always wait for
            // Ready instead of promoting the lossy preview into a result.
            for sender in senders {
                let _ = sender.send(());
            }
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
    fn parallel_checks_share_a_tick_but_retain_separate_latest_output_and_keep_signals() {
        let mut page = PageState::default();
        let (ticket, cancel) = page.begin("running", true);
        let (run, mut keep) = Running::new(
            ticket.clone(),
            &["vmstat".into(), "mpstat".into(), "pidstat".into()],
        );
        let latest = run.latest.clone();
        page.scratchpad.running = Some(run);
        assert!(page.scratchpad.running_group());
        // A completed sibling cannot prevent the remaining receivers from
        // seeing Keep. A stale tick must not make unseen samples eligible.
        drop(keep.remove(0));
        latest.lock().unwrap()[2] = Some(ReviewedProgress {
            stderr_bytes: 12,
            stderr_tail: "third check".into(),
            ..Default::default()
        });
        page.scratchpad.tick(&Arc::new(()));
        page.keep_check(&ticket);
        assert!(!page.scratchpad.keeping());
        page.scratchpad.tick(&ticket);
        latest.lock().unwrap()[1] = Some(ReviewedProgress {
            stdout_bytes: 7,
            stdout_tail: "second".into(),
            ..Default::default()
        });
        page.scratchpad.tick(&ticket);
        let run = page.scratchpad.running.as_ref().unwrap();
        assert!(!run.rows[0].has_output());
        assert_eq!(run.rows[1].sample.stdout_tail, "second");
        assert_eq!(run.rows[2].sample.stderr_tail, "third check");
        assert!(latest.lock().unwrap().iter().all(Option::is_none));
        page.keep_check(&ticket);
        page.stop_check(&ticket);
        assert!(page.scratchpad.keeping() && page.pending.is_some());
        assert!(!cancel.unwrap().load(Ordering::Acquire));
        for mut receiver in keep {
            receiver.try_recv().unwrap();
        }
        assert!(page.scratchpad.results.entries.is_empty() && page.attachment.is_none());
    }

    #[test]
    fn a_finished_silent_check_can_be_kept_while_another_channel_is_quiet() {
        let mut page = PageState::default();
        let (ticket, _) = page.begin("running", true);
        let (run, mut keep) = Running::new(ticket.clone(), &["true".into(), "sleep 3".into()]);
        page.scratchpad.running = Some(run);
        drop(keep.remove(0));
        page.scratchpad.tick(&Arc::new(()));
        page.keep_check(&ticket);
        assert!(!page.scratchpad.keeping());
        page.scratchpad.tick(&ticket);
        page.keep_check(&ticket);
        keep[0].try_recv().unwrap();
        assert!(page.scratchpad.keeping());
        page.finish(
            ticket,
            Ok(Outcome::Group(vec![
                Ok(Completed {
                    source: (1, 2),
                    command: "true".into(),
                    check: ReviewedCheck {
                        collected_unix_ms: 1_788_888_888_000,
                        elapsed_ms: 125,
                        stdout: String::new(),
                        stderr: String::new(),
                        stdout_truncated: false,
                        stderr_truncated: false,
                        partial: false,
                        exit_status: Some(0),
                    },
                }),
                Err("No SSH output to keep.".into()),
            ])),
        );
        let entries = &page.scratchpad.results.entries;
        assert_eq!(entries.len(), 1);
        assert!(entries[0].text.contains("exit 0") && entries[0].included);
    }

    #[test]
    fn discard_cancels_the_entire_group_and_ignores_late_updates() {
        let mut page = PageState::default();
        let (ticket, cancel) = page.begin("running", true);
        let (run, mut keep) = Running::new(ticket.clone(), &["vmstat".into(), "mpstat".into()]);
        let latest = run.latest.clone();
        page.scratchpad.running = Some(run);
        drop(keep.remove(0));
        page.stop_check(&Arc::new(()));
        assert!(!page.scratchpad.stopping());
        page.stop_check(&ticket);
        assert!(cancel.unwrap().load(Ordering::Acquire));
        assert!(page.scratchpad.running_group() && page.scratchpad.stopping());
        latest.lock().unwrap()[1] = Some(ReviewedProgress {
            stdout_bytes: 9,
            ..Default::default()
        });
        page.scratchpad.tick(&ticket);
        page.keep_check(&ticket);
        assert!(!page.scratchpad.running.as_ref().unwrap().rows[1].has_output());
        assert!(matches!(
            keep[0].try_recv(),
            Err(oneshot::error::TryRecvError::Closed)
        ));
        page.finish(ticket, Err("stopped".into()));
        assert!(!page.scratchpad.running_group() && !page.scratchpad.busy());
        assert!(page.scratchpad.results.entries.is_empty());
    }

    #[test]
    fn keep_requires_visible_output_and_the_matching_pending_check() {
        let mut page = PageState::default();
        let (ticket, cancel) = page.begin("running", true);
        let (run, mut keep) = Running::new(ticket.clone(), &["vmstat".into()]);
        let mut keep = keep.pop().unwrap();
        let latest = run.latest.clone();
        page.scratchpad.running = Some(run);
        page.keep_check(&ticket);
        latest.lock().unwrap()[0] = Some(ReviewedProgress {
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
                collected_unix_ms: 1_788_888_888_000,
                elapsed_ms: 125,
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
            let (mut run, _) = Running::new(ticket.clone(), &["vmstat".into()]);
            run.rows[0].sample.stdout_bytes = 8;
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
        let (run, _) = Running::new(ticket.clone(), &["uptime".into()]);
        let latest = run.latest.clone();
        page.scratchpad.running = Some(run);
        latest.lock().unwrap()[0] = Some(ReviewedProgress {
            stdout_bytes: 5,
            ..Default::default()
        });
        page.scratchpad.tick(&stale);
        page.stop_check(&stale);
        assert!(!page.scratchpad.stopping());
        assert_eq!(
            page.scratchpad.running.as_ref().unwrap().rows[0]
                .sample
                .stdout_bytes,
            0
        );
        page.scratchpad.tick(&ticket);
        assert_eq!(
            page.scratchpad.running.as_ref().unwrap().rows[0]
                .sample
                .stdout_bytes,
            5
        );
        assert!(page.pending.as_ref().unwrap().preview.is_none());
        page.stop_check(&ticket);
        assert!(cancel.unwrap().load(Ordering::Acquire));
        assert!(page.scratchpad.stopping() && page.pending.is_some());
        latest.lock().unwrap()[0] = Some(ReviewedProgress {
            stdout_bytes: 100,
            ..Default::default()
        });
        page.scratchpad.tick(&ticket);
        assert_eq!(
            page.scratchpad.running.as_ref().unwrap().rows[0]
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
                    collected_unix_ms: 1_788_888_888_000,
                    elapsed_ms: 125,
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
