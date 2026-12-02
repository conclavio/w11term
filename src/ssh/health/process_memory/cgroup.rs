use super::Field;
use crate::ssh::health::ResourceStalls;
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Serialize;

mod stat;
use stat::MemoryStat;

const SIZES: [(&str, &str, bool); 6] = [
    ("memory.current", "Group memory used", false),
    ("memory.peak", "Group peak memory", false),
    ("memory.high", "Group memory high threshold", true),
    ("memory.max", "Group memory hard limit", true),
    ("memory.swap.current", "Group swap used", false),
    ("memory.swap.max", "Group swap hard limit", true),
];

const EVENTS: [Field; 5] = [
    ("high", "High threshold events"),
    ("max", "Hard limit events"),
    ("oom", "OOM events"),
    ("oom_kill", "Processes killed by OOM"),
    ("oom_group_kill", "Group OOM kills"),
];

const MARGINS: [(&str, &str, &str); 3] = [
    ("Memory hard limit", "memory.current", "memory.max"),
    ("Memory high threshold", "memory.current", "memory.high"),
    ("Swap hard limit", "memory.swap.current", "memory.swap.max"),
];

const MAX_PARENTS: usize = 32;
type MemorySizes = [Option<MemoryValue>; SIZES.len()];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemoryValue {
    Bytes(u64),
    Unlimited,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ParentCoverage {
    MountRoot,
    Partial,
}

#[derive(Debug)]
pub struct ParentMemory {
    path_len: usize,
    sizes: MemorySizes,
}

#[derive(Debug, PartialEq, Eq)]
pub struct LimitMargin<'a> {
    pub path: &'a [u8],
    pub usage: u64,
    pub limit: u64,
}

impl ParentMemory {
    pub fn sizes(&self) -> impl Iterator<Item = (&'static str, MemoryValue)> + '_ {
        self.size_fields().map(|((_, label), value)| (label, value))
    }

    pub(super) fn size_fields(&self) -> impl Iterator<Item = (Field, MemoryValue)> + '_ {
        size_fields(&self.sizes)
    }
}

