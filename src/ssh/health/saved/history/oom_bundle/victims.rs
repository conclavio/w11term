//! Recognize reported kills in the verified bundle's kernel journal.

use super::{
    Journal,
    cgroup::{Dump, Limit, journal_path},
};
use crate::{
    diagnostic_text::safe_text,
    sftp::TransferCancel,
    ssh::health::log_snapshot::{
        search::SnapshotScan,
        text::{leading_timestamp, without_timestamp},
    },
};
use anyhow::Result;
use chrono::{DateTime, FixedOffset, Local, TimeDelta};
use serde::Serialize;
use std::num::{NonZeroU32, NonZeroUsize};

const VICTIM_LIMIT: usize = 64;

#[derive(Serialize)]
pub struct Summary {
    pub recognized_kill_records: usize,
    pub oversized_lines: usize,
    pub omitted_records: usize,
    pub victims: Vec<Victim>,
}

#[derive(Serialize)]
pub struct Victim {
    pub line: NonZeroUsize,
    pub timestamp: Option<String>,
    pub pid: NonZeroU32,
    pub task: String,
    pub scope: Scope,
    pub uid: Option<u32>,
    pub rss_bytes: Option<u64>,
    pub limit_cgroup: Option<String>,
    pub task_cgroup: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub cgroup_limits: Vec<Limit>,
}

#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    Kernel,
    MemoryCgroup,
    Unspecified,
}

impl Scope {
    pub fn label(self) -> &'static str {
        match self {
            Self::Kernel => "Kernel OOM",
            Self::MemoryCgroup => "Memory cgroup OOM",
            Self::Unspecified => "OOM scope unreported",
        }
    }
}

pub fn scan(journal: &Journal, cancel: &TransferCancel) -> Result<Summary> {
    scan_with(journal, cancel, None)
}

pub(super) fn scan_with(
    journal: &Journal,
    cancel: &TransferCancel,
    mut observe: Option<&mut dyn FnMut(&Victim)>,
) -> Result<Summary> {
    let mut entries = SnapshotScan::open(&journal.path(), Default::default(), false, cancel)?;
    let mut victims = Vec::new();
    let mut recognized_kill_records = 0;
    let mut previous: Option<(usize, Context)> = None;
    let mut pending_dump = Dump::default();
    let mut last_line = 0;
    while let Some(entry) = entries.next_entry()? {
        if entry.line - 1 != last_line {
            pending_dump = Dump::default();
        }
        last_line = entry.line;
        let prior = previous.take();
        let line = NonZeroUsize::new(entry.line).expect("snapshot lines start at one");
        let Some(message) = std::str::from_utf8(entry.bytes)
            .ok()
            .and_then(kernel_message)
        else {
            pending_dump.observe(None, line, || None);
            continue;
        };
        if let Some(kill) = Kill::parse(message) {
            let dump = std::mem::take(&mut pending_dump);
            recognized_kill_records += 1;
            let retain = victims.len() < VICTIM_LIMIT;
            if retain || observe.is_some() {
                let timestamp = leading_timestamp(entry.bytes);
                let context = prior.filter(|(line, context)| {
                    *line == entry.line - 1 && context.matches(&kill, timestamp)
                });
                let cgroup_limits = context
                    .as_ref()
                    .filter(|(_, context)| context.memory_cgroup)
                    .and_then(|(_, context)| context.limit_cgroup.as_deref())
                    .map(|path| dump.finish(path, line, timestamp))
                    .unwrap_or_default();
                let (limit_cgroup, task_cgroup) = context
                    .map(|(_, context)| (context.limit_cgroup, context.task_cgroup))
                    .unwrap_or_default();
                let victim = Victim {
                    line,
                    timestamp: timestamp.map(|time| time.with_timezone(&Local).to_rfc3339()),
                    pid: kill.pid,
                    task: safe_text(kill.task),
                    scope: kill.scope,
                    uid: kill.uid,
                    rss_bytes: kill.rss_bytes,
                    limit_cgroup,
                    task_cgroup,
                    cgroup_limits,
                };
                if let Some(observe) = &mut observe {
                    observe(&victim);
                }
                if retain {
                    victims.push(victim);
                }
            }
        } else if victims.len() < VICTIM_LIMIT || observe.is_some() {
            previous = Context::parse(message, entry.bytes).map(|context| (entry.line, context));
            pending_dump.observe(Some(message), line, || leading_timestamp(entry.bytes));
        }
    }
    Ok(Summary {
        recognized_kill_records,
        oversized_lines: entries.into_coverage().oversized_lines,
        omitted_records: recognized_kill_records - victims.len(),
        victims,
    })
}

