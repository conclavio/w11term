use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};

const SIZES: [(&str, &str, bool); 6] = [
    ("memory.current", "Group memory used", false),
    ("memory.peak", "Group peak memory", false),
    ("memory.high", "Group memory high threshold", true),
    ("memory.max", "Group memory hard limit", true),
    ("memory.swap.current", "Group swap used", false),
    ("memory.swap.max", "Group swap hard limit", true),
];

const EVENTS: [(&str, &str); 5] = [
    ("high", "High threshold events"),
    ("max", "Hard limit events"),
    ("oom", "OOM events"),
    ("oom_kill", "Processes killed by OOM"),
    ("oom_group_kill", "Group OOM kills"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemoryValue {
    Bytes(u64),
    Unlimited,
}

#[derive(Debug)]
pub struct CgroupMemory {
    pub path: Vec<u8>,
    sizes: [Option<MemoryValue>; SIZES.len()],
    events: [Option<u64>; EVENTS.len()],
}

impl CgroupMemory {
    pub(super) fn new(value: &str) -> Result<Self> {
        let path = STANDARD
            .decode(value)
            .context("Invalid memory cgroup path encoding")?;
        ensure!(
            path.starts_with(b"/")
                && path.len() <= 4096
                && !path.contains(&0)
                && !path
                    .split(|&byte| byte == b'/')
                    .any(|part| matches!(part, b"." | b"..")),
            "Invalid memory cgroup path"
        );
        Ok(Self {
            path,
            sizes: [None; SIZES.len()],
            events: [None; EVENTS.len()],
        })
    }

    pub(super) fn record(&mut self, field: &str, value: &str) -> Result<()> {
        if let Some(event) = field.strip_prefix("event.") {
            let index = EVENTS
                .iter()
                .position(|(name, _)| *name == event)
                .context("Unknown memory cgroup event")?;
            let count = value.parse().context("Invalid memory cgroup event count")?;
            ensure!(
                self.events[index].replace(count).is_none(),
                "Duplicate memory cgroup event"
            );
        } else {
            let index = SIZES
                .iter()
                .position(|(name, _, _)| *name == field)
                .context("Unknown memory cgroup size")?;
            let size = if value == "max" && SIZES[index].2 {
                MemoryValue::Unlimited
            } else {
                MemoryValue::Bytes(value.parse().context("Invalid memory cgroup size")?)
            };
            ensure!(
                self.sizes[index].replace(size).is_none(),
                "Duplicate memory cgroup size"
            );
        }
        Ok(())
    }

    pub fn sizes(&self) -> impl Iterator<Item = (&'static str, MemoryValue)> + '_ {
        SIZES
            .iter()
            .zip(self.sizes)
            .filter_map(|((_, label, _), value)| Some((*label, value?)))
    }

    pub fn events(&self) -> impl Iterator<Item = (&'static str, u64)> + '_ {
        super::counters(&EVENTS, &self.events)
    }
}
