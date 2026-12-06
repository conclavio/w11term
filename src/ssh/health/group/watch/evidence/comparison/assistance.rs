use super::Comparison;
use std::fmt::Write as _;

const REVIEW_HOST_LIMIT: usize = 8;

impl Comparison {
    /// Prepare bounded evidence from the shown rows using numbered host labels.
    pub fn review_evidence(&self, shown_hosts: &[usize], include_peaks: bool) -> String {
        let hosts = shown_hosts
            .iter()
            .filter_map(|&index| self.hosts.get(index));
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
        for (index, host) in hosts.take(REVIEW_HOST_LIMIT).enumerate() {
            let _ = writeln!(
                text,
                "\nShown host {} · {}",
                index + 1,
                host.verdict_caption()
            );
            for (label, coverage) in [("Before", &host.before), ("After", &host.after)] {
                let _ = writeln!(text, "{}", coverage.caption(label, false));
                if include_peaks {
                    for peak in coverage.peaks.lines(coverage.recorded_rounds(), false) {
                        let _ = writeln!(text, "{label} peak · {}", peak.text);
                    }
                }
            }
        }
        text
    }
}
