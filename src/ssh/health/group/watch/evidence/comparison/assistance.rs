use super::{ArchiveSide, Comparison, Host, HostRound};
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

impl Comparison {
    /// Prepare bounded evidence from the shown rows using numbered host labels.
    pub fn review_evidence(&self, shown_hosts: &[usize], include_peaks: bool) -> String {
        self.watch_review(shown_hosts, include_peaks).text
    }

    pub fn watch_review(&self, shown_hosts: &[usize], include_peaks: bool) -> WatchReview {
        let hosts = shown_hosts
            .iter()
            .filter_map(|&index| self.hosts.get(index).map(|host| (index, host)));
        let shown = hosts.clone().count();
        let included = shown.min(REVIEW_HOST_LIMIT);
        let mut text = format!(
            "SSH Health watch comparison\n{shown} of {} hosts shown · {included} included\nHosts are numbered in the displayed order when this draft was opened.\n",
            self.hosts.len()
        );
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
        let mut review = WatchReview {
            text,
            links: Vec::new(),
        };
        for (ordinal, (index, host)) in hosts.take(REVIEW_HOST_LIMIT).enumerate() {
            review.host(host, index, ordinal + 1, include_peaks);
        }
        review
    }
}
