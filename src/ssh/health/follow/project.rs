use super::*;
use crate::ssh::health::{
    COMPOSE_LOG_CONTAINERS, ComposeLogSource,
    log_snapshot::text::{label_container_line, leading_timestamp},
};
use chrono::{DateTime, Utc};
use std::collections::HashSet;

const PROJECT_POLL: Duration = Duration::from_millis(100);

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
        let (follow, canceled, output) = Output::channel();
        let rate = Arc::new(Mutex::new(Rate::new()));
        let sources: Vec<_> = sources
            .iter()
            .map(|source| {
                let target = Self {
                    link: self.link.clone(),
                    lease: self.lease.clone(),
                    generation: self.generation,
                };
                let stream = target.follow_with_rate(
                    "SSH Docker project logs",
                    source.follow_command(),
                    FollowMode::Text { combined: true },
                    Some(rate.clone()),
                );
                Source::new(source.name(), stream)
            })
            .collect();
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
    let mut first_publish = None;
    let mut initialized = false;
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
        batch.sort_by_key(|entry| (entry.timestamp.is_none(), entry.timestamp));
        for entry in batch.drain(..) {
            output.tail.push(entry.line, entry.shortened);
        }
        let ended = sources.iter().all(|source| source.stream.is_none());
        if !initialized {
            if !ended {
                if sources
                    .iter()
                    .any(|source| source.state == LogFollowState::Starting)
                {
                    continue;
                }
                // A channel can report exec success before publishing its first tail.
                let publish =
                    first_publish.get_or_insert_with(|| Instant::now() + PUBLISH_INTERVAL);
                if Instant::now() < *publish {
                    continue;
                }
            }
            output
                .tail
                .lines
                .make_contiguous()
                .sort_by_cached_key(|line| {
                    let timestamp = leading_timestamp(line.as_bytes());
                    (timestamp.is_none(), timestamp)
                });
            initialized = true;
            changed = true;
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
