use super::{
    Target,
    processes::{cpu_denominator, cpu_tenths},
    triage,
};
use anyhow::{Context, Result, ensure};
use std::{
    cmp::Reverse,
    collections::BTreeMap,
    num::{NonZeroU32, NonZeroU64},
    time::Duration,
};
use tokio::sync::oneshot;

const PROBE: &str = concat!(
    "# w11term-health-process-threads-v1\n",
    include_str!("../health-process-identity.sh"),
    include_str!("../health-scan-frames.sh"),
    include_str!("../health-process-threads.sh"),
);
pub const LIMIT: usize = 256;
const MAX_OUTPUT: usize = 2 * LIMIT * 160 + 256;

pub struct ThreadSnapshot {
    pub interval: Duration,
    pub partial: bool,
    pub threads: Vec<ThreadReading>,
}

pub struct ThreadReading {
    pub tid: NonZeroU32,
    /// Linux task start ticks. A recycled TID starts a different history.
    pub started: u64,
    pub name: String,
    pub cpu_tenths_percent: Option<u64>,
    pub last_cpu: Option<u32>,
    pub state: char,
}

struct Sample {
    uptime: Duration,
    partial: bool,
    tasks: BTreeMap<NonZeroU32, Task>,
}

struct Task {
    started: u64,
    ticks: u64,
    last_cpu: Option<u32>,
    state: char,
    name: String,
}

impl Target {
    pub fn process_threads_blocking(
        self,
        pid: NonZeroU32,
        started: u64,
        mut cancel: oneshot::Receiver<()>,
    ) -> Result<ThreadSnapshot> {
        super::super::NETWORK.block_on(async move {
            tokio::select! {
                biased;
                _ = &mut cancel => anyhow::bail!("SSH thread inspection was canceled"),
                result = self.process_threads_sample(pid, started) => result,
            }
        })
    }

    /// Waiting for the Health channel and taking both CPU readings must fit
    /// in this slot. A timeout leaves a gap in the thread history.
    pub fn process_threads_watch_slot_blocking(
        self,
        pid: NonZeroU32,
        started: u64,
        deadline: std::time::Instant,
        mut cancel: oneshot::Receiver<()>,
    ) -> Result<Option<ThreadSnapshot>> {
        super::super::NETWORK.block_on(async move {
            tokio::select! {
                biased;
                _ = &mut cancel => anyhow::bail!("SSH process thread watch was canceled"),
                result = super::record::sample_recording_slot(
                    deadline.into(), self.process_threads_sample(pid, started)
                ) => result,
            }
        })
    }

    pub(crate) async fn process_threads_sample(
        &self,
        pid: NonZeroU32,
        started: u64,
    ) -> Result<ThreadSnapshot> {
        let command = format!(
            "/bin/sh -c {} w11term-health-process-threads {pid} {started} {LIMIT}",
            triage::quote(PROBE),
        );
        let bytes = self
            .read_on_connection(
                "SSH process threads",
                command,
                Duration::from_secs(10),
                MAX_OUTPUT,
                false,
            )
            .await?;
        parse(&bytes)
    }
}

fn parse(bytes: &[u8]) -> Result<ThreadSnapshot> {
    ensure!(
        bytes.ends_with(b"end\n"),
        "Incomplete process thread response"
    );
    let document = String::from_utf8_lossy(bytes);
    let mut lines = document.lines();
    let clock_hz: NonZeroU64 = lines
        .next()
        .and_then(|line| line.strip_prefix("w11term-health-process-threads-v1\t"))
        .context("Invalid process thread response")?
        .parse()
        .context("Invalid process thread clock rate")?;
    let before = read_sample(&mut lines, "sample\tbefore\t")?;
    let after = read_sample(&mut lines, "sample\tafter\t")?;
    ensure!(
        lines.next() == Some("end") && lines.next().is_none(),
        "Incomplete process thread response"
    );
    let interval = after
        .uptime
        .checked_sub(before.uptime)
        .context("Thread sample time went backwards")?;
    let denominator = cpu_denominator(interval, clock_hz)
        .context("No measurable interval between thread samples")?;
    let mut threads: Vec<_> = after
        .tasks
        .into_iter()
        .map(|(tid, task)| {
            let cpu_tenths_percent = before
                .tasks
                .get(&tid)
                .filter(|prior| prior.started == task.started)
                .and_then(|prior| task.ticks.checked_sub(prior.ticks))
                .and_then(|ticks| cpu_tenths(ticks, denominator));
            ThreadReading {
                tid,
                started: task.started,
                name: task.name,
                cpu_tenths_percent,
                last_cpu: task.last_cpu,
                state: task.state,
            }
        })
        .collect();
    threads.sort_unstable_by_key(|thread| (Reverse(thread.cpu_tenths_percent), thread.tid));
    Ok(ThreadSnapshot {
        interval,
        partial: before.partial || after.partial,
        threads,
    })
}

