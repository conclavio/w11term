use super::{Evidence, Summary, local_time};
use crate::{
    diagnostic_text::{markdown_literal, safe_text},
    ssh::{
        Endpoint,
        health::{
            group::comparison::{Checks, SavedHostReview},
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
};

mod archive;
pub use archive::ArchiveSide;
use archive::Source;
pub(in crate::ssh::health) use archive::{ARCHIVE_KIND, ARCHIVE_MAX_BYTES};

#[derive(Serialize)]
pub struct Comparison {
    kind: &'static str,
    schema_version: u32,
    before: Scope,
    after: Scope,
    baseline_match: bool,
    limits_match: bool,
    hosts: Vec<Host>,
    #[serde(skip)]
    labels: [String; 2],
    #[serde(skip)]
    sources: Option<[Source; 2]>,
}

#[derive(Serialize)]
struct Scope {
    watch: Summary,
    samples_completed: usize,
}

#[derive(Serialize)]
pub struct Host {
    name: String,
    endpoint: String,
    before: Coverage,
    after: Coverage,
}

#[derive(Default, Serialize)]
struct Coverage {
    passed: usize,
    exceeded: usize,
    inconclusive: usize,
    absent: usize,
    first_breach: Option<Breach>,
}

#[derive(Serialize)]
struct Breach {
    round: usize,
    completed_at: String,
    checks: Checks,
}

impl Comparison {
    pub fn open(before: &Path, after: &Path) -> Result<Self> {
        let labels = [before, after].map(|path| {
            path.file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy()
                .into_owned()
        });
        Self::build(labels, |side| {
            let path = match side {
                ArchiveSide::Before => before,
                ArchiveSide::After => after,
            };
            let (evidence, source) = Source::open(path)?;
            Ok((evidence, Some(source)))
        })
    }

    fn build(
        labels: [String; 2],
        mut read: impl FnMut(ArchiveSide) -> Result<(Evidence, Option<Source>)>,
    ) -> Result<Self> {
        let mut hosts = BTreeMap::new();
        let (before, before_source) =
            read(ArchiveSide::Before).context("Loading the Before Health watch")?;
        let before = collect(before, &mut hosts, |host| &mut host.before)?;
        let (after, after_source) =
            read(ArchiveSide::After).context("Loading the After Health watch")?;
        let after = collect(after, &mut hosts, |host| &mut host.after)?;
        let baseline_match = before.watch.baseline_sha256 == after.watch.baseline_sha256
            && before.watch.baseline.same_source(&after.watch.baseline);
        let limits_match = before.watch.limits == after.watch.limits;
        let hosts = hosts
            .into_values()
            .map(|mut host| {
                host.before.set_absent(before.samples_completed);
                host.after.set_absent(after.samples_completed);
                host
            })
            .collect();
        Ok(Self {
            kind: "w11term-ssh-group-health-watch-comparison",
            schema_version: 1,
            before,
            after,
            baseline_match,
            limits_match,
            hosts,
            labels,
            sources: before_source
                .zip(after_source)
                .map(|(before, after)| [before, after]),
        })
    }

    pub fn source_labels(&self) -> [&str; 2] {
        self.labels.each_ref().map(String::as_str)
    }

    pub fn can_save_archive(&self) -> bool {
        self.sources.is_some()
    }

    pub fn hosts(&self) -> &[Host] {
        &self.hosts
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
        captions
    }

    pub fn write_json(&self, output: impl Write) -> io::Result<()> {
        let mut output = BufWriter::new(output);
        serde_json::to_writer_pretty(&mut output, self)?;
        writeln!(output)?;
        output.flush()
    }

    pub fn write_markdown(&self, mut output: impl Write) -> io::Result<()> {
        writeln!(output, "# SSH group Health watch comparison\n")?;
        for caption in self
            .captions()
            .into_iter()
            .chain(self.timing_captions())
            .chain(self.policy_captions())
        {
            writeln!(output, "- {}", markdown_literal(&caption))?;
        }
        if self.hosts.is_empty() {
            writeln!(output, "\nNo completed host checks.")?;
        }
        for host in &self.hosts {
            writeln!(output, "\n## {}\n", markdown_literal(&host.title()))?;
            for caption in host.captions() {
                writeln!(output, "- {}", markdown_literal(&caption))?;
            }
        }
        Ok(())
    }

    fn sides(&self) -> [(&'static str, &Scope); 2] {
        [("Before", &self.before), ("After", &self.after)]
    }
}

fn collect(
    evidence: Evidence,
    hosts: &mut BTreeMap<Endpoint, Host>,
    side: impl Fn(&mut Host) -> &mut Coverage,
) -> Result<Scope> {
    let samples_completed = evidence.rounds.len();
    for (index, round) in evidence.rounds.into_iter().enumerate() {
        for checked_host in round.hosts() {
            let (name, endpoint) = checked_host.identity();
            let key = Endpoint::from_display(endpoint).context("Invalid SSH endpoint in watch")?;
            let host = match hosts.entry(key) {
                Entry::Occupied(entry) => entry.into_mut(),
                Entry::Vacant(entry) => entry.insert(Host {
                    name: name.to_owned(),
                    endpoint: endpoint.to_owned(),
                    before: Coverage::default(),
                    after: Coverage::default(),
                }),
            };
            side(host).record(index + 1, round.current_completed_at(), checked_host);
        }
    }
    Ok(Scope {
        watch: evidence.summary,
        samples_completed,
    })
}

impl Host {
    pub fn title(&self) -> String {
        format!("{} · {}", safe_text(&self.name), safe_text(&self.endpoint))
    }

    pub fn breached(&self) -> bool {
        self.before.exceeded > 0 || self.after.exceeded > 0
    }

    pub fn captions(&self) -> [String; 2] {
        [("Before", &self.before), ("After", &self.after)].map(|(label, coverage)| {
            let breach = coverage
                .first_breach
                .as_ref()
                .map_or_else(String::new, |entry| {
                    format!(
                        " · First breach in round {} · {} · {}",
                        entry.round,
                        local_time(&entry.completed_at),
                        entry.checks.caption()
                    )
                });
            format!(
                "{label} · {} passed · {} exceeded · {} inconclusive · {} absent{breach}",
                coverage.passed, coverage.exceeded, coverage.inconclusive, coverage.absent
            )
        })
    }
}

impl Coverage {
    fn record(&mut self, round: usize, completed_at: &str, host: &SavedHostReview) {
        match host.outcome {
            Outcome::Passed => self.passed += 1,
            Outcome::Inconclusive => self.inconclusive += 1,
            Outcome::Exceeded => {
                self.exceeded += 1;
                self.first_breach.get_or_insert_with(|| Breach {
                    round,
                    completed_at: completed_at.to_owned(),
                    checks: host.checks().clone(),
                });
            }
        }
    }

    fn set_absent(&mut self, rounds: usize) {
        self.absent = rounds - self.passed - self.exceeded - self.inconclusive;
    }
}
