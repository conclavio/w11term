//! Build a bounded preview from typed rows. UI labels for parent rows and
//! formatted margins include paths, so they must never be copied as text.
use super::values::LimitPosition;
use super::{CgroupPath, Comparison, Delta, Observation};
use crate::openrouter::MAX_INPUT;
use std::{collections::BTreeMap, fmt::Write};

struct Aliases<'a> {
    groups: BTreeMap<(bool, &'a str), usize>,
    same_endpoint: bool,
}

impl<'a> Aliases<'a> {
    fn group(&mut self, path: &'a CgroupPath, after: bool) -> usize {
        let next = self.groups.len() + 1;
        *self
            .groups
            .entry((after && !self.same_endpoint, &path.base64))
            .or_insert(next)
    }

    fn value(
        &mut self,
        field: Option<&'a Observation>,
        parent: Option<&'a CgroupPath>,
        after: bool,
    ) -> String {
        let Some(field) = field else {
            return "unknown".into();
        };
        let text = match field {
            Observation::Path { path } => format!("G{}", self.group(path, after)),
            Observation::LimitMargin {
                path,
                position,
                distance_bytes,
            } => {
                let relation = match position {
                    LimitPosition::Below => "below",
                    LimitPosition::At => "at",
                    LimitPosition::Above => "above",
                };
                format!(
                    "G{} {distance_bytes} B {relation} threshold",
                    self.group(path, after)
                )
            }
            Observation::Bytes { value } => format!("{value} B"),
            Observation::Count { value } => value.to_string(),
            Observation::Percent { value } => format!("{value:.2}%"),
            Observation::Unlimited => "unlimited".into(),
            Observation::Coverage { scan } => match scan {
                super::super::ParentCoverage::MountRoot => "visible mount root".into(),
                super::super::ParentCoverage::Partial => "partial".into(),
            },
        };
        if let Some(path) = parent {
            format!("G{} {text}", self.group(path, after))
        } else {
            text
        }
    }
}

impl Comparison {
    pub fn analysis(&self, changes_only: bool) -> String {
        self.analysis_with_limit(changes_only, MAX_INPUT)
    }

    pub(super) fn analysis_with_limit(&self, changes_only: bool, limit: usize) -> String {
        let [before, after] = self.sides();
        let mut groups = Aliases {
            groups: BTreeMap::new(),
            same_endpoint: before.endpoint() == after.endpoint(),
        };
        let mut text = String::from("Linux process memory · Before → After\n");
        text.push_str(if self.different_process() {
            "Different endpoint or process identity. Compare as separate samples.\n"
        } else {
            "Same recorded endpoint, PID and start tick. Boot continuity unknown.\n"
        });
        let gap = (after.sampled_at - before.sampled_at).num_milliseconds();
        writeln!(text, "After minus Before = {gap} ms").unwrap();
        for (side, report) in [("Before", before), ("After", after)] {
            if report.stale {
                writeln!(text, "{side} is stale after a failed refresh.").unwrap();
            }
        }
        text.push_str("Each G number represents one endpoint and cgroup path. Paths and identities omitted.\n");
        text.push_str(if changes_only {
            "Changes only\n"
        } else {
            "All measured rows\n"
        });
        let mut omitted = 0;
        let mut shown = 0;
        // Bound complete lines and keep long parent lists after the
        // process, pressure, margin and local event evidence.
        let mut sections: Vec<_> = self.sections.iter().collect();
        sections.sort_by_key(|section| section.id == "cgroup-parents");
        for section in sections {
            let mut heading = true;
            for row in section
                .rows
                .iter()
                .filter(|row| !changes_only || row.changed)
            {
                let parent = row.cgroup_path.as_ref();
                let label = &row.metric;
                let left = groups.value(row.before.as_ref(), parent, false);
                let right = groups.value(row.after.as_ref(), parent, true);
                let mut line = format!("{label} = {left} → {right}");
                match &row.delta {
                    Some(Delta::Bytes {
                        negative,
                        magnitude,
                    }) => {
                        let sign = if *negative { "-" } else { "+" };
                        write!(line, " ({sign}{magnitude} B)").unwrap();
                    }
                    Some(Delta::PercentagePoints { value }) => {
                        write!(line, " ({value:+.2} pp)").unwrap()
                    }
                    None => {}
                }
                if omitted > 0 || text.len() + section.title.len() + line.len() + 100 > limit {
                    omitted += 1;
                    continue;
                }
                if heading {
                    writeln!(text, "\n{}", section.title).unwrap();
                    heading = false;
                }
                writeln!(text, "{line}").unwrap();
                shown += 1;
            }
        }
        if shown == 0 && omitted == 0 {
            text.push_str("No rows in this view.\n");
        }
        if omitted != 0 {
            writeln!(text, "{omitted} additional rows omitted for length.").unwrap();
        }
        text.pop();
        text
    }
}
