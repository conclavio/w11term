//! Compare the already displayed host checks without exporting identities.
use super::*;
use std::collections::BTreeMap;
use std::fmt::Write;
use w11term::control::SftpDeploymentFindings;

// No host labels, deployment roots, policy files or raw transport errors
// cross into the formatter. Ordinals follow the order frozen at check time.
struct Host<'a> {
    status: Option<Status>,
    findings: Option<&'a SftpDeploymentFindings>,
    evidence_failed: bool,
}

impl Completed {
    pub(super) fn review_text(&self) -> String {
        let hosts = self.batch.targets.iter().map(|row| Host {
            status: row.check.as_ref().map(|check| check.status),
            findings: row.check.as_ref().and_then(|check| check.findings.as_ref()),
            evidence_failed: row.check.is_some() && row.error.is_some(),
        });
        let mut text = summary(self.batch.status, hosts);
        match &self.compared {
            Some(Ok(comparison)) => {
                let _ = write!(text, "\n{}", comparison.opened.comparison.regression_gate);
            }
            Some(Err(_)) => text.push_str("\nEarlier deployment comparison unavailable."),
            None => {}
        }
        if matches!(self.archive, Some(Err(_))) {
            text.push_str("\nDeployment evidence ZIP could not be saved.");
        }
        text
    }
}

fn summary<'a>(status: Status, hosts: impl Iterator<Item = Host<'a>>) -> String {
    let (mut passed, mut exceeded, mut inconclusive, mut unavailable) = (0, 0, 0, 0);
    let mut rows = String::new();
    let mut groups = BTreeMap::<String, (usize, Vec<usize>)>::new();
    for (index, host) in hosts.enumerate() {
        let number = index + 1;
        let Some(outcome) = host.status else {
            unavailable += 1;
            let _ = write!(rows, "\nHost {number} · Could not check");
            continue;
        };
        match outcome {
            Status::Passed => passed += 1,
            Status::Exceeded => exceeded += 1,
            Status::Inconclusive => inconclusive += 1,
        }
        let _ = write!(rows, "\nHost {number} · {}", status_label(&outcome));
        if host.evidence_failed {
            rows.push_str(" · Evidence could not be saved");
        }
        let Some(findings) = host.findings else {
            rows.push_str(" · Findings unavailable");
            continue;
        };
        let _ = write!(rows, " · {}", findings.summary);
        if findings.has_more {
            let _ = write!(rows, " · First {} findings only", findings.entries.len());
        }
        for finding in &findings.entries {
            let order = groups.len();
            let (_, members) = groups
                .entry(finding.analysis_line())
                .or_insert_with(|| (order, Vec::new()));
            if members.last() != Some(&number) {
                members.push(number);
            }
        }
    }
    let mut text = format!(
        "SSH group deployment check · {}\n{passed} passed · {exceeded} exceeded policy · {inconclusive} inconclusive · {unavailable} could not be checked\nHosts are numbered in roster order. All use the same baseline and policy.{rows}",
        status_label(&status),
    );
    if !groups.is_empty() {
        text.push_str("\n\nRecorded findings grouped by host number. Paths are relative.");
        let mut lines: Vec<_> = groups.into_iter().collect();
        // Surface common findings first. Keep the original priority for ties.
        lines.sort_unstable_by_key(|(_, (order, members))| {
            (std::cmp::Reverse(members.len()), *order)
        });
        for (line, (_, members)) in lines {
            let label = if members.len() == 1 { "Host" } else { "Hosts" };
            let ids = members
                .iter()
                .map(usize::to_string)
                .collect::<Vec<_>>()
                .join(", ");
            let _ = write!(text, "\n{label} {ids} · {line}");
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use w11term::sftp::folder_check::Finding;

    #[test]
    fn repeated_findings_keep_host_numbers_and_omit_source_values() {
        let path = || Finding::Path {
            reason: "Changed path",
            relative: "config\nnew".into(),
        };
        let first = SftpDeploymentFindings {
            summary: "5 paths observed · 2 changed · Limit 1".into(),
            entries: vec![
                Finding::Source {
                    subject: "Current folder",
                    missing: false,
                    values: "/srv/private".into(),
                },
                path(),
                path(),
            ],
            has_more: true,
        };
        let other = SftpDeploymentFindings {
            summary: "1 path observed · 1 changed · Limit 1".into(),
            entries: vec![path()],
            has_more: false,
        };
        let output = summary(
            Status::Exceeded,
            [
                Host {
                    status: Some(Status::Exceeded),
                    findings: Some(&first),
                    evidence_failed: false,
                },
                Host {
                    status: None,
                    findings: None,
                    evidence_failed: false,
                },
                Host {
                    status: Some(Status::Passed),
                    findings: Some(&other),
                    evidence_failed: true,
                },
                Host {
                    status: Some(Status::Inconclusive),
                    findings: None,
                    evidence_failed: false,
                },
            ]
            .into_iter(),
        );
        assert!(
            output
                .contains("1 passed · 1 exceeded policy · 1 inconclusive · 1 could not be checked")
        );
        assert!(
            output.contains("Host 1 · Policy exceeded") && output.contains("First 3 findings only")
        );
        assert!(output.contains("Host 2 · Could not check"));
        assert!(output.contains("Host 3 · Passed · Evidence could not be saved"));
        assert!(output.contains("Host 4 · Inconclusive · Findings unavailable"));
        assert_eq!(output.matches("Changed path").count(), 1);
        let shared = output
            .find(r#"Hosts 1, 3 · Changed path · "config\nnew""#)
            .unwrap();
        assert!(
            shared
                < output
                    .find("Host 1 · Current folder differs from policy")
                    .unwrap()
        );
        assert!(!output.contains("/srv/private"));
    }
}
