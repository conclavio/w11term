//! Scheduled readings for one validated process. No raw labels, absolute
//! timestamps, command arguments or host identifiers enter the draft.
use super::{HISTORY_INTERVAL, History};
use crate::ssh::health::process_memory::analysis::snapshot;
use std::{collections::BTreeMap, fmt::Write};

fn amount(n: Option<u64>) -> String {
    n.map_or_else(|| "?".into(), |v| v.to_string())
}

impl History {
    pub fn analysis(&self, selected: usize) -> Option<String> {
        let focus = self.buckets().get(selected)?.as_ref()?;
        let mut text = format!(
            "Linux process memory recording · {}\nSelected sample at +{} s\n",
            self.coverage_label(),
            selected as u64 * HISTORY_INTERVAL.as_secs(),
        );
        text.push_str("Scheduled offsets, sizes in bytes. ? = unknown. G numbers identify distinct cgroup paths within this recording.\n");
        text.push_str(
            "Sample and offset | RSS | PSS | Private swap | Group | Group memory | Group swap\n",
        );
        let mut groups = BTreeMap::new();
        let summary = self.summary();
        for (index, sample) in summary.buckets.iter().enumerate() {
            let seconds = index as u64 * HISTORY_INTERVAL.as_secs();
            if self
                .termination()
                .is_some_and(|end| index >= end.sample_index as usize)
            {
                break;
            }
            let Some(sample) = sample else {
                writeln!(text, "+{seconds} s | Missing sample").unwrap();
                continue;
            };
            write!(
                text,
                "[sample:{}] +{seconds} s | {} | {} | {} | ",
                index + 1,
                amount(sample.rss_bytes),
                amount(sample.pss_bytes),
                amount(sample.private_swap_bytes)
            )
            .unwrap();
            if let Some(group) = &sample.cgroup {
                let next = groups.len() + 1;
                let alias = groups.entry(&group.path.base64).or_insert(next);
                writeln!(
                    text,
                    "G{alias} | {} | {}",
                    amount(group.memory_bytes),
                    amount(group.swap_bytes)
                )
                .unwrap();
            } else {
                text.push_str("? | ? | ?\n");
            }
        }
        text.push_str("\nSelected reading only\n");
        text.push_str(&snapshot(&focus.memory, false));
        Some(text)
    }
}
