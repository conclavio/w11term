//! Freeze one bounded tail at ingestion. The viewer polls at 5 Hz and can
//! miss an entire window of short lines between two paints.
use super::super::log_snapshot::text::{Query, TimestampFormat};
use super::super::{ComposeActivityScope, DockerActivityFilter, DockerEvent};
use super::{FollowMode, LogFollow, LogFollowSnapshot, Output, Tail, Target};
use anyhow::{Context, Result, bail};
use std::sync::{Arc, OnceLock};
use tokio::sync::Notify;

enum Matcher {
    Text(regex::Regex, TimestampFormat),
    Activity(DockerActivityFilter, Option<ComposeActivityScope>),
}

impl Matcher {
    fn offset(&self, line: &str) -> Option<usize> {
        match self {
            Self::Text(pattern, timestamps) => pattern
                .find(&timestamps.for_line(line))
                .map(|hit| hit.start()),
            Self::Activity(filter, scope) => {
                let event = DockerEvent::from_scoped_activity_line(line, scope.as_ref()).ok()??;
                filter.matches(&event).then_some(0)
            }
        }
    }
}

pub(super) struct Rule {
    matcher: Matcher,
    hit: OnceLock<(LogFollowSnapshot, usize)>,
    ready: Notify,
}

impl Rule {
    pub(super) fn observe(&self, tail: &Tail) {
        if self.hit.get().is_none()
            && let Some(line) = tail.lines.back()
            && let Some(offset) = self.matcher.offset(line)
        {
            let _ = self.hit.set((tail.snapshot(), offset));
            self.ready.notify_one();
        }
    }
}

impl LogFollow {
    /// Match future complete entries in the same timestamp format as Find.
    pub fn pause_on_match(
        &mut self,
        query: &Query,
        timestamps: TimestampFormat,
    ) -> anyhow::Result<()> {
        let pattern = query.compile()?;
        self.arm(Matcher::Text(pattern, timestamps));
        Ok(())
    }

    /// Keep the first complete event accepted by the same local filter and
    /// Compose scope as the activity list, even if the next batch evicts it.
    pub fn pause_on_activity(
        &mut self,
        filter: DockerActivityFilter,
        scope: Option<ComposeActivityScope>,
    ) {
        self.arm(Matcher::Activity(filter, scope));
    }

    fn arm(&mut self, matcher: Matcher) {
        self.pause.send_replace(Some(Arc::new(Rule {
            matcher,
            hit: OnceLock::new(),
            ready: Notify::new(),
        })));
    }

    pub fn pause_armed(&self) -> bool {
        self.pause.borrow().is_some()
    }

    pub fn cancel_pause(&mut self) {
        self.pause.send_replace(None);
    }

    /// The last retained row is the matching line. The offset is measured
    /// in UTF-8 bytes of the displayed line, just like the log search hits.
    pub fn take_pause(&mut self) -> Option<(LogFollowSnapshot, usize)> {
        let hit = self.pause.borrow().as_ref()?.hit.get()?.clone();
        self.cancel_pause();
        Some(hit)
    }
}

impl Target {
    pub(crate) async fn wait_for_new_log_entry(
        self,
        command: String,
        docker: bool,
        pattern: regex::Regex,
        timestamps: TimestampFormat,
        timeout: std::time::Duration,
    ) -> Result<(LogFollowSnapshot, usize)> {
        self.wait_for_match(
            command,
            FollowMode::NewEntries { docker },
            Matcher::Text(pattern, timestamps),
            timeout,
        )
        .await
    }

    pub(crate) async fn wait_for_new_docker_event(
        self,
        filter: DockerActivityFilter,
        timeout: std::time::Duration,
    ) -> Result<DockerEvent> {
        let (capture, _) = self
            .wait_for_match(
                super::super::docker::new_events_command(),
                FollowMode::DockerEvents,
                Matcher::Activity(filter, None),
                timeout,
            )
            .await?;
        DockerEvent::from_activity_line(capture.lines.last().context("Missing Docker event")?)
    }

    async fn wait_for_match(
        self,
        command: String,
        mode: FollowMode,
        matcher: Matcher,
        timeout: std::time::Duration,
    ) -> Result<(LogFollowSnapshot, usize)> {
        let (source, operation) = match &matcher {
            Matcher::Text(..) => ("SSH log", "SSH log wait"),
            Matcher::Activity(..) => ("Docker event", "Docker event wait"),
        };
        let (mut follow, cancel, mut output) = Output::channel();
        // Arm before opening the channel so the first packet is eligible.
        // Dropping the request cancels run_follow even if the CLI disconnects.
        follow.arm(matcher);
        let rule = follow.pause.borrow().clone().expect("just armed");
        let worker = crate::ssh::NETWORK.spawn(async move {
            self.run_follow(
                operation,
                command,
                mode,
                super::owner::Control::new(cancel),
                &mut output,
                None,
            )
            .await
        });
        let finished = tokio::select! {
            biased;
            _ = rule.ready.notified() => None,
            result = worker => Some(result.with_context(|| format!("The {source} wait worker stopped"))?),
            _ = tokio::time::sleep(timeout) => bail!("Timed out waiting for a new matching {source} entry"),
        };
        if let Some(hit) = follow.take_pause() {
            return Ok(hit);
        }
        if let Some(result) = finished {
            result?;
        }
        bail!("{source} stream ended before a new matching entry arrived")
    }
}

#[cfg(test)]
mod tests {
    use super::super::{LineBuffer, MAX_LINE, MAX_LINES, Output};
    use super::*;

    fn query() -> Query {
        Query {
            text: r"warn\s+雪\d+$".into(),
            regex: true,
            match_case: true,
            whole_word: false,
        }
    }

