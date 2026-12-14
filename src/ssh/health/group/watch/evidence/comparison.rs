use super::{Evidence, Summary, WatchDocument, local_time, review::PolicyVerdict};
use crate::{
    diagnostic_text::{markdown_literal, safe_text},
    ssh::{
        Endpoint,
        health::{
            group::{
                comparison::{Checks, Limits, VerdictChange},
                rollout_setup::NamedPolicy,
            },
            saved::Outcome,
        },
    },
};
use anyhow::{Context, Result};
use serde::Serialize;
use std::{
    collections::{BTreeMap, btree_map::Entry},
    io::{self, BufWriter, Write},
    path::Path,
    sync::Arc,
};

mod archive;
mod assistance;
pub use assistance::{WatchReference, WatchReview};
mod filter;
mod gate;
mod peaks;
pub use archive::ArchiveSide;
pub(in crate::ssh::health) use archive::{ARCHIVE_KIND, ARCHIVE_MAX_BYTES};
use archive::{Originals, Source};
pub use filter::{HostEvidenceFilter, HostSort};
use gate::{ComparedInputs, RecordedInputs};
pub use gate::{RegressionGate, RepeatGate};
pub use peaks::PeakLine;
use peaks::Peaks;

pub struct Comparison {
    before: Scope,
    after: Scope,
    baseline_match: bool,
    limits_match: bool,
    shared_policy: Option<NamedPolicy>,
    repeat_gate: RepeatGate,
    regression_gate: RegressionGate,
    hosts: Vec<Host>,
    labels: [String; 2],
    originals: Originals,
}

#[derive(Serialize)]
struct JsonComparison<'a, Hosts> {
    kind: &'static str,
    schema_version: u32,
    before: &'a Scope,
    after: &'a Scope,
    baseline_match: bool,
    limits_match: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    shared_policy: Option<&'a NamedPolicy>,
    repeat_gate: &'a RepeatGate,
    regression_gate: &'a RegressionGate,
    hosts: Hosts,
    #[serde(skip_serializing_if = "Option::is_none")]
    host_selection: Option<JsonHostSelection<'a>>,
}

#[derive(Serialize)]
struct JsonHostSelection<'a> {
    query: &'a str,
    evidence: &'static str,
    sort: &'static str,
    shown_hosts: usize,
    total_hosts: usize,
    before_source: &'a str,
    after_source: &'a str,
    repeat_gate_scope: &'static str,
    regression_gate_scope: &'static str,
}

pub struct HostSelection<'a> {
    pub indices: &'a [usize],
    pub query: &'a str,
    pub evidence: HostEvidenceFilter,
    pub sort: HostSort,
}

impl Serialize for Comparison {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.json_report(self.hosts(), None).serialize(serializer)
    }
}

#[derive(Serialize)]
struct Scope {
    watch: Summary,
    samples_completed: usize,
    #[serde(skip)]
    has_baseline: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    policy_recheck: Option<PolicyVerdict>,
}

#[derive(Serialize)]
pub struct Host {
    name: String,
    endpoint: String,
    before: Coverage,
    after: Coverage,
    #[serde(flatten)]
    verdicts: HostVerdicts,
}

#[derive(Serialize)]
struct HostVerdicts {
    before_outcome: Outcome,
    after_outcome: Outcome,
    change: VerdictChange,
}

impl HostVerdicts {
    fn new(before_outcome: Outcome, after_outcome: Outcome, comparable: bool) -> Self {
        Self {
            before_outcome,
            after_outcome,
            change: VerdictChange::new(Some(before_outcome), Some(after_outcome), comparable),
        }
    }
}

#[derive(Default, Serialize)]
struct Coverage {
    passed: usize,
    exceeded: usize,
    inconclusive: usize,
    absent: usize,
    first_breach: Option<Breach>,
    peaks: Peaks,
}

#[derive(Serialize)]
struct Breach {
    round: usize,
    completed_at: String,
    checks: Checks,
    #[serde(skip)]
    host_index: usize,
}

#[derive(Clone, Copy)]
pub struct HostRound {
    pub round_index: usize,
    pub host_index: usize,
}

pub type BreachLocation = HostRound;

impl Comparison {
    pub fn open(before: &Path, after: &Path) -> Result<Self> {
        Self::open_with_policy(before, after, None)
    }

