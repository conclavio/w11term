use super::{ArchiveSide, Comparison, Host, HostRound, HostSelection};
use std::fmt::Write as _;

const REVIEW_HOST_LIMIT: usize = 8;

/// A local, non-serialized destination for a metric in a comparison review.
#[derive(Clone)]
pub struct WatchReference {
    pub host: usize,
    pub number: usize,
    pub round: Option<(ArchiveSide, HostRound)>,
    pub token: String,
    pub line: String,
}

pub struct WatchReview {
    pub text: String,
    pub links: Vec<WatchReference>,
}

impl WatchReview {
    fn append(
        &mut self,
        host: usize,
        number: usize,
        round: Option<(ArchiveSide, HostRound)>,
        mut line: String,
    ) {
        let token = match round {
            Some((side, position)) => format!(
                "[host:{number}:{}:{}]",
                side.label().to_ascii_lowercase(),
                position.round_index + 1
            ),
            None => format!("[host:{number}]"),
        };
        // A breach and one or more peaks may have the same destination.
        if !self.links.iter().any(|entry| entry.token == token) {
            let _ = write!(line, " · {token}");
            self.links.push(WatchReference {
                host,
                number,
                round,
                token,
                line: line.clone(),
            });
        }
        let _ = writeln!(self.text, "{line}");
    }

    fn host(&mut self, host: &Host, index: usize, number: usize, include_peaks: bool) {
        self.text.push('\n');
        self.append(
            index,
            number,
            None,
            format!("Shown host {number} · {}", host.verdict_caption()),
        );
        for side in [ArchiveSide::Before, ArchiveSide::After] {
            let label = side.label();
            let coverage = side.pick([&host.before, &host.after]);
            let line = coverage.caption(label, false);
            if let Some(location) = host.breach_location(side) {
                self.append(index, number, Some((side, location)), line);
            } else {
                let _ = writeln!(self.text, "{line}");
            }
            if include_peaks {
                for peak in coverage.peaks.lines(coverage.recorded_rounds(), false) {
                    let line = format!("{label} peak · {}", peak.text);
                    if let Some(location) = peak.location {
                        self.append(index, number, Some((side, location)), line);
                    } else {
                        let _ = writeln!(self.text, "{line}");
                    }
                }
            }
        }
    }
}

#[derive(Default)]
struct Counts {
    changes: std::collections::BTreeMap<&'static str, usize>,
    breaches: [usize; 2],
    gaps: [usize; 2],
    total: usize,
}

impl Counts {
    fn add(&mut self, host: &Host) {
        self.total += 1;
        *self
            .changes
            .entry(host.verdicts.change.label())
            .or_default() += 1;
        for (index, coverage) in [&host.before, &host.after].into_iter().enumerate() {
            self.breaches[index] += usize::from(coverage.exceeded > 0);
            self.gaps[index] += usize::from(coverage.has_outcome_gap());
        }
    }

    fn describe(&self, label: &str, text: &mut String) {
        let _ = write!(text, "{label} · {}", self.total);
        for (change, count) in &self.changes {
            let _ = write!(text, " · {change} {count}");
        }
        let [b0, b1] = self.breaches;
        let [g0, g1] = self.gaps;
        let _ = writeln!(
            text,
            "\nHosts with breaches · Before {b0} · After {b1}\nHosts with gaps · Before {g0} · After {g1}"
        );
    }
}

impl WatchReview {
    fn with_hosts<'a>(
        mut heading: String,
        total: usize,
        hosts: impl Iterator<Item = (usize, &'a Host)>,
        include_peaks: bool,
    ) -> Self {
        // Prefer complete records over clipping a long metric or its source.
        // Leave room for two summaries, the count header and the omission note.
        let mut all = Counts::default();
        let mut omitted = Counts::default();
        let mut review = Self {
            text: String::new(),
            links: Vec::new(),
        };
        let mut included = 0;
        for (index, host) in hosts {
            all.add(host);
            if included < REVIEW_HOST_LIMIT && omitted.total == 0 {
                let (bytes, links) = (review.text.len(), review.links.len());
                review.host(host, index, included + 1, include_peaks);
                if heading.len() + review.text.len() + 1536 <= crate::openrouter::MAX_INPUT {
                    included += 1;
                    continue;
                }
                review.text.truncate(bytes);
                review.links.truncate(links);
            }
            omitted.add(host);
        }
        let _ = writeln!(
            heading,
            "{} of {total} hosts shown · {included} included",
            all.total
        );
        all.describe("All shown hosts", &mut heading);
        if omitted.total > 0 {
            omitted.describe("Shown hosts without individual detail", &mut heading);
            heading.push_str("The omitted counts are included in the shown totals. The first rows in display order may be unrepresentative.\n");
        }
        heading.push_str("Gaps count hosts with absent or inconclusive rounds or no recorded rounds. A host can have both breaches and gaps.\n");
        if include_peaks {
            heading.push_str(
                "Peak increases are relative to each watch baseline. Their rounds can differ.\n",
            );
        }
        heading.push_str(&review.text);
        review.text = heading;
        review
    }
}

