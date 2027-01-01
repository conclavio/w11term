//! Local install suggestions. The remote replies identify the OS, package
//! manager and effective UID. Every word of the command comes from local code.
use anyhow::{Result, bail, ensure};
use std::fmt;

mod availability;
pub use availability::DiagnosticTools;

pub(super) fn with_probe(script: &str) -> String {
    script.replacen("# w11term-tool-probe", include_str!("tool-probe.sh"), 1)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Tool {
    Perf,
    Strace,
    Tcpdump,
}

impl Tool {
    fn name(self) -> &'static str {
        match self {
            Self::Perf => "perf",
            Self::Strace => "strace",
            Self::Tcpdump => "tcpdump",
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Packages {
    distro: &'static str,
    installer: &'static str,
    perf: &'static str,
    root: bool,
}

impl Packages {
    fn detect(fields: &str) -> Result<Option<Self>> {
        let invalid = || anyhow::anyhow!("Invalid diagnostic package information");
        let (id, rest) = fields.split_once('\t').ok_or_else(invalid)?;
        let (manager, uid) = rest.split_once('\t').ok_or_else(invalid)?;
        ensure!(
            !uid.is_empty() && uid.bytes().all(|b| b.is_ascii_digit()),
            "Invalid diagnostic user ID"
        );
        let root = uid.parse::<u32>().map_err(|_| invalid())? == 0;
        let (distro, installer, perf) = match (id, manager) {
            ("ubuntu", "apt-get") => (
                "Ubuntu",
                "apt-get install",
                r#"linux-tools-common "linux-tools-$(uname -r)""#,
            ),
            ("ubuntu-linux-perf", "apt-get") => ("Ubuntu", "apt-get install", "linux-perf"),
            ("debian", "apt-get") => ("Debian", "apt-get install", "linux-perf"),
            ("arch", "pacman") => ("Arch Linux", "pacman -S", "perf"),
            (id, "dnf" | "yum") => (
                match id {
                    "rhel" => "Red Hat Enterprise Linux",
                    "rocky" => "Rocky Linux",
                    "almalinux" => "AlmaLinux",
                    "centos" => "CentOS",
                    "fedora" => "Fedora",
                    "ol" => "Oracle Linux",
                    _ => return Ok(None),
                },
                if manager == "dnf" {
                    "dnf install"
                } else {
                    "yum install"
                },
                "perf",
            ),
            _ => return Ok(None),
        };
        Ok(Some(Self {
            distro,
            installer,
            perf,
            root,
        }))
    }

    fn package(self, tool: Tool) -> &'static str {
        if tool == Tool::Perf {
            self.perf
        } else {
            tool.name()
        }
    }

    fn install(self, packages: &[&'static str]) -> String {
        let prefix = if self.root { "" } else { "sudo " };
        format!("{prefix}{} {}", self.installer, packages.join(" "))
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ToolUnavailable {
    tool: Tool,
    packages: Packages,
}

impl ToolUnavailable {
    pub fn install_command(self) -> String {
        self.packages.install(&[self.packages.package(self.tool)])
    }
}

impl fmt::Display for ToolUnavailable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} is missing or could not start on {}. Review this command before running it on the SSH host, then try again.\n{}",
            self.tool.name(),
            self.packages.distro,
            self.install_command()
        )
    }
}

impl std::error::Error for ToolUnavailable {}

pub(super) fn check_review(bytes: &[u8], tool: Tool) -> Result<()> {
    let marker = format!("w11term-{}-unavailable-v1\t", tool.name());
    let Some(payload) = bytes.strip_prefix(marker.as_bytes()) else {
        return Ok(());
    };
    let fields = std::str::from_utf8(payload)?
        .strip_suffix('\n')
        .ok_or_else(|| anyhow::anyhow!("Invalid {} availability response", tool.name()))?;
    let Some(packages) = Packages::detect(fields)? else {
        if tool == Tool::Perf {
            bail!(
                "perf is missing or could not start. Install perf for the running Linux kernel on the SSH host, check perf --version, then review again."
            );
        }
        bail!("Install {} on the SSH host, then try again.", tool.name());
    };
    Err(ToolUnavailable { tool, packages }.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unavailable(fields: &str) -> anyhow::Error {
        check_review(
            format!("w11term-perf-unavailable-v1\t{fields}\n").as_bytes(),
            Tool::Perf,
        )
        .unwrap_err()
    }

    #[test]
    fn commands_match_distro_package_manager_and_ssh_user() {
        for (fields, expected) in [
            (
                "ubuntu\tapt-get\t0",
                r#"apt-get install linux-tools-common "linux-tools-$(uname -r)""#,
            ),
            (
                "ubuntu-linux-perf\tapt-get\t0",
                "apt-get install linux-perf",
            ),
            (
                "ubuntu-linux-perf\tapt-get\t1000",
                "sudo apt-get install linux-perf",
            ),
            ("debian\tapt-get\t1000", "sudo apt-get install linux-perf"),
            ("fedora\tdnf\t1001", "sudo dnf install perf"),
            ("rhel\tyum\t0", "yum install perf"),
            ("arch\tpacman\t0", "pacman -S perf"),
        ] {
            let error = unavailable(fields);
            let help = error.downcast_ref::<ToolUnavailable>().unwrap();
            assert_eq!(help.install_command(), expected);
            assert!(error.to_string().contains(expected));
        }
    }

    #[test]
    fn capture_guidance_fixes_the_package_name_locally() {
        for tool in [Tool::Strace, Tool::Tcpdump] {
            for (fields, expected) in [
                ("ubuntu\tapt-get\t0", "apt-get install"),
                ("ubuntu-linux-perf\tapt-get\t1000", "sudo apt-get install"),
                ("debian\tapt-get\t1000", "sudo apt-get install"),
                ("rocky\tdnf\t1001", "sudo dnf install"),
                ("rhel\tyum\t0", "yum install"),
                ("arch\tpacman\t0", "pacman -S"),
            ] {
                let name = tool.name();
                let wire = format!("w11term-{name}-unavailable-v1\t{fields}\n");
                let error = check_review(wire.as_bytes(), tool).unwrap_err();
                let help = error.downcast_ref::<ToolUnavailable>().unwrap();
                assert_eq!(help.install_command(), format!("{expected} {name}"));
                assert!(error.to_string().ends_with(&help.install_command()));
                check_review(wire.as_bytes(), Tool::Perf).unwrap();
            }
        }
    }

    #[test]
    fn only_well_formed_known_combinations_offer_a_command() {
        for fields in [
            "unknown\tapt-get\t0",
            "ubuntu\tdnf\t0",
            "ubuntu-linux-perf\tdnf\t0",
            "ubuntu-linux-perf\tunknown\t0",
            "ubuntu-linux-perf;extra\tapt-get\t0",
            "debian\tapt-get\t0\nextra",
            "ubuntu\tapt-get; extra\t0",
            "ubuntu$(extra)\tapt-get\t0",
            "arch\tpacman",
            "ubuntu\tapt-get\t+0",
            "ubuntu\tapt-get\t0\tstrace",
        ] {
            let error = unavailable(fields);
            assert!(!error.is::<ToolUnavailable>());
            assert!(!error.to_string().contains("extra"));
        }
        check_review(b"w11term-cpu-profile-v1\t800\td29ya2Vy\n", Tool::Perf).unwrap();
        check_review(b"w11term-cpu-launch-v2\t...\n", Tool::Perf).unwrap();
    }
}