    pub fn open_with_policy(
        before: &Path,
        after: &Path,
        shared_policy: Option<NamedPolicy>,
    ) -> Result<Self> {
        let labels = [before, after].map(|path| {
            path.file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy()
                .into_owned()
        });
        Self::build(
            labels,
            shared_policy,
            |side| Source::open(side.pick([before, after])),
            Originals::Pair,
        )
    }

    pub fn from_documents(documents: [Arc<WatchDocument>; 2]) -> Result<Self> {
        Self::from_documents_with_policy(documents, None)
    }

    pub fn from_documents_with_policy(
        documents: [Arc<WatchDocument>; 2],
        shared_policy: Option<NamedPolicy>,
    ) -> Result<Self> {
        let labels = documents.each_ref().map(|watch| watch.label.clone());
        let originals = documents.clone();
        Self::build(
            labels,
            shared_policy,
            |side| Ok((side.pick(documents.each_ref()).evidence().clone(), ())),
            |_| Originals::Documents(originals),
        )
    }

    fn build<T>(
        labels: [String; 2],
        shared_policy: Option<NamedPolicy>,
        mut read: impl FnMut(ArchiveSide) -> Result<(Evidence, T)>,
        originals: impl FnOnce([T; 2]) -> Originals,
    ) -> Result<Self> {
        let shared_policy = shared_policy.map(NamedPolicy::validate).transpose()?;
        let mut hosts = BTreeMap::new();
        let (before, before_source) =
            read(ArchiveSide::Before).context("Loading the Before Health watch")?;
        let (before, before_inputs) =
            collect(before, shared_policy.as_ref(), &mut hosts, |host| {
                &mut host.before
            })?;
        let (after, after_source) =
            read(ArchiveSide::After).context("Loading the After Health watch")?;
        let (after, after_inputs) = collect(after, shared_policy.as_ref(), &mut hosts, |host| {
            &mut host.after
        })?;
        let baseline_match = before.watch.baseline_sha256 == after.watch.baseline_sha256
            && before.watch.baseline.same_source(&after.watch.baseline);
        let limits_match = before.watch.limits == after.watch.limits;
        let inputs = ComparedInputs::check(
            &before.watch,
            before_inputs,
            &after.watch,
            after_inputs,
            baseline_match,
            limits_match || shared_policy.is_some(),
        );
        let repeat_gate = RepeatGate::check(&inputs, &after.watch, after.policy_recheck);
        let limits = |scope: &Scope| {
            shared_policy
                .as_ref()
                .map_or(scope.watch.limits, |policy| policy.limits)
        };
        let before_limits = limits(&before);
        let after_limits = limits(&after);
        for host in hosts.values_mut() {
            host.before.finish(before.samples_completed, before_limits);
            host.after.finish(after.samples_completed, after_limits);
            host.verdicts = HostVerdicts::new(
                host.before.watch_outcome(before.watch.samples_requested),
                host.after.watch_outcome(after.watch.samples_requested),
                inputs.comparable_readings,
            );
        }
        let regression_gate = RegressionGate::check(inputs, &hosts);
        Ok(Self {
            before,
            after,
            baseline_match,
            limits_match,
            shared_policy,
            repeat_gate,
            regression_gate,
            hosts: hosts.into_values().collect(),
            labels,
            originals: originals([before_source, after_source]),
        })
    }

    pub fn source_labels(&self) -> [&str; 2] {
        self.labels.each_ref().map(String::as_str)
    }

    pub fn shared_policy(&self) -> Option<&NamedPolicy> {
        self.shared_policy.as_ref()
    }

    pub fn has_embedded_baseline(&self, side: ArchiveSide) -> bool {
        side.pick([&self.before, &self.after]).has_baseline
    }

    pub fn baselines_match(&self) -> bool {
        self.baseline_match
    }

    pub fn can_save_archive(&self) -> bool {
        match &self.originals {
            Originals::Archive {
                shared_policy,
                swapped,
                ..
            } => *swapped || *shared_policy != self.shared_policy,
            Originals::Pair(_) | Originals::Documents(_) => true,
        }
    }

    pub fn hosts(&self) -> &[Host] {
        &self.hosts
    }

    pub fn repeat_gate(&self) -> &RepeatGate {
        &self.repeat_gate
    }

    pub fn regression_gate(&self) -> &RegressionGate {
        &self.regression_gate
    }

    pub fn captions(&self) -> [String; 2] {
        self.sides().map(|(label, side)| {
            let watch = &side.watch;
            format!(
                "{label} · {} · {} · {} · {} · {} of {} rounds",
                safe_text(&watch.group),
                safe_text(&watch.policy),
                watch.status.label(),
                watch.outcome.label(),
                side.samples_completed,
                watch.samples_requested
            )
        })
    }

