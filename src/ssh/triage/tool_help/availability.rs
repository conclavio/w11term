use super::{Packages, Tool};
use crate::ssh::triage::{Target, quote};
use anyhow::{Context, Result, ensure};
use std::time::Duration;

const CHECKS: &[&str] = &[
    "perf", "tcpdump", "strace", "mpstat", "pidstat", "iostat", "sar", "vmstat", "free", "top",
    "uptime", "dmesg",
];
const HEADER: &str = "w11term-diagnostic-tools-v1";
const SCRIPT: &str = concat!(
    "# w11term-diagnostic-tools-v1\n",
    include_str!("../tool-probe.sh"),
    "\n",
    include_str!("availability.sh")
);

/// A read-only inventory. Availability does not imply permission to capture.
#[derive(Debug, serde::Serialize)]
pub struct DiagnosticTools {
    pub distribution: Option<&'static str>,
    pub available: Vec<&'static str>,
    pub missing: Vec<&'static str>,
    pub install_commands: Vec<String>,
}

impl Target {
    pub fn check_diagnostic_tools_blocking(mut self) -> Result<DiagnosticTools> {
        crate::ssh::NETWORK.block_on(self.check_diagnostic_tools())
    }

    pub(crate) async fn check_diagnostic_tools(&mut self) -> Result<DiagnosticTools> {
        let (stdout, _) = self
            .run_diagnostic(
                "SSH diagnostic tool check",
                format!(
                    "/bin/bash -c {} w11term-diagnostic-tools {}",
                    quote(SCRIPT),
                    CHECKS.join(" ")
                ),
                Duration::from_secs(8),
                1024,
            )
            .await?;
        parse(&stdout)
    }
}

fn parse(bytes: &[u8]) -> Result<DiagnosticTools> {
    let invalid = "Invalid SSH diagnostic tool response";
    let mut lines = std::str::from_utf8(bytes)?
        .strip_suffix('\n')
        .context(invalid)?
        .split('\n');
    let (header, fields) = lines
        .next()
        .context(invalid)?
        .split_once('\t')
        .context(invalid)?;
    ensure!(header == HEADER, "{invalid}");
    let packages = Packages::detect(fields)?;
    let mut report = DiagnosticTools {
        distribution: packages.map(|p| p.distro),
        available: vec![],
        missing: vec![],
        install_commands: vec![],
    };
    for &name in CHECKS {
        let (returned, present) = lines
            .next()
            .context(invalid)?
            .split_once('\t')
            .context(invalid)?;
        ensure!(
            returned == name && matches!(present, "0" | "1"),
            "{invalid}"
        );
        if present == "1" {
            report.available.push(name);
        } else {
            report.missing.push(name);
        }
    }
    ensure!(lines.next().is_none(), "{invalid}");
    if let Some(packages) = packages {
        for &name in &report.missing {
            let command = match name {
                "perf" => packages.command(Tool::Perf),
                "tcpdump" => packages.command(Tool::Tcpdump),
                "strace" => packages.command(Tool::Strace),
                "mpstat" | "pidstat" | "iostat" | "sar" => packages.install("sysstat"),
                "vmstat" | "free" | "top" | "uptime" => {
                    packages.install(if packages.installer == "apt-get install" {
                        "procps"
                    } else {
                        "procps-ng"
                    })
                }
                // dmesg can be split into different utility packages.
                _ => continue,
            };
            if !report.install_commands.contains(&command) {
                report.install_commands.push(command);
            }
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn response(fields: &str, missing: &[&str]) -> String {
        let mut result = format!("{HEADER}\t{fields}\n");
        for name in CHECKS {
            let present = u8::from(!missing.contains(name));
            result.push_str(&format!("{name}\t{present}\n"));
        }
        result
    }

    #[test]
    fn triage_programs_share_one_install_per_package() {
        let missing = [
            "strace", "mpstat", "pidstat", "iostat", "sar", "free", "top",
        ];
        let report = parse(response("ubuntu\tapt-get\t1000", &missing).as_bytes()).unwrap();
        assert_eq!(report.missing, missing);
        assert_eq!(report.distribution, Some("Ubuntu"));
        assert_eq!(
            report.available,
            ["perf", "tcpdump", "vmstat", "uptime", "dmesg"]
        );
        assert_eq!(
            report.install_commands,
            [
                "sudo apt-get install strace",
                "sudo apt-get install sysstat",
                "sudo apt-get install procps"
            ]
        );
        let rpm = parse(response("rocky\tdnf\t0", &missing).as_bytes()).unwrap();
        assert_eq!(
            rpm.install_commands,
            [
                "dnf install strace",
                "dnf install sysstat",
                "dnf install procps-ng"
            ]
        );
    }

    #[test]
    fn unfamiliar_hosts_still_get_results_without_untrusted_commands() {
        let report = parse(response("unknown\tapt-get\t0", &["perf"]).as_bytes()).unwrap();
        assert!(report.install_commands.is_empty());
        assert_eq!(report.missing, ["perf"]);
        assert!(report.distribution.is_none());
        let all = parse(response("debian\tapt-get\t0", &[]).as_bytes()).unwrap();
        assert_eq!(all.available, CHECKS);
        assert!(all.install_commands.is_empty());
    }

    #[test]
    fn reject_incomplete_repeated_or_extra_rows_before_offering_suggestions() {
        let good = response("debian\tapt-get\t0", &["perf"]);
        for bad in [
            good.replace("perf\t0", "strace\t0"),
            good.replace("perf\t0", "perf\t2"),
            good.replace("tcpdump\t1\n", ""),
            good.replace("perf\t0", "perf;other\t0"),
            good.trim_end().to_owned(),
            format!("{good}extra\t0\n"),
        ] {
            assert!(parse(bad.as_bytes()).is_err());
        }
    }
}
