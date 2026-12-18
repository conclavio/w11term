use w11term::ssh::health::MainExit;

// Use the names and numbers printed by systemd-analyze exit-status.
// systemd.exec(5) has listed BPF as 245, but src/shared/exit-status.h
// assigns BPF to 244 and KSM to 245. CHOWN (235) is socket-only.
// The program itself can return these numbers, so qualify the hint.
pub(super) fn hint(result: Option<&str>, exit: &MainExit) -> Option<String> {
    let (Some("exit-code"), MainExit::Exited(code)) = (result, exit) else {
        return None;
    };
    let (step, check) = match code {
        200 => (
            "CHDIR",
            "Check WorkingDirectory and the service account's access to each parent folder.",
        ),
        201 => (
            "NICE",
            "Check the requested Nice value and scheduling privileges.",
        ),
        202 => (
            "FDS",
            "Check the journal for errors preparing file descriptors.",
        ),
        203 => (
            "EXEC",
            "Check the executable path, execute permission and script interpreter.",
        ),
        204 => ("MEMORY", "Check available memory at startup."),
        205 => (
            "LIMITS",
            "Check the unit's resource limits, including LimitNOFILE.",
        ),
        206 => (
            "OOM_ADJUST",
            "Check OOMScoreAdjust and the manager's permissions.",
        ),
        207 => ("SIGNAL_MASK", "Check the journal for signal mask errors."),
        208 => (
            "STDIN",
            "Check StandardInput and access to the input source.",
        ),
        209 => (
            "STDOUT",
            "Check StandardOutput and access to the output destination.",
        ),
        210 => ("CHROOT", "Check the configured RootDirectory or RootImage."),
        211 => (
            "IOPRIO",
            "Check IOSchedulingClass and IOSchedulingPriority.",
        ),
        212 => ("TIMERSLACK", "Check TimerSlackNSec."),
        213 => ("SECUREBITS", "Check SecureBits."),
        214 => (
            "SETSCHEDULER",
            "Check CPUSchedulingPolicy and CPUSchedulingPriority.",
        ),
        215 => (
            "CPUAFFINITY",
            "Check CPUAffinity against the available CPUs.",
        ),
        216 => ("GROUP", "Check Group and SupplementaryGroups on this host."),
        217 => (
            "USER",
            "Check User, DynamicUser and the PrivateUsers setting.",
        ),
        218 => (
            "CAPABILITIES",
            "Check CapabilityBoundingSet and AmbientCapabilities.",
        ),
        219 => (
            "CGROUP",
            "Check the journal for control group setup errors.",
        ),
        220 => ("SETSID", "Check the journal for session creation errors."),
        221 => (
            "CONFIRM",
            "Check whether a startup confirmation was declined.",
        ),
        222 => (
            "STDERR",
            "Check StandardError and access to the error destination.",
        ),
        224 => ("PAM", "Check PAMName and the PAM session logs."),
        225 => ("NETWORK", "Check PrivateNetwork and the network namespace."),
        226 => (
            "NAMESPACE",
            "Check mount paths and namespace settings such as PrivateIPC.",
        ),
        227 => (
            "NO_NEW_PRIVILEGES",
            "Check NoNewPrivileges and the journal.",
        ),
        228 => ("SECCOMP", "Check the system call filter settings."),
        229 => ("SELINUX_CONTEXT", "Check the configured SELinux context."),
        230 => (
            "PERSONALITY",
            "Check the requested Personality against the host architecture.",
        ),
        231 => ("APPARMOR", "Check the configured AppArmor profile."),
        232 => ("ADDRESS_FAMILIES", "Check RestrictAddressFamilies."),
        233 => (
            "RUNTIME_DIRECTORY",
            "Check RuntimeDirectory and its permissions.",
        ),
        236 => ("SMACK_PROCESS_LABEL", "Check SmackProcessLabel."),
        237 => ("KEYRING", "Check the journal for kernel keyring errors."),
        238 => (
            "STATE_DIRECTORY",
            "Check StateDirectory and its permissions.",
        ),
        239 => (
            "CACHE_DIRECTORY",
            "Check CacheDirectory and its permissions.",
        ),
        240 => ("LOGS_DIRECTORY", "Check LogsDirectory and its permissions."),
        241 => (
            "CONFIGURATION_DIRECTORY",
            "Check ConfigurationDirectory and its permissions.",
        ),
        242 => ("NUMA_POLICY", "Check NUMAPolicy and NUMAMask."),
        243 => (
            "CREDENTIALS",
            "Check which configured credentials systemd could load.",
        ),
        244 => (
            "BPF",
            "Check the journal for BPF setup failures and RestrictFileSystems.",
        ),
        245 => (
            "KSM",
            "Check MemoryKSM and kernel support for memory merging.",
        ),
        _ => return None,
    };
    Some(format!(
        "Possible systemd startup failure · {code}/{step}. {check}"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setup_hints_identify_the_step_and_a_setting_to_check() {
        for (code, step, check) in [
            (200, "CHDIR", "WorkingDirectory"),
            (203, "EXEC", "interpreter"),
            (216, "GROUP", "SupplementaryGroups"),
            (217, "USER", "PrivateUsers"),
            (226, "NAMESPACE", "mount paths"),
            (231, "APPARMOR", "AppArmor"),
            (238, "STATE_DIRECTORY", "StateDirectory"),
            (244, "BPF", "BPF"),
            (245, "KSM", "MemoryKSM"),
        ] {
            let message = hint(Some("exit-code"), &MainExit::Exited(code)).unwrap();
            assert!(message.starts_with("Possible systemd startup failure"));
            assert!(message.contains(&format!("{code}/{step}.")));
            assert!(message.contains(check));
        }
    }

    #[test]
    fn no_setup_hint_for_signals_ordinary_exits_or_unrelated_results() {
        for exit in [
            MainExit::Killed(203),
            MainExit::Dumped(203),
            MainExit::Exited(0),
            MainExit::Exited(17),
            MainExit::Exited(235),
            MainExit::Exited(255),
        ] {
            assert_eq!(hint(Some("exit-code"), &exit), None);
        }
        for result in [None, Some("success"), Some("signal"), Some("timeout")] {
            assert_eq!(hint(result, &MainExit::Exited(203)), None);
        }
    }
}