    pub fn timing_captions(&self) -> [String; 2] {
        self.sides().map(|(label, side)| {
            let watch = &side.watch;
            format!(
                "{label} saved {} · {} s between rounds · {} s round timeout",
                watch.captured_caption(),
                watch.interval_seconds,
                watch.timeout_seconds
            )
        })
    }

    pub fn policy_captions(&self) -> Vec<String> {
        let baseline = if self.baseline_match {
            "Matching baseline SHA-256"
        } else {
            "Different baselines"
        };
        let limits = if self.limits_match {
            "Matching limits"
        } else {
            "Different limits"
        };
        let mut captions = vec![format!("{baseline} · {limits}")];
        if self.baseline_match && self.limits_match {
            captions.push(self.before.watch.baseline_caption());
            captions.push(format!("Limits · {}", self.before.watch.limits_caption()));
        } else {
            captions.push("Each watch used its own baseline or limits.".into());
            for (label, side) in self.sides() {
                let watch = &side.watch;
                captions.push(format!(
                    "{label} · {} · Limits · {}",
                    watch.baseline_caption(),
                    watch.limits_caption()
                ));
            }
        }
        for (label, side) in self.sides() {
            if let Some(error) = &side.watch.error {
                captions.push(format!("{label} · {}", safe_text(error)));
            }
        }
        if let Some(policy) = &self.shared_policy {
            captions.push(format!(
                "Shared policy · {} · {}",
                safe_text(&policy.name),
                policy.limits_caption()
            ));
            for (label, side) in self.sides() {
                if let Some(recheck) = side.policy_recheck {
                    captions.push(format!(
                        "{label} rechecked · {} · {}",
                        recheck.outcome.label(),
                        recheck.reason_caption()
                    ));
                }
            }
        }
        captions
    }

    pub fn write_json(&self, output: impl Write) -> io::Result<()> {
        write_json(output, self)
    }

    pub fn write_shown_hosts_json(
        &self,
        output: impl Write,
        selection: HostSelection<'_>,
    ) -> io::Result<()> {
        let hosts = self.selected_hosts(selection.indices)?;
        let [before_source, after_source] = self.source_labels();
        let selection = JsonHostSelection {
            query: selection.query.trim(),
            evidence: selection.evidence.as_str(),
            sort: selection.sort.as_str(),
            shown_hosts: hosts.len(),
            total_hosts: self.hosts.len(),
            before_source,
            after_source,
            repeat_gate_scope: "full_comparison",
            regression_gate_scope: "full_comparison",
        };
        write_json(output, &self.json_report(hosts, Some(selection)))
    }