    #[test]
    fn activity_stops_on_first_complete_new_scoped_event_before_a_burst_evicts_it() {
        let (mut stream, _cancel, mut output) = Output::channel();
        let mut buffer = LineBuffer {
            json_lines: true,
            ..Default::default()
        };
        let event = |name: &str, service: &str, code: &str| {
            format!(
                "{}\n",
                serde_json::json!({
                    "kind":"container", "name":name, "id":"abcd", "action":"die",
                    "compose_project":"ops", "compose_service":service, "exit_code":code,
                    "time":1782864310, "time_nano":1782864310000000000i64
                })
            )
        };
        buffer.input(event("old", "web", "137").as_bytes(), &mut output.tail);
        let scope = ComposeActivityScope::new("ops", Some("web")).unwrap();
        stream.pause_on_activity(
            DockerActivityFilter::new("action:die exit:137"),
            Some(scope),
        );
        buffer.input(b"bad record\n", &mut output.tail);
        buffer.input(event("other", "db", "137").as_bytes(), &mut output.tail);
        buffer.input(event("137", "web", "0").as_bytes(), &mut output.tail);
        let hit = event("first", "web", "137");
        buffer.input(hit.trim_end().as_bytes(), &mut output.tail);
        assert!(stream.take_pause().is_none());
        buffer.input(b"\n", &mut output.tail);
        buffer.input(event("second", "web", "137").as_bytes(), &mut output.tail);
        for _ in 0..=MAX_LINES {
            output.tail.push("after".into(), false);
        }
        output.publish(None);
        let (capture, _) = stream.take_pause().unwrap();
        assert_eq!(&**capture.lines.last().unwrap(), hit.trim_end());
        assert!(stream.poll().unwrap().snapshot.unwrap().first > 4);
        assert!(!stream.pause_armed());
        assert!(stream.take_pause().is_none());
    }

    #[test]
    fn first_match_survives_a_burst_before_publication_and_ignores_existing_rows() {
        let (mut stream, _cancel, mut output) = Output::channel();
        let mut bytes = LineBuffer::default();
        bytes.input("warn 雪0\n".as_bytes(), &mut output.tail);
        stream
            .pause_on_match(&query(), TimestampFormat::Server)
            .unwrap();
        bytes.input("WARN 雪2\nbefore warn ".as_bytes(), &mut output.tail);
        bytes.input(&[0xe9, 0x9b], &mut output.tail);
        assert!(stream.take_pause().is_none());
        bytes.input(b"\xaa3\r\n", &mut output.tail);
        bytes.input("warn 雪4\n".as_bytes(), &mut output.tail);
        for _ in 0..=MAX_LINES {
            output.tail.push("after".into(), false);
        }
        output.publish(None);
        let (capture, byte) = stream.take_pause().unwrap();
        assert_eq!(capture.first, 0);
        assert_eq!(capture.lines.len(), 3);
        assert_eq!(&capture.lines[2][byte..], "warn 雪3");
        assert!(!stream.pause_armed());
        assert!(stream.take_pause().is_none());
        assert!(stream.poll().unwrap().snapshot.unwrap().first > 3);
    }

    #[test]
    fn cancelled_or_replaced_rules_cannot_deliver_and_shortened_lines_are_skipped() {
        let (mut stream, _cancel, mut output) = Output::channel();
        let invalid = Query {
            text: "[".into(),
            ..query()
        };
        assert!(
            stream
                .pause_on_match(&invalid, TimestampFormat::Server)
                .is_err()
        );
        assert!(!stream.pause_armed());
        let literal = Query {
            text: "[ok]".into(),
            ..Query::default()
        };
        stream
            .pause_on_match(&literal, TimestampFormat::Server)
            .unwrap();
        output.tail.push("[ok]".into(), false);
        stream.cancel_pause();
        assert!(stream.take_pause().is_none());
        stream
            .pause_on_match(&literal, TimestampFormat::Server)
            .unwrap();
        let mut buffer = LineBuffer::default();
        buffer.input(
            format!("[ok]{}\n", "x".repeat(MAX_LINE)).as_bytes(),
            &mut output.tail,
        );
        assert!(stream.take_pause().is_none());
        output.tail.push("x [OK]".into(), false);
        assert_eq!(stream.take_pause().unwrap().1, 2);
    }

    #[test]
    fn whole_word_pause_waits_for_a_complete_standalone_value() {
        let (mut stream, _cancel, mut output) = Output::channel();
        let mut buffer = LineBuffer::default();
        let query = Query {
            text: "status=5".into(),
            whole_word: true,
            ..Query::default()
        };
        stream
            .pause_on_match(&query, TimestampFormat::Server)
            .unwrap();
        buffer.input(b"status=5", &mut output.tail);
        assert!(stream.take_pause().is_none());
        buffer.input(b"02\nold_status=5\n", &mut output.tail);
        assert!(stream.take_pause().is_none());
        buffer.input(b"new STATUS=5, done\n", &mut output.tail);
        let (capture, byte) = stream.take_pause().unwrap();
        assert_eq!(byte, 4);
        assert_eq!(&**capture.lines.last().unwrap(), "new STATUS=5, done");
    }

    #[test]
    fn matching_uses_the_timestamp_shown_by_the_windows_viewer() {
        let line = "2026-04-01T01:02:03+0000 ok";
        let query = Query {
            text: TimestampFormat::Windows.for_line(line).into_owned(),
            ..Query::default()
        };
        let (mut stream, _cancel, mut output) = Output::channel();
        stream
            .pause_on_match(&query, TimestampFormat::Windows)
            .unwrap();
        output.tail.push(line.into(), false);
        assert_eq!(stream.take_pause().unwrap().1, 0);
    }
}
