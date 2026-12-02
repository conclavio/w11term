//! Compare the recorded counter and recognizable victim records in two verified bundles.

use super::{
    Journal, Summary,
    cgroup::Limit,
    inspect_summary,
    victims::{Scope, Victim},
};
use crate::sftp::TransferCancel;
use anyhow::{Context, Result};
use serde::Serialize;
use std::{
    collections::{BTreeMap, btree_map::Entry},
    num::NonZeroUsize,
    path::Path,
};

const GROUP_LIMIT: usize = 256;

#[derive(Serialize)]
pub struct Comparison {
    pub before: Summary,
    pub after: Summary,
    pub groups_complete: bool,
    pub ungrouped_before_records: usize,
    pub ungrouped_after_records: usize,
    pub groups: Vec<Group>,
}

#[derive(Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct VictimKey {
    pub task: String,
    pub scope: Scope,
    pub limit_cgroup: Option<String>,
    pub task_cgroup: Option<String>,
}

#[derive(Default, Serialize)]
pub struct Occurrences {
    pub records: usize,
    pub first_line: Option<NonZeroUsize>,
    pub peak_rss_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub cgroup_limits: Vec<Limit>,
}

#[derive(Serialize)]
pub struct Group {
    pub victim: VictimKey,
    pub before: Occurrences,
    pub after: Occurrences,
}

#[derive(Default)]
struct Grouped {
    by_victim: BTreeMap<VictimKey, Occurrences>,
    ungrouped: usize,
}

impl Grouped {
    fn add(&mut self, victim: &Victim) {
        let has_room = self.by_victim.len() < GROUP_LIMIT;
        let key = VictimKey {
            task: victim.task.clone(),
            scope: victim.scope,
            limit_cgroup: victim.limit_cgroup.clone(),
            task_cgroup: victim.task_cgroup.clone(),
        };
        let group = match self.by_victim.entry(key) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) if has_room => entry.insert(Occurrences::default()),
            Entry::Vacant(_) => {
                self.ungrouped += 1;
                return;
            }
        };
        group.records += 1;
        group.first_line.get_or_insert(victim.line);
        group.peak_rss_bytes = group.peak_rss_bytes.max(victim.rss_bytes);
        if group.cgroup_limits.is_empty() {
            group.cgroup_limits.clone_from(&victim.cgroup_limits);
        }
    }
}

impl Comparison {
    pub fn open(
        [before, after]: [&Path; 2],
        cancel: &TransferCancel,
    ) -> Result<(Self, [Journal; 2])> {
        let mut before_groups = Grouped::default();
        let mut after_groups = Grouped::default();
        let (before, before_journal) = inspect_summary(
            before,
            cancel,
            Some(&mut |victim| before_groups.add(victim)),
        )
        .context("Opening Before OOM evidence")?;
        let (after, after_journal) =
            inspect_summary(after, cancel, Some(&mut |victim| after_groups.add(victim)))
                .context("Opening After OOM evidence")?;
        let mut groups: Vec<_> = before_groups
            .by_victim
            .into_iter()
            .map(|(victim, before)| Group {
                after: after_groups.by_victim.remove(&victim).unwrap_or_default(),
                victim,
                before,
            })
            .collect();
        groups.extend(
            after_groups
                .by_victim
                .into_iter()
                .map(|(victim, after)| Group {
                    victim,
                    before: Occurrences::default(),
                    after,
                }),
        );
        groups.sort_by(|left, right| {
            right
                .before
                .records
                .abs_diff(right.after.records)
                .cmp(&left.before.records.abs_diff(left.after.records))
                .then_with(|| left.victim.cmp(&right.victim))
        });
        let groups_complete = before_groups.ungrouped == 0
            && after_groups.ungrouped == 0
            && before.journal.oversized_lines == 0
            && after.journal.oversized_lines == 0;
        Ok((
            Self {
                before,
                after,
                groups_complete,
                ungrouped_before_records: before_groups.ungrouped,
                ungrouped_after_records: after_groups.ungrouped,
                groups,
            },
            [before_journal, after_journal],
        ))
    }

    pub fn swap(&mut self) {
        std::mem::swap(&mut self.before, &mut self.after);
        std::mem::swap(
            &mut self.ungrouped_before_records,
            &mut self.ungrouped_after_records,
        );
        for group in &mut self.groups {
            std::mem::swap(&mut group.before, &mut group.after);
        }
    }
}
