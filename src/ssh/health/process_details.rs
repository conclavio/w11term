use super::{InvocationId, ServiceUnit, Target, triage};
use anyhow::{Context, Result, ensure};
use std::{num::NonZeroU32, str, time::Duration};
use tokio::sync::oneshot;

const PROBE: &str = concat!(
    "# w11term-health-process-details-v2\n",
    include_str!("../health-process-identity.sh"),
    include_str!("../health-process-details.sh"),
);
const SERVICE_PROBE: &str = concat!(
    "# w11term-health-service-main-process-v1\n",
    include_str!("../health-process-identity.sh"),
    include_str!("../health-service-main-process.sh"),
    include_str!("../health-process-details.sh"),
    "check_service_main\n",
);
const COMMAND_LIMIT: usize = 16 * 1024;
const PATH_LIMIT: usize = 4096;
const OUTPUT_LIMIT: usize = COMMAND_LIMIT + 1 + 2 * PATH_LIMIT + 128;

#[derive(Debug)]
pub struct ProcessDetails {
    pub started: u64,
    pub parent_pid: u32,
    pub uid: Option<u32>,
    pub executable: Vec<u8>,
    pub cwd: Vec<u8>,
    pub arguments: Option<Vec<Vec<u8>>>,
    pub arguments_truncated: bool,
    cwd_reachable: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ServiceMainProcess {
    pub pid: NonZeroU32,
    unit: ServiceUnit,
    invocation: InvocationId,
}

impl ServiceMainProcess {
    pub(super) fn new(unit: &ServiceUnit, pid: NonZeroU32, invocation: InvocationId) -> Self {
        Self {
            pid,
            unit: unit.clone(),
            invocation,
        }
    }

    fn command(&self) -> String {
        format!(
            "/bin/sh -c {} w11term-health-service-main-process {} {} {} {}",
            triage::quote(SERVICE_PROBE),
            self.pid,
            triage::quote(self.unit.name()),
            COMMAND_LIMIT + 1,
            self.invocation.as_str(),
        )
    }
}

impl ProcessDetails {
    pub fn files_directory(&self) -> Option<&str> {
        let cwd = str::from_utf8(&self.cwd).ok()?;
        (self.cwd_reachable && cwd.starts_with('/') && !cwd.chars().any(char::is_control))
            .then_some(cwd)
    }
}

impl Target {
    pub fn service_main_process_blocking(
        self,
        process: ServiceMainProcess,
        cancel: oneshot::Receiver<()>,
    ) -> Result<ProcessDetails> {
        let bytes = self.read_blocking(
            "SSH service main process",
            process.command(),
            Duration::from_secs(7),
            OUTPUT_LIMIT,
            cancel,
        )?;
        parse(&bytes)
    }