impl Comparison {
    /// Prepare bounded evidence from the shown rows using numbered host labels.
    pub fn review_evidence(&self, shown_hosts: &[usize], include_peaks: bool) -> String {
        self.build_review(shown_hosts, include_peaks, None).text
    }

    pub fn watch_review(&self, selection: HostSelection<'_>, include_peaks: bool) -> WatchReview {
        self.build_review(selection.indices, include_peaks, Some(&selection))
    }

    fn build_review(
        &self,
        shown_hosts: &[usize],
        include_peaks: bool,
        selection: Option<&HostSelection<'_>>,
    ) -> WatchReview {
        let hosts = shown_hosts
            .iter()
            .filter_map(|&index| self.hosts.get(index).map(|host| (index, host)));
        let mut text = String::from(
            "SSH Health watch comparison\nHosts are numbered in the displayed order when this draft was opened.\n",
        );
        if let Some(selected) = selection {
            let search = if selected.query.trim().is_empty() {
                "No text filter"
            } else {
                "Text filter active (terms omitted)"
            };
            let _ = writeln!(
                text,
                "Host filter · {} · {search} · Sorted by {}",
                selected.evidence.label(),
                selected.sort.label()
            );
        }
        let baselines = if self.baseline_match {
            "Matching baselines"
        } else {
            "Different baselines"
        };
        let limits = if self.limits_match {
            "Matching limits"
        } else {
            "Different limits"
        };
        let _ = writeln!(text, "{baselines} · {limits}");
        if self.shared_policy.is_some() {
            text.push_str("Both watches were rechecked with shared limits.\n");
        }
        for (label, scope) in self.sides() {
            let watch = &scope.watch;
            let outcome = scope
                .policy_recheck
                .map_or(watch.outcome, |review| review.outcome);
            let limits = self
                .shared_policy
                .as_ref()
                .map_or_else(|| watch.limits_caption(), |policy| policy.limits_caption());
            let _ = writeln!(
                text,
                "{label} · {} · {} · {} of {} rounds · {} s interval · {} s timeout\n{label} limits · {limits}",
                watch.status.label(),
                outcome.label(),
                scope.samples_completed,
                watch.samples_requested,
                watch.interval_seconds,
                watch.timeout_seconds,
            );
            if let Some(review) = scope.policy_recheck {
                let _ = writeln!(text, "{label} policy recheck · {}", review.reason_caption());
            }
        }
        let _ = writeln!(
            text,
            "Gates use the full comparison.\n{}\n{}",
            self.repeat_gate.caption(),
            self.regression_gate.caption(),
        );
        WatchReview::with_hosts(text, self.hosts.len(), hosts, include_peaks)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Coverage, HostVerdicts, Outcome};
    use super::*;

    fn host(after: Outcome) -> Host {
        Host {
            name: "private-name".into(),
            endpoint: "private-endpoint".into(),
            before: Coverage {
                passed: 2,
                ..Coverage::default()
            },
            after: Coverage {
                passed: 1,
                exceeded: usize::from(after == Outcome::Exceeded),
                inconclusive: usize::from(after == Outcome::Inconclusive),
                ..Coverage::default()
            },
            verdicts: HostVerdicts::new(Outcome::Passed, after, true),
        }
    }

    #[test]
    fn a_regression_beyond_the_eighth_host_is_counted_without_an_address_or_link() {
        let mut hosts: Vec<_> = (0..8).map(|_| host(Outcome::Passed)).collect();
        hosts.push(host(Outcome::Exceeded));
        hosts.push(host(Outcome::Inconclusive));
        let review = WatchReview::with_hosts(String::new(), 13, hosts.iter().enumerate(), false);
        assert!(review.text.contains("10 of 13 hosts shown · 8 included"));
        assert!(
            review.text.contains(
                "All shown hosts · 10 · Became inconclusive 1 · Regressed 1 · Unchanged 8"
            )
        );
        assert!(review.text.contains("Shown hosts without individual detail · 2 · Became inconclusive 1 · Regressed 1\nHosts with breaches · Before 0 · After 1\nHosts with gaps · Before 0 · After 1"));
        assert!(!review.text.contains("[host:9]") && !review.text.contains("private"));
        assert_eq!(review.links.len(), 8);
    }

    #[test]
    fn the_review_budget_keeps_only_whole_host_blocks_in_display_order() {
        let host = host(Outcome::Passed);
        let size = crate::openrouter::MAX_INPUT;
        let review = WatchReview::with_hosts(
            "x".repeat(size - 1536 - 260),
            10,
            [(5, &host), (3, &host), (9, &host)].into_iter(),
            false,
        );
        assert!(review.text.len() <= size);
        assert_eq!(review.links.len(), 1);
        assert_eq!(review.links[0].host, 5);
        assert!(review.text.contains("3 of 10 hosts shown · 1 included"));
        assert!(!review.text.contains("Shown host 2"));
    }
}