    fn json_report<'a, Hosts>(
        &'a self,
        hosts: Hosts,
        host_selection: Option<JsonHostSelection<'a>>,
    ) -> JsonComparison<'a, Hosts> {
        JsonComparison {
            kind: "w11term-ssh-group-health-watch-comparison",
            schema_version: 1,
            before: &self.before,
            after: &self.after,
            baseline_match: self.baseline_match,
            limits_match: self.limits_match,
            shared_policy: self.shared_policy.as_ref(),
            repeat_gate: &self.repeat_gate,
            regression_gate: &self.regression_gate,
            hosts,
            host_selection,
        }
    }

    pub fn write_markdown(&self, mut output: impl Write) -> io::Result<()> {
        writeln!(output, "# SSH group Health watch comparison\n")?;
        self.write_markdown_summary(&mut output)?;
        if self.hosts.is_empty() {
            writeln!(output, "\nNo completed host checks.")?;
        }
        for host in &self.hosts {
            host.write_markdown(&mut output)?;
        }
        Ok(())
    }

    pub fn write_shown_hosts_markdown(
        &self,
        mut output: impl Write,
        selection: HostSelection<'_>,
    ) -> io::Result<()> {
        let hosts = self.selected_hosts(selection.indices)?;
        writeln!(
            output,
            "# SSH group Health watch comparison · Shown hosts\n"
        )?;
        let scope = format!("Shown hosts · {} of {}", hosts.len(), self.hosts.len());
        writeln!(output, "- {}", markdown_literal(&scope))?;
        let evidence = format!("Host evidence · {}", selection.evidence.label());
        writeln!(output, "- {}", markdown_literal(&evidence))?;
        let order = format!("Host order · {}", selection.sort.label());
        writeln!(output, "- {}", markdown_literal(&order))?;
        let query = selection.query.trim();
        if !query.is_empty() {
            let search = format!("Host search · {}", safe_text(query));
            writeln!(output, "- {}", markdown_literal(&search))?;
        }
        for (label, source) in ["Before", "After"].into_iter().zip(self.source_labels()) {
            let provenance = format!("{label} source · {}", safe_text(source));
            writeln!(output, "- {}", markdown_literal(&provenance))?;
        }
        writeln!(output, "- Repeat gate scope · Full comparison")?;
        writeln!(output, "- Regression gate scope · Full comparison")?;
        self.write_markdown_summary(&mut output)?;

        if hosts.is_empty() {
            writeln!(output, "\nNo hosts match the selected filters.")?;
        }
        for host in hosts {
            host.write_markdown(&mut output)?;
        }
        Ok(())
    }

    fn selected_hosts(&self, shown: &[usize]) -> io::Result<Vec<&Host>> {
        shown
            .iter()
            .map(|&index| {
                self.hosts.get(index).ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "Invalid host selection for the watch comparison",
                    )
                })
            })
            .collect()
    }

    fn write_markdown_summary(&self, output: &mut impl Write) -> io::Result<()> {
        for caption in self
            .captions()
            .into_iter()
            .chain(self.timing_captions())
            .chain(self.policy_captions())
            .chain([self.repeat_gate.caption(), self.regression_gate.caption()])
        {
            writeln!(output, "- {}", markdown_literal(&caption))?;
        }
        Ok(())
    }

    fn sides(&self) -> [(&'static str, &Scope); 2] {
        [("Before", &self.before), ("After", &self.after)]
    }
}

fn write_json(output: impl Write, report: &impl Serialize) -> io::Result<()> {
    let mut output = BufWriter::new(output);
    serde_json::to_writer_pretty(&mut output, report)?;
    writeln!(output)?;
    output.flush()
}

fn collect(
    evidence: Evidence,
    shared_policy: Option<&NamedPolicy>,
    hosts: &mut BTreeMap<Endpoint, Host>,
    side: impl Fn(&mut Host) -> &mut Coverage,
) -> Result<(Scope, RecordedInputs)> {
    let samples_completed = evidence.rounds.len();
    let mut inputs = RecordedInputs::new(&evidence);
    let review = shared_policy
        .cloned()
        .map(|policy| evidence.check_policy(policy))
        .transpose()?;
    for (index, round) in evidence.rounds.iter().enumerate() {
        let completed_at = Arc::<str>::from(round.current_completed_at());
        inputs.record_time(&completed_at)?;
        for (host_index, checked_host) in round.hosts().iter().enumerate() {
            let (name, endpoint) = checked_host.identity();
            let key = Endpoint::from_display(endpoint).context("Invalid SSH endpoint in watch")?;
            let host = match hosts.entry(key) {
                Entry::Occupied(entry) => entry.into_mut(),
                Entry::Vacant(entry) => entry.insert(Host {
                    name: name.to_owned(),
                    endpoint: endpoint.to_owned(),
                    before: Coverage::default(),
                    after: Coverage::default(),
                    verdicts: HostVerdicts::new(Outcome::Inconclusive, Outcome::Inconclusive, true),
                }),
            };
            let (outcome, checks) = match &review {
                Some(review) => review
                    .round_report(index)
                    .and_then(|report| report.host_verdict(host_index))
                    .context("The policy recheck is missing an archived host result")?,
                None => (checked_host.outcome, checked_host.checks()),
            };
            side(host).record(
                HostRound {
                    round_index: index,
                    host_index,
                },
                &completed_at,
                outcome,
                checks,
            );
        }
    }
    let policy_recheck = review.map(|review| review.verdict());
    Ok((
        Scope {
            has_baseline: evidence.baseline_report().is_some(),
            watch: evidence.summary,
            samples_completed,
            policy_recheck,
        },
        inputs,
    ))
}

impl Host {
    fn write_markdown(&self, output: &mut impl Write) -> io::Result<()> {
        writeln!(output, "\n## {}\n", markdown_literal(&self.title()))?;
        writeln!(output, "- {}", markdown_literal(&self.verdict_caption()))?;
        for caption in self.captions() {
            writeln!(output, "- {}", markdown_literal(&caption))?;
        }
        for side in [ArchiveSide::Before, ArchiveSide::After] {
            for peak in self.peak_lines(side) {
                let detail = format!("{} peak · {}", side.label(), peak.text);
                writeln!(output, "- {}", markdown_literal(&detail))?;
            }
        }
        Ok(())
    }

