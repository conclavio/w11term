use anyhow::{Result, bail};
use std::fmt;

/// A missing profiler reported by either CPU review worker. Only local, fixed
/// package commands may reach the clipboard, even for an untrusted SSH host.
#[derive(Debug, Clone, Copy)]
pub struct PerfUnavailable {
    distro: &'static str,
    install: &'static str,
    root: bool,
}

impl PerfUnavailable {
    pub fn install_command(self) -> String {
        let prefix = if self.root { "" } else { "sudo " };
        format!("{prefix}{}", self.install)
    }
}

impl fmt::Display for PerfUnavailable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "perf is missing or could not start on {}. Check the suggested command before running it on the SSH host, then review the CPU profile again.\n{}",
            self.distro,
            self.install_command()
        )
    }
}

impl std::error::Error for PerfUnavailable {}

pub(super) fn check_review(bytes: &[u8]) -> Result<()> {
    let Some(payload) = bytes.strip_prefix(b"w11term-perf-unavailable-v1\t") else {
        return Ok(());
    };
    let invalid = || anyhow::anyhow!("Invalid perf availability response");
    let fields = std::str::from_utf8(payload)?
        .strip_suffix('\n')
        .ok_or_else(invalid)?;
    let (id, rest) = fields.split_once('\t').ok_or_else(invalid)?;
    let (manager, uid) = rest.split_once('\t').ok_or_else(invalid)?;
    let root = uid.parse::<u32>().map_err(|_| invalid())? == 0;
    let (distro, install) = match (id, manager) {
        ("ubuntu", "apt-get") => (
            "Ubuntu",
            r#"apt-get install linux-tools-common "linux-tools-$(uname -r)""#,
        ),
        ("debian", "apt-get") => ("Debian", "apt-get install linux-perf"),
        ("arch", "pacman") => ("Arch Linux", "pacman -S perf"),
        ("rhel" | "rocky" | "almalinux" | "centos" | "fedora" | "ol", "dnf" | "yum") => (
            "this RPM-based system",
            if manager == "dnf" {
                "dnf install perf"
            } else {
                "yum install perf"
            },
        ),
        _ => bail!(
            "perf is missing or could not start. Install perf for the running Linux kernel on the SSH host, check `perf --version`, then review again."
        ),
    };
    Err(PerfUnavailable {
        distro,
        install,
        root,
    }
    .into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unavailable(fields: &str) -> anyhow::Error {
        check_review(format!("w11term-perf-unavailable-v1\t{fields}\n").as_bytes()).unwrap_err()
    }

    #[test]
    fn commands_match_distro_package_manager_and_ssh_user() {
        for (fields, expected) in [
            (
                "ubuntu\tapt-get\t0",
                r#"apt-get install linux-tools-common "linux-tools-$(uname -r)""#,
            ),
            ("debian\tapt-get\t1000", "sudo apt-get install linux-perf"),
            ("fedora\tdnf\t1001", "sudo dnf install perf"),
            ("rhel\tyum\t0", "yum install perf"),
            ("arch\tpacman\t0", "pacman -S perf"),
        ] {
            let error = unavailable(fields);
            let help = error.downcast_ref::<PerfUnavailable>().unwrap();
            assert_eq!(help.install_command(), expected);
            assert!(error.to_string().contains(expected));
        }
    }

    #[test]
    fn only_well_formed_known_combinations_offer_a_command() {
        for fields in [
            "unknown\tapt-get\t0",
            "ubuntu\tdnf\t0",
            "debian\tapt-get\t0\nextra",
            "ubuntu\tapt-get; extra\t0",
            "ubuntu$(extra)\tapt-get\t0",
            "arch\tpacman",
        ] {
            let error = unavailable(fields);
            assert!(!error.is::<PerfUnavailable>());
            assert!(!error.to_string().contains("extra"));
        }
        check_review(b"w11term-cpu-profile-v1\t800\td29ya2Vy\n").unwrap();
        check_review(b"w11term-cpu-launch-v2\t...\n").unwrap();
    }
}