#[derive(Debug)]
pub struct CgroupMemory {
    pub path: Vec<u8>,
    sizes: MemorySizes,
    events: [Option<u64>; EVENTS.len()],
    parents: Vec<ParentMemory>,
    parent_coverage: Option<ParentCoverage>,
    pub pressure: ResourceStalls,
    stat: MemoryStat,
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
                && (path.len() == 1
                    || !path[1..]
                        .split(|&byte| byte == b'/')
                        .any(|part| matches!(part, b"" | b"." | b".."))),
            "Invalid memory cgroup path"
        );
        Ok(Self {
            path,
            sizes: [None; SIZES.len()],
            events: [None; EVENTS.len()],
            parents: Vec::new(),
            parent_coverage: None,
            pressure: ResourceStalls::default(),
            stat: MemoryStat::default(),
        })
    }

    pub(super) fn record(&mut self, field: &str, value: &str) -> Result<()> {
        if field == "parent" {
            self.add_parent(value)?;
        } else if field == "parents" {
            ensure!(
                self.parent_coverage.is_none(),
                "Duplicate cgroup parent coverage"
            );
            self.parent_coverage = Some(match value {
                "mount-root" => ParentCoverage::MountRoot,
                "partial" => ParentCoverage::Partial,
                _ => anyhow::bail!("Invalid cgroup parent coverage"),
            });
        } else if let Some(field) = field.strip_prefix("parent.") {
            ensure!(
                self.parent_coverage.is_none(),
                "Cgroup parent counters follow coverage"
            );
            let parent = self
                .parents
                .last_mut()
                .context("Missing cgroup parent row")?;
            record_size(&mut parent.sizes, field, value)?;
        } else if let Some(scope) = field.strip_prefix("pressure.") {
            self.pressure.record(scope, value.split_ascii_whitespace());
        } else if let Some(field) = field.strip_prefix("stat.") {
            self.stat.record(field, value);
        } else if let Some(event) = field.strip_prefix("event.") {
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
            record_size(&mut self.sizes, field, value)?;
        }
        Ok(())
    }

    fn add_parent(&mut self, depth: &str) -> Result<()> {
        ensure!(
            self.parent_coverage.is_none()
                && self.parents.len() < MAX_PARENTS
                && depth.parse::<usize>().ok() == Some(self.parents.len() + 1),
            "Invalid cgroup parent depth"
        );
        let previous_len = self
            .parents
            .last()
            .map_or(self.path.len(), |parent| parent.path_len);
        ensure!(previous_len > 1, "Cgroup parent extends above root");
        let separator = self.path[..previous_len]
            .iter()
            .rposition(|&byte| byte == b'/')
            .context("Invalid cgroup parent path")?;
        self.parents.push(ParentMemory {
            path_len: separator.max(1),
            sizes: [None; SIZES.len()],
        });
        Ok(())
    }

    pub(super) fn validate(&self) -> Result<()> {
        ensure!(
            self.parents.is_empty() || self.parent_coverage.is_some(),
            "Missing cgroup parent coverage"
        );
        Ok(())
    }

    pub fn parent_coverage(&self) -> Option<ParentCoverage> {
        self.parent_coverage
    }

    pub fn parents(&self) -> impl Iterator<Item = (&[u8], &ParentMemory)> {
        self.parents
            .iter()
            .map(|parent| (&self.path[..parent.path_len], parent))
    }

    pub fn tightest_parent_hard_limit(&self) -> Option<(&[u8], u64)> {
        let index = size_index("memory.max")?;
        self.parents()
            .filter_map(|(path, parent)| match parent.sizes[index]? {
                MemoryValue::Bytes(limit) => Some((path, limit)),
                MemoryValue::Unlimited => None,
            })
            .min_by_key(|(_, limit)| *limit)
    }

    pub fn sizes(&self) -> impl Iterator<Item = (&'static str, MemoryValue)> + '_ {
        self.size_fields().map(|((_, label), value)| (label, value))
    }

    pub(super) fn size_fields(&self) -> impl Iterator<Item = (Field, MemoryValue)> + '_ {
        size_fields(&self.sizes)
    }

    pub fn limit_margins(&self) -> impl Iterator<Item = (&'static str, LimitMargin<'_>)> + '_ {
        self.margin_fields()
            .map(|((_, label), value)| (label, value))
    }

    pub(super) fn margin_fields(&self) -> impl Iterator<Item = (Field, LimitMargin<'_>)> + '_ {
        MARGINS.into_iter().filter_map(|(label, usage, limit)| {
            let usage_index = size_index(usage)?;
            let limit_index = size_index(limit)?;
            let groups = std::iter::once((self.path.as_slice(), &self.sizes))
                .chain(self.parents().map(|(path, parent)| (path, &parent.sizes)));
            let closest = groups
                .filter_map(
                    |(path, sizes)| match (sizes[usage_index]?, sizes[limit_index]?) {
                        (MemoryValue::Bytes(usage), MemoryValue::Bytes(limit)) => {
                            Some(LimitMargin { path, usage, limit })
                        }
                        _ => None,
                    },
                )
                .min_by_key(|reading| i128::from(reading.limit) - i128::from(reading.usage))?;
            Some(((limit, label), closest))
        })
    }

    pub fn events(&self) -> impl Iterator<Item = (&'static str, u64)> + '_ {
        self.event_fields()
            .map(|((_, label), value)| (label, value))
    }

    pub(super) fn event_fields(&self) -> impl Iterator<Item = (Field, u64)> + '_ {
        super::measured(&EVENTS, &self.events)
    }

    pub fn memory_breakdown(&self) -> impl Iterator<Item = (&'static str, u64)> + '_ {
        self.breakdown_fields()
            .map(|((_, label), value)| (label, value))
    }

    pub(super) fn breakdown_fields(&self) -> impl Iterator<Item = (Field, u64)> + '_ {
        self.stat.breakdown()
    }

    pub fn reclaim_counters(&self) -> impl Iterator<Item = (&'static str, u64)> + '_ {
        self.reclaim_fields()
            .map(|((_, label), value)| (label, value))
    }

    pub(super) fn reclaim_fields(&self) -> impl Iterator<Item = (Field, u64)> + '_ {
        self.stat.reclaim()
    }
}

fn size_fields(values: &MemorySizes) -> impl Iterator<Item = (Field, MemoryValue)> + '_ {
    SIZES
        .iter()
        .zip(values)
        .filter_map(|(&(name, label, _), &value)| Some(((name, label), value?)))
}

fn record_size(sizes: &mut MemorySizes, field: &str, value: &str) -> Result<()> {
    let index = size_index(field).context("Unknown memory cgroup size")?;
    let size = if value == "max" && SIZES[index].2 {
        MemoryValue::Unlimited
    } else {
        MemoryValue::Bytes(value.parse().context("Invalid memory cgroup size")?)
    };
    ensure!(
        sizes[index].replace(size).is_none(),
        "Duplicate memory cgroup size"
    );
    Ok(())
}

fn size_index(field: &str) -> Option<usize> {
    SIZES.iter().position(|(name, _, _)| *name == field)
}
