use super::*;
use crate::ssh::health::{
    COMPOSE_LOG_CONTAINERS, ComposeLogSource, log_snapshot::text::label_container_line,
};
use chrono::{DateTime, Utc};
use std::collections::{BTreeMap, HashSet};

const PROJECT_POLL: Duration = Duration::from_millis(100);
const STARTUP_DATA_WAIT: Duration = Duration::from_millis(600);

impl Target {
    pub fn follow_compose_logs(self, sources: &[ComposeLogSource]) -> Result<LogFollow> {
        ensure!(
            (1..=COMPOSE_LOG_CONTAINERS).contains(&sources.len()),
            "Select between 1 and {COMPOSE_LOG_CONTAINERS} project containers"
        );
        let ids: HashSet<_> = sources.iter().map(|source| &source.id).collect();
        ensure!(
            ids.len() == sources.len(),
            "Duplicate project log source ID"
        );
        let (mut follow, canceled, output) = Output::channel();
        // One lease change covers every surviving container, even when some
        // sources have already ended or are still opening their channels.
        let owner = owner::Owner::new(self.link.transport_id(), self.lease.clone());
        let rate = Arc::new(Mutex::new(Rate::new()));
        let sources: Vec<_> = sources
            .iter()
            .map(|source| {
                let target = Self {
                    link: self.link.clone(),
                    lease: self.lease.clone(),
                    generation: self.generation,
                };
                let stream = target.follow_stream(
                    "SSH Docker project logs",
                    source.follow_command(),
                    FollowMode::Text { combined: true },
                    Some((&owner, rate.clone())),
                );
                Source::new(source.name(), stream)
            })
            .collect();
        follow.owner = Some(owner);
        crate::ssh::NETWORK.spawn(follow_project(sources, canceled, output));
        Ok(follow)
    }
}

struct Source {
    name: String,
    stream: Option<LogFollow>,
    state: LogFollowState,
    seen: usize,
    timestamp: Option<DateTime<Utc>>,
}

struct Entry {
    timestamp: Option<DateTime<Utc>>,
    line: Arc<str>,
    shortened: bool,
}

type EntryOrder = (bool, Option<DateTime<Utc>>);
type StartupKey = (EntryOrder, usize);

impl Entry {
    fn order(&self) -> EntryOrder {
        (self.timestamp.is_none(), self.timestamp)
    }
}

#[derive(Default)]
struct StartupBacklog {
    lines: BTreeMap<StartupKey, Arc<str>>,
    last_dropped: Option<StartupKey>,
    dropped: usize,
    bytes: usize,
    shortened: bool,
}

impl StartupBacklog {
    fn push(&mut self, entry: Entry) {
        let arrival = self.dropped + self.lines.len();
        let key = (entry.order(), arrival);
        self.shortened |= entry.shortened;
        // A late row cannot refill spare bytes before an already omitted row.
        if self.last_dropped.is_some_and(|previous| key <= previous) {
            self.dropped += 1;
            return;
        }
        self.bytes += entry.line.len() + 1;
        self.lines.insert(key, entry.line);
        while self.lines.len() > MAX_LINES || self.bytes > MAX_TEXT {
            let (key, removed) = self
                .lines
                .pop_first()
                .expect("backlog contains the appended line");
            self.last_dropped = Some(key);
            self.bytes -= removed.len() + 1;
            self.dropped += 1;
        }
    }

    fn into_tail(self) -> Tail {
        Tail {
            observer: None,
            lines: self.lines.into_values().collect(),
            first: self.dropped,
            bytes: self.bytes,
            shortened: self.shortened,
        }
    }
}

impl Source {
    fn new(name: &str, stream: LogFollow) -> Self {
        Self {
            name: name.to_owned(),
            stream: Some(stream),
            state: LogFollowState::Starting,
            seen: 0,
            timestamp: None,
        }
    }

    fn poll(&mut self, batch: &mut Vec<Entry>) -> bool {
        let Some(update) = self.stream.as_mut().and_then(LogFollow::poll) else {
            return false;
        };
        if let Some(snapshot) = update.snapshot {
            self.append(&snapshot, batch);
        }
        let changed = self.state != update.state;
        self.state = update.state;
        if matches!(
            self.state,
            LogFollowState::Ended | LogFollowState::Failed(_)
        ) {
            self.stream = None;
        }
        changed
    }