fn read_sample(lines: &mut std::str::Lines<'_>, prefix: &str) -> Result<Sample> {
    let uptime = lines
        .next()
        .and_then(|line| line.strip_prefix(prefix))
        .context("Missing process thread sample time")?
        .parse()
        .context("Invalid process thread sample time")?;
    let uptime =
        Duration::try_from_secs_f64(uptime).context("Invalid process thread sample time")?;
    let mut tasks = BTreeMap::new();
    for line in lines.by_ref() {
        if let Some(coverage) = line.strip_prefix("coverage\t") {
            ensure!(
                matches!(coverage, "complete" | "partial"),
                "Invalid process thread coverage"
            );
            return Ok(Sample {
                uptime,
                partial: coverage == "partial",
                tasks,
            });
        }
        ensure!(tasks.len() < LIMIT, "Too many process threads");
        let mut fields = line.split('\t');
        let row = [
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
        ];
        let [
            Some("thread"),
            Some(tid),
            Some(started),
            Some(user),
            Some(system),
            Some(state),
            Some(cpu),
            Some(name),
        ] = row
        else {
            anyhow::bail!("Invalid process thread row");
        };
        ensure!(
            fields.next().is_none() && name.len() <= 64,
            "Invalid process thread name"
        );
        let [state] = state.as_bytes() else {
            anyhow::bail!("Invalid process thread state")
        };
        ensure!(state.is_ascii_alphabetic(), "Invalid process thread state");
        let user: u64 = user.parse().context("Invalid thread user ticks")?;
        let system: u64 = system.parse().context("Invalid thread system ticks")?;
        let task = Task {
            started: started.parse().context("Invalid thread start time")?,
            ticks: user
                .checked_add(system)
                .context("Invalid thread CPU time")?,
            last_cpu: (!cpu.is_empty())
                .then(|| cpu.parse())
                .transpose()
                .context("Invalid last CPU for thread")?,
            state: char::from(*state),
            name: name.to_owned(),
        };
        let tid = tid.parse().context("Invalid Linux thread ID")?;
        ensure!(
            tasks.insert(tid, task).is_none(),
            "Duplicate Linux thread ID"
        );
    }
    anyhow::bail!("Missing process thread coverage")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_thread_names_keep_distinct_identities_across_samples() -> Result<()> {
        let sample = |before: u64, after: u64| -> Result<_> {
            let response = format!(
                "w11term-health-process-threads-v1\t100\n\
                 sample\tbefore\t12\nthread\t44\t{before}\t1\t0\tR\t1\tworker\ncoverage\tcomplete\n\
                 sample\tafter\t13\nthread\t44\t{after}\t11\t0\tR\t1\tworker\ncoverage\tcomplete\nend\n"
            );
            let row = parse(response.as_bytes())?.threads.pop().unwrap();
            Ok((row.tid.get(), row.started, row.cpu_tenths_percent))
        };
        assert_eq!(sample(4, 4)?, (44, 4, Some(100)));
        assert_eq!(sample(4, 10)?, (44, 10, None));
        assert_eq!(sample(10, 10)?, (44, 10, Some(100)));
        Ok(())
    }

    #[test]
    fn ranks_cpu_and_keeps_new_reused_and_rolled_back_threads_unmeasured() -> Result<()> {
        let response = b"w11term-health-process-threads-v1\t100\n\
            sample\tbefore\t12.50\nthread\t42\t3\t50\t4\tR\t3\tworker\n\
            thread\t43\t4\t8\t6\tS\t1\tsleep\nthread\t44\t4\t8\t0\tS\t0\told\n\
            thread\t46\t6\t8\t6\tR\t2\trollback\ncoverage\tcomplete\n\
            sample\tafter\t13.50\nthread\t43\t4\t8\t6\tS\t1\tsleep\n\
            thread\t42\t3\t90\t14\tD\t4\tworker\nthread\t44\t10\t80\t8\tR\t0\treused\n\
            thread\t45\t12\t2\t0\tR\t\tnew\nthread\t46\t6\t0\t0\tR\t2\trollback\ncoverage\tpartial\nend\n";
        let snapshot = parse(response)?;
        assert!(snapshot.partial);
        assert_eq!(snapshot.interval, Duration::from_secs(1));
        assert_eq!(
            snapshot
                .threads
                .iter()
                .map(|row| (row.tid.get(), row.started, row.cpu_tenths_percent))
                .collect::<Vec<_>>(),
            [
                (42, 3, Some(500)),
                (43, 4, Some(0)),
                (44, 10, None),
                (45, 12, None),
                (46, 6, None)
            ]
        );
        assert_eq!(snapshot.threads[0].last_cpu, Some(4));
        assert_eq!(snapshot.threads[0].state, 'D');
        assert!(parse(&response[..response.len() - 4]).is_err());
        Ok(())
    }
}
