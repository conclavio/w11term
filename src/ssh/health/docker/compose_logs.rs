use super::{ContainerId, LogRange, Target, triage};
use crate::ssh::{
    ConnectionShare, NETWORK,
    health::{
        RecentLogSnapshot,
        log_snapshot::text::label_container_line,
        snapshot_tail::{Tail, WIRE_BYTES},
    },
};
use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, Utc};
use std::{collections::HashSet, fmt::Write, time::Duration};
use tokio::{sync::oneshot, task::JoinSet, time::Instant};

pub const COMPOSE_LOG_CONTAINERS: usize = 16;
pub const COMPOSE_LOG_LINES: usize = 100;
const PARALLEL: usize = 3;
const MAX_BYTES_PER_CONTAINER: usize = 128 * 1024;
const PER_CONTAINER_DEADLINE: Duration = Duration::from_secs(6);
const DEADLINE: Duration = Duration::from_secs(20);

#[derive(Clone)]
pub struct ComposeLogSource {
    pub id: ContainerId,
    name: String,
}

impl ComposeLogSource {
    pub fn new(id: ContainerId, name: &str) -> Self {
        let first = name.split(',').next().unwrap_or_default();
        let label = if (1..=255).contains(&first.len())
            && first
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-'))
        {
            first
        } else {
            id.full()
        };
        Self {
            name: label.to_owned(),
            id,
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    fn command(&self, range: Option<LogRange>) -> String {
        // Docker tails before applying the time bound. Bound a historical read by
        // its time and byte budget, then limit the displayed lines on the client.
        let options = range.map_or_else(
            || format!("--tail={COMPOSE_LOG_LINES}"),
            LogRange::docker_options,
        );
        self.guarded_command(&options)
    }

    pub(in crate::ssh::health) fn follow_command(&self) -> String {
        self.guarded_command(&format!("--tail={COMPOSE_LOG_LINES} --follow"))
    }

    fn guarded_command(&self, options: &str) -> String {
        let id = self.id.full();
        format!(
            "actual=$(LC_ALL=C docker container inspect --format '{{{{.Id}}}}' -- {id}) || exit $?\n\
             if [ \"$actual\" != '{id}' ]; then\n\
             printf '%s\\n' 'Docker no longer reports the selected container ID' >&2\n\
             exit 1\n\
             fi\n\
             exec env LC_ALL=C docker container logs --timestamps {options} -- {id}"
        )
    }
}

pub struct ComposeLogFailure {
    pub id: ContainerId,
    pub diagnostic: String,
}

pub struct ComposeLogSnapshot {
    pub text: String,
    pub failures: Vec<ComposeLogFailure>,
    pub shortened: bool,
}

impl Target {
    pub fn compose_logs_blocking(
        self,
        sources: &[ComposeLogSource],
        range: Option<LogRange>,
        mut cancel: oneshot::Receiver<()>,
    ) -> Result<ComposeLogSnapshot> {
        ensure!(
            (1..=COMPOSE_LOG_CONTAINERS).contains(&sources.len()),
            "Select between 1 and {COMPOSE_LOG_CONTAINERS} project containers"
        );
        let ids: HashSet<_> = sources.iter().map(|source| &source.id).collect();
        ensure!(
            ids.len() == sources.len(),
            "Duplicate project log source ID"
        );
        NETWORK.block_on(async {
            let mut lease = self.lease.clone();
            tokio::select! {
                biased;
                _ = &mut cancel => bail!("SSH Compose logs were canceled"),
                _ = lease.changed() => bail!("The selected SSH connection closed or changed"),
                result = self.compose_logs(sources, range) => result,
            }
        })
    }

    async fn compose_logs(
        &self,
        sources: &[ComposeLogSource],
        range: Option<LogRange>,
    ) -> Result<ComposeLogSnapshot> {
        let deadline = Instant::now() + DEADLINE;
        let _permit = tokio::time::timeout_at(deadline, self.link.lock_health())
            .await
            .context("Waiting for the SSH Health channel timed out")?;
        let mut jobs = JoinSet::new();
        let mut inputs = sources.iter().cloned().enumerate();
        let start = |jobs: &mut JoinSet<_>, (index, source)| {
            let link = self.link.clone();
            jobs.spawn(async move {
                let result = read_source(&link, &source, range, deadline).await;
                (index, result)
            });
        };
        for input in inputs.by_ref().take(PARALLEL) {
            start(&mut jobs, input);
        }
        let mut batch = Timeline::default();
        while let Some(result) = jobs.join_next().await {
            let (index, result) = result.context("Reading a project container's logs failed")?;
            match result {
                Ok((output, prior_timestamp)) => {
                    batch.add(index, &sources[index], output, prior_timestamp);
                }
                Err(error) => batch.failed.push((
                    index,
                    ComposeLogFailure {
                        id: sources[index].id.clone(),
                        diagnostic: format!("{error:#}").chars().take(512).collect(),
                    },
                )),
            }
            if let Some(input) = inputs.next() {
                start(&mut jobs, input);
            }
        }
        batch.finish(sources)
    }
}

async fn read_source(
    link: &ConnectionShare,
    source: &ComposeLogSource,
    range: Option<LogRange>,
    deadline: Instant,
) -> Result<(RecentLogSnapshot, Option<DateTime<Utc>>)> {
    let now = Instant::now();
    ensure!(now < deadline, "The project log request timed out");
    let mut tail = Tail::new(MAX_BYTES_PER_CONTAINER, Some(COMPOSE_LOG_LINES), true);
    tokio::time::timeout_at(
        deadline.min(now + PER_CONTAINER_DEADLINE),
        triage::read_diagnostic_streams(
            link,
            "SSH Docker project logs",
            source.command(range),
            WIRE_BYTES,
            &mut tail,
            None,
            true,
        ),
    )
    .await
    .context("Reading this container's logs timed out")??;
    Ok(tail.finish_docker())
}

type SortKey = (bool, Option<DateTime<Utc>>, usize, usize);

#[derive(Default)]
struct Timeline {
    entries: Vec<(SortKey, String)>,
    failed: Vec<(usize, ComposeLogFailure)>,
    shortened: bool,
}

impl Timeline {
    fn add(
        &mut self,
        source_index: usize,
        source: &ComposeLogSource,
        output: RecentLogSnapshot,
        mut last_time: Option<DateTime<Utc>>,
    ) {
        self.shortened |= output.dropped != 0 || output.shortened;
        for (sequence, line) in output.text.lines().enumerate() {
            let (instant, text) = label_container_line(source.name(), line);
            if let Some(instant) = instant {
                last_time = Some(instant);
            }
            let order = (
                last_time.is_none(),
                last_time,
                source_index,
                output.dropped + sequence,
            );
            self.entries.push((order, text));
        }
    }

    fn finish(mut self, sources: &[ComposeLogSource]) -> Result<ComposeLogSnapshot> {
        self.failed.sort_unstable_by_key(|(index, _)| *index);
        if self.failed.len() == sources.len()
            && let Some((index, failure)) = self.failed.first()
        {
            bail!(
                "Could not read logs from any of the {} project containers. {} · {}",
                sources.len(),
                sources[*index].name,
                failure.diagnostic
            );
        }
        self.entries.sort_unstable_by_key(|(order, _)| *order);
        self.shortened |= !self.failed.is_empty();
        let mut text = String::new();
        for (_, entry) in self.entries {
            let _ = writeln!(text, "{entry}");
        }
        Ok(ComposeLogSnapshot {
            text,
            failures: self
                .failed
                .into_iter()
                .map(|(_, failure)| failure)
                .collect(),
            shortened: self.shortened,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merges_distinct_sources_by_instant_and_keeps_the_exact_ids() -> Result<()> {
        let api = ComposeLogSource::new(ContainerId::parse("a".repeat(64))?, "api");
        let worker = ComposeLogSource::new(ContainerId::parse("b".repeat(64))?, "worker");
        let expected = format!(" -- {}", api.id.full());
        let range = LogRange::new(
            DateTime::from_timestamp(1_782_864_000, 0).unwrap(),
            DateTime::from_timestamp(1_782_864_010, 0).unwrap(),
        )?;
        let command = api.command(Some(range));
        assert_eq!(command.matches(&expected).count(), 2);
        assert!(command.contains("--timestamps --since="));
        assert!(!command.contains("--tail"));
        assert!(api.command(None).contains("--timestamps --tail=100 -- "));
        let mut timeline = Timeline::default();
        for (index, source, text) in [
            (1, &worker, "2026-07-01T00:00:00.123456788-07:00 begin\n"),
            (
                0,
                &api,
                "2026-07-01T07:00:00.123456789Z next\n  continuation\n",
            ),
            (1, &worker, "warning without a timestamp\n"),
        ] {
            timeline.add(
                index,
                source,
                RecentLogSnapshot {
                    text: text.into(),
                    dropped: 0,
                    shortened: false,
                },
                None,
            );
        }
        let snapshot = timeline.finish(&[api, worker])?;
        assert_eq!(
            snapshot.text.lines().collect::<Vec<_>>(),
            [
                "2026-07-01T00:00:00.123456788-07:00 [worker] begin",
                "2026-07-01T07:00:00.123456789Z [api] next",
                "[api]   continuation",
                "[worker] warning without a timestamp",
            ]
        );
        assert!(!snapshot.shortened);
        Ok(())
    }
}