    fn append(&mut self, snapshot: &LogFollowSnapshot, batch: &mut Vec<Entry>) {
        if self.seen < snapshot.first {
            batch.push(Entry {
                timestamp: self.timestamp,
                line: format!(
                    "[{}] … {} earlier lines omitted while following …",
                    self.name,
                    snapshot.first - self.seen
                )
                .into(),
                shortened: true,
            });
        }
        for line in snapshot
            .lines
            .iter()
            .skip(self.seen.saturating_sub(snapshot.first))
        {
            let (instant, labeled) = label_container_line(&self.name, line);
            self.timestamp = instant.or(self.timestamp);
            batch.push(Entry {
                timestamp: self.timestamp,
                line: labeled.into(),
                shortened: snapshot.shortened,
            });
        }
        self.seen = snapshot.first + snapshot.lines.len();
    }
}

async fn follow_project(
    mut sources: Vec<Source>,
    mut cancel: oneshot::Receiver<()>,
    mut output: Output,
) {
    let mut tick = tokio::time::interval(PROJECT_POLL);
    tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut ready_since = None;
    let mut last_startup_batch = None;
    let mut startup = Some(StartupBacklog::default());
    let mut previous = LogFollowState::Starting;
    let mut batch = Vec::new();
    loop {
        tokio::select! {
            biased;
            _ = &mut cancel => return,
            _ = tick.tick() => {},
        }
        let mut changed = false;
        for source in &mut sources {
            changed |= source.poll(&mut batch);
        }
        let ended = sources.iter().all(|source| source.stream.is_none());
        if let Some(backlog) = &mut startup {
            if !batch.is_empty() {
                last_startup_batch = Some(Instant::now());
            }
            for entry in batch.drain(..) {
                backlog.push(entry);
            }
            if !ended {
                if sources
                    .iter()
                    .any(|source| source.state == LogFollowState::Starting)
                {
                    continue;
                }
                // Exec success can precede the first tail. A tail split over
                // SSH packets can also straddle two source publications.
                // Give the next publish time to reach a project poll before
                // permanently switching from timestamp order to append order.
                let elapsed = ready_since.get_or_insert_with(Instant::now).elapsed();
                let awaiting_lines = sources
                    .iter()
                    .any(|source| source.stream.is_some() && source.seen == 0);
                let settling = last_startup_batch
                    .is_some_and(|last| last.elapsed() < PUBLISH_INTERVAL + PROJECT_POLL);
                if elapsed < STARTUP_DATA_WAIT
                    && (elapsed < PUBLISH_INTERVAL || awaiting_lines || settling)
                {
                    continue;
                }
            }
            // The merged startup history predates the live stream. Watch
            // subsequent entries, retaining the outer channel's observer.
            let observer = output.tail.observer.take();
            output.tail = std::mem::take(backlog).into_tail();
            output.tail.observer = observer;
            startup = None;
            changed = true;
        } else {
            batch.sort_by_key(Entry::order);
            for entry in batch.drain(..) {
                output.tail.push(entry.line, entry.shortened);
            }
        }
        let state = if !ended {
            LogFollowState::Following
        } else if sources
            .iter()
            .any(|source| source.state == LogFollowState::Ended)
        {
            LogFollowState::Ended
        } else {
            LogFollowState::Failed("Live follow ended with container errors".into())
        };
        let report = changed.then(|| sources.iter().map(|source| source.state.clone()).collect());
        output.publish_sources((state != previous).then(|| state.clone()), report);
        previous = state;
        if ended {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn startup_merges_split_backlogs_before_switching_to_live_order() {
        let (older, _, mut older_output) = Output::channel();
        let (newer, _, mut newer_output) = Output::channel();
        newer_output
            .tail
            .push("2026-07-01T00:00:03Z newest".into(), false);
        newer_output.publish(Some(LogFollowState::Ended));
        older_output
            .tail
            .push("2026-07-01T00:00:01Z first".into(), false);
        older_output.publish(Some(LogFollowState::Following));
        let (mut follow, cancel, output) = Output::channel();
        let start = Instant::now();
        let worker = tokio::spawn(follow_project(
            vec![Source::new("newer", newer), Source::new("older", older)],
            cancel,
            output,
        ));
        // The first packet was visible at the first poll. A second source
        // publication can land just after the next 200 ms boundary.
        tokio::time::sleep(PUBLISH_INTERVAL + PROJECT_POLL / 2).await;
        assert!(follow.poll().is_none(), "published a partial startup tail");
        older_output
            .tail
            .push("2026-07-01T00:00:02Z second".into(), false);
        older_output.publish(None);
        follow.updates.changed().await.unwrap();
        let startup = follow.updates.borrow().snapshot.clone().unwrap();
        assert_eq!(
            startup.lines.iter().map(AsRef::as_ref).collect::<Vec<_>>(),
            [
                "2026-07-01T00:00:01Z [older] first",
                "2026-07-01T00:00:02Z [older] second",
                "2026-07-01T00:00:03Z [newer] newest",
            ]
        );
        assert!(start.elapsed() <= STARTUP_DATA_WAIT + PROJECT_POLL);
        drop(follow);
        worker.await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn a_busy_tail_cannot_keep_extending_the_startup_deadline() {
        let (stream, _, mut source) = Output::channel();
        source.publish(Some(LogFollowState::Following));
        let (mut follow, cancel, output) = Output::channel();
        let worker = tokio::spawn(follow_project(
            vec![Source::new("busy", stream)],
            cancel,
            output,
        ));
        let start = Instant::now();
        loop {
            source.tail.push("busy".into(), false);
            source.publish(None);
            tokio::time::sleep(PROJECT_POLL / 2).await;
            assert!(start.elapsed() <= STARTUP_DATA_WAIT + PROJECT_POLL);
            if let Some(update) = follow.poll() {
                assert!(start.elapsed() >= STARTUP_DATA_WAIT);
                assert_eq!(update.state, LogFollowState::Following);
                assert!(update.snapshot.is_some());
                break;
            }
        }
        drop(follow);
        worker.await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn startup_gives_quiet_channels_time_to_contribute_without_waiting_indefinitely() {
        for delay in [
            Some(PROJECT_POLL),
            Some(PUBLISH_INTERVAL + PROJECT_POLL),
            None,
        ] {
            let (newer, _, mut newer_output) = Output::channel();
            let (older, _, mut older_output) = Output::channel();
            newer_output
                .tail
                .push("2026-07-01T00:00:01Z newer".into(), false);
            newer_output.publish(Some(LogFollowState::Following));
            older_output.publish(Some(LogFollowState::Following));

            let (mut follow, cancel, output) = Output::channel();
            let start = Instant::now();
            let worker = tokio::spawn(follow_project(
                vec![Source::new("newer", newer), Source::new("older", older)],
                cancel,
                output,
            ));
            tokio::time::sleep(delay.unwrap_or(PUBLISH_INTERVAL + PROJECT_POLL)).await;
            assert!(
                follow.poll().is_none(),
                "exec success is not an initial backlog"
            );

            if delay.is_some() {
                older_output
                    .tail
                    .push("2026-07-01T00:00:00Z older".into(), false);
                older_output.publish(None);
            }
            follow.updates.changed().await.unwrap();
            let update = follow.updates.borrow().clone();
            assert_eq!(update.state, LogFollowState::Following);
            let snapshot = update.snapshot.unwrap();
            assert!(start.elapsed() <= STARTUP_DATA_WAIT + PROJECT_POLL);
            if let Some(delay) = delay {
                if delay == PROJECT_POLL {
                    assert!(start.elapsed() < STARTUP_DATA_WAIT);
                }
                assert_eq!(
                    snapshot.lines.iter().map(AsRef::as_ref).collect::<Vec<_>>(),
                    [
                        "2026-07-01T00:00:00Z [older] older",
                        "2026-07-01T00:00:01Z [newer] newer"
                    ]
                );
            } else {
                assert!(start.elapsed() >= STARTUP_DATA_WAIT);
                assert_eq!(snapshot.lines.len(), 1);
            }
            drop(follow);
            worker.await.unwrap();
        }
    }

    #[test]
    fn startup_line_limit_evicts_by_timestamp_and_keeps_equal_times_stable() {
        let mut backlog = StartupBacklog::default();
        let newer = DateTime::from_timestamp(12, 0);
        let older = DateTime::from_timestamp(10, 0);
        for index in 0..MAX_LINES {
            backlog.push(Entry {
                timestamp: newer,
                line: format!("newer {index}").into(),
                shortened: false,
            });
        }
        for _ in 0..MAX_LINES {
            backlog.push(Entry {
                timestamp: older,
                line: "older".into(),
                shortened: true,
            });
        }
        let tail = backlog.into_tail();
        assert_eq!(tail.first, MAX_LINES);
        assert_eq!(tail.count(), 2 * MAX_LINES);
        assert!(tail.shortened);
        for (index, actual) in tail.lines.iter().enumerate() {
            assert_eq!(actual.as_ref(), format!("newer {index}"));
        }
    }

    #[test]
    fn startup_byte_limit_never_refills_space_before_an_omitted_entry() {
        let mut backlog = StartupBacklog::default();
        let entry = |seconds, line: Arc<str>| Entry {
            timestamp: DateTime::from_timestamp(seconds, 0),
            line,
            shortened: false,
        };
        backlog.push(entry(10, "x".repeat(MAX_TEXT - 1).into()));
        backlog.push(entry(12, "newest".into()));
        backlog.push(entry(9, "older arrival".into()));
        backlog.push(entry(11, "late but recent".into()));
        let tail = backlog.into_tail();
        assert_eq!(tail.first, 2);
        assert_eq!(tail.count(), 4);
        assert_eq!(tail.bytes, "late but recent\nnewest\n".len());
        assert_eq!(
            tail.lines.iter().map(AsRef::as_ref).collect::<Vec<_>>(),
            ["late but recent", "newest"]
        );
    }

    #[test]
    fn startup_orders_continuations_with_their_container_timestamp() {
        let (follow, _, _) = Output::channel();
        let mut source = Source::new("web", follow);
        let mut batch = Vec::new();
        source.append(
            &LogFollowSnapshot {
                first: 0,
                lines: [
                    "2026-07-01T00:00:00Z first".into(),
                    "continuation".into(),
                    "2026-07-01T00:00:01Z second".into(),
                ]
                .into(),
                shortened: false,
            },
            &mut batch,
        );
        let mut backlog = StartupBacklog::default();
        for entry in batch {
            backlog.push(entry);
        }
        let tail = backlog.into_tail();
        assert_eq!(
            tail.lines.iter().map(AsRef::as_ref).collect::<Vec<_>>(),
            [
                "2026-07-01T00:00:00Z [web] first",
                "[web] continuation",
                "2026-07-01T00:00:01Z [web] second",
            ]
        );
    }

    #[test]
    fn consumes_only_new_retained_lines_and_marks_an_unseen_gap() {
        let (follow, _, _) = Output::channel();
        let mut source = Source::new("web", follow);
        let mut batch = Vec::new();
        source.append(
            &LogFollowSnapshot {
                first: 0,
                lines: ["2026-07-01T00:00:00Z first".into()].into(),
                shortened: false,
            },
            &mut batch,
        );
        source.append(
            &LogFollowSnapshot {
                first: 0,
                lines: ["2026-07-01T00:00:00Z first".into(), "continuation".into()].into(),
                shortened: false,
            },
            &mut batch,
        );
        source.append(
            &LogFollowSnapshot {
                first: 4,
                lines: ["2026-07-01T00:00:01Z next".into()].into(),
                shortened: false,
            },
            &mut batch,
        );
        assert_eq!(batch.len(), 4);
        assert_eq!(&*batch[0].line, "2026-07-01T00:00:00Z [web] first");
        assert_eq!(&*batch[1].line, "[web] continuation");
        assert_eq!(batch[0].timestamp, batch[1].timestamp);
        assert!(batch[2].shortened && batch[2].line.contains("2 earlier lines omitted"));
        assert_eq!(&*batch[3].line, "2026-07-01T00:00:01Z [web] next");
    }
}
