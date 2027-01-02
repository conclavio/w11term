use super::{
    comparison::{self, Limits},
    report,
};
use crate::{diagnostic_text::safe_text, ssh::health::saved::read_bounded};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{io, io::Write, path::Path};

pub(in crate::ssh::health) const KIND: &str = "w11term-ssh-group-health-rollout-setup";
const VERSION: u32 = 1;
pub(in crate::ssh::health) const MAX_BYTES: u64 = report::MAX_BYTES + 64 * 1024;
const TOO_LARGE: &str = "SSH group Health rollout setup exceeds 8 MiB plus 64 KiB";

#[derive(Clone, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct NamedPolicy {
    pub name: String,
    pub limits: Limits,
}

impl NamedPolicy {
    pub fn load(path: &Path) -> Result<Self> {
        Self::for_file(path, Limits::load_policy(path)?)
    }

    pub fn for_file(path: &Path, limits: Limits) -> Result<Self> {
        let name = path.file_name().context("The policy needs a file name")?;
        Self {
            name: name.to_string_lossy().into_owned(),
            limits,
        }
        .validate()
    }

    pub fn limits_caption(&self) -> String {
        self.limits.caption()
    }

    pub fn validate(mut self) -> Result<Self> {
        self.name = safe_text(&self.name).replace('\t', "\\t");
        ensure!(
            !self.name.trim().is_empty() && self.name.len() <= 4096,
            "Expected a rollout policy name of 1 to 4096 bytes"
        );
        self.limits.validate()?;
        Ok(self)
    }
}

#[derive(Deserialize)]
struct Marker {
    kind: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Setup<B> {
    kind: String,
    schema_version: u32,
    baseline: B,
    policy: NamedPolicy,
}

#[derive(Serialize)]
pub struct Summary<'a> {
    kind: &'static str,
    schema_version: u32,
    baseline: comparison::Check,
    baseline_sha256: String,
    roster_sha256: String,
    policy: &'a NamedPolicy,
    sampled_hosts: usize,
    hosts: Vec<HostSummary<'a>>,
}

#[derive(Serialize)]
struct HostSummary<'a> {
    name: &'a str,
    endpoint: &'a str,
    sampled: bool,
}

pub fn summarize<'a>(baseline: &'a report::Report, policy: &'a NamedPolicy) -> Result<Summary<'a>> {
    let hosts: Vec<_> = baseline
        .hosts()
        .iter()
        .map(|host| HostSummary {
            name: &host.name,
            endpoint: &host.endpoint,
            sampled: host.reading.is_some(),
        })
        .collect();
    Ok(Summary {
        kind: KIND,
        schema_version: VERSION,
        baseline: comparison::Check::new(baseline)?,
        baseline_sha256: comparison::baseline_digest(baseline)?,
        roster_sha256: baseline.rollout_roster_digest()?,
        policy,
        sampled_hosts: hosts.iter().filter(|host| host.sampled).count(),
        hosts,
    })
}

/// Open a portable setup or an ordinary saved baseline report.
pub fn load(path: &Path) -> Result<(report::Report, Option<NamedPolicy>)> {
    parse(&read_bounded(path, MAX_BYTES, TOO_LARGE)?)
}

pub fn load_setup(path: &Path) -> Result<(report::Report, NamedPolicy)> {
    let (baseline, policy) = load(path)?;
    let policy =
        policy.context("This operation requires a saved rollout setup with an embedded policy")?;
    baseline.rollout_roster()?;
    Ok((baseline, policy))
}

fn parse(bytes: &[u8]) -> Result<(report::Report, Option<NamedPolicy>)> {
    let marker: Marker =
        serde_json::from_slice(bytes).context("Invalid SSH group Health rollout baseline")?;
    if marker.kind != KIND {
        ensure!(
            bytes.len() as u64 <= report::MAX_BYTES,
            "SSH group Health report exceeds 8 MiB"
        );
        return Ok((report::Report::parse(bytes)?, None));
    }
    let setup: Setup<report::Report> =
        serde_json::from_slice(bytes).context("Invalid SSH group Health rollout setup")?;
    ensure!(
        setup.schema_version == VERSION,
        "Expected a version 1 SSH group Health rollout setup"
    );
    setup
        .baseline
        .validate()
        .context("Invalid rollout setup baseline")?;
    let policy = setup
        .policy
        .validate()
        .context("Invalid rollout setup policy")?;
    Ok((setup.baseline, Some(policy)))
}

pub fn write(
    baseline: &report::Report,
    policy: NamedPolicy,
    mut output: impl Write,
) -> io::Result<()> {
    baseline.validate().map_err(io::Error::other)?;
    baseline.rollout_roster().map_err(io::Error::other)?;
    let setup = Setup {
        kind: KIND.into(),
        schema_version: VERSION,
        baseline,
        policy: policy.validate().map_err(io::Error::other)?,
    };
    let bytes = serde_json::to_vec(&setup)?;
    if bytes.len() as u64 >= MAX_BYTES {
        return Err(io::Error::other(TOO_LARGE));
    }
    output.write_all(&bytes)?;
    output.write_all(b"\n")?;
    output.flush()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ssh::health::group::Reading;
    use chrono::DateTime;

    #[test]
    fn setup_round_trips_exact_inputs_and_validates_both_versions() {
        let now = DateTime::parse_from_rfc3339("2026-11-19T17:25:00-08:00").unwrap();
        let reading = Reading {
            cpu_percent: Some(25),
            memory_used: 1_073_741_825,
            memory_total: 2_147_483_648,
            load_one_minute: 0.125,
            root_space: None,
            root_inodes: None,
            uptime_seconds: 1,
            sampled_at: now,
        };
        let baseline = report::Report::new(
            "Canaries",
            now,
            now,
            report::Sort::Roster,
            vec![report::Host::new(
                7,
                "West",
                None,
                "user@west.example:22",
                Ok(&reading),
            )],
        );
        let limits = Limits {
            cpu_increase_hundredths_pp: Some(125),
            memory_used_increase_bytes: Some(u64::MAX),
            root_available_drop_bytes: Some(77),
            root_free_drop_inodes: Some(0),
            load_increase_thousandths: Some(0),
        };
        let mut bytes = Vec::new();
        write(
            &baseline,
            NamedPolicy {
                name: "canary.json".into(),
                limits,
            },
            &mut bytes,
        )
        .unwrap();
        let (reopened, policy) = parse(&bytes).unwrap();
        assert_eq!(
            serde_json::to_value(&reopened).unwrap(),
            serde_json::to_value(&baseline).unwrap()
        );
        let policy = policy.unwrap();
        assert_eq!(policy.name, "canary.json");
        assert!(policy.limits == limits);

        let document = serde_json::from_slice::<serde_json::Value>(&bytes).unwrap();
        for (path, replacement) in [
            ("/schema_version", serde_json::json!(2)),
            ("/baseline/schema_version", serde_json::json!(2)),
            ("/policy/limits", serde_json::json!({})),
        ] {
            let mut invalid = document.clone();
            *invalid.pointer_mut(path).unwrap() = replacement;
            assert!(
                parse(&serde_json::to_vec(&invalid).unwrap()).is_err(),
                "{path}"
            );
        }
        bytes.clear();
        baseline.write(&mut bytes).unwrap();
        assert!(parse(&bytes).unwrap().1.is_none());
    }
}
