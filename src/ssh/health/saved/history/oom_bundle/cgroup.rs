//! Extract limits from the memory controller's named OOM dump.

use crate::diagnostic_text::safe_text;
use chrono::{DateTime, FixedOffset, TimeDelta};
use serde::Serialize;
use std::num::NonZeroUsize;

const MAX_DUMP_LINES: usize = 16_384;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Resource {
    Memory,
    Swap,
    MemoryAndSwap,
    KernelMemory,
}

impl Resource {
    pub fn label(self) -> &'static str {
        match self {
            Self::Memory => "Memory",
            Self::Swap => "Swap",
            Self::MemoryAndSwap => "Memory + swap",
            Self::KernelMemory => "Kernel memory",
        }
    }
}

#[derive(Clone, Serialize)]
pub struct Limit {
    pub resource: Resource,
    pub line: NonZeroUsize,
    pub usage_bytes: u64,
    pub limit_bytes: u64,
    pub failcnt: u64,
}

impl Limit {
    fn parse(message: &str, line: NonZeroUsize) -> Option<Self> {
        let (name, values) = message.split_once(": usage ")?;
        let resource = match name {
            "memory" => Resource::Memory,
            "swap" => Resource::Swap,
            "memory+swap" => Resource::MemoryAndSwap,
            "kmem" => Resource::KernelMemory,
            _ => return None,
        };
        let (usage, values) = values.split_once(", limit ")?;
        let (limit, failures) = values.split_once(", failcnt ")?;
        let bytes = |value: &str| {
            value
                .strip_suffix("kB")?
                .parse::<u64>()
                .ok()?
                .checked_mul(1024)
        };
        Some(Self {
            resource,
            line,
            usage_bytes: bytes(usage)?,
            limit_bytes: bytes(limit)?,
            failcnt: failures.parse().ok()?,
        })
    }
}

#[derive(Default)]
pub(super) enum Dump {
    #[default]
    Empty,
    Reading {
        limits: Vec<Limit>,
        last_line: NonZeroUsize,
        timestamp: Option<DateTime<FixedOffset>>,
    },
    Named {
        limits: Vec<Limit>,
        path: String,
        header: NonZeroUsize,
        timestamp: Option<DateTime<FixedOffset>>,
        context_seen: bool,
    },
}

impl Dump {
    pub(super) fn observe(
        &mut self,
        message: Option<&str>,
        line: NonZeroUsize,
        timestamp: impl FnOnce() -> Option<DateTime<FixedOffset>>,
    ) {
        if let Some(limit) = message.and_then(|message| Limit::parse(message, line)) {
            if limit.resource == Resource::Memory {
                *self = Self::Reading {
                    limits: vec![limit],
                    last_line: line,
                    timestamp: timestamp(),
                };
            } else if let Self::Reading {
                limits,
                last_line,
                timestamp: started,
            } = self
                && last_line.get() == line.get() - 1
                && limits
                    .iter()
                    .all(|previous| previous.resource != limit.resource)
                && close_in_time(*started, timestamp())
            {
                limits.push(limit);
                *last_line = line;
            } else {
                *self = Self::Empty;
            }
            return;
        }
        if let Some(path) = message.and_then(|text| text.strip_prefix("Memory cgroup stats for ")) {
            if let Self::Reading {
                limits,
                last_line,
                timestamp: started,
            } = std::mem::take(self)
                && last_line.get() == line.get() - 1
                && let Some(path) = path.strip_suffix(':').and_then(journal_path)
                && close_in_time(started, timestamp())
            {
                *self = Self::Named {
                    limits,
                    path,
                    header: line,
                    timestamp: started,
                    context_seen: false,
                };
            }
        } else if message.is_some_and(|text| text.starts_with("oom-kill:constraint="))
            && let Self::Named { context_seen, .. } = self
        {
            if *context_seen {
                *self = Self::Empty;
            } else {
                *context_seen = true;
            }
        } else if matches!(self, Self::Reading { .. })
            || message.is_some_and(|text| {
                text.contains(" invoked oom-killer: gfp_mask=")
                    || text.starts_with("memory: usage ")
            })
        {
            *self = Self::Empty;
        }
    }

    pub(super) fn finish(
        self,
        path: &str,
        line: NonZeroUsize,
        time: Option<DateTime<FixedOffset>>,
    ) -> Vec<Limit> {
        let Self::Named {
            limits,
            path: recorded_path,
            header,
            timestamp,
            context_seen,
        } = self
        else {
            return Vec::new();
        };
        if context_seen
            && close_in_time(timestamp, time)
            && recorded_path == path
            && line.get() - header.get() <= MAX_DUMP_LINES
        {
            limits
        } else {
            Vec::new()
        }
    }
}

fn close_in_time(
    before: Option<DateTime<FixedOffset>>,
    after: Option<DateTime<FixedOffset>>,
) -> bool {
    match (before, after) {
        (Some(before), Some(after)) => {
            (TimeDelta::zero()..=TimeDelta::seconds(5)).contains(&(after - before))
        }
        (None, None) => true,
        _ => false,
    }
}

pub(super) fn journal_path(path: &str) -> Option<String> {
    (path.starts_with('/') && path.len() <= 4096).then(|| safe_text(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_a_stale_or_interrupted_named_dump() {
        let line = |number| NonZeroUsize::new(number).unwrap();
        let at = |second| DateTime::from_timestamp(second, 0).unwrap().fixed_offset();
        let feed = |dump: &mut Dump, number, text, second| {
            dump.observe(Some(text), line(number), || Some(at(second)));
        };
        let mut stale = Dump::default();
        feed(&mut stale, 1, "memory: usage 0kB, limit 0kB, failcnt 5", 1);
        feed(&mut stale, 2, "Memory cgroup stats for /demo:", 8);
        feed(&mut stale, 3, "oom-kill:constraint=CONSTRAINT_MEMCG", 8);
        assert!(stale.finish("/demo", line(4), Some(at(8))).is_empty());

        let mut superseded = Dump::default();
        feed(
            &mut superseded,
            1,
            "memory: usage 0kB, limit 0kB, failcnt 5",
            1,
        );
        feed(&mut superseded, 2, "Memory cgroup stats for /demo:", 1);
        feed(
            &mut superseded,
            3,
            "other invoked oom-killer: gfp_mask=0x1",
            2,
        );
        feed(
            &mut superseded,
            4,
            "oom-kill:constraint=CONSTRAINT_MEMCG",
            2,
        );
        assert!(superseded.finish("/demo", line(5), Some(at(2))).is_empty());
    }
}