    pub fn title(&self) -> String {
        format!("{} · {}", safe_text(&self.name), safe_text(&self.endpoint))
    }

    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn verdict_caption(&self) -> String {
        format!(
            "{} · Before {} · After {}",
            self.verdicts.change.label(),
            self.verdicts.before_outcome.label(),
            self.verdicts.after_outcome.label(),
        )
    }

    pub fn breached(&self) -> bool {
        self.before.exceeded > 0 || self.after.exceeded > 0
    }

    pub fn breach_location(&self, side: ArchiveSide) -> Option<BreachLocation> {
        let breach = side
            .pick([&self.before, &self.after])
            .first_breach
            .as_ref()?;
        Some(HostRound {
            round_index: breach.round - 1,
            host_index: breach.host_index,
        })
    }

    pub fn has_outcome_gap(&self, side: ArchiveSide) -> bool {
        side.pick([&self.before, &self.after]).has_outcome_gap()
    }

    pub fn peak_lines(&self, side: ArchiveSide) -> impl Iterator<Item = PeakLine> + '_ {
        let results = side.pick([&self.before, &self.after]);
        results.peaks.lines(results.recorded_rounds(), true)
    }

    pub fn captions(&self) -> [String; 2] {
        [("Before", &self.before), ("After", &self.after)]
            .map(|(label, coverage)| coverage.caption(label, true))
    }
}

impl Coverage {
    fn caption(&self, label: &str, include_time: bool) -> String {
        if self.recorded_rounds() == 0 {
            return format!("{label} · No recorded rounds");
        }
        let breach = self
            .first_breach
            .as_ref()
            .map_or_else(String::new, |entry| {
                let time = if include_time {
                    format!(" · {}", local_time(&entry.completed_at))
                } else {
                    String::new()
                };
                format!(
                    " · First breach in round {}{time} · {}",
                    entry.round,
                    entry.checks.caption()
                )
            });
        format!(
            "{label} · {} passed · {} exceeded · {} inconclusive · {} absent{breach}",
            self.passed, self.exceeded, self.inconclusive, self.absent
        )
    }

    fn watch_outcome(&self, requested: u64) -> Outcome {
        if self.exceeded > 0 {
            Outcome::Exceeded
        } else if self.passed as u64 == requested {
            Outcome::Passed
        } else {
            Outcome::Inconclusive
        }
    }

    fn recorded_rounds(&self) -> usize {
        self.passed + self.exceeded + self.inconclusive + self.absent
    }

    fn has_outcome_gap(&self) -> bool {
        self.inconclusive > 0 || self.absent > 0 || self.recorded_rounds() == 0
    }

    fn record(
        &mut self,
        location: HostRound,
        completed_at: &Arc<str>,
        outcome: Outcome,
        checks: &Checks,
    ) {
        self.peaks.record(checks, location, completed_at);
        match outcome {
            Outcome::Passed => self.passed += 1,
            Outcome::Inconclusive => self.inconclusive += 1,
            Outcome::Exceeded => {
                self.exceeded += 1;
                self.first_breach.get_or_insert_with(|| Breach {
                    round: location.round_index + 1,
                    completed_at: completed_at.to_string(),
                    checks: checks.clone(),
                    host_index: location.host_index,
                });
            }
        }
    }

    fn finish(&mut self, rounds: usize, limits: Limits) {
        self.absent = rounds - self.passed - self.exceeded - self.inconclusive;
        self.peaks.note_limits(limits);
    }
}

#[cfg(test)]
mod tests {
    use super::Coverage;

    #[test]
    fn outcome_gaps_distinguish_missing_results_from_decisive_breaches() {
        let coverage = |passed, exceeded, inconclusive, absent| Coverage {
            passed,
            exceeded,
            inconclusive,
            absent,
            ..Coverage::default()
        };
        assert!(coverage(0, 0, 0, 0).has_outcome_gap());
        assert!(coverage(1, 0, 0, 1).has_outcome_gap());
        assert!(coverage(1, 1, 1, 0).has_outcome_gap());
        assert!(!coverage(0, 1, 0, 0).has_outcome_gap());
        assert!(!coverage(1, 1, 0, 0).has_outcome_gap());
    }
}
