//! A separate, on-demand read. Ordinary Health snapshots never require systemd.
use super::{Target, check_with};
use crate::ssh::{health::ServiceUnit, triage};
use anyhow::{Context, Result, ensure};
use std::{collections::BTreeSet, time::Duration};
use tokio::sync::oneshot;

const PROBE: &str = r#"# w11term-group-failed-services-v1
export LC_ALL=C SYSTEMD_COLORS=0 SYSTEMD_URLIFY=0
printf 'w11term-group-failed-services-v1\n'
systemctl --system --no-pager --no-legend --plain --full --type=service --state=failed list-units || exit $?
printf 'end\n'
"#;
const MAX_UNITS: usize = 256;
pub type Results = super::Results<Vec<ServiceUnit>>;

pub fn check_blocking(
    targets: Vec<(u64, Target)>,
    cancel: oneshot::Receiver<()>,
) -> Result<Results> {
    check_with(targets, cancel, read)
}

async fn read(target: Target) -> Result<Vec<ServiceUnit>> {
    let bytes = target
        .read_on_connection(
            "SSH failed services",
            format!("/bin/sh -c {}", triage::quote(PROBE)),
            Duration::from_secs(7),
            128 * 1024,
            false,
        )
        .await?;
    parse(&bytes)
}

fn parse(bytes: &[u8]) -> Result<Vec<ServiceUnit>> {
    let mut lines = std::str::from_utf8(bytes)
        .context("Invalid systemd service list")?
        .lines();
    ensure!(
        lines.next() == Some("w11term-group-failed-services-v1")
            && lines.next_back() == Some("end"),
        "Incomplete systemd service list"
    );
    let mut units = BTreeSet::new();
    for line in lines {
        let mut fields = line.split_ascii_whitespace();
        let name = fields.next().context("Missing systemd service name")?;
        // UNIT LOAD ACTIVE SUB DESCRIPTION. Descriptions are arbitrary host text.
        ensure!(
            fields.next().is_some() && fields.next() == Some("failed") && fields.next().is_some(),
            "Unexpected systemd service state"
        );
        ensure!(
            units.insert(ServiceUnit::parse_instance(name)?),
            "Duplicate systemd service"
        );
        ensure!(
            units.len() <= MAX_UNITS,
            "More than {MAX_UNITS} failed services"
        );
    }
    Ok(units.into_iter().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_complete_empty_list_means_no_failures() {
        assert!(
            parse(b"w11term-group-failed-services-v1\nend\n")
                .unwrap()
                .is_empty()
        );
        for invalid in [
            "",
            "end\n",
            "w11term-group-failed-services-v1\n",
            "w11term-group-failed-services-v1\nend\nunexpected\n",
        ] {
            assert!(parse(invalid.as_bytes()).is_err());
        }
    }

    fn list(body: &str) -> Result<Vec<ServiceUnit>> {
        parse(format!("w11term-group-failed-services-v1\n{body}end\n").as_bytes())
    }

    #[test]
    fn sort_specific_failed_units_and_ignore_descriptions() {
        let units = list("  worker@demo.service loaded failed failed Worker description\nbackup.service not-found failed failed\n").unwrap();
        assert_eq!(
            units.iter().map(ServiceUnit::name).collect::<Vec<_>>(),
            ["backup.service", "worker@demo.service"]
        );
    }

    #[test]
    fn reject_ambiguous_or_oversized_failure_lists() {
        for row in [
            "a.service loaded active running",
            "a.service loaded failed",
            "a@.service loaded failed failed",
            "a.timer loaded failed failed",
            "a.service loaded failed failed\na.service loaded failed failed",
        ] {
            assert!(list(&format!("{row}\n")).is_err(), "{row}");
        }
        let rows = (0..=MAX_UNITS)
            .map(|i| format!("s{i}.service loaded failed failed\n"))
            .collect::<String>();
        assert!(list(&rows).is_err());
    }
}