fn kernel_message(line: &str) -> Option<&str> {
    let text = without_timestamp(line);
    text.strip_prefix("kernel: ").or_else(|| {
        // journalctl can insert the hostname between the timestamp and kernel tag.
        (text.len() < line.len())
            .then_some(text)?
            .split_once(' ')?
            .1
            .strip_prefix("kernel: ")
    })
}

struct Kill<'a> {
    scope: Scope,
    pid: NonZeroU32,
    task: &'a str,
    uid: Option<u32>,
    rss_bytes: Option<u64>,
}

impl<'a> Kill<'a> {
    fn parse(message: &'a str) -> Option<Self> {
        let (prefix, rest) = message.split_once("Killed process ")?;
        let scope = match prefix {
            "Out of memory: " | "Out of memory (oom_kill_allocating_task): " => Scope::Kernel,
            "Memory cgroup out of memory: " => Scope::MemoryCgroup,
            "" => Scope::Unspecified,
            _ => return None,
        };
        let (pid, rest) = rest.trim_end().split_once(" (")?;
        let pid = pid.parse().ok()?;
        let (task, metrics) = match rest.strip_suffix(')') {
            Some(task) => (task, ""),
            None => rest.rsplit_once(") ")?,
        };
        if task.is_empty()
            || task.len() > 64
            || (scope == Scope::Unspecified && kibibytes(metrics, "total-vm:").is_none())
        {
            return None;
        }
        let uid = field(metrics, "UID:").and_then(|value| value.parse().ok());
        let rss_bytes = ["anon-rss:", "file-rss:", "shmem-rss:"]
            .into_iter()
            .try_fold(0u64, |sum, key| sum.checked_add(kibibytes(metrics, key)?))
            .and_then(|sum| sum.checked_mul(1024));
        Some(Self {
            scope,
            pid,
            task,
            uid,
            rss_bytes,
        })
    }
}

fn field<'a>(metrics: &'a str, key: &str) -> Option<&'a str> {
    metrics
        .split_ascii_whitespace()
        .find_map(|word| word.strip_prefix(key))
}

fn kibibytes(metrics: &str, key: &str) -> Option<u64> {
    field(metrics, key)?
        .trim_end_matches(',')
        .strip_suffix("kB")?
        .parse()
        .ok()
}

struct Context {
    timestamp: Option<DateTime<FixedOffset>>,
    memory_cgroup: bool,
    pid: NonZeroU32,
    task: String,
    limit_cgroup: Option<String>,
    task_cgroup: Option<String>,
}

impl Context {
    fn parse(message: &str, line: &[u8]) -> Option<Self> {
        let fields = message.strip_prefix("oom-kill:constraint=")?;
        let constraint = fields.split(',').next()?;
        let memory_cgroup = match constraint {
            "CONSTRAINT_MEMCG" => true,
            "CONSTRAINT_NONE" | "CONSTRAINT_CPUSET" | "CONSTRAINT_MEMORY_POLICY" => false,
            _ => return None,
        };
        let (fields, _) = fields.rsplit_once(",uid=")?;
        let (fields, pid) = fields.rsplit_once(",pid=")?;
        let (fields, task) = fields.rsplit_once(",task=")?;
        if task.len() > 64 {
            return None;
        }
        let (fields, task_cgroup) = fields
            .split_once(",task_memcg=")
            .map_or((fields, None), |(before, path)| {
                (before, journal_path(path))
            });
        let limit_cgroup = fields
            .split_once(",oom_memcg=")
            .and_then(|(_, path)| journal_path(path));
        Some(Self {
            timestamp: leading_timestamp(line),
            memory_cgroup,
            pid: pid.parse().ok()?,
            task: task.into(),
            limit_cgroup,
            task_cgroup,
        })
    }

    fn matches(&self, kill: &Kill<'_>, timestamp: Option<DateTime<FixedOffset>>) -> bool {
        let nearby = match (self.timestamp, timestamp) {
            (Some(before), Some(after)) => {
                (TimeDelta::zero()..=TimeDelta::seconds(1)).contains(&(after - before))
            }
            (None, None) => true,
            _ => false,
        };
        self.pid == kill.pid
            && self.task == kill.task
            && nearby
            && (kill.scope == Scope::Unspecified
                || (kill.scope == Scope::MemoryCgroup) == self.memory_cgroup)
    }
}
