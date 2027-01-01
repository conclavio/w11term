use super::{Packages, Tool};
use crate::ssh::triage::{PROBES, Target, quote};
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
    #[serde(skip)]
    packages: Option<Packages>,
}

impl DiagnosticTools {
    /// Resolve only reviewed triage IDs. The two network checks share sar.
    pub fn triage_tool(probe_id: &str) -> Option<&'static str> {
        let &(id, ..) = PROBES.iter().find(|(id, ..)| *id == probe_id)?;
        Some(match id {
            "sar-dev" | "sar-tcp" => "sar",
            _ => id,
        })
    }

    /// Find the exact local suggestion for a tool missing from this inventory.
    pub fn install_index(&self, tool: &str) -> Option<usize> {
        if !self.missing.contains(&tool) {
            return None;
        }
        let packages = self.packages?;
        let expected = packages.install(&[packages.package_for(tool)?]);
        self.install_commands
            .iter()
            .position(|cmd| *cmd == expected)
    }

    /// Offer one installer invocation when at least two distinct suggestions apply.
    /// The two perf arguments on older Ubuntu releases count as one suggestion.
    pub fn combined_install_command(&self) -> Option<String> {
        let packages = self.packages?;
        let missing = packages.for_missing(&self.missing);
        (missing.len() > 1).then(|| packages.install(&missing))
    }
}

impl Packages {
    fn for_missing(self, missing: &[&str]) -> Vec<&'static str> {
        let mut packages = Vec::new();
        for name in missing {
            if let Some(package) = self.package_for(name)
                && !packages.contains(&package)
            {
                packages.push(package);
            }
        }
        packages
    }

    fn package_for(self, name: &str) -> Option<&'static str> {
        Some(match name {
            "perf" => self.package(Tool::Perf),
            "tcpdump" => self.package(Tool::Tcpdump),
            "strace" => self.package(Tool::Strace),
            "mpstat" | "pidstat" | "iostat" | "sar" => "sysstat",
            "vmstat" | "free" | "top" | "uptime" => {
                if self.installer == "apt-get install" {
                    "procps"
                } else {
                    "procps-ng"
                }
            }
            // dmesg can be split into different utility packages.
            _ => return None,
        })
    }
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
        packages,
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
        report.install_commands = packages
            .for_missing(&report.missing)
            .into_iter()
            .map(|package| packages.install(&[package]))
            .collect();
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
    fn only_exact_triage_probe_ids_resolve_to_inventory_tools() {
        for (id, command, _) in PROBES {
            let name = DiagnosticTools::triage_tool(id).unwrap();
            assert!(CHECKS.contains(&name));
            assert_eq!(Some(name), command.split_ascii_whitespace().next());
        }
        for id in ["", "sar", "sar-dev ", "sar-other", "perf", "mpstat -P ALL"] {
            assert_eq!(DiagnosticTools::triage_tool(id), None);
        }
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
        assert_eq!(
            report.combined_install_command().as_deref(),
            Some("sudo apt-get install strace sysstat procps")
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
        for inventory in [&report, &rpm] {
            assert_eq!(inventory.install_index("strace"), Some(0));
            for name in ["mpstat", "pidstat", "iostat", "sar"] {
                assert_eq!(inventory.install_index(name), Some(1));
            }
            for name in ["free", "top"] {
                assert_eq!(inventory.install_index(name), Some(2));
            }
            // Other procps programs are already available.
            for name in ["vmstat", "uptime", "procps", "sar-dev", "stat", "sar "] {
                assert_eq!(inventory.install_index(name), None);
            }
        }
    }

    #[test]
    fn ubuntu_linux_perf_uses_its_display_name_and_keeps_other_packages() {
        let wire = response(
            "ubuntu-linux-perf\tapt-get\t1000",
            &["perf", "tcpdump", "strace", "mpstat", "top"],
        );
        let report = parse(wire.as_bytes()).unwrap();
        assert_eq!(report.distribution, Some("Ubuntu"));
        assert_eq!(report.install_index("perf"), Some(0));
        assert_eq!(
            report.install_commands[0],
            "sudo apt-get install linux-perf"
        );
        assert_eq!(
            report.combined_install_command().as_deref(),
            Some("sudo apt-get install linux-perf tcpdump strace sysstat procps")
        );
        let wire = response("ubuntu-linux-perf\tapt-get\t0", &["perf"]);
        let root = parse(wire.as_bytes()).unwrap();
        assert_eq!(root.install_commands, ["apt-get install linux-perf"]);
        assert!(root.combined_install_command().is_none());
    }

    #[test]
    fn combined_install_uses_one_local_installer_and_distinct_packages_in_probe_order() {
        for (fields, expected) in [
            (
                "ubuntu\tapt-get\t1000",
                r#"sudo apt-get install linux-tools-common "linux-tools-$(uname -r)" tcpdump strace sysstat procps"#,
            ),
            (
                "debian\tapt-get\t0",
                "apt-get install linux-perf tcpdump strace sysstat procps",
            ),
            (
                "arch\tpacman\t0",
                "pacman -S perf tcpdump strace sysstat procps-ng",
            ),
            (
                "rocky\tdnf\t1000",
                "sudo dnf install perf tcpdump strace sysstat procps-ng",
            ),
            (
                "rhel\tyum\t0",
                "yum install perf tcpdump strace sysstat procps-ng",
            ),
        ] {
            let mut report = parse(response(fields, CHECKS).as_bytes()).unwrap();
            assert_eq!(report.combined_install_command().as_deref(), Some(expected));
            assert_eq!(report.install_commands.len(), 5);
            assert_eq!(report.install_index("dmesg"), None);
            // The combined line must never be assembled from rendered commands.
            report.install_commands[0].push_str("; extra");
            assert_eq!(report.combined_install_command().as_deref(), Some(expected));
        }
    }

    #[test]
    fn no_combined_install_for_unknown_hosts_or_one_mapped_package() {
        for (fields, missing) in [
            ("unknown\tapt-get\t0", &["strace", "tcpdump"][..]),
            ("ubuntu\tapt-get\t0", &["perf", "dmesg"]),
            (
                "debian\tapt-get\t0",
                &["mpstat", "pidstat", "iostat", "sar"],
            ),
            ("fedora\tdnf\t1000", &[]),
        ] {
            let report = parse(response(fields, missing).as_bytes()).unwrap();
            assert!(report.combined_install_command().is_none());
        }
    }

    #[test]
    fn install_lookup_requires_the_complete_suggestion_and_keeps_wire_fields() {
        let mut report =
            parse(response("debian\tapt-get\t0", &["vmstat", "dmesg"]).as_bytes()).unwrap();
        assert_eq!(report.install_index("dmesg"), None);
        assert_eq!(report.install_index("vmstat"), Some(0));
        assert_eq!(
            serde_json::to_value(&report).unwrap(),
            serde_json::json!({
                "distribution": "Debian",
                "available": report.available,
                "missing": ["vmstat", "dmesg"],
                "install_commands": ["apt-get install procps"],
            })
        );
        report.install_commands[0].push_str("-ng");
        assert_eq!(report.install_index("vmstat"), None);
    }

    #[test]
    fn unfamiliar_hosts_still_get_results_without_untrusted_commands() {
        let report = parse(response("unknown\tapt-get\t0", &["perf"]).as_bytes()).unwrap();
        assert!(report.install_commands.is_empty());
        assert_eq!(report.missing, ["perf"]);
        assert_eq!(report.install_index("perf"), None);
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