    pub fn process_details_blocking(
        self,
        pid: NonZeroU32,
        started: u64,
        cancel: oneshot::Receiver<()>,
    ) -> Result<ProcessDetails> {
        let command = format!(
            "/bin/sh -c {} w11term-health-process-details {pid} {started} {}",
            triage::quote(PROBE),
            COMMAND_LIMIT + 1,
        );
        let bytes = self.read_blocking(
            "SSH process details",
            command,
            Duration::from_secs(7),
            OUTPUT_LIMIT,
            cancel,
        )?;
        let details = parse(&bytes)?;
        ensure!(details.started == started, "Unexpected process start time");
        Ok(details)
    }
}

fn parse(bytes: &[u8]) -> Result<ProcessDetails> {
    let mut fields = bytes.splitn(9, |&byte| byte == 0);
    let mut next = || fields.next().context("Incomplete SSH process details");
    ensure!(
        next()? == b"w11term-health-process-details-v2",
        "Invalid SSH process details header"
    );
    let parent_pid = str::from_utf8(next()?)?
        .parse()
        .context("Invalid parent PID")?;
    let uid = match next()? {
        b"" => None,
        value => Some(
            str::from_utf8(value)?
                .parse()
                .context("Invalid process UID")?,
        ),
    };
    let executable = next()?;
    let cwd = next()?;
    ensure!(
        executable.len() <= PATH_LIMIT && cwd.len() <= PATH_LIMIT,
        "SSH process paths exceed 4 KiB"
    );
    let cwd_reachable = match next()? {
        b"0" => false,
        b"1" => true,
        _ => anyhow::bail!("Invalid process directory status"),
    };
    let started = str::from_utf8(next()?)?
        .parse()
        .context("Invalid process start time")?;
    let command_status = next()?;
    let raw = next()?;
    ensure!(
        raw.len() <= COMMAND_LIMIT + 1,
        "SSH process command line exceeds its byte limit"
    );
    let arguments_truncated = raw.len() > COMMAND_LIMIT;
    let arguments = match command_status {
        b"0" if raw.is_empty() => None,
        b"1" => Some(command_arguments(raw, arguments_truncated)),
        _ => anyhow::bail!("Invalid process command line status"),
    };
    Ok(ProcessDetails {
        started,
        parent_pid,
        uid,
        executable: executable.to_vec(),
        cwd: cwd.to_vec(),
        arguments,
        arguments_truncated,
        cwd_reachable,
    })
}

fn command_arguments(raw: &[u8], truncated: bool) -> Vec<Vec<u8>> {
    if raw.is_empty() {
        return Vec::new();
    }
    let raw = if truncated {
        let Some(end) = raw[..COMMAND_LIMIT].iter().rposition(|&byte| byte == 0) else {
            return Vec::new();
        };
        &raw[..end]
    } else {
        raw.strip_suffix(&[0]).unwrap_or(raw)
    };
    raw.split(|&byte| byte == 0).map(<[u8]>::to_vec).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply(cwd: &[u8], reachable: bool, status: &[u8], raw: &[u8]) -> Vec<u8> {
        let mut output = b"w11term-health-process-details-v2\0".to_vec();
        for field in [
            b"12".as_slice(),
            b"1000",
            b"/usr/bin/worker",
            cwd,
            if reachable { b"1" } else { b"0" },
            b"7",
            status,
        ] {
            output.extend_from_slice(field);
            output.push(0);
        }
        output.extend_from_slice(raw);
        output
    }

    #[test]
    fn service_process_command_pins_the_literal_unit_pid_and_invocation() -> Result<()> {
        let unit = ServiceUnit::parse(r"worker@host\x2dgroup.service")?;
        let pid = NonZeroU32::new(42).unwrap();
        let invocation = "a".repeat(32);
        let process =
            ServiceMainProcess::new(&unit, pid, InvocationId::parse(&invocation).unwrap());
        assert!(process.command().ends_with(&format!(
            r" w11term-health-service-main-process 42 'worker@host\x2dgroup.service' 16385 {invocation}"
        )));
        assert!(InvocationId::parse(&"0".repeat(32)).is_none());
        assert!(InvocationId::parse(&";".repeat(32)).is_none());
        assert!(InvocationId::parse("bad").is_none());
        assert!(SERVICE_PROBE.ends_with("check_service_main\n"));
        Ok(())
    }

    #[test]
    fn preserves_empty_arguments_and_uses_only_safe_literal_directories() {
        let raw = b"worker\0--label\0two words\0\0";
        let details = parse(&reply(b"/srv/working dir", true, b"1", raw)).unwrap();
        assert_eq!(details.started, 7);
        assert_eq!((details.parent_pid, details.uid), (12, Some(1000)));
        assert_eq!(details.executable, b"/usr/bin/worker");
        assert_eq!(details.files_directory(), Some("/srv/working dir"));
        assert_eq!(
            details.arguments.unwrap(),
            [
                b"worker".to_vec(),
                b"--label".to_vec(),
                b"two words".to_vec(),
                Vec::new()
            ]
        );
        for (cwd, reachable) in [
            (b"/srv/other view".as_slice(), false),
            (b"/srv/invalid\xff", true),
            (b"/srv/line\nbreak", true),
            (b"relative", true),
        ] {
            let details = parse(&reply(cwd, reachable, b"1", raw)).unwrap();
            assert_eq!(details.cwd, cwd);
            assert_eq!(details.files_directory(), None);
        }
    }

    #[test]
    fn keeps_only_complete_arguments_when_the_capture_is_bounded() {
        let mut raw = b"worker\0".to_vec();
        raw.resize(COMMAND_LIMIT + 1, b'x');
        let details = parse(&reply(b"", false, b"1", &raw)).unwrap();
        assert!(details.arguments_truncated);
        assert_eq!(details.arguments.unwrap(), [b"worker".to_vec()]);
        assert!(parse(&reply(b"", false, b"0", b"unexpected")).is_err());
        assert!(
            parse(&reply(b"", false, b"0", b""))
                .unwrap()
                .arguments
                .is_none()
        );
    }
}
