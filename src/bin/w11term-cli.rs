//! Console companion for JSON control replies and JSON Lines output streams.
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::{
    fmt,
    io::{self, Read, Write},
    path::PathBuf,
    process::ExitCode,
};
use w11term::control::{self, Reply, Request};
#[path = "w11term-cli/analysis_usage.rs"]
mod analysis_usage;
#[path = "w11term-cli/automation.rs"]
mod automation;
#[path = "w11term-cli/command_reference.rs"]
mod command_reference;
#[path = "w11term-cli/compare_command_output.rs"]
mod compare_command_output;
#[path = "w11term-cli/cpu_profile.rs"]
mod cpu_profile;
#[path = "w11term-cli/deployment_evidence.rs"]
mod deployment_evidence;
#[path = "w11term-cli/diagnostics.rs"]
mod diagnostics;
#[path = "w11term-cli/dotfile_profiles.rs"]
mod dotfile_profiles;
#[path = "w11term-cli/dotfiles.rs"]
mod dotfiles;
#[path = "w11term-cli/explorer_menu.rs"]
mod explorer_menu;
#[path = "w11term-cli/group_files.rs"]
mod group_files;
#[path = "w11term-cli/health.rs"]
mod health;
#[path = "w11term-cli/health_wait.rs"]
mod health_wait;
#[path = "w11term-cli/local_forwards.rs"]
mod local_forwards;
#[path = "w11term-cli/log_capture.rs"]
mod log_capture;
#[path = "w11term-cli/logs.rs"]
mod logs;
#[path = "w11term-cli/offline.rs"]
mod offline;
#[path = "w11term-cli/packet_capture.rs"]
mod packet_capture;
#[path = "w11term-cli/pane_text.rs"]
mod pane_text;
#[path = "w11term-cli/sftp.rs"]
mod sftp_args;
#[path = "w11term-cli/sftp_folder_capture.rs"]
mod sftp_folder_capture;
#[path = "w11term-cli/sftp_folder_check.rs"]
mod sftp_folder_check;
#[path = "w11term-cli/syscall_capture.rs"]
mod syscall_capture;
#[path = "w11term-cli/text_files.rs"]
mod text_files;
#[path = "w11term-cli/timers.rs"]
mod timers;
#[path = "w11term-cli/tool_bundles.rs"]
mod tool_bundles;
#[path = "w11term-cli/triage.rs"]
mod triage;
#[path = "w11term-cli/tui_wait.rs"]
mod tui_wait;
#[path = "w11term-cli/workspace_file.rs"]
mod workspace_file;

const HELP: &str = "w11term-cli [--pid PID] list\nw11term-cli [--pid PID] list-windows\nw11term-cli [--pid PID] find-window --name NAME [--timeout SECONDS]\nw11term-cli [--pid PID] list-alerts --window ID|@NAME [--unread] [--pane ID | --tab ID] [--filter QUERY] [--after-arrival ID] [--include-text] [--timeout SECONDS]\nw11term-cli [--pid PID] mark-alerts-read --window ID|@NAME --arrival ID [--arrival ID ...]\nw11term-cli [--pid PID] list-tabs --window ID|@NAME\nw11term-cli [--pid PID] set-tab-position --window ID|@NAME --tab ID --position N|first|last\nw11term-cli [--pid PID] reorder-tabs --window ID|@NAME --tab ID [--tab ID ...]\nw11term-cli [--pid PID] rename-window --window ID|@NAME (--name NAME | --reset)\nw11term-cli [--pid PID] rename-tab --window ID|@NAME --tab ID (--name NAME | --reset)\nw11term-cli [--pid PID] rename-pane --pane ID (--name NAME | --reset)\nw11term-cli [--pid PID] pin-tab --window ID|@NAME --tab ID (--on | --off)\nw11term-cli [--pid PID] set-tab-color --window ID|@NAME --tab ID (--color NAME | --reset)\nw11term-cli [--pid PID] list-profiles\nw11term-cli [--pid PID] list-workspaces\nw11term-cli [--pid PID] get-workspace --name NAME [--window ID|@NAME] [--tab-index N]\nw11term-cli [--pid PID] rename-workspace --name OLD --to NEW\nw11term-cli [--pid PID] repair-workspace --window ID|@NAME --name NAME --replace OLD NEW [--replace OLD NEW ...]\nw11term-cli [--pid PID] save-workspace --window ID|@NAME --name NAME\nw11term-cli [--pid PID] open-workspace (--window ID|@NAME [--activate] | --new-window [--window-name TITLE]) --name NAME [--tab-index N] [--skip-ssh-commands]\nw11term-cli [--pid PID] send-text --pane ID --no-paste [--connection-generation N] [TEXT | --base64 BASE64 | --file PATH | --stdin]\nw11term-cli [--pid PID] get-text --pane ID\nw11term-cli [--pid PID] screenshot --pane ID PATH\nw11term-cli instances\n\nUse --tab-index to select one saved workspace tab (zero-based). Use --skip-ssh-commands to open without replaying saved SSH commands.\nTEXT is literal UTF-8 (no escape interpretation). Use --base64/--file/--stdin for arbitrary bytes.\nControl commands without --pid require exactly one live instance. No command starts a GUI or changes focus.";

#[derive(Debug)]
struct Invocation {
    pid: Option<u32>,
    request: Request,
    success_check: Option<SuccessCheck>,
    wireshark: Option<PathBuf>,
    deployment_evidence: deployment_evidence::BatchOptions,
    deployment_inputs: Option<w11term::sftp::deployment_settings_bundle::Prepared>,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
enum SuccessCheck {
    Command,
    TextMatch,
    TimedTextMatch,
    SshGroup,
    OomEvidence,
    DockerUsageRepeat,
    LinuxTriageMany,
    SftpDeployment,
    SftpDeploymentBatch,
    SftpRegressionGate,
}

impl Invocation {
    fn new(pid: Option<u32>, request: Request) -> Self {
        Self {
            pid,
            request,
            success_check: None,
            wireshark: None,
            deployment_evidence: deployment_evidence::BatchOptions::default(),
            deployment_inputs: None,
        }
    }

    async fn call(mut self) -> Result<Reply> {
        let evidence = self.deployment_evidence.stage(&mut self.request)?;
        let mut reply = control::call(self.pid, &self.request).await?;
        if let Some(prepared) = &self.deployment_inputs {
            sftp_folder_capture::restore_reply_metadata(prepared, &mut reply)?;
        }
        if let Some(evidence) = evidence {
            evidence.finish(&mut reply);
        }
        if let Some(executable) = self.wireshark {
            packet_capture::open_in_wireshark(&mut reply, executable);
        }
        Ok(reply)
    }
}

fn parse_invocation(args: impl IntoIterator<Item = String>) -> Result<Invocation> {
    let mut args = args.into_iter();
    let mut pid = None;
    let mut repeated_pid = false;
    let mut verb = None;
    let mut pane = None;
    let mut no_paste = false;
    let mut connection_generation = None;
    let mut payload = None;
    let mut path = None;
    while let Some(arg) = args.next() {
        let value = |args: &mut dyn Iterator<Item = String>| -> Result<String> {
            args.next()
                .with_context(|| format!("{arg} requires a value"))
        };
        match arg.as_str() {
            "find-text"
            | "wait-for-activity"
            | "wait-for-text"
            | "events"
            | "open"
            | "resize"
            | "record"
            | "save-text"
            | "restart"
            | "stop-ssh-attempt"
            | "retry-ssh-now"
            | "disconnect-ssh-shell"
            | "wait-ssh-connected"
            | "wait-ssh-disconnected"
            | "wait-pane-exit"
            | "close-pane"
            | "split-pane"
            | "open-ssh-shell"
            | "move-pane"
            | "move-tab"
            | "find-window"
            | "list-alerts"
            | "mark-alerts-read"
            | "list-tabs"
            | "reorder-tabs"
            | "set-tab-position"
            | "rename-window"
            | "rename-tab"
            | "rename-pane"
            | "pin-tab"
            | "set-tab-color"
            | "focus-pane"
            | "zoom-pane"
            | "get-tab-layout"
            | "arrange-panes"
            | "undo-pane-layout"
            | "redo-pane-layout"
            | "apply-workspace-layout"
            | "copy-tab-layout"
            | "resize-split"
            | "list-commands"
            | "command-runs"
            | "find-command-output"
            | "get-command"
            | "get-running-output"
            | "wait-running-output"
            | "interrupt-command"
            | "wait-command"
            | "inspect"
            | "rustmush-tui-snapshot"
            | "ssh-health-snapshot"
            | "ssh-group-health-snapshot"
            | "ssh-health-history"
            | "ssh-health-record"
            | "ssh-descriptor-record"
            | "ssh-process-storage-record"
            | "ssh-process-threads"
            | "ssh-process-memory-snapshot"
            | "ssh-process-memory-record"
            | "check-diagnostic-tools"
            | "preview-linux-triage"
            | "linux-triage"
            | "playback"
            | "list-ssh-groups"
            | "list-saved-ssh-groups"
            | "open-ssh-group"
            | "open-workspace"
            | "get-workspace"
            | "rename-workspace"
            | "repair-workspace"
            | "save-workspace"
            | "get-ssh-group-roster"
            | "get-ssh-group-run"
            | "get-ssh-group-retry-plan"
            | "retry-ssh-group-run"
            | "interrupt-ssh-group-command"
            | "ssh-group-queue"
            | "save-ssh-group-report"
            | "submit-ssh-group-command"
            | "wait-ssh-group-run"
            | "wait-ssh-group-approval"
            | "wait-ssh-group-output"
            | "get-ssh-group-output"
            | "follow-ssh-group-output"
            | "wait-ssh-group-ready"
                if verb.is_none() =>
            {
                ensure!(
                    payload.is_none() && path.is_none() && !no_paste,
                    "invalid options before automation command"
                );
                if matches!(
                    arg.as_str(),
                    "check-diagnostic-tools"
                        | "command-runs"
                        | "arrange-panes"
                        | "undo-pane-layout"
                        | "redo-pane-layout"
                        | "apply-workspace-layout"
                        | "copy-tab-layout"
                ) {
                    ensure!(!repeated_pid, "specify --pid only once");
                }
                return automation::parse(&arg, args, pid, pane);
            }
            compare_command_output::VERB if verb.is_none() => {
                ensure!(
                    !repeated_pid
                        && payload.is_none()
                        && path.is_none()
                        && !no_paste
                        && connection_generation.is_none(),
                    "{arg} accepts only --pid and --pane before the command"
                );
                return compare_command_output::parse(pid, pane, args);
            }
            pane_text::VERB if verb.is_none() => {
                ensure!(
                    !repeated_pid
                        && pane.is_none()
                        && payload.is_none()
                        && path.is_none()
                        && !no_paste,
                    "{arg} accepts only one --pid before the command"
                );
                return pane_text::parse(pid, args);
            }
            group_files::live::SNAPSHOT if verb.is_none() => {
                ensure!(
                    !repeated_pid
                        && pane.is_none()
                        && payload.is_none()
                        && path.is_none()
                        && !no_paste
                        && connection_generation.is_none(),
                    "{arg} accepts only one --pid before the command"
                );
                return Ok(Invocation::new(pid, group_files::live::parse(args)?));
            }
            triage::MANY_VERB if verb.is_none() => {
                ensure!(
                    pane.is_none()
                        && payload.is_none()
                        && path.is_none()
                        && !no_paste
                        && connection_generation.is_none(),
                    "{arg} accepts only --pid before the command"
                );
                ensure!(!repeated_pid, "specify --pid only once");
                let mut invocation = Invocation::new(pid, triage::parse_many(args)?);
                invocation.success_check = Some(SuccessCheck::LinuxTriageMany);
                return Ok(invocation);
            }
            "open-diagnostic" if verb.is_none() => {
                ensure!(
                    pane.is_none()
                        && payload.is_none()
                        && path.is_none()
                        && !no_paste
                        && connection_generation.is_none(),
                    "open-diagnostic accepts --pid before the command"
                );
                return Ok(Invocation::new(pid, diagnostics::parse(args)?));
            }
            health::docker_usage::CAPTURE_VERB
            | health::docker_usage::RECORD_VERB
            | health::docker_usage::PEAK_EVIDENCE_VERB
            | health::docker_usage::REPEAT_VERB
                if verb.is_none() =>
            {
                ensure!(
                    payload.is_none()
                        && path.is_none()
                        && !no_paste
                        && connection_generation.is_none(),
                    "{arg} accepts --pid and --pane before the command"
                );
                let request = match arg.as_str() {
                    health::docker_usage::PEAK_EVIDENCE_VERB => {
                        health::docker_usage::parse_peak_evidence(args, pane)?
                    }
                    health::docker_usage::REPEAT_VERB => {
                        health::docker_usage::parse_repeat(args, pane)?
                    }
                    _ => health::docker_usage::parse_live(&arg, args, pane)?,
                };
                let mut invocation = Invocation::new(pid, request);
                if arg == health::docker_usage::REPEAT_VERB {
                    invocation.success_check = Some(SuccessCheck::DockerUsageRepeat);
                }
                return Ok(invocation);
            }
            health::rollout::OPEN_VERB if verb.is_none() => {
                ensure!(
                    pane.is_none()
                        && payload.is_none()
                        && path.is_none()
                        && !no_paste
                        && connection_generation.is_none(),
                    "open-ssh-group-health-rollout-setup accepts --pid before the command"
                );
                return Ok(Invocation::new(pid, health::rollout::parse_open(args)?));
            }
            local_forwards::LIST
            | local_forwards::START
            | local_forwards::STOP
            | local_forwards::WAIT
                if verb.is_none() =>
            {
                ensure!(
                    payload.is_none()
                        && path.is_none()
                        && !no_paste
                        && connection_generation.is_none(),
                    "{arg} accepts --pid and --pane before the command"
                );
                return local_forwards::parse(&arg, args, pane)
                    .map(|request| Invocation::new(pid, request));
            }
            sftp_folder_capture::VERB
            | sftp_folder_capture::SAVE_VERB
            | sftp_folder_capture::CHECK_VERB
            | sftp_folder_capture::BATCH_VERB
                if verb.is_none() =>
            {
                ensure!(
                    pane.is_none()
                        && payload.is_none()
                        && path.is_none()
                        && !no_paste
                        && connection_generation.is_none(),
                    "{arg} accepts --pid before the command"
                );
                let sftp_folder_capture::Parsed {
                    request,
                    evidence,
                    prepared,
                } = sftp_folder_capture::parse(&arg, args)?;
                let mut invocation = Invocation::new(pid, request);
                invocation.success_check = match arg.as_str() {
                    sftp_folder_capture::CHECK_VERB => Some(SuccessCheck::SftpDeployment),
                    sftp_folder_capture::BATCH_VERB if evidence.require_no_regressions => {
                        Some(SuccessCheck::SftpRegressionGate)
                    }
                    sftp_folder_capture::BATCH_VERB => Some(SuccessCheck::SftpDeploymentBatch),
                    _ => None,
                };
                invocation.deployment_evidence = evidence;
                invocation.deployment_inputs = prepared;
                return Ok(invocation);
            }
            tui_wait::VERB if verb.is_none() => {
                ensure!(!repeated_pid, "specify --pid only once");
                ensure!(
                    payload.is_none()
                        && path.is_none()
                        && !no_paste
                        && connection_generation.is_none(),
                    "{arg} accepts --pid and --pane before the command"
                );
                return Ok(Invocation::new(pid, tui_wait::parse(args, pane)?));
            }
            health_wait::VERB if verb.is_none() => {
                ensure!(
                    payload.is_none()
                        && path.is_none()
                        && !no_paste
                        && connection_generation.is_none(),
                    "SSH Health waits accept --pid and --pane before the command"
                );
                return Ok(Invocation::new(pid, health_wait::parse(args, pane)?));
            }
            timers::LIST_VERB | timers::INSPECT_VERB if verb.is_none() => {
                ensure!(
                    payload.is_none()
                        && path.is_none()
                        && !no_paste
                        && connection_generation.is_none(),
                    "SSH timer tools accept --pid and --pane before the command"
                );
                return Ok(Invocation::new(pid, timers::parse(&arg, args, pane)?));
            }
            log_capture::VERB
            | log_capture::WAIT_VERB
            | log_capture::WAIT_DOCKER_VERB
            | log_capture::OOM_VERB
            | log_capture::SERVICE_RUNS_VERB
            | log_capture::COMPARE_SERVICE_RUNS_VERB
            | log_capture::COMPARE_WATCH_JOURNALS_VERB
                if verb.is_none() =>
            {
                ensure!(
                    payload.is_none()
                        && path.is_none()
                        && !no_paste
                        && connection_generation.is_none(),
                    "SSH log tools accept --pid and --pane before the command"
                );
                let request = match arg.as_str() {
                    log_capture::VERB => log_capture::parse(args, pane)?,
                    log_capture::WAIT_VERB => log_capture::parse_wait(args, pane)?,
                    log_capture::WAIT_DOCKER_VERB => log_capture::parse_docker_wait(args, pane)?,
                    log_capture::OOM_VERB => log_capture::parse_oom(args, pane)?,
                    log_capture::COMPARE_WATCH_JOURNALS_VERB => {
                        log_capture::parse_watch_journals(args, pane)?
                    }
                    _ => log_capture::parse_service_runs(&arg, args, pane)?,
                };
                return Ok(Invocation::new(pid, request));
            }
            command_reference::OPEN_VERB if verb.is_none() => {
                ensure!(
                    pane.is_none()
                        && payload.is_none()
                        && path.is_none()
                        && !no_paste
                        && connection_generation.is_none(),
                    "open-command-reference accepts --pid before the command"
                );
                return Ok(Invocation::new(pid, command_reference::parse_open(args)?));
            }
            "preview-cpu-profile" | "capture-cpu-profile" | "stop-cpu-profile"
                if verb.is_none() =>
            {
                ensure!(
                    payload.is_none()
                        && path.is_none()
                        && !no_paste
                        && connection_generation.is_none(),
                    "CPU process profiling accepts --pid and --pane before the command"
                );
                let request = cpu_profile::parse(&arg, args, pane)?;
                return Ok(Invocation::new(pid, request));
            }
            "preview-cpu-command" | "capture-cpu-command" | "stop-cpu-command"
                if verb.is_none() =>
            {
                ensure!(
                    payload.is_none()
                        && path.is_none()
                        && !no_paste
                        && connection_generation.is_none(),
                    "CPU command profiling accepts --pid and --pane before the command"
                );
                let request = cpu_profile::parse_command(&arg, args, pane)?;
                return Ok(Invocation::new(pid, request));
            }
            "list-packet-interfaces"
            | "preview-packet-capture"
            | "capture-packets"
            | "stop-packet-capture"
                if verb.is_none() =>
            {
                ensure!(
                    payload.is_none() && path.is_none() && !no_paste,
                    "invalid options before packet capture command"
                );
                let (request, wireshark) = packet_capture::parse(&arg, args, pane)?;
                return Ok(Invocation {
                    wireshark,
                    ..Invocation::new(pid, request)
                });
            }
            "preview-syscall-capture" | "capture-syscalls" | "stop-syscall-capture"
                if verb.is_none() =>
            {
                ensure!(
                    payload.is_none() && path.is_none() && !no_paste,
                    "invalid options before syscall capture command"
                );
                return syscall_capture::parse(&arg, args, pane)
                    .map(|request| Invocation::new(pid, request));
            }
            "sftp" if verb.is_none() => {
                ensure!(
                    payload.is_none() && path.is_none() && !no_paste,
                    "sftp accepts only --pid and --pane before the command"
                );
                return sftp_args::parse(args, pid, pane)
                    .map(|(pid, request)| Invocation::new(pid, request));
            }
            "--pid" => repeated_pid |= pid.replace(value(&mut args)?.parse()?).is_some(),
            "--pane" => {
                ensure!(pane.is_none(), "specify --pane only once");
                pane = Some(value(&mut args)?.parse()?);
            }
            "--no-paste" => no_paste = true,
            "--connection-generation" if verb.as_deref() == Some("send-text") => {
                ensure!(
                    connection_generation.is_none(),
                    "specify --connection-generation only once"
                );
                connection_generation = Some(
                    value(&mut args)?
                        .parse()
                        .context("--connection-generation requires a positive integer")?,
                );
            }
            "--base64" | "--file" | "--stdin" => {
                ensure!(payload.is_none(), "choose one input source");
                let bytes = match arg.as_str() {
                    "--base64" => STANDARD
                        .decode(value(&mut args)?)
                        .context("invalid base64")?,
                    "--file" => read_limited(std::fs::File::open(value(&mut args)?)?)?,
                    _ => read_limited(std::io::stdin().lock())?,
                };
                payload = Some(bytes);
            }
            "--" => {
                ensure!(payload.is_none(), "choose one input source");
                payload = Some(
                    args.next()
                        .context("-- requires literal text")?
                        .into_bytes(),
                );
                ensure!(
                    args.next().is_none(),
                    "only one literal text argument is accepted"
                );
            }
            _ if arg.starts_with("--") => {
                bail!("unknown option {arg}; use -- before literal text beginning with --")
            }
            _ if verb.is_none() => verb = Some(arg),
            _ if verb.as_deref() == Some("send-text") => {
                ensure!(payload.is_none(), "choose one input source");
                payload = Some(arg.into_bytes());
            }
            _ if verb.as_deref() == Some("screenshot") => {
                ensure!(path.is_none(), "only one screenshot path is accepted");
                path = Some(PathBuf::from(arg));
            }
            _ => bail!("unknown argument {arg}"),
        }
    }
    let verb = verb.context(HELP)?;
    let request = match verb.as_str() {
        "list" | "list-windows" | "list-workspaces" | "list-profiles" => {
            ensure!(
                pane.is_none() && payload.is_none() && path.is_none() && !no_paste,
                "{verb} takes no pane/input options"
            );
            match verb.as_str() {
                "list-windows" => Request::ListWindows,
                "list-workspaces" => Request::ListWorkspaces,
                "list-profiles" => Request::ListProfiles,
                _ => Request::List,
            }
        }
        "get-text" => {
            ensure!(
                payload.is_none() && path.is_none() && !no_paste,
                "get-text takes only --pane"
            );
            Request::GetText {
                pane: pane.context("--pane is required")?,
            }
        }
        "send-text" => {
            ensure!(no_paste, "--no-paste is required (raw SSH input)");
            let bytes = payload.context("provide TEXT, --base64, --file, or --stdin")?;
            ensure!(bytes.len() <= control::MAX_BYTES, "input exceeds 1 MiB");
            Request::SendText {
                pane: pane.context("--pane is required")?,
                data_base64: STANDARD.encode(bytes),
                no_paste,
                connection_generation,
            }
        }
        "screenshot" => {
            ensure!(
                payload.is_none() && !no_paste,
                "screenshot takes only --pane and PATH"
            );
            Request::Screenshot {
                pane: pane.context("--pane is required")?,
                path: std::path::absolute(path.context("screenshot path is required")?)?,
            }
        }
        _ => bail!("unknown command {verb}\n{HELP}"),
    };
    Ok(Invocation::new(pid, request))
}
fn read_limited(reader: impl Read) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    reader
        .take((control::MAX_BYTES + 1) as u64)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= control::MAX_BYTES, "input exceeds 1 MiB");
    Ok(bytes)
}
#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args == ["--version"] {
        use w11term::windows_release::{VERSION, build_commit};
        match build_commit() {
            Some(commit) => println!("w11term-cli {VERSION} ({commit})"),
            None => println!("w11term-cli {VERSION}"),
        }
        return ExitCode::SUCCESS;
    }
    if args == ["--help"] || args == ["-h"] {
        println!(
            "{HELP}\n\n{}\n\n{}\n\n{}",
            sftp_args::HELP,
            automation::HELP,
            tool_bundles::HELP
        );
        println!("\n{}", local_forwards::HELP);
        println!("\n{}", explorer_menu::HELP);
        println!(
            "\nw11term-cli [--pid PID] check-diagnostic-tools --pane ID\n  Report available and missing Linux diagnostics and suggested package commands without installing anything."
        );
        println!(
            "\nw11term-cli [--pid PID] preview-linux-triage --pane ID [--stream-kib 16|64|256]\nw11term-cli [--pid PID] linux-triage --pane ID --connection-generation N [--stream-kib 16|64|256] --output-file PATH"
        );
        println!("{}", triage::MANY_HELP);
        println!("{}", pane_text::HELP);
        println!("{}", compare_command_output::HELP);
        println!("{}", automation::RUNS_HELP);
        println!("{}", text_files::COMPARE_HELP);
        println!("{}", text_files::CHECK_HELP);
        println!(
            "w11term-cli [--pid PID] ssh-health-snapshot --pane ID [--connection-generation N] [--processes] [--process-io] [--output-file PATH]"
        );
        println!(
            "w11term-cli [--pid PID] rustmush-tui-snapshot --pane ID [--connection-generation N]"
        );
        println!("{}", tui_wait::HELP);
        println!(
            "w11term-cli [--pid PID] ssh-group-health-snapshot --window ID --tab ID [--timeout SECONDS] [--output-file PATH]"
        );
        println!(
            "w11term-cli [--pid PID] ssh-health-history --pane ID [--connection-generation N] [--output-file PATH]"
        );
        println!(
            "w11term-cli [--pid PID] ssh-health-record --pane ID --seconds SECONDS [--connection-generation N] [--output-file PATH] [--oom-evidence-file PATH]"
        );
        println!(
            "w11term-cli [--pid PID] ssh-descriptor-record --pane ID --connection-generation N --process-pid PID --process-start-ticks N --seconds SECONDS [--output-file PATH]"
        );
        println!(
            "w11term-cli [--pid PID] ssh-process-storage-record --pane ID --connection-generation N --process-pid PID --process-start-ticks N --seconds SECONDS [--output-file PATH]"
        );
        println!(
            "w11term-cli [--pid PID] ssh-process-threads --pane ID --connection-generation N --process-pid PID --process-start-ticks N"
        );
        println!(
            "w11term-cli [--pid PID] ssh-process-memory-snapshot --pane ID --connection-generation N --process-pid PID --process-start-ticks N [--output-file PATH]"
        );
        println!(
            "w11term-cli [--pid PID] ssh-process-memory-record --pane ID --connection-generation N --process-pid PID --process-start-ticks N --seconds SECONDS [--output-file PATH]"
        );
        println!("{}", health::COMPARE_HELP);
        println!("{}", health::docker_usage::HELP);
        println!("{}", health::docker_usage::CHECK_HELP);
        println!("{}", health::docker_usage::CHECK_RECORDING_HELP);
        println!("{}", health::docker_usage::COMPARE_RECORDINGS_HELP);
        println!("{}", health::docker_usage::CHECK_RECORDINGS_HELP);
        println!("{}", health::docker_usage::PEAK_EVIDENCE_HELP);
        println!("{}", health::docker_usage::CAPTURE_HELP);
        println!("{}", health::docker_usage::RECORD_HELP);
        println!("{}", health::docker_usage::REPEAT_HELP);
        println!("{}", health::docker_usage::SUMMARY_HELP);
        println!("{}", health::docker_usage::EXTRACT_HELP);
        println!("{}", health::docker_usage::EXTRACT_ARCHIVE_HELP);
        println!("{}", health::COMPARE_GROUP_HELP);
        println!("{}", health::COMPARE_GROUP_CHECKS_HELP);
        println!("{}", health::COMPARE_GROUP_WATCHES_HELP);
        println!("{}", health::watch_evidence::EXTRACT_ARCHIVE_HELP);
        println!("{}", health::COMPARE_HISTORY_HELP);
        println!("{}", health::process_memory::HELP);
        println!("{}", health::process_memory::SUMMARY_HELP);
        println!("{}", health::process_memory::HISTORY_COMPARE_HELP);
        println!("{}", logs::HELP);
        println!("{}", logs::CHECK_HELP);
        println!("{}", logs::UNPACK_HELP);
        println!("{}", logs::watch_verification::HELP);
        println!("{}", logs::watch_verification::PACK_HELP);
        println!("{}", logs::bookmarks::LIST_HELP);
        println!("{}", logs::bookmarks::EXPORT_HELP);
        println!("{}", logs::bookmarks::IMPORT_HELP);
        println!("{}", logs::bookmarks::TIMELINE_HELP);
        println!("{}", logs::search::HELP);
        println!("{}", logs::search::BATCH_HELP);
        println!("{}", logs::search::RESUME_HELP);
        println!("{}", logs::search::RELINK_HELP);
        println!("{}", logs::search::MARKDOWN_HELP);
        println!("{}", logs::timeline_bundle::PACK_HELP);
        println!("{}", logs::timeline_bundle::UNPACK_HELP);
        println!("{}", log_capture::SERVICE_RUNS_HELP);
        println!("{}", timers::HELP);
        println!("{}", log_capture::COMPARE_SERVICE_RUNS_HELP);
        println!("{}", log_capture::COMPARE_WATCH_JOURNALS_HELP);
        println!("{}", log_capture::HELP);
        println!("{}", log_capture::WAIT_HELP);
        println!("{}", health_wait::HELP);
        println!("{}", log_capture::WAIT_DOCKER_HELP);
        println!("{}", log_capture::OOM_HELP);
        println!("{}", health::CHECK_HELP);
        println!("{}", health::CHECK_GROUP_HELP);
        println!("{}", health::SAVE_GROUP_POLICY_HELP);
        println!("{}", health::rollout::SAVE_HELP);
        println!("{}", health::rollout::INSPECT_HELP);
        println!("{}", health::rollout::OPEN_HELP);
        println!("{}", health::live_group::HELP);
        println!("{}", health::live_group::WATCH_HELP);
        println!("{}", health::watch_evidence::SUMMARY_HELP);
        println!("{}", health::watch_evidence::HISTORY_HELP);
        println!("{}", health::watch_evidence::CHECK_HELP);
        println!("{}", health::watch_evidence::EXTRACT_HELP);
        println!("{}", health::watch_evidence::EXTRACT_SETUP_HELP);
        println!("{}", health::CHECK_HISTORY_HELP);
        println!("{}", health::process_memory::CHECK_HELP);
        println!("{}", health::process_memory::HISTORY_CHECK_HELP);
        println!("{}", health::oom::HELP);
        println!("{}", health::oom_bundle::PACK_HELP);
        println!("{}", health::oom_bundle::UNPACK_HELP);
        println!("{}", health::oom_bundle::SUMMARY_HELP);
        println!("{}", health::oom_bundle::COMPARE_HELP);
        println!("{}", health::descriptor::HELP);
        println!("{}", health::process_storage_history::HELP);
        println!("{}", sftp_folder_capture::HELP);
        println!("{}", sftp_folder_capture::SAVE_SETTINGS_HELP);
        println!("{}", sftp_folder_capture::VERIFY_SETTINGS_HELP);
        println!("{}", sftp_folder_capture::BUNDLE_SETTINGS_HELP);
        println!("{}", sftp_folder_capture::UNPACK_SETTINGS_HELP);
        println!("{}", sftp_folder_capture::INSPECT_SETTINGS_BUNDLE_HELP);
        println!("{}", sftp_folder_capture::COMPARE_SETTINGS_BUNDLES_HELP);
        println!("{}", deployment_evidence::SUMMARY_HELP);
        println!("{}", deployment_evidence::EXTRACT_HELP);
        println!("{}", deployment_evidence::EXTRACT_RUN_HELP);
        println!("{}", deployment_evidence::COMPARE_HELP);
        println!("{}", sftp_folder_check::HELP);
        println!("{}", group_files::live::HELP);
        println!("{}", group_files::live::CHECK_HELP);
        println!("{}", group_files::HELP);
        println!("{}", sftp_folder_check::SAVE_POLICY_HELP);
        println!("{}", triage::SEARCH_HELP);
        println!("{}", triage::SUMMARY_HELP);
        println!("{}", triage::COMPARE_HELP);
        println!("{}", triage::COMPARE_BATCHES_HELP);
        println!("{}", triage::CHECK_HELP);
        println!("{}", triage::CHECK_BATCHES_HELP);
        println!("{}", triage::SAVE_SETTINGS_HELP);
        println!(
            "\n{}\n{}\n{}\n{}\n{}\n{}\n{}",
            cpu_profile::HELP,
            cpu_profile::INSPECT_HELP,
            cpu_profile::EXPORT_HELP,
            cpu_profile::COMPARE_HELP,
            cpu_profile::COMPARE_SYMBOLS_HELP,
            cpu_profile::VERIFY_REPORT_HELP,
            cpu_profile::SAVE_SETTINGS_HELP,
        );
        println!(
            "\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}",
            packet_capture::HELP,
            packet_capture::INSPECT_HELP,
            packet_capture::COMPARE_HELP,
            packet_capture::COMPARE_EXCERPTS_HELP,
            packet_capture::CLIP_HELP,
            packet_capture::CLIP_CAPTURES_HELP,
            packet_capture::CLIP_EXCERPTS_HELP,
            packet_capture::PACK_EXCERPTS_HELP,
            packet_capture::UNPACK_EXCERPTS_HELP,
            packet_capture::SAVE_SETTINGS_HELP,
            packet_capture::VERIFY_REPORT_HELP
        );
        println!(
            "{}\n{}",
            packet_capture::CHECK_HELP,
            packet_capture::CHECK_EXCERPTS_HELP
        );
        println!(
            "\n{}\n{}\n{}\n{}\n{}\n{}",
            syscall_capture::HELP,
            syscall_capture::INSPECT_HELP,
            syscall_capture::COMPARE_HELP,
            syscall_capture::COMPARE_SUMMARIES_HELP,
            syscall_capture::SAVE_SETTINGS_HELP,
            syscall_capture::VERIFY_REPORT_HELP,
        );
        println!("\n{}\n{}", diagnostics::HELP, diagnostics::LIST_HELP);
        println!("{}", analysis_usage::HELP);
        println!("\n{}", command_reference::HELP);
        println!(
            "\n{}\n{}\n{}",
            dotfiles::HELP,
            dotfiles::INSPECT_HELP,
            dotfiles::COMPARE_HELP
        );
        println!("{}", dotfile_profiles::HELP);
        println!("{}", dotfile_profiles::ROLLOUT_HELP);
        println!("{}", dotfile_profiles::ROLLBACK_HELP);
        println!("{}", tool_bundles::AUDIT_HELP);
        println!("{}", tool_bundles::PREPARE_HELP);
        println!("{}", tool_bundles::ROLLOUT_HELP);
        println!("{}", tool_bundles::ROLLBACK_HELP);
        println!("{}", command_reference::OPEN_HELP);
        println!(
            "\n{}\n{}\n{}",
            workspace_file::EXPORT_HELP,
            workspace_file::INSPECT_HELP,
            workspace_file::IMPORT_HELP
        );
        return ExitCode::SUCCESS;
    }
    if args == ["command-runs", "--help"] || args == ["command-runs", "-h"] {
        println!("{}", automation::RUNS_HELP);
        return ExitCode::SUCCESS;
    }
    if args == ["fetch-tool-bundle", "--help"] || args == ["fetch-tool-bundle", "-h"] {
        println!("{}", tool_bundles::HELP);
        return ExitCode::SUCCESS;
    }
    if args == ["open-diagnostic", "--help"] || args == ["open-diagnostic", "-h"] {
        println!("{}", diagnostics::HELP);
        return ExitCode::SUCCESS;
    }
    if args == [triage::MANY_VERB, "--help"] || args == [triage::MANY_VERB, "-h"] {
        println!("{}", triage::MANY_HELP);
        return ExitCode::SUCCESS;
    }
    if args == [health::docker_usage::CAPTURE_VERB, "--help"]
        || args == [health::docker_usage::CAPTURE_VERB, "-h"]
    {
        println!("{}", health::docker_usage::CAPTURE_HELP);
        return ExitCode::SUCCESS;
    }
    if args == [health::docker_usage::RECORD_VERB, "--help"]
        || args == [health::docker_usage::RECORD_VERB, "-h"]
    {
        println!("{}", health::docker_usage::RECORD_HELP);
        return ExitCode::SUCCESS;
    }
    if args == [health::docker_usage::REPEAT_VERB, "--help"]
        || args == [health::docker_usage::REPEAT_VERB, "-h"]
    {
        println!("{}", health::docker_usage::REPEAT_HELP);
        return ExitCode::SUCCESS;
    }
    if args == [health::docker_usage::PEAK_EVIDENCE_VERB, "--help"]
        || args == [health::docker_usage::PEAK_EVIDENCE_VERB, "-h"]
    {
        println!("{}", health::docker_usage::PEAK_EVIDENCE_HELP);
        return ExitCode::SUCCESS;
    }
    if args == [health::rollout::OPEN_VERB, "--help"] || args == [health::rollout::OPEN_VERB, "-h"]
    {
        println!("{}", health::rollout::OPEN_HELP);
        return ExitCode::SUCCESS;
    }
    if matches!(
        args.as_slice(),
        [verb, help] if matches!(verb.as_str(), sftp_folder_capture::VERB | sftp_folder_capture::SAVE_VERB | sftp_folder_capture::CHECK_VERB | sftp_folder_capture::BATCH_VERB)
            && matches!(help.as_str(), "--help" | "-h")
    ) {
        println!("{}", sftp_folder_capture::HELP);
        return ExitCode::SUCCESS;
    }
    if args == [tui_wait::VERB, "--help"] || args == [tui_wait::VERB, "-h"] {
        println!("{}", tui_wait::HELP);
        return ExitCode::SUCCESS;
    }
    if args == [health_wait::VERB, "--help"] || args == [health_wait::VERB, "-h"] {
        println!("{}", health_wait::HELP);
        return ExitCode::SUCCESS;
    }
    if args == [log_capture::WAIT_DOCKER_VERB, "--help"]
        || args == [log_capture::WAIT_DOCKER_VERB, "-h"]
    {
        println!("{}", log_capture::WAIT_DOCKER_HELP);
        return ExitCode::SUCCESS;
    }
    if args == [log_capture::WAIT_VERB, "--help"] || args == [log_capture::WAIT_VERB, "-h"] {
        println!("{}", log_capture::WAIT_HELP);
        return ExitCode::SUCCESS;
    }
    if args == [log_capture::OOM_VERB, "--help"] || args == [log_capture::OOM_VERB, "-h"] {
        println!("{}", log_capture::OOM_HELP);
        return ExitCode::SUCCESS;
    }
    if args == [command_reference::OPEN_VERB, "--help"]
        || args == [command_reference::OPEN_VERB, "-h"]
    {
        println!("{}", command_reference::OPEN_HELP);
        return ExitCode::SUCCESS;
    }
    if args == [group_files::live::SNAPSHOT, "--help"]
        || args == [group_files::live::SNAPSHOT, "-h"]
    {
        println!("{}", group_files::live::HELP);
        return ExitCode::SUCCESS;
    }
    let live_files = match args.as_slice() {
        [flag, pid, verb, flags @ ..] if flag == "--pid" && verb == group_files::live::CHECK => {
            Some((Some(pid.as_str()), flags))
        }
        [verb, flags @ ..] if verb == group_files::live::CHECK => Some((None, flags)),
        _ => None,
    };
    if let Some((pid, flags)) = live_files {
        return group_files::live::run_check(pid, flags).await;
    }
    let live_group = match args.as_slice() {
        [flag, pid, verb, flags @ ..] if flag == "--pid" => {
            health::live_group::Mode::from_verb(verb).map(|mode| (mode, Some(pid.as_str()), flags))
        }
        [verb, flags @ ..] => {
            health::live_group::Mode::from_verb(verb).map(|mode| (mode, None, flags))
        }
        _ => None,
    };
    if let Some((mode, pid, flags)) = live_group {
        return health::live_group::run(mode, pid, flags).await;
    }
    if let Some(exit) = offline::run(&args) {
        return exit;
    }
    let mut success_check = None;
    let result = if args
        .first()
        .is_some_and(|command| command == "fetch-tool-bundle")
    {
        tool_bundles::run(&args[1..]).map(|result| Reply::from_result(Ok(result)))
    } else if args == ["instances"] {
        control::discover().await.map(|instances| {
            Reply::from_result(serde_json::to_value(instances).map_err(Into::into))
        })
    } else {
        match parse_invocation(args) {
            Ok(Invocation {
                pid,
                request: request @ Request::FollowSshGroupOutput { .. },
                ..
            }) => {
                let followed = control::follow(pid, &request, |reply| {
                    write_follow_reply(&mut io::stdout().lock(), reply)
                })
                .await;
                match follow_exit_code(followed) {
                    Ok(status) => return status,
                    Err(error) => Err(error),
                }
            }
            Ok(invocation) => {
                success_check = invocation.success_check;
                invocation.call().await
            }
            Err(e) => Err(e),
        }
    };
    let reply = result.unwrap_or_else(|e| Reply::from_result(Err(e)));
    println!("{}", serde_json::to_string(&reply).unwrap());
    cli_exit_code(&reply, success_check)
}

#[derive(Debug)]
struct FollowStdoutClosed;

impl fmt::Display for FollowStdoutClosed {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("standard output closed while following SSH group output")
    }
}

impl std::error::Error for FollowStdoutClosed {}

fn write_follow_reply(stdout: &mut impl Write, reply: &Reply) -> Result<()> {
    let bytes = serde_json::to_vec(reply)?;
    stdout
        .write_all(&bytes)
        .and_then(|()| stdout.write_all(b"\n"))
        .and_then(|()| stdout.flush())
        .map_err(|error| match error.kind() {
            io::ErrorKind::BrokenPipe => FollowStdoutClosed.into(),
            _ => error.into(),
        })
}

fn follow_exit_code(result: Result<bool>) -> Result<ExitCode> {
    match result {
        Ok(true) => Ok(ExitCode::SUCCESS),
        Ok(false) => Ok(ExitCode::FAILURE),
        Err(error) if error.is::<FollowStdoutClosed>() => Ok(ExitCode::SUCCESS),
        Err(error) => Err(error),
    }
}

fn cli_exit_code(reply: &Reply, success_check: Option<SuccessCheck>) -> ExitCode {
    if !reply.ok {
        return ExitCode::FAILURE;
    }
    let Some(success_check) = success_check else {
        return ExitCode::SUCCESS;
    };
    let Some(result) = reply.result.as_ref() else {
        return ExitCode::FAILURE;
    };
    if success_check == SuccessCheck::TimedTextMatch {
        return compare_command_output::timed_exit(result);
    }
    if success_check == SuccessCheck::TextMatch {
        return match result["matches"].as_bool() {
            Some(true) => ExitCode::SUCCESS,
            Some(false) => ExitCode::from(2),
            None => ExitCode::FAILURE,
        };
    }
    if success_check == SuccessCheck::Command {
        return if result["exit_code"].as_i64() == Some(0) {
            ExitCode::SUCCESS
        } else {
            ExitCode::from(2)
        };
    }
    if success_check == SuccessCheck::OomEvidence {
        return match result["oom_evidence"]["status"].as_str() {
            Some("saved" | "no-recorded-increase") => ExitCode::SUCCESS,
            _ => ExitCode::FAILURE,
        };
    }
    if success_check == SuccessCheck::DockerUsageRepeat {
        use serde::Deserialize;
        use w11term::ssh::health::saved::Outcome;
        return Outcome::deserialize(&result["outcome"])
            .map_or(ExitCode::FAILURE, health::check_exit_code);
    }
    if success_check == SuccessCheck::LinuxTriageMany {
        return match result["outcome"].as_str() {
            Some("complete") => ExitCode::SUCCESS,
            Some("partial") => ExitCode::from(2),
            _ => ExitCode::FAILURE,
        };
    }
    if success_check == SuccessCheck::SftpRegressionGate {
        use serde::Deserialize;
        use w11term::sftp::deployment_evidence::compare::GateStatus;
        return GateStatus::deserialize(&result["comparison"]["regression_gate"]["status"])
            .map_or(ExitCode::FAILURE, deployment_evidence::gate_exit_code);
    }
    if matches!(
        success_check,
        SuccessCheck::SftpDeployment | SuccessCheck::SftpDeploymentBatch
    ) {
        use serde::Deserialize;
        use w11term::sftp::folder_check::Status;
        let status = if success_check == SuccessCheck::SftpDeploymentBatch {
            result.get("status")
        } else {
            result.get("check").and_then(|check| check.get("status"))
        };
        return status
            .and_then(|status| Status::deserialize(status).ok())
            .map_or(ExitCode::FAILURE, |status| {
                if result.get("comparison_error").is_some()
                    || (status == Status::Passed && result.get("evidence_bundle_error").is_some())
                {
                    ExitCode::FAILURE
                } else {
                    status.exit_code()
                }
            });
    }
    let Some(run) = result.get("run") else {
        return ExitCode::FAILURE;
    };
    let Some(recipients) = run.get("recipients").and_then(serde_json::Value::as_array) else {
        return ExitCode::FAILURE;
    };
    let has_expected_output = run.get("output_expectation").is_some();
    let all_succeeded = !recipients.is_empty()
        && recipients.iter().all(|recipient| {
            recipient["delivery"]["state"] == "sent"
                && recipient["execution"]["state"] == "completed"
                && recipient["execution"]["exit_code"].as_i64() == Some(0)
                && (!has_expected_output || recipient["output_expectation"] == "matched")
        });
    if all_succeeded {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(2)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: impl IntoIterator<Item = String>) -> Result<(Option<u32>, Request)> {
        let invocation = parse_invocation(args)?;
        Ok((invocation.pid, invocation.request))
    }

    #[test]
    fn linux_triage_many_preserves_target_order_and_maps_capture_outcomes() {
        let invocation = parse_invocation(
            [
                "--pid",
                "27",
                triage::MANY_VERB,
                "--target",
                "8:2",
                "--target",
                "2:9",
                "--target",
                "9:2",
                "--target",
                "3:10",
                "--output-directory",
                "fleet triage",
            ]
            .into_iter()
            .map(str::to_owned),
        )
        .unwrap();
        let Request::LinuxTriageMany {
            targets,
            output_directory,
        } = invocation.request
        else {
            panic!("expected a fleet Linux triage request");
        };
        assert_eq!(invocation.pid, Some(27));
        assert_eq!(
            targets
                .iter()
                .map(|target| (target.pane.get(), target.connection_generation.get()))
                .collect::<Vec<_>>(),
            [(8, 2), (2, 9), (9, 2), (3, 10)],
        );
        assert_eq!(
            output_directory,
            std::path::absolute("fleet triage").unwrap()
        );
        assert_eq!(
            invocation.success_check,
            Some(SuccessCheck::LinuxTriageMany)
        );

        for (outcome, expected) in [
            ("complete", ExitCode::SUCCESS),
            ("partial", ExitCode::from(2)),
            ("failed", ExitCode::FAILURE),
            ("unknown", ExitCode::FAILURE),
        ] {
            let reply = Reply::from_result(Ok(serde_json::json!({"outcome": outcome})));
            assert_eq!(cli_exit_code(&reply, invocation.success_check), expected);
        }
        let refusal = Reply::from_result(Err(anyhow::anyhow!("Invalid target")));
        assert_eq!(
            cli_exit_code(&refusal, invocation.success_check),
            ExitCode::FAILURE
        );
    }

    #[test]
    fn linux_triage_many_requires_two_to_four_distinct_generation_pinned_panes() {
        let parse_line = |line: &str| parse(line.split_ascii_whitespace().map(str::to_owned));
        let valid = format!(
            "{} --target 1:3 --target 2:9 --output-directory reports",
            triage::MANY_VERB
        );
        assert!(parse_line(&valid).is_ok());
        for replacement in [
            "",
            "--target 2",
            "--target 0:3",
            "--target 2:0",
            "--target 2:1:9",
            "--target 1:9",
        ] {
            let invalid = valid.replacen("--target 2:9", replacement, 1);
            assert!(parse_line(&invalid).is_err(), "{invalid}");
        }
        for extra in [
            "--target 3:4 --target 4:4 --target 5:4",
            "--output-directory other",
            "--pane 1",
            "--connection-generation 3",
            "--pid 27",
        ] {
            assert!(parse_line(&format!("{valid} {extra}")).is_err(), "{extra}");
        }
        for prefix in ["--pane 1", "--connection-generation 3", "--pid 27 --pid 28"] {
            assert!(
                parse_line(&format!("{prefix} {valid}")).is_err(),
                "{prefix}"
            );
        }
        assert!(parse_line(&valid.replace("--output-directory reports", "")).is_err());
    }

    #[test]
    fn docker_usage_repeat_pins_the_baseline_and_uses_gate_exit_codes() {
        use w11term::ssh::health::saved::docker_usage::Sort;

        let invocation = parse_invocation(
            [
                "--pid",
                "27",
                "--pane",
                "4",
                health::docker_usage::REPEAT_VERB,
                "before recording.json",
                "--connection-generation",
                "6",
                "--match-replacements-by-name",
                "--max-cpu-increase-pp",
                "34.99",
                "--max-memory-increase-bytes",
                "1024",
                "--max-memory-limit-increase-pp",
                "0",
                "--output-file",
                "checked recordings.json",
            ]
            .into_iter()
            .map(str::to_owned),
        )
        .unwrap();
        let Request::SshCheckDockerUsageRepeat(request) = invocation.request else {
            panic!("expected a Docker baseline repeat request");
        };
        assert_eq!(invocation.pid, Some(27));
        assert_eq!(request.pane, 4);
        assert_eq!(
            request.connection_generation.map(std::num::NonZeroU64::get),
            Some(6)
        );
        assert_eq!(
            request.baseline,
            std::path::absolute("before recording.json").unwrap()
        );
        assert!(request.match_replacements_by_name);
        assert_eq!(
            request.output_file,
            std::path::absolute("checked recordings.json").unwrap()
        );
        assert_eq!(
            request
                .budgets
                .iter()
                .map(|budget| (budget.metric, budget.maximum))
                .collect::<Vec<_>>(),
            [
                (Sort::Cpu, 3499),
                (Sort::Memory, 1024),
                (Sort::MemoryLimit, 0)
            ],
        );

        for (outcome, expected) in [
            ("passed", ExitCode::SUCCESS),
            ("exceeded", ExitCode::from(2)),
            ("inconclusive", ExitCode::FAILURE),
            ("unknown", ExitCode::FAILURE),
        ] {
            let reply = Reply::from_result(Ok(serde_json::json!({"outcome": outcome})));
            assert_eq!(cli_exit_code(&reply, invocation.success_check), expected);
        }
    }

    #[test]
    fn docker_usage_repeat_rejects_missing_limits_and_capture_overrides() {
        let parse_line = |line: &str| parse(line.split_ascii_whitespace().map(str::to_owned));
        let base = health::docker_usage::REPEAT_VERB;
        let valid = format!(
            "{base} baseline.json --pane 4 --max-cpu-increase-pp 0 --output-file pair.json"
        );
        let (_, Request::SshCheckDockerUsageRepeat(request)) = parse_line(&valid).unwrap() else {
            panic!("expected a Docker baseline repeat request");
        };
        assert!(!request.match_replacements_by_name);
        assert_eq!(request.connection_generation, None);
        for (from, to) in [
            ("baseline.json", ""),
            ("--pane 4", "--pane 0"),
            ("--pane 4", "--pane 4 --connection-generation 0"),
            ("--max-cpu-increase-pp 0", ""),
            ("--max-cpu-increase-pp 0", "--max-cpu-increase-pp 0.001"),
            (
                "--max-cpu-increase-pp 0",
                "--max-cpu-increase-pp 0 --max-cpu-increase-pp 1",
            ),
            ("--output-file pair.json", ""),
        ] {
            let invalid = valid.replacen(from, to, 1);
            assert!(parse_line(&invalid).is_err(), "{invalid}");
        }
        for extra in [
            "--seconds 5",
            "--filter worker",
            "--sort cpu",
            "--compose-project another",
            "--match-replacements-by-name --match-replacements-by-name",
        ] {
            assert!(parse_line(&format!("{valid} {extra}")).is_err(), "{extra}");
        }
    }

    #[test]
    fn docker_peak_evidence_preserves_both_recordings_and_the_exact_capture_options() {
        use w11term::{control::DockerPeakEvidenceSource, ssh::health::saved::docker_usage::Sort};

        let before_id = "a".repeat(64);
        let after_id = "b".repeat(64);
        let invocation = parse_invocation(
            [
                "--pid",
                "27",
                "--pane",
                "4",
                health::docker_usage::PEAK_EVIDENCE_VERB,
                "before recording.json",
                "after recording.json",
                "--connection-generation",
                "6",
                "--before-id",
                &before_id,
                "--after-id",
                &after_id,
                "--logs",
                "--max-cpu-increase-pp",
                "34.99",
                "--output-file",
                "peak evidence.w11log",
            ]
            .into_iter()
            .map(str::to_owned),
        )
        .unwrap();

        let Request::CompareSshDockerPeakEvidence(request) = invocation.request else {
            panic!("expected a Docker peak evidence capture");
        };
        assert_eq!(invocation.pid, Some(27));
        assert_eq!(request.pane, 4);
        assert_eq!(
            request.connection_generation.map(std::num::NonZeroU64::get),
            Some(6)
        );
        assert_eq!(
            request.before,
            std::path::absolute("before recording.json").unwrap()
        );
        assert_eq!(
            request.after,
            Some(std::path::absolute("after recording.json").unwrap())
        );
        assert_eq!(request.before_id, before_id);
        assert_eq!(request.after_id, Some(after_id));
        assert!(matches!(request.source, DockerPeakEvidenceSource::Logs));
        assert_eq!(request.metric, Sort::Cpu);
        assert_eq!(request.maximum, 3499);
        assert_eq!(
            request.output_file,
            std::path::absolute("peak evidence.w11log").unwrap()
        );
        for outcome in ["exceeded", "inconclusive"] {
            let reply =
                Reply::from_result(Ok(serde_json::json!({ "verdict": { "outcome": outcome } })));
            assert_eq!(
                cli_exit_code(&reply, invocation.success_check),
                ExitCode::SUCCESS
            );
        }
    }

    #[test]
    fn docker_peak_evidence_accepts_an_archive_and_rejects_ambiguous_inputs() {
        use w11term::{control::DockerPeakEvidenceSource, ssh::health::saved::docker_usage::Sort};

        let before_id = "a".repeat(64);
        let uppercase_id = before_id.to_ascii_uppercase();
        let command = format!(
            "{} pair.json --pane 4 --before-id {before_id} --events --max-memory-limit-increase-pp 0 --output-file peak.w11log",
            health::docker_usage::PEAK_EVIDENCE_VERB,
        );
        let parse_line = |line: &str| parse(line.split_ascii_whitespace().map(str::to_owned));
        let (_, Request::CompareSshDockerPeakEvidence(request)) = parse_line(&command).unwrap()
        else {
            panic!("expected a Docker peak evidence capture");
        };
        assert_eq!(request.before, std::path::absolute("pair.json").unwrap());
        assert_eq!(request.after, None);
        assert_eq!(request.after_id, None);
        assert!(matches!(request.source, DockerPeakEvidenceSource::Events));
        assert_eq!(request.metric, Sort::MemoryLimit);
        assert_eq!(request.maximum, 0);

        for (valid, invalid) in [
            ("pair.json", ""),
            ("pair.json", "one.json two.json three.json"),
            ("--pane 4", ""),
            ("--pane 4", "--pane 0"),
            ("--pane 4", "--pane 4 --pane 5"),
            ("--pane 4", "--pane 4 --connection-generation 0"),
            (before_id.as_str(), "abc"),
            (before_id.as_str(), uppercase_id.as_str()),
            ("--events", ""),
            ("--events", "--events --logs"),
            ("--events", "--events --after-id invalid"),
            ("--max-memory-limit-increase-pp 0", ""),
            (
                "--max-memory-limit-increase-pp 0",
                "--max-cpu-increase-pp 0.001",
            ),
            (
                "--max-memory-limit-increase-pp 0",
                "--max-memory-increase-bytes 1 --max-cpu-increase-pp 0",
            ),
            ("--output-file peak.w11log", ""),
            (
                "--output-file peak.w11log",
                "--output-file peak.w11log --output-file second.w11log",
            ),
        ] {
            let invalid_command = command.replacen(valid, invalid, 1);
            assert!(parse_line(&invalid_command).is_err(), "{invalid_command}");
        }
    }

    #[test]
    fn deployment_batch_gate_requires_an_earlier_archive() {
        let batch = "check-sftp-deployments --reference-file base.w11folder --policy policy.json --current-root /deploy --current-pane 4";
        let parse_options = |flags: &str| {
            parse_invocation(
                batch
                    .split_ascii_whitespace()
                    .chain(flags.split_ascii_whitespace())
                    .map(str::to_owned),
            )
        };
        let invocation =
            parse_options("--require-no-regressions --compare-with before.zip").unwrap();
        assert_eq!(
            invocation.success_check,
            Some(SuccessCheck::SftpRegressionGate)
        );
        assert!(
            invocation
                .deployment_evidence
                .compare_with
                .unwrap()
                .value()
                .path()
                .ends_with("before.zip")
        );
        assert_eq!(
            parse_options("--compare-with before.zip")
                .unwrap()
                .success_check,
            Some(SuccessCheck::SftpDeploymentBatch),
        );
        for flags in [
            "--require-no-regressions",
            "--compare-with",
            "--compare-with before.zip --compare-with another.zip",
            "--compare-with before.zip --require-no-regressions --require-no-regressions",
            "--compare-with before.zip --evidence-bundle output.zip --report-directory reports",
        ] {
            assert!(parse_options(flags).is_err(), "{flags}");
        }
    }

    #[test]
    fn service_run_discovery_pins_a_literal_unit_and_optional_connection() {
        let parse_line = |command: &str| parse(command.split_whitespace().map(str::to_owned));
        let (pid, request) = parse_line(
            "--pid 27 --pane 4 ssh-health-service-runs --service api@tenant.service --connection-generation 6",
        )
        .unwrap();
        assert_eq!(pid, Some(27));
        assert_eq!(
            serde_json::to_value(request).unwrap(),
            serde_json::json!({
                "verb": "ssh-health-service-runs",
                "pane": 4,
                "unit": "api@tenant.service",
                "connection_generation": 6,
            })
        );
        let (_, unpinned) =
            parse_line("ssh-health-service-runs --pane 4 --service api.service").unwrap();
        assert_eq!(
            serde_json::to_value(unpinned).unwrap(),
            serde_json::json!({"verb": "ssh-health-service-runs", "pane": 4, "unit": "api.service"})
        );
        for arguments in [
            "--pane 4 ssh-health-service-runs --pane 5 --service api.service",
            "ssh-health-service-runs --pane 0 --service api.service",
            "ssh-health-service-runs --pane 4 --service api@.service",
            "ssh-health-service-runs --pane 4 --service *.service",
            "ssh-health-service-runs --pane 4 --service api.service --service other.service",
            "ssh-health-service-runs --pane 4 --service api.service --connection-generation 0",
            "ssh-health-service-runs --pane 4 --service api.service --limit 1",
            "ssh-health-service-runs --pane 4",
            "ssh-health-service-runs --service api.service",
        ] {
            assert!(parse_line(arguments).is_err(), "{arguments}");
        }
    }

    #[test]
    fn ssh_timer_queries_use_exact_units_and_connection_pins() {
        let parse_line = |command: &str| parse(command.split_whitespace().map(str::to_owned));
        let (pid, request) = parse_line(
            "--pid 27 --pane 4 ssh-health-timers --connection-generation 6 --loaded-only",
        )
        .unwrap();
        assert_eq!(pid, Some(27));
        assert_eq!(
            serde_json::to_value(request).unwrap(),
            serde_json::json!({
                "verb": "ssh-health-timers", "pane": 4, "connection_generation": 6, "loaded_only": true,
            })
        );
        let (_, request) = parse_line("ssh-health-timers --pane 4").unwrap();
        assert_eq!(
            serde_json::to_value(request).unwrap(),
            serde_json::json!({
                "verb": "ssh-health-timers", "pane": 4,
            })
        );
        let (_, request) = parse_line(
            r"ssh-health-timer --pane 4 --timer backup@work\x2dwest.timer --calendar-rule 2",
        )
        .unwrap();
        assert_eq!(
            serde_json::to_value(request).unwrap(),
            serde_json::json!({
                "verb": "ssh-health-timer", "pane": 4, "unit": r"backup@work\x2dwest.timer", "calendar_rule": 2,
            })
        );
        for arguments in [
            "ssh-health-timers --pane 0",
            "--pane 4 ssh-health-timers --pane 5",
            "ssh-health-timers --pane 4 --connection-generation 0",
            "ssh-health-timers --pane 4 --loaded-only --loaded-only",
            "ssh-health-timers --pane 4 --timer backup.timer",
            "ssh-health-timer --pane 4 --timer *.timer",
            "ssh-health-timer --pane 4 --timer backup@.timer",
            "ssh-health-timer --pane 4 --timer backup.service",
            "ssh-health-timer --pane 4 --timer backup.timer --calendar-rule 0",
            "ssh-health-timer --pane 4 --timer backup.timer --calendar-rule 1 --calendar-rule 2",
            "ssh-health-timer --pane 4 --timer backup.timer --loaded-only",
            "ssh-health-timer --pane 4",
        ] {
            assert!(parse_line(arguments).is_err(), "{arguments}");
        }
    }

    #[test]
    fn service_run_comparison_requires_distinct_exact_ids_and_a_destination() -> Result<()> {
        let older = "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF";
        let newer = "0123456789abcdef0123456789abcdef";
        let parse_line = |command: &str| parse(command.split_whitespace().map(str::to_owned));
        let command = "compare-ssh-service-runs --pane 4 --service worker.service";
        let (_, request) = parse_line(&format!(
            "--pid 27 {command} --before {older} --after {newer} --severity warning --connection-generation 8 --output-file runs.w11log"
        ))?;
        let wire = serde_json::to_value(request)?;
        assert_eq!(wire["verb"], "compare-ssh-service-runs");
        assert_eq!(wire["pane"], 4);
        assert_eq!(wire["unit"], "worker.service");
        assert_eq!(wire["before"], older);
        assert_eq!(wire["after"], newer);
        assert_eq!(wire["severity"], "warning");
        assert_eq!(wire["connection_generation"], 8);
        assert!(wire.get("after_pane").is_none());
        assert!(wire.get("after_connection_generation").is_none());
        assert!(wire.get("after_unit").is_none());
        assert_eq!(
            wire["output_file"],
            serde_json::to_value(std::path::absolute("runs.w11log")?)?
        );
        for suffix in [
            format!(
                "--before {older} --after {} --output-file runs.w11log",
                older.to_ascii_lowercase()
            ),
            format!("--before latest --after {newer} --output-file runs.w11log"),
            format!(
                "--before {older} --after 00000000000000000000000000000000 --output-file runs.w11log"
            ),
            format!("--before {older} --after {newer}"),
            format!("--before {older} --output-file runs.w11log"),
            format!("--before {older} --after {newer} --severity info --output-file runs.w11log"),
        ] {
            assert!(
                parse_line(&format!("{command} {suffix}")).is_err(),
                "{suffix}"
            );
        }
        Ok(())
    }

    #[test]
    fn service_run_comparison_passes_separate_after_pane_unit_and_generation() -> Result<()> {
        let id = "0123456789abcdef0123456789abcdef";
        let command = format!(
            "compare-ssh-service-runs --pane 4 --service worker.service --before {id} --after {id} --output-file runs.w11log"
        );
        let parse_line = |flags: &str| {
            let arguments = format!("{command} {flags}");
            parse(arguments.split_whitespace().map(str::to_owned))
        };
        let (_, request) = parse_line(
            "--after-pane 9 --connection-generation 3 --after-connection-generation 6 --after-service worker@peer.service",
        )?;
        let wire = serde_json::to_value(request)?;
        assert_eq!(wire["after_pane"], 9);
        assert_eq!(wire["after_connection_generation"], 6);
        assert_eq!(wire["after_unit"], "worker@peer.service");
        assert!(parse_line("--after-pane 9").is_ok());
        assert!(parse_line("--after-service worker@peer.service").is_ok());
        for flags in [
            "--after-pane 4",
            "--after-pane 0 --after-service worker@peer.service",
            "--after-pane 9 --after-connection-generation 0",
            "--after-pane 9 --after-service worker@.service",
        ] {
            assert!(parse_line(flags).is_err(), "{flags}");
        }
        Ok(())
    }

    #[test]
    fn service_run_comparison_resolves_each_window_to_absolute_seconds() -> Result<()> {
        let id = "0123456789abcdef0123456789abcdef";
        let command = format!(
            "compare-ssh-service-runs --pane 4 --service worker.service --before {id} --after {id} --output-file runs.w11log"
        );
        let parse_line = |flags: &str| {
            let arguments = format!("{command} {flags}");
            parse(arguments.split_whitespace().map(str::to_owned))
        };
        let before =
            "--before-from 2026-11-01T01:30:00-07:00 --before-until 2026-11-01T01:31:00-07:00";
        let after =
            "--after-from 2026-11-01T01:30:00-08:00 --after-until 2026-11-01T01:31:00-08:00";
        let (_, both) = parse_line(&format!("{before} {after}"))?;
        let wire = serde_json::to_value(both)?;
        assert_eq!(
            wire["before_range"],
            serde_json::json!({"from": 1793521800, "before": 1793521860})
        );
        assert_eq!(
            wire["after_range"],
            serde_json::json!({"from": 1793525400, "before": 1793525460})
        );
        let (_, mixed) = parse_line(after)?;
        let wire = serde_json::to_value(mixed)?;
        assert!(wire.get("before_range").is_none());
        assert_eq!(wire["after_range"]["from"], 1793525400);
        for flags in [
            "--before-from 2026-11-01T08:30:00Z".to_owned(),
            "--after-from 2026-11-01T09:31:00Z --after-until 2026-11-01T09:30:00Z".to_owned(),
            "--after-from 2026-11-01T09:30:00.1Z --after-until 2026-11-01T09:31:00Z".to_owned(),
            format!(
                "{before} --after-from 2026-11-01T08:30:00Z --after-until 2026-11-01T08:31:00Z"
            ),
        ] {
            assert!(parse_line(&flags).is_err(), "{flags}");
        }
        Ok(())
    }

    #[test]
    fn lists_windows_and_targets_a_specific_gui_window() {
        let parse_line = |command: &str| parse(command.split_whitespace().map(str::to_owned));
        let (pid, request) = parse_line("--pid 7 list-windows").unwrap();
        assert_eq!(pid, Some(7));
        assert_eq!(
            serde_json::to_value(request).unwrap(),
            serde_json::json!({"verb":"list-windows"})
        );
        let (_, request) = parse_line("open --profile desk --window 12 --activate").unwrap();
        assert!(matches!(
            request,
            Request::Open {
                window_id: Some(control::WindowTarget::Id(12)),
                activate: true,
                ..
            }
        ));
        let (_, request) = parse_line("open --profile desk").unwrap();
        assert!(matches!(
            request,
            Request::Open {
                window_id: None,
                ..
            }
        ));
        let legacy: Request = serde_json::from_value(serde_json::json!({
            "verb": "open",
            "profile": "desk",
            "rows": 30
        }))
        .unwrap();
        assert!(matches!(
            legacy,
            Request::Open {
                window_id: None,
                rows: Some(30),
                ..
            }
        ));
        for invalid in [
            "list-windows --pane 1",
            "open --profile desk --window 0",
            "open --profile desk --window 1 --window 2",
            "open --profile desk --tab 1",
        ] {
            assert!(parse_line(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn sets_a_percentage_for_two_distinct_panes() {
        let parse_line = |command: &str| parse(command.split_whitespace().map(str::to_owned));
        let (pid, request) =
            parse_line("--pid 3 resize-split --pane 42 --target-pane 57 --percent 62.5").unwrap();
        assert_eq!(pid, Some(3));
        assert_eq!(
            serde_json::to_value(request).unwrap(),
            serde_json::json!({"verb":"resize-split","pane":42,"target_pane":57,"percent":62.5})
        );
        for invalid in [
            "resize-split --pane 1 --target-pane 2",
            "resize-split --pane 1 --percent 50",
            "resize-split --pane 1 --target-pane 1 --percent 50",
            "resize-split --pane 1 --target-pane 0 --percent 50",
            "resize-split --pane 1 --target-pane 2 --percent 50 --percent 60",
            "resize-split --pane 1 --target-pane 2 --percent 0",
            "resize-split --pane 1 --target-pane 2 --percent 100",
            "resize-split --pane 1 --target-pane 2 --percent NaN",
            "resize-split --pane 1 --target-pane 2 --percent inf",
        ] {
            assert!(parse_line(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn arrange_panes_requires_one_positive_pane_and_an_explicit_layout() {
        let parse_line = |command: &str| parse(command.split_whitespace().map(str::to_owned));
        let usage = "w11term-cli [--pid PID] arrange-panes --pane ID --layout grid|columns|rows|balance|main-left|main-top";
        assert!(automation::HELP.lines().any(|line| line == usage));
        for layout in [
            "grid",
            "columns",
            "rows",
            "balance",
            "main-left",
            "main-top",
        ] {
            let (pid, request) = parse_line(&format!(
                "--pid 3 arrange-panes --pane 42 --layout {layout}"
            ))
            .unwrap();
            assert_eq!(pid, Some(3));
            assert_eq!(
                serde_json::to_value(request).unwrap(),
                serde_json::json!({"verb":"arrange-panes","pane":42,"layout":layout})
            );
        }
        assert!(parse_line("--pane 42 arrange-panes --layout rows").is_ok());
        for invalid in [
            "arrange-panes",
            "arrange-panes --layout grid",
            "arrange-panes --pane 42",
            "arrange-panes --pane 42 --layout",
            "arrange-panes --pane 0 --layout rows",
            "arrange-panes --pane -1 --layout columns",
            "arrange-panes --pane 42 --layout diagonal",
            "arrange-panes --pane 42 --layout main_left",
            "arrange-panes --pane 42 --layout main-left --activate",
            "arrange-panes --pane 42 --layout main-top --target-pane 43",
            "arrange-panes --layout main-top",
            "arrange-panes --pane 42 --layout grid --layout balance",
            "arrange-panes --pane 42 --pane 43 --layout rows",
            "--pane 42 arrange-panes --pane 43 --layout rows",
            "--pid 3 --pid 4 arrange-panes --pane 42 --layout grid",
            "--pid 3 arrange-panes --pane 42 --layout grid --pid 4",
            "arrange-panes --pid 0 --pane 42 --layout grid",
            "arrange-panes --pane 42 --layout rows --activate",
            "arrange-panes --pane 42 --layout grid --target-pane 43",
            "arrange-panes --pane 42 --layout grid trailing",
            "arrange-panes --pane 42 --axis columns",
            "get-tab-layout --pane 42 --layout rows",
        ] {
            assert!(parse_line(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn saved_layout_requires_a_pane_revision_workspace_and_zero_based_tab() {
        let usage = "w11term-cli [--pid PID] apply-workspace-layout --pane ID --layout-revision N --name NAME --tab-index INDEX";
        assert!(automation::HELP.lines().any(|line| line == usage));
        let verb = "apply-workspace-layout";
        let args = [
            "--pid",
            "3",
            "--pane",
            "42",
            verb,
            "--name",
            "Fleet Ops",
            "--tab-index",
            "0",
            "--layout-revision",
            "17",
        ];
        let (pid, request) = parse(args.map(str::to_owned)).unwrap();
        assert_eq!(pid, Some(3));
        assert_eq!(
            serde_json::to_value(request).unwrap(),
            serde_json::json!({
                "verb":verb,"pane":42,"layout_revision":17,"name":"Fleet Ops","tab_index":0
            })
        );
        for invalid in ["", "   ", " Ops", "Ops ", "Ops\n", "--skip-ssh-commands"] {
            let mut bad = args;
            bad[6] = invalid;
            assert!(parse(bad.map(str::to_owned)).is_err(), "{invalid:?}");
        }
        let parse_line = |command: &str| parse(command.split_whitespace().map(str::to_owned));
        let limit = w11term::workspace::MAX_WORKSPACE_TABS;
        let live = format!("{verb} --pane 42 --layout-revision 17");
        let full = format!("{live} --name Fleet --tab-index 0");
        let (_, last) =
            parse_line(&format!("{live} --tab-index {} --name Fleet", limit - 1)).unwrap();
        assert!(
            matches!(last, Request::ApplyWorkspaceLayout { tab_index, .. } if tab_index == limit - 1)
        );
        for invalid in [
            format!("{verb} --pane 42 --name Fleet --tab-index 0"),
            format!("{verb} --layout-revision 17 --name Fleet --tab-index 0"),
            format!("{live} --tab-index 0"),
            format!("{live} --name Fleet"),
            format!("{live} --name Fleet --tab-index"),
            format!("{live} --name Fleet --tab-index {limit}"),
            format!("{live} --name Fleet --tab-index -1"),
            format!("{live} --name Fleet --tab-index abc"),
            format!("{full} --tab-index 1"),
            format!("{full} --name Another"),
            format!("{full} --pane 42"),
            format!("{full} --layout-revision 18"),
            format!("--pane 42 {full}"),
            format!("--pid 0 {full}"),
            format!("--pid 3 --pid 4 {full}"),
            format!("--pid 3 {full} --pid 4"),
            full.replace("--pane 42", "--pane 0"),
            full.replace("--layout-revision 17", "--layout-revision 0"),
            format!("{full} --layout grid"),
            format!("{full} --activate"),
            format!("{full} --skip-ssh-commands"),
            format!("{full} --window 2"),
            format!("{full} trailing"),
        ] {
            assert!(parse_line(&invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn copy_tab_layout_targets_distinct_panes_at_two_reviewed_revisions() {
        let usage = "w11term-cli [--pid PID] copy-tab-layout --pane ID --layout-revision N --source-pane ID --source-layout-revision N";
        assert!(automation::HELP.lines().any(|line| line == usage));
        let parse_line = |command: &str| parse(command.split_whitespace().map(str::to_owned));
        let verb = "copy-tab-layout";
        let dest = "--pane 42 --layout-revision 17";
        let source = "--source-pane 51 --source-layout-revision 99";
        let full = format!("{verb} {dest} {source}");
        for valid in [
            format!("--pid 3 {full}"),
            format!("{verb} {source} {dest} --pid 3"),
            format!("--pane 42 {verb} {source} --pid 3 --layout-revision 17"),
        ] {
            let (pid, request) = parse_line(&valid).unwrap();
            assert_eq!(pid, Some(3));
            assert_eq!(
                serde_json::to_value(request).unwrap(),
                serde_json::json!({
                    "verb":verb,"pane":42,"layout_revision":17,
                    "source_pane":51,"source_layout_revision":99
                })
            );
        }
        assert!(parse_line(&full.replace("99", &u64::MAX.to_string())).is_ok());
        for option in [
            "--pane 42",
            "--layout-revision 17",
            "--source-pane 51",
            "--source-layout-revision 99",
        ] {
            let flag = option.split_once(' ').unwrap().0;
            for value in ["", "0", "-1", "latest", "18446744073709551616"] {
                let invalid = full.replace(option, &format!("{flag} {value}"));
                assert!(parse_line(&invalid).is_err(), "{invalid}");
            }
            assert!(parse_line(&full.replace(option, "")).is_err(), "{option}");
            assert!(parse_line(&format!("{full} {option}")).is_err(), "{option}");
        }
        for invalid in [
            full.replace("--source-pane 51", "--source-pane 42"),
            format!("--pid 0 {full}"),
            format!("--pid 3 --pid 4 {full}"),
            format!("--pid 3 {full} --pid 4"),
            format!("--pane 42 {full}"),
            format!("--source-pane 51 {verb} {dest} --source-layout-revision 99"),
            format!("{full} --activate"),
            format!("{full} --name Desk"),
            format!("{full} --tab-index 0"),
            format!("{full} --target-pane 8"),
            format!("{full} trailing"),
            format!("undo-pane-layout {dest} --source-pane 51"),
            format!("redo-pane-layout {dest} --source-layout-revision 99"),
        ] {
            assert!(parse_line(&invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn layout_history_targets_one_pane_at_the_reviewed_revision() {
        let parse_line = |command: &str| parse(command.split_whitespace().map(str::to_owned));
        for verb in ["undo-pane-layout", "redo-pane-layout"] {
            let usage = format!("w11term-cli [--pid PID] {verb} --pane ID --layout-revision N");
            assert!(automation::HELP.lines().any(|line| line == usage));
            let full = format!("{verb} --pane 42 --layout-revision 17");
            for valid in [
                format!("--pid 3 {full}"),
                format!("--pane 42 {verb} --layout-revision 17 --pid 3"),
                format!("{verb} --pid 3 --layout-revision 17 --pane 42"),
            ] {
                let (pid, request) = parse_line(&valid).unwrap();
                assert_eq!(pid, Some(3));
                assert_eq!(
                    serde_json::to_value(request).unwrap(),
                    serde_json::json!({"verb":verb,"pane":42,"layout_revision":17})
                );
            }
            assert!(parse_line(&format!("{verb} --pane 1 --layout-revision {}", u64::MAX)).is_ok());
            for invalid in [
                verb.to_owned(),
                format!("{verb} --pane 42"),
                format!("{verb} --layout-revision 17"),
                format!("{verb} --pane 42 --layout-revision"),
                format!("{verb} --pane 0 --layout-revision 17"),
                format!("{verb} --pane -1 --layout-revision 17"),
                format!("{verb} --pane 42 --layout-revision 0"),
                format!("{verb} --pane 42 --layout-revision -1"),
                format!("{verb} --pane 42 --layout-revision 18446744073709551616"),
                format!("{verb} --pane 42 --layout-revision latest"),
                format!("{full} --layout-revision 18"),
                format!("{full} --pane 43"),
                format!("--pane 43 {full}"),
                format!("--pane 42 --pane 43 {verb} --layout-revision 17"),
                format!("--pid 0 {full}"),
                format!("--pid 3 --pid 4 {full}"),
                format!("--pid 3 {full} --pid 4"),
                format!("{full} --pid 3 --pid 4"),
                format!("--layout-revision 17 {verb} --pane 42"),
                format!("--no-paste {full}"),
                format!("{full} --activate"),
                format!("{full} --layout grid"),
                format!("{full} trailing"),
            ] {
                assert!(parse_line(&invalid).is_err(), "{invalid}");
            }
        }
        assert!(parse_line("get-tab-layout --pane 42 --layout-revision 17").is_err());
    }

    #[test]
    fn reads_the_layout_of_one_exact_pane() {
        let parse_line = |command: &str| parse(command.split_whitespace().map(str::to_owned));
        let (pid, request) = parse_line("--pid 3 get-tab-layout --pane 42").unwrap();
        assert_eq!(pid, Some(3));
        assert_eq!(
            serde_json::to_value(request).unwrap(),
            serde_json::json!({"verb":"get-tab-layout","pane":42})
        );
        for invalid in [
            "get-tab-layout",
            "get-tab-layout --pane 0",
            "get-tab-layout --pane 1 --pane 2",
            "get-tab-layout --pane 1 --activate",
            "get-tab-layout --window 1",
            "get-tab-layout --pane 1 trailing",
        ] {
            assert!(parse_line(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn selects_an_exact_pane_and_requires_an_explicit_zoom_state() {
        let parse_line = |command: &str| parse(command.split_whitespace().map(str::to_owned));
        assert!(matches!(
            parse_line("--pid 3 focus-pane --pane 42").unwrap(),
            (Some(3), Request::FocusPane { pane: 42 })
        ));
        let (_, request) = parse_line("zoom-pane --pane 42 --on").unwrap();
        assert_eq!(
            serde_json::to_value(request).unwrap(),
            serde_json::json!({"verb":"zoom-pane","pane":42,"zoomed":true})
        );
        assert!(matches!(
            parse_line("zoom-pane --off --pane 42").unwrap(),
            (
                _,
                Request::ZoomPane {
                    pane: 42,
                    zoomed: false
                }
            )
        ));
        for invalid in [
            "focus-pane --pane 0",
            "focus-pane --pane 1 --pane 2",
            "focus-pane --pane 1 --on",
            "focus-pane --pane 1 --window 2",
            "zoom-pane --pane 1",
            "zoom-pane --on",
            "zoom-pane --pane 0 --on",
            "zoom-pane --pane 1 --pane 2 --on",
            "zoom-pane --pane 1 --on --off",
            "zoom-pane --pane 1 --off --off",
        ] {
            assert!(parse_line(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn pins_tabs_and_keeps_hidden_colors_distinct_from_profile_defaults() {
        let parse_line = |command: &str| parse(command.split_whitespace().map(str::to_owned));
        let (_, pin) = parse_line("pin-tab --window 12 --tab 14 --off").unwrap();
        assert_eq!(
            serde_json::to_value(pin).unwrap(),
            serde_json::json!({"verb":"pin-tab","window_id":12,"tab_id":14,"pinned":false})
        );
        for (option, expected) in [
            ("--color BLUE", serde_json::json!("blue")),
            ("--color none", serde_json::json!("none")),
            ("--reset", serde_json::Value::Null),
        ] {
            let (_, command) =
                parse_line(&format!("set-tab-color --window 12 --tab 14 {option}")).unwrap();
            let value = serde_json::to_value(command).unwrap();
            assert_eq!(
                value,
                serde_json::json!({"verb":"set-tab-color","window_id":12,"tab_id":14,"color":expected})
            );
            assert!(matches!(
                serde_json::from_value::<Request>(value),
                Ok(Request::SetTabColor { .. })
            ));
        }
        for invalid in [
            "pin-tab --window 12 --tab 14",
            "pin-tab --tab 14 --on",
            "pin-tab --window 12 --on",
            "pin-tab --window 12 --tab 14 --on --off",
            "set-tab-color --window 12 --tab 14",
            "set-tab-color --window 12 --tab 14 --color chartreuse",
            "set-tab-color --window 12 --tab 14 --color blue --reset",
            "set-tab-color --window 12 --tab 14 --color blue --color red",
        ] {
            assert!(parse_line(invalid).is_err(), "{invalid}");
        }
        assert!(
            serde_json::from_value::<Request>(
                serde_json::json!({"verb":"set-tab-color","window_id":12,"tab_id":14})
            )
            .is_err()
        );
    }

    #[test]
    fn existing_window_targets_support_exact_names_and_keep_numeric_ids() {
        let parse_line = |command: &str| parse(command.split_whitespace().map(str::to_owned));
        for command in [
            "open --profile desk",
            "move-tab --pane 1",
            "list-alerts",
            "mark-alerts-read --arrival 0",
            "list-tabs",
            "reorder-tabs --tab 1",
            "set-tab-position --tab 1 --position last",
            "rename-window --reset",
            "rename-tab --tab 1 --name Ops",
            "pin-tab --tab 1 --on",
            "set-tab-color --tab 1 --reset",
            "get-workspace --name W",
            "open-workspace --name W",
            "repair-workspace --name W --replace A B",
            "save-workspace --name W",
        ] {
            for (target, expected) in [
                ("5", serde_json::json!(5)),
                ("@5", serde_json::json!({"name":"5"})),
                ("@@Build", serde_json::json!({"name":"@Build"})),
            ] {
                let (_, request) = parse_line(&format!("{command} --window {target}")).unwrap();
                let wire = serde_json::to_value(request).unwrap();
                assert_eq!(wire["window_id"], expected, "{command}");
                serde_json::from_value::<Request>(wire).unwrap();
            }
        }
        for malformed in [
            "list-tabs --window @",
            "list-tabs --window Ops",
            "list-tabs --window 1 --window @Ops",
            "open --profile desk --window @Ops --new-window",
            "move-tab --pane 1 --window @Ops --new-window",
            "rename-tab --window @Ops --tab @Ops --reset",
            "get-ssh-group-roster --window @Ops --tab 1",
        ] {
            assert!(parse_line(malformed).is_err(), "{malformed}");
        }
        for bad in [
            serde_json::json!({"name":"Ops","id":2}),
            serde_json::json!({"name":""}),
            serde_json::json!("Ops"),
        ] {
            assert!(
                serde_json::from_value::<Request>(
                    serde_json::json!({"verb":"list-tabs","window_id":bad})
                )
                .is_err()
            );
        }
    }

    #[test]
    fn finds_a_named_window_with_optional_bounded_wait() {
        let (_, request) =
            parse(["find-window", "--name", "Build logs"].map(str::to_owned)).unwrap();
        assert_eq!(
            serde_json::to_value(request).unwrap(),
            serde_json::json!({"verb":"find-window","name":"Build logs"})
        );
        let parse_line = |command: &str| parse(command.split_whitespace().map(str::to_owned));
        let (pid, request) = parse_line("--pid 7 find-window --timeout 12 --name Logs").unwrap();
        assert_eq!(pid, Some(7));
        assert_eq!(
            serde_json::to_value(request).unwrap(),
            serde_json::json!({"verb":"find-window","name":"Logs","timeout_seconds":12})
        );
        for invalid in [
            "find-window",
            "find-window --name A --name B",
            "find-window --name A --window 2",
            "find-window --name A --timeout 0",
            "find-window --name A --timeout 3601",
            "find-window --name A --timeout 1 --timeout 3",
            "find-window --name A --activate",
        ] {
            assert!(parse_line(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn window_naming_requires_one_destination_and_an_explicit_name_or_reset() {
        let parse_line = |command: &str| parse(command.split_whitespace().map(str::to_owned));
        for (option, name) in [("--name Fleet", Some("Fleet")), ("--reset", None)] {
            let (_, request) = parse_line(&format!("rename-window --window 12 {option}")).unwrap();
            let wire = serde_json::json!({"verb":"rename-window","window_id":12,"name":name});
            assert_eq!(serde_json::to_value(request).unwrap(), wire);
            let Request::RenameWindow {
                window_id: control::WindowTarget::Id(12),
                name: parsed,
            } = serde_json::from_value(wire).unwrap()
            else {
                panic!("wrong window request")
            };
            assert_eq!(parsed.as_ref().map(|title| title.as_str()), name);
        }
        for invalid in [
            "rename-window --reset",
            "rename-window --window 0 --reset",
            "rename-window --window 1 --window 2 --reset",
            "rename-window --window 1",
            "rename-window --window 1 --reset --name Dev",
            "rename-window --window 1 --name Dev --name Ops",
            "rename-window --window 1 --tab 2 --reset",
            "rename-window --window 1 --activate --reset",
        ] {
            assert!(parse_line(invalid).is_err(), "{invalid}");
        }
        for invalid in [
            serde_json::json!({"verb":"rename-window","window_id":12}),
            serde_json::json!({"verb":"rename-window","window_id":12,"name":" Leading"}),
            serde_json::json!({"verb":"rename-window","window_id":12,"name":"a".repeat(129)}),
        ] {
            assert!(serde_json::from_value::<Request>(invalid).is_err());
        }
    }

    #[test]
    fn names_terminal_tabs_and_panes_with_an_explicit_reset() {
        let (_, request) = parse(
            [
                "rename-tab",
                "--window",
                "12",
                "--tab",
                "14",
                "--name",
                "Fleet Ops",
            ]
            .into_iter()
            .map(str::to_owned),
        )
        .unwrap();
        assert_eq!(
            serde_json::to_value(request).unwrap(),
            serde_json::json!({"verb":"rename-tab","window_id":12,"tab_id":14,"name":"Fleet Ops"})
        );
        let parse_line = |command: &str| parse(command.split_whitespace().map(str::to_owned));
        let (_, request) = parse_line("rename-pane --pane 42 --reset").unwrap();
        let reset = serde_json::json!({"verb":"rename-pane","pane":42,"name":null});
        assert_eq!(serde_json::to_value(request).unwrap(), reset);
        assert!(matches!(
            serde_json::from_value::<Request>(reset).unwrap(),
            Request::RenamePane {
                pane: 42,
                name: None
            }
        ));
        for invalid in [
            "rename-tab --tab 14 --reset",
            "rename-tab --window 12 --reset",
            "rename-tab --window 12 --tab 0 --reset",
            "rename-pane --pane 42",
            "rename-pane --pane 42 --name Fleet --reset",
            "rename-pane --pane 42 --reset --reset",
            "rename-pane --pane 42 --window 12 --name Fleet",
        ] {
            assert!(parse_line(invalid).is_err(), "{invalid}");
        }
        for invalid in [
            serde_json::json!({"verb":"rename-pane","pane":42}),
            serde_json::json!({"verb":"rename-tab","window_id":12,"tab_id":14}),
            serde_json::json!({"verb":"rename-tab","window_id":12,"tab_id":14,"name":" Fleet "}),
            serde_json::json!({"verb":"rename-pane","pane":42,"name":"invalid\nname"}),
        ] {
            assert!(serde_json::from_value::<Request>(invalid).is_err());
        }
    }

    #[test]
    fn single_tab_position_requires_a_unique_target_and_one_based_position_or_edge() {
        let parse_line = |command: &str| parse(command.split_whitespace().map(str::to_owned));
        let command = "set-tab-position --window 12 --tab 14";
        for (arg, position) in [
            ("3", serde_json::json!(3)),
            ("FIRST", serde_json::json!("first")),
            ("last", serde_json::json!("last")),
        ] {
            let (_, request) = parse_line(&format!("{command} --position {arg}")).unwrap();
            let wire = serde_json::to_value(request).unwrap();
            assert_eq!(
                wire,
                serde_json::json!({"verb":"set-tab-position","window_id":12,"tab_id":14,"position":position})
            );
            serde_json::from_value::<Request>(wire).unwrap();
        }
        for invalid in [
            command,
            "set-tab-position --window 12 --position 1",
            "set-tab-position --tab 14 --position 1",
            "set-tab-position --window 12 --tab 14 --position 0",
            "set-tab-position --window 12 --tab 14 --position -1",
            "set-tab-position --window 12 --tab 14 --position middle",
            "set-tab-position --window 12 --tab 14 --position 1 --position last",
            "set-tab-position --window 12 --tab 14 --position 1 --tab 15",
            "reorder-tabs --window 12 --tab 14 --position 1",
        ] {
            assert!(parse_line(invalid).is_err(), "{invalid}");
        }
        for position in serde_json::json!([0, -1, 1.5, "1", "middle", null])
            .as_array()
            .unwrap()
        {
            let wire = serde_json::json!({"verb":"set-tab-position","window_id":12,"tab_id":14,"position":position});
            assert!(
                serde_json::from_value::<Request>(wire).is_err(),
                "{position}"
            );
        }
    }

    #[test]
    fn acknowledges_only_explicit_alert_ids_in_one_window() {
        let parse_line = |args: &str| {
            parse(
                format!("mark-alerts-read {args}")
                    .split_whitespace()
                    .map(str::to_owned),
            )
        };
        let (_, request) = parse_line("--window @Ops --arrival 0 --arrival 12").unwrap();
        assert_eq!(
            serde_json::to_value(request).unwrap(),
            serde_json::json!({
                "verb":"mark-alerts-read", "window_id":{"name":"Ops"}, "arrival_ids":[0,12]
            })
        );
        for args in [
            "--window 1",
            "--arrival 1",
            "--window 0 --arrival 1",
            "--window 1 --arrival -1",
            "--window 1 --arrival 2 --arrival 2",
            "--window 1 --arrival 2 --pane 1",
            "--window 1 --arrival 2 --tab 1",
            "--window 1 --arrival 2 --unread",
            "--window 1 --arrival 2 --include-text",
            "--window 1 --arrival 2 --all",
        ] {
            assert!(parse_line(args).is_err(), "{args}");
        }
    }

    #[test]
    fn lists_alerts_only_for_one_explicit_window_and_scope() {
        let parse_line = |command: &str| parse(command.split_whitespace().map(str::to_owned));
        for (args, expected) in [
            (
                "--window @Ops --filter is:unread --timeout 15",
                serde_json::json!({"verb":"list-alerts","window_id":{"name":"Ops"},"filter":"is:unread","timeout_seconds":15}),
            ),
            (
                "--window @Ops --pane 4 --after-arrival 0 --filter type:bell",
                serde_json::json!({"verb":"list-alerts","window_id":{"name":"Ops"},"pane":4,"filter":"type:bell","after_arrival":0}),
            ),
            (
                "--window 2",
                serde_json::json!({"verb":"list-alerts","window_id":2}),
            ),
            (
                "--window @Ops --unread --tab 6",
                serde_json::json!({"verb":"list-alerts","window_id":{"name":"Ops"},"tab_id":6,"unread":true}),
            ),
            (
                "--window 2 --pane 7 --include-text",
                serde_json::json!({"verb":"list-alerts","window_id":2,"pane":7,"include_text":true}),
            ),
        ] {
            let (_, request) = parse_line(&format!("list-alerts {args}")).unwrap();
            assert_eq!(serde_json::to_value(request).unwrap(), expected);
        }
        for args in [
            "",
            "--unread",
            "--window 1 --pane 0",
            "--window 1 --tab 0",
            "--window 1 --tab 3 --pane 7",
            "--window 1 --tab 3 --tab 4",
            "--window 1 --unread --unread",
            "--window 1 --filter --include-text",
            "--window 1 --filter x --filter y",
            "--window 1 --after-arrival -1",
            "--window 1 --timeout 0",
            "--window 1 --timeout 3601",
            "--window 1 --timeout 2 --timeout 3",
            "--window 1 --after-arrival 0 --after-arrival 1",
            "--window 1 --include-text --include-text",
            "--window 1 --window 2",
            "--window 1 --activate",
        ] {
            assert!(
                parse_line(&format!("list-alerts {args}")).is_err(),
                "{args}"
            );
        }
    }

    #[test]
    fn lists_tabs_and_accepts_the_requested_order_in_one_window() {
        let parse_line = |command: &str| parse(command.split_whitespace().map(str::to_owned));
        assert!(matches!(
            parse_line("--pid 7 list-tabs --window 12").unwrap(),
            (
                Some(7),
                Request::ListTabs {
                    window_id: control::WindowTarget::Id(12)
                }
            )
        ));
        let (_, request) = parse_line("reorder-tabs --window 12 --tab 14 --tab 2 --tab 6").unwrap();
        assert_eq!(
            serde_json::to_value(request).unwrap(),
            serde_json::json!({"verb":"reorder-tabs","window_id":12,"tab_ids":[14,2,6]})
        );
        for invalid in [
            "list-tabs",
            "list-tabs --window 0",
            "list-tabs --window 12 --tab 14",
            "reorder-tabs --tab 14",
            "reorder-tabs --window 12",
            "reorder-tabs --window 12 --tab 0",
            "reorder-tabs --window 12 --tab 14 --window 13",
            "reorder-tabs --window 12 --tab 14 --activate",
        ] {
            assert!(parse_line(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn a_window_name_can_only_be_set_when_creating_a_distinct_window() {
        for (command, verb, target, value) in [
            (
                "open --profile Dev",
                "open-profile-window",
                "profile",
                serde_json::json!("Dev"),
            ),
            (
                "open-workspace --name Ops",
                "open-workspace-window",
                "name",
                serde_json::json!("Ops"),
            ),
            (
                "move-tab --pane 42",
                "move-tab",
                "pane",
                serde_json::json!(42),
            ),
        ] {
            let parse_extra = |extra: &[&str]| {
                parse(
                    command
                        .split_whitespace()
                        .chain(extra.iter().copied())
                        .map(str::to_owned),
                )
            };
            let (_, request) = parse_extra(&["--window-name", "Ops 夜", "--new-window"]).unwrap();
            let wire = serde_json::to_value(request).unwrap();
            assert_eq!(wire["verb"], verb);
            assert_eq!(wire[target], value);
            assert_eq!(wire["window_name"], "Ops 夜");
            assert!(serde_json::from_value::<Request>(wire.clone()).is_ok());
            for invalid in [
                &["--window", "1", "--window-name", "Wrong"][..],
                &["--new-window", "--window-name", "Invalid "],
                &[
                    "--new-window",
                    "--window-name",
                    "First",
                    "--window-name",
                    "Second",
                ],
                &["--new-window", "--window-name"],
            ] {
                assert!(parse_extra(invalid).is_err(), "{command} {invalid:?}");
            }
            let mut invalid = wire;
            invalid["window_name"] = serde_json::json!("invalid\nname");
            assert!(serde_json::from_value::<Request>(invalid).is_err());
        }
    }

    #[test]
    fn moves_a_tab_with_an_explicit_window_choice() {
        let parse_line = |command: &str| parse(command.split_whitespace().map(str::to_owned));
        let (pid, request) =
            parse_line("--pid 7 move-tab --pane 42 --window 9 --activate").unwrap();
        assert_eq!(pid, Some(7));
        assert_eq!(
            serde_json::to_value(request).unwrap(),
            serde_json::json!({"verb":"move-tab","pane":42,"window_id":9,"activate":true})
        );
        let (_, request) = parse_line("move-tab --pane 42 --new-window").unwrap();
        assert_eq!(
            serde_json::to_value(request).unwrap(),
            serde_json::json!({"verb":"move-tab","pane":42,"new_window":true})
        );
        for invalid in [
            "move-tab --pane 1",
            "move-tab --new-window",
            "move-tab --pane 0 --new-window",
            "move-tab --pane 1 --window 0",
            "move-tab --pane 1 --window 2 --new-window",
            "move-tab --pane 1 --new-window --activate",
            "move-tab --pane 1 --pane 2 --new-window",
            "move-tab --pane 1 --target-pane 2 --new-window",
        ] {
            assert!(parse_line(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn moves_an_exact_pane_beside_another_pane() {
        let parse_line = |command: &str| parse(command.split_whitespace().map(str::to_owned));
        let (_, request) =
            parse_line("move-pane --pane 42 --target-pane 9 --direction down --activate").unwrap();
        assert_eq!(
            serde_json::to_value(request).unwrap(),
            serde_json::json!({
                "verb": "move-pane", "pane": 42, "target_pane": 9, "direction": "down", "activate": true,
            })
        );
        for invalid in [
            "move-pane --pane 42 --target-pane 9",
            "move-pane --pane 42 --direction left",
            "move-pane --target-pane 9 --direction left",
            "move-pane --pane 0 --target-pane 9 --direction left",
            "move-pane --pane 42 --target-pane 0 --direction left",
            "move-pane --pane 42 --target-pane 42 --direction left",
            "move-pane --pane 42 --pane 43 --target-pane 9 --direction left",
            "move-pane --pane 42 --target-pane 9 --target-pane 10 --direction left",
            "move-pane --pane 42 --target-pane 9 --direction left --direction right",
            "move-pane --pane 42 --target-pane 9 --direction diagonal",
            "move-pane --pane 42 --target-pane 9 --direction left --window 1",
        ] {
            assert!(parse_line(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn opens_tabs_or_splits_only_on_an_explicit_ssh_login() {
        let parse_line = |command: &str| parse(command.split_whitespace().map(str::to_owned));
        let cmd = "open-ssh-shell --pane 42 --connection-generation 7";
        let (_, request) = parse_line(cmd).unwrap();
        let mut expected = serde_json::json!({
            "verb": "open-ssh-shell", "pane": 42, "connection_generation": 7, "activate": false,
        });
        assert_eq!(serde_json::to_value(request).unwrap(), expected);
        for axis in ["rows", "columns"] {
            let (_, request) = parse_line(&format!("{cmd} --axis {axis} --activate")).unwrap();
            expected["axis"] = axis.into();
            expected["activate"] = true.into();
            assert_eq!(serde_json::to_value(request).unwrap(), expected);
        }
        for args in [
            "--pane 42",
            "--connection-generation 7",
            "--pane 0 --connection-generation 7",
            "--pane 42 --connection-generation 0",
        ] {
            assert!(
                parse_line(&format!("open-ssh-shell {args}")).is_err(),
                "{args}"
            );
        }
        for extra in [
            "--pane 2",
            "--connection-generation 2",
            "--axis rows --axis columns",
            "--axis right",
            "--profile desk",
            "--new-window",
            "--window 3",
        ] {
            assert!(parse_line(&format!("{cmd} {extra}")).is_err(), "{extra}");
        }
    }

    #[test]
    fn fresh_profile_directories_resolve_at_the_caller_and_keep_posix_paths_literal() {
        let here = std::env::current_dir().unwrap();
        let posix = "/srv/Project's $source;#雪";
        for (args, verb, path) in [
            (vec!["open", "--window", "1"], "open", "."),
            (vec!["open", "--new-window"], "open-profile-window", posix),
            (
                vec!["split-pane", "--pane", "8", "--axis", "columns"],
                "split-pane",
                posix,
            ),
        ] {
            let parse_args = |extra: &[&str]| {
                parse(
                    args.iter()
                        .copied()
                        .chain(["--profile", "Dev"])
                        .chain(extra.iter().copied())
                        .map(str::to_owned),
                )
            };
            let request = parse_args(&["--directory", path]).unwrap().1;
            let json = serde_json::to_value(request).unwrap();
            assert_eq!(json["verb"], verb);
            assert_eq!(
                json["directory"],
                if path == "." {
                    here.to_str().unwrap()
                } else {
                    posix
                }
            );
            let decoded: Request = serde_json::from_value(json.clone()).unwrap();
            assert_eq!(serde_json::to_value(decoded).unwrap(), json);
            assert!(
                serde_json::to_value(parse_args(&[]).unwrap().1)
                    .unwrap()
                    .get("directory")
                    .is_none()
            );
            for invalid in [
                &["--directory"][..],
                &["--directory", ""],
                &["--directory", "/bad\npath"],
                &["--directory", "/tmp", "--directory", "."],
                &["--current-directory"],
                &["--command-directory", "2"],
            ] {
                assert!(parse_args(invalid).is_err(), "{args:?} {invalid:?}");
            }
        }
    }

    #[test]
    fn ssh_shell_directories_are_literal_or_resolved_in_the_gui() {
        let base = [
            "open-ssh-shell",
            "--pane",
            "8",
            "--connection-generation",
            "7",
        ];
        let parse_opts =
            |options: &[&str]| parse(base.iter().chain(options).copied().map(str::to_owned));
        let path = "/srv/Pilot's $project #雪 ";
        for (args, expected) in [
            (vec!["--directory", path, "--axis", "rows"], path),
            (vec!["--current-directory"], "current"),
            (vec!["--command-directory", "42"], "command:42"),
            (vec!["--directory", "/command:42"], "/command:42"),
        ] {
            let request = parse_opts(&args).unwrap().1;
            let json = serde_json::to_value(request).unwrap();
            assert_eq!(json["directory"], expected);
            let decoded: Request = serde_json::from_value(json.clone()).unwrap();
            assert_eq!(serde_json::to_value(decoded).unwrap(), json);
        }
        for args in [
            vec!["--directory"],
            vec!["--directory", "current"],
            vec!["--directory", "relative"],
            vec!["--directory", "/bad\npath"],
            vec!["--directory", "/one", "--directory", "/two"],
            vec!["--current-directory", "--current-directory"],
            vec!["--current-directory", "--directory", "/tmp"],
            vec!["--directory", "/", "--current-directory"],
            vec!["--command-directory"],
            vec!["--directory", "command:1"],
            vec!["--command-directory", "3", "--directory", "/tmp"],
            vec!["--current-directory", "--command-directory", "3"],
            vec!["--command-directory", "3", "--command-directory", "4"],
        ] {
            assert!(parse_opts(&args).is_err(), "{args:?}");
        }
        for value in ["", ".", "relative", "/bad\rpath", "/bad\0path"] {
            let raw = serde_json::json!({"verb":"open-ssh-shell", "pane":8,
                "connection_generation":7, "directory":value});
            assert!(serde_json::from_value::<Request>(raw).is_err(), "{value:?}");
        }
        for id in ["", "0", "-1", "+2", " 3", "1:2", "18446744073709551616"] {
            assert!(parse_opts(&["--command-directory", id]).is_err(), "{id:?}");
            let raw = serde_json::json!({"verb":"open-ssh-shell", "pane":8,
                "connection_generation":7, "directory":format!("command:{id}")});
            assert!(serde_json::from_value::<Request>(raw).is_err(), "{id:?}");
        }
        assert!(
            parse(["open", "--profile", "a", "--current-directory"].map(str::to_owned)).is_err()
        );
    }

    #[test]
    fn splits_an_explicit_pane_with_a_saved_profile() {
        let parse_line = |command: &str| parse(command.split_whitespace().map(str::to_owned));
        let (pid, request) = parse(
            [
                "--pid",
                "7",
                "split-pane",
                "--pane",
                "42",
                "--profile",
                "Fleet Ops",
                "--axis",
                "columns",
            ]
            .map(str::to_owned),
        )
        .unwrap();
        assert_eq!(pid, Some(7));
        assert_eq!(
            serde_json::to_value(request).unwrap(),
            serde_json::json!({
                "verb": "split-pane", "pane": 42, "profile": "Fleet Ops", "axis": "columns",
                "activate": false,
            })
        );
        assert!(matches!(
            parse_line("split-pane --pane 42 --profile local --axis rows --activate")
                .unwrap()
                .1,
            Request::SplitPane {
                axis: w11term::pane_layout::Axis::Rows,
                activate: true,
                ..
            }
        ));
        for invalid in [
            "split-pane --pane 42 --profile local",
            "split-pane --pane 42 --axis rows",
            "split-pane --profile local --axis rows",
            "split-pane --pane 0 --profile local --axis rows",
            "split-pane --pane 42 --pane 43 --profile local --axis rows",
            "split-pane --pane 42 --profile local --profile remote --axis rows",
            "split-pane --pane 42 --profile local --axis diagonal",
            "split-pane --pane 42 --profile local --axis rows --axis columns",
            "split-pane --pane 42 --profile local --axis rows --window 1",
        ] {
            assert!(parse_line(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn lists_profiles_and_opens_one_in_a_new_window() {
        let parse_line = |command: &str| parse(command.split_whitespace().map(str::to_owned));
        assert!(matches!(
            parse_line("list-profiles --pid 7").unwrap(),
            (Some(7), Request::ListProfiles)
        ));
        let (_, request) = parse(
            [
                "open",
                "--profile",
                "Fleet Ops",
                "--new-window",
                "--cols",
                "88",
                "--rows",
                "27",
            ]
            .map(str::to_owned),
        )
        .unwrap();
        assert_eq!(
            serde_json::to_value(request).unwrap(),
            serde_json::json!({"verb":"open-profile-window","profile":"Fleet Ops","cols":88,"rows":27})
        );
        for invalid in [
            "list-profiles --pane 1",
            "list-profiles --window 1",
            "open --new-window",
            "open --profile fleet --new-window --window 1",
            "open --profile fleet --new-window --activate",
            "open --profile fleet --new-window --new-window",
        ] {
            assert!(parse_line(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn repairs_explicit_missing_ssh_profile_names_in_one_workspace() {
        let (_, request) = parse(
            [
                "repair-workspace",
                "--window",
                "12",
                "--name",
                "Fleet Ops",
                "--replace",
                "Old DB",
                "New DB",
                "--replace",
                "Old App",
                "New App",
            ]
            .map(str::to_owned),
        )
        .unwrap();
        assert_eq!(
            serde_json::to_value(request).unwrap(),
            serde_json::json!({
                "verb":"repair-workspace","window_id":12,"name":"Fleet Ops",
                "replacements":[
                    {"missing":"Old DB","replacement":"New DB"},
                    {"missing":"Old App","replacement":"New App"}
                ]
            })
        );
        for invalid in [
            "repair-workspace --window 12 --name Fleet",
            "repair-workspace --name Fleet --replace old new",
            "repair-workspace --window 12 --replace old new",
            "repair-workspace --window 0 --name Fleet --replace old new",
            "repair-workspace --window 12 --name Fleet --replace old",
            "repair-workspace --window 12 --name Fleet --replace old old",
            "repair-workspace --window 12 --name Fleet --replace old one --replace old two",
        ] {
            assert!(
                parse(invalid.split_whitespace().map(str::to_owned)).is_err(),
                "{invalid}"
            );
        }
    }

    #[test]
    fn previews_a_saved_workspace_with_an_optional_window() {
        let (_, request) =
            parse(["get-workspace", "--name", "Fleet Ops", "--window", "12"].map(str::to_owned))
                .unwrap();
        assert_eq!(
            serde_json::to_value(request).unwrap(),
            serde_json::json!({"verb":"get-workspace","name":"Fleet Ops","window_id":12})
        );
        let parse_line = |command: &str| parse(command.split_whitespace().map(str::to_owned));
        assert!(matches!(
            parse_line("get-workspace --name Fleet").unwrap(),
            (
                _,
                Request::GetWorkspace {
                    window_id: None,
                    ..
                }
            )
        ));
        for invalid in [
            "get-workspace",
            "get-workspace --window 12",
            "get-workspace --name Fleet --window 0",
            "get-workspace --name Fleet --window 12 --window 13",
            "get-workspace --name Fleet --name Other",
            "get-workspace --name Fleet --activate",
            "get-workspace --name Fleet --new-window",
        ] {
            assert!(parse_line(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn renames_an_existing_workspace_in_the_process_catalog() {
        let (pid, request) = parse(
            [
                "--pid",
                "7",
                "rename-workspace",
                "--name",
                "Fleet Ops",
                "--to",
                "Production Ops",
            ]
            .map(str::to_owned),
        )
        .unwrap();
        assert_eq!(pid, Some(7));
        assert_eq!(
            serde_json::to_value(request).unwrap(),
            serde_json::json!({
                "verb":"rename-workspace","name":"Fleet Ops","new_name":"Production Ops"
            })
        );
        for invalid in [
            "rename-workspace --name fleet",
            "rename-workspace --to ops",
            "rename-workspace --name fleet --to ops --to other",
            "rename-workspace --name fleet --name lab --to ops",
            "rename-workspace --name fleet --to ops --window 1",
            "rename-workspace --name fleet --to ops --pane 1",
            "rename-workspace --name fleet --to ops --overwrite",
        ] {
            assert!(
                parse(invalid.split_whitespace().map(str::to_owned)).is_err(),
                "{invalid}"
            );
        }
    }

    #[test]
    fn saves_a_live_workspace_to_a_new_name_in_an_explicit_window() {
        let (pid, request) = parse(
            [
                "--pid",
                "7",
                "save-workspace",
                "--window",
                "12",
                "--name",
                "Fleet Ops",
            ]
            .into_iter()
            .map(str::to_owned),
        )
        .unwrap();
        assert_eq!(pid, Some(7));
        assert_eq!(
            serde_json::to_value(request).unwrap(),
            serde_json::json!({"verb":"save-workspace","window_id":12,"name":"Fleet Ops"})
        );
        for invalid in [
            "save-workspace --name fleet",
            "save-workspace --window 1",
            "save-workspace --window 0 --name fleet",
            "save-workspace --window 1 --window 2 --name fleet",
            "save-workspace --window 1 --name fleet --name twice",
            "save-workspace --window 1 --name fleet --overwrite",
            "save-workspace --window 1 --name fleet --activate",
        ] {
            assert!(
                parse(invalid.split_whitespace().map(str::to_owned)).is_err(),
                "{invalid}"
            );
        }
    }

    #[test]
    fn lists_and_opens_saved_workspaces() {
        let parse_line = |command: &str| parse(command.split_whitespace().map(str::to_owned));
        assert!(matches!(
            parse_line("list-workspaces --pid 7").unwrap(),
            (Some(7), Request::ListWorkspaces)
        ));
        let (_, request) = parse(
            [
                "open-workspace",
                "--window",
                "12",
                "--name",
                "Fleet Ops",
                "--activate",
            ]
            .map(str::to_owned),
        )
        .unwrap();
        assert_eq!(
            serde_json::to_value(request).unwrap(),
            serde_json::json!({
                "verb": "open-workspace", "window_id": 12, "name": "Fleet Ops", "activate": true,
            })
        );
        let (_, request) =
            parse(["open-workspace", "--new-window", "--name", "Fleet Ops"].map(str::to_owned))
                .unwrap();
        assert_eq!(
            serde_json::to_value(request).unwrap(),
            serde_json::json!({"verb": "open-workspace-window", "name": "Fleet Ops"})
        );
        for invalid in [
            "list-workspaces --window 1",
            "open-workspace --name fleet",
            "open-workspace --window 1",
            "open-workspace --window 0 --name fleet",
            "open-workspace --window 1 --window 2 --name fleet",
            "open-workspace --window 1 --name fleet --name another",
            "open-workspace --window 1 --name fleet --pane 2",
            "open-workspace --new-window",
            "open-workspace --new-window --window 1 --name fleet",
            "open-workspace --new-window --activate --name fleet",
            "open-workspace --new-window --new-window --name fleet",
        ] {
            assert!(parse_line(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn selects_saved_tabs_and_skips_ssh_commands_independently() {
        for (command, expected) in [
            (
                "get-workspace --name Ops --tab-index 0",
                serde_json::json!({"verb":"get-workspace","name":"Ops","tab_index":0}),
            ),
            (
                "get-workspace --tab-index 63 --window 12 --name Ops",
                serde_json::json!({
                    "verb":"get-workspace","name":"Ops","window_id":12,"tab_index":63
                }),
            ),
            (
                "open-workspace --window @Desk --activate --name Ops --tab-index 0 --skip-ssh-commands",
                serde_json::json!({
                    "verb":"open-workspace","name":"Ops","window_id":{"name":"Desk"},
                    "activate":true,"tab_index":0,"skip_ssh_commands":true
                }),
            ),
            (
                "open-workspace --new-window --skip-ssh-commands --tab-index 63 --name Ops --window-name Dev",
                serde_json::json!({
                    "verb":"open-workspace-window","name":"Ops","window_name":"Dev",
                    "tab_index":63,"skip_ssh_commands":true
                }),
            ),
            (
                "open-workspace --name Ops --new-window --tab-index 1",
                serde_json::json!({"verb":"open-workspace-window","name":"Ops","tab_index":1}),
            ),
            (
                "open-workspace --name Ops --window 1 --skip-ssh-commands",
                serde_json::json!({
                    "verb":"open-workspace","name":"Ops","window_id":1,
                    "activate":false,"skip_ssh_commands":true
                }),
            ),
        ] {
            let (_, request) = parse(command.split_whitespace().map(str::to_owned)).unwrap();
            assert_eq!(
                serde_json::to_value(request).unwrap(),
                expected,
                "{command}"
            );
            serde_json::from_value::<Request>(expected).unwrap();
        }
    }

    #[test]
    fn rejects_ambiguous_or_misplaced_workspace_restore_options() {
        for invalid in [
            "get-workspace --name Ops --tab-index",
            "get-workspace --name Ops --tab-index -1",
            "get-workspace --name Ops --tab-index 64",
            "get-workspace --name Ops --tab-index 0 --tab-index 1",
            "get-workspace --name Ops --skip-ssh-commands",
            "get-workspace --name Ops --tab 1",
            "open-workspace --name Ops --new-window --tab-index abc",
            "open-workspace --name Ops --window 1 --tab-index 64",
            "open-workspace --name Ops --window 1 --tab-index 1 --tab-index 1",
            "open-workspace --name Ops --new-window --skip-ssh-commands --skip-ssh-commands",
            "open-workspace --name Ops --window 1 --skip-ssh-commands false",
            "open-workspace --name Ops --new-window --window-name --skip-ssh-commands",
            "open-workspace --new-window --name --skip-ssh-commands",
            "open-workspace --name Ops --new-window --tab 1",
            "open-workspace --name Ops --tab-index 0 --skip-ssh-commands",
            "save-workspace --name Ops --window 1 --tab-index 1",
            "open --profile Dev --new-window --skip-ssh-commands",
            "rename-tab --window 1 --tab 2 --name Ops --tab-index 1",
        ] {
            assert!(
                parse(invalid.split_whitespace().map(str::to_owned)).is_err(),
                "{invalid}"
            );
        }
    }

    #[test]
    fn require_success_is_a_cli_option_for_the_group_wait() {
        let invocation = parse_invocation(
            "wait-ssh-group-run --window 2 --tab 3 --run 4 --require-success"
                .split_ascii_whitespace()
                .map(str::to_owned),
        )
        .unwrap();
        assert_eq!(invocation.success_check, Some(SuccessCheck::SshGroup));
        assert_eq!(
            serde_json::to_value(invocation.request).unwrap(),
            serde_json::json!({
                "verb":"wait-ssh-group-run","window_id":2,"tab_id":3,"run_id":4,"timeout_seconds":30,
            })
        );
        assert!(
            parse_invocation(
                "get-ssh-group-run --window 2 --tab 3 --run 4 --require-success"
                    .split_ascii_whitespace()
                    .map(str::to_owned)
            )
            .is_err()
        );
    }

    #[test]
    fn strict_wait_requires_verified_zero_exits_and_checked_output() {
        use serde_json::{Value, json};

        let success = json!({
            "delivery":{"state":"sent"},
            "execution":{"state":"completed","exit_code":0},
            "output_expectation":"matched",
        });
        let outcome = |recipient: Value| {
            Reply::from_result(Ok(json!({
                "run":{"recipients":[success.clone(), recipient],"output_expectation":{"query":"ready"}},
            })))
        };
        assert_eq!(
            cli_exit_code(&outcome(success.clone()), Some(SuccessCheck::SshGroup)),
            ExitCode::SUCCESS
        );
        for (field, bad) in [
            ("delivery", json!({"state":"skipped"})),
            ("execution", json!({"state":"completed","exit_code":17})),
            ("execution", json!({"state":"completed","exit_code":null})),
            ("output_expectation", json!("missing")),
            ("output_expectation", json!("unverified")),
        ] {
            let mut recipient = success.clone();
            recipient[field] = bad;
            let reply = outcome(recipient);
            assert!(reply.ok);
            assert_eq!(
                cli_exit_code(&reply, Some(SuccessCheck::SshGroup)),
                ExitCode::from(2)
            );
            assert_eq!(cli_exit_code(&reply, None), ExitCode::SUCCESS);
        }
        assert_eq!(
            cli_exit_code(
                &Reply::from_result(Err(anyhow::anyhow!("timeout"))),
                Some(SuccessCheck::SshGroup)
            ),
            ExitCode::FAILURE
        );
    }

    #[test]
    fn parses_ssh_group_submission_without_rewriting_the_command() {
        let base = [
            "--pid",
            "7",
            "submit-ssh-group-command",
            "--window",
            "2",
            "--tab",
            "3",
        ];
        let submit = |extra: &[&str]| {
            parse(
                base.into_iter()
                    .chain(extra.iter().copied())
                    .map(str::to_owned),
            )
        };
        let (pid, request) =
            submit(&["--pane", "9", "--pane", "5", "--", "show  status; pwd"]).unwrap();
        assert_eq!(pid, Some(7));
        assert_eq!(
            serde_json::to_value(request).unwrap(),
            serde_json::json!({
                "verb":"submit-ssh-group-command", "window_id":2, "tab_id":3,
                "pane_ids":[9,5], "command":"show  status; pwd",
            }),
        );
        let (_, checked) = submit(&[
            "--pane",
            "9",
            "--pane",
            "5",
            "--canary",
            "5",
            "--parallel",
            "3",
            "--interval-ms",
            "0",
            "--queue-expiry-ms",
            "1750",
            "--on-failure",
            "continue",
            "--dry-run",
            "--expect-output",
            "^READY [0-9]+$",
            "--regex",
            "--match-case",
            "--record-output",
            "capture output.txt",
            "--",
            "show  status",
        ])
        .unwrap();
        let checked = serde_json::to_value(checked).unwrap();
        assert_eq!(checked["dry_run"], true);
        assert_eq!(checked["canary_pane_id"], 5);
        assert_eq!(checked["parallel_limit"], 3);
        assert_eq!(checked["interval_ms"], 0);
        assert_eq!(checked["queue_expiry_ms"], 1750);
        assert_eq!(checked["stop_on_failure"], false);
        let (_, stop) = submit(&["--pane", "5", "--on-failure", "stop", "show"]).unwrap();
        assert_eq!(serde_json::to_value(stop).unwrap()["stop_on_failure"], true);
        assert_eq!(
            checked["expect_output"],
            serde_json::json!({ "query":"^READY [0-9]+$", "regex":true, "match_case":true }),
        );
        assert_eq!(
            checked["record_output"],
            serde_json::to_value(std::path::absolute("capture output.txt").unwrap()).unwrap()
        );
        for invalid in [
            &["show"][..],
            &["--pane", "0", "show"],
            &["--pane", "5", "--pane", "5", "show"],
            &["--pane", "5", "show\rstatus"],
            &["--pane", "5", "--run", "1", "show"],
            &["--pane", "5", "show", "status"],
            &["--pane", "5", "--regex", "show"],
            &["--pane", "5", "--match-case", "show"],
            &["--pane", "9", "--pane", "5", "--canary", "8", "show"],
            &["--pane", "5", "--canary", "5", "show"],
            &["--pane", "5", "--parallel", "0", "show"],
            &["--pane", "5", "--parallel", "-1", "show"],
            &["--pane", "5", "--parallel", "1", "--parallel", "4", "show"],
            &["--pane", "5", "--interval-ms", "-1", "show"],
            &["--pane", "5", "--queue-expiry-ms", "-1", "show"],
            &["--pane", "5", "--on-failure", "ignore", "show"],
            &[
                "--pane",
                "5",
                "--on-failure",
                "stop",
                "--on-failure",
                "continue",
                "show",
            ],
            &[
                "--pane",
                "5",
                "--queue-expiry-ms",
                "0",
                "--queue-expiry-ms",
                "4",
                "show",
            ],
            &[
                "--pane",
                "5",
                "--interval-ms",
                "1",
                "--interval-ms",
                "4",
                "show",
            ],
            &[
                "--pane", "5", "--pane", "9", "--canary", "5", "--canary", "9", "show",
            ],
            &["--pane", "5", "--expect-output"],
            &["--pane", "5", "--record-output"],
            &[
                "--pane",
                "5",
                "--record-output",
                "a",
                "--record-output",
                "b",
                "show",
            ],
            &[
                "--pane",
                "5",
                "--expect-output",
                "a",
                "--expect-output",
                "b",
                "show",
            ],
        ] {
            assert!(submit(invalid).is_err(), "{invalid:?}");
        }
    }

    #[test]
    fn parses_explicit_ssh_group_queue_actions() {
        let parse_queue = |action: &[&str]| {
            parse(
                [
                    "ssh-group-queue",
                    "--window",
                    "2",
                    "--tab",
                    "3",
                    "--run",
                    "4",
                ]
                .into_iter()
                .chain(action.iter().copied())
                .map(str::to_owned),
            )
        };
        for action in ["pause", "resume", "stop"] {
            let (_, request) = parse_queue(&[action]).unwrap();
            assert_eq!(
                serde_json::to_value(request).unwrap(),
                serde_json::json!({"verb":"ssh-group-queue","window_id":2,"tab_id":3,"run_id":4,"action":action})
            );
        }
        for (command, wire) in [("approve-canary", "approve_canary"), ("skip", "skip")] {
            let (_, targeted) = parse_queue(&[command, "--pane", "5"]).unwrap();
            assert_eq!(
                serde_json::to_value(targeted).unwrap(),
                serde_json::json!({
                    "verb":"ssh-group-queue","window_id":2,"tab_id":3,"run_id":4,
                    "action":{(wire):{"pane_id":5}}
                })
            );
            assert!(parse_queue(&[command]).is_err());
            assert!(parse_queue(&[command, "--pane", "0"]).is_err());
            assert!(parse_queue(&[command, "--pane", "5", "--pane", "6"]).is_err());
        }
        assert!(parse_queue(&["cancel"]).is_err());
        assert!(parse_queue(&["pause", "--pane", "5"]).is_err());
        assert!(
            parse(["ssh-group-queue", "--window", "2", "--tab", "3", "pause"].map(str::to_owned))
                .is_err()
        );
    }

    #[test]
    fn parses_report_exports_and_defaults_to_json_without_overwriting() {
        use w11term::control::SshGroupReportFormat;

        let base = [
            "save-ssh-group-report",
            "--window",
            "2",
            "--tab",
            "3",
            "--run",
            "4",
        ];
        let save = |extra: &[&str]| {
            parse(
                base.into_iter()
                    .chain(extra.iter().copied())
                    .map(str::to_owned),
            )
        };
        assert!(matches!(
            save(&["report file.json"]).unwrap().1,
            Request::SaveSshGroupReport {
                window_id: 2, tab_id: 3, run_id: 4, path, format: SshGroupReportFormat::Json, overwrite: false,
            } if path == std::path::absolute("report file.json").unwrap()
        ));
        assert!(matches!(
            save(&["--format", "text", "--overwrite", "--", "--report.txt"])
                .unwrap()
                .1,
            Request::SaveSshGroupReport {
                format: SshGroupReportFormat::Text,
                overwrite: true,
                ..
            }
        ));
        for invalid in [
            &[][..],
            &["--format", "yaml", "report.txt"],
            &["--format", "json", "--format", "text", "report.txt"],
            &["--pane", "1", "report.txt"],
            &["one.json", "two.json"],
        ] {
            assert!(save(invalid).is_err(), "{invalid:?}");
        }
    }

    #[test]
    fn parses_saved_ssh_group_launch_with_an_explicit_window() {
        let (pid, catalog) =
            parse(["--pid", "7", "list-saved-ssh-groups", "--window", "3"].map(str::to_owned))
                .unwrap();
        assert_eq!(pid, Some(7));
        assert_eq!(
            serde_json::to_value(catalog).unwrap(),
            serde_json::json!({"verb":"list-saved-ssh-groups", "window_id":3}),
        );
        let (pid, request) = parse(
            [
                "--pid",
                "7",
                "open-ssh-group",
                "--name",
                "Fleet Ops",
                "--window",
                "3",
            ]
            .into_iter()
            .map(str::to_owned),
        )
        .unwrap();
        assert_eq!(pid, Some(7));
        assert_eq!(
            serde_json::to_value(request).unwrap(),
            serde_json::json!({"verb":"open-ssh-group", "window_id":3, "name":"Fleet Ops"}),
        );
        for invalid in [
            "list-saved-ssh-groups",
            "list-saved-ssh-groups --window 0",
            "list-saved-ssh-groups --window 3 --name Fleet",
            "list-saved-ssh-groups --window 3 --pane 4",
            "open-ssh-group --name Fleet",
            "open-ssh-group --window 3",
            "open-ssh-group --window 0 --name Fleet",
            "open-ssh-group --window 3 --name Fleet --name Other",
            "open-ssh-group --window 3 --window 4 --name Fleet",
            "open-ssh-group --window 3 --name Fleet --tab 4",
            "open-ssh-group --window 3 --name Fleet --pane 4",
        ] {
            assert!(
                parse(invalid.split_whitespace().map(str::to_owned)).is_err(),
                "{invalid}"
            );
        }
    }

    #[test]
    fn parses_background_rollout_group_launch_and_preview() {
        let verb = health::rollout::OPEN_VERB;
        let (pid, request) = parse(
            [
                "--pid",
                "7",
                verb,
                "--window",
                "3",
                "--setup",
                "staging rollout.json",
                "--profile",
                "West backup",
                "--profile",
                "East",
                "--dry-run",
            ]
            .map(str::to_owned),
        )
        .unwrap();
        assert_eq!(pid, Some(7));
        assert_eq!(
            serde_json::to_value(request).unwrap(),
            serde_json::json!({
                "verb": verb,
                "window_id": 3,
                "setup": std::path::absolute("staging rollout.json").unwrap(),
                "profiles": ["West backup", "East"],
                "dry_run": true,
            })
        );
        for invalid in [
            "--setup setup.json",
            "--window 3",
            "--window 0 --setup setup.json",
            "--window 3 --window 4 --setup setup.json",
            "--window 3 --setup setup.json --setup other.json",
            "--window 3 --setup setup.json --profile --dry-run",
            "--window 3 --setup setup.json --dry-run --dry-run",
            "--window 3 --setup setup.json --activate",
        ] {
            let args = std::iter::once(verb).chain(invalid.split_ascii_whitespace());
            assert!(parse(args.map(str::to_owned)).is_err(), "{invalid}");
        }
    }

    #[test]
    fn parses_ssh_group_discovery_and_scoped_run_ids() {
        let parse_line = |line: &str| parse(line.split_ascii_whitespace().map(str::to_owned));
        assert!(matches!(
            parse_line("list-ssh-groups --pid 7").unwrap(),
            (Some(7), Request::ListSshGroups)
        ));
        assert!(matches!(
            parse_line("get-ssh-group-roster --window 11 --tab 12 --pid 7").unwrap(),
            (
                Some(7),
                Request::GetSshGroupRoster {
                    window_id: 11,
                    tab_id: 12
                }
            )
        ));
        assert!(matches!(
            parse_line("wait-ssh-group-ready --window 11 --tab 12 --timeout 4").unwrap(),
            (
                None,
                Request::WaitSshGroupReady {
                    window_id: 11,
                    tab_id: 12,
                    pane_ids: None,
                    timeout_seconds: 4
                }
            )
        ));
        assert!(matches!(
            parse_line("wait-ssh-group-ready --window 11 --tab 12").unwrap(),
            (
                None,
                Request::WaitSshGroupReady {
                    timeout_seconds: 30,
                    ..
                }
            )
        ));
        assert!(matches!(
            parse_line("wait-ssh-group-ready --window 11 --tab 12 --pane 8 --pane 3 --timeout 4").unwrap(),
            (None, Request::WaitSshGroupReady { window_id: 11, tab_id: 12, pane_ids: Some(panes), timeout_seconds: 4 })
                if panes == [8, 3]
        ));
        assert!(matches!(
            parse_line("wait-ssh-group-run --window 11 --tab 12 --run 4 --timeout 7").unwrap(),
            (
                None,
                Request::WaitSshGroupRun {
                    window_id: 11,
                    tab_id: 12,
                    run_id: 4,
                    timeout_seconds: 7
                }
            )
        ));
        assert!(matches!(
            parse_line("wait-ssh-group-run --window 11 --tab 12 --run 4").unwrap(),
            (
                None,
                Request::WaitSshGroupRun {
                    timeout_seconds: 30,
                    ..
                }
            )
        ));
        assert!(matches!(
            parse_line("wait-ssh-group-output --window 11 --tab 12 --run 4 --pane 5 --after-line 0 --regex --match-case -- --ready").unwrap(),
            (
                None,
                Request::WaitSshGroupOutput {
                    window_id: 11,
                    tab_id: 12,
                    run_id: 4,
                    pane: Some(5),
                    after_line: Some(0),
                    pattern,
                    regex: true,
                    match_case: true,
                    timeout_seconds: 30,
                }
            ) if pattern == "--ready"
        ));
        assert!(matches!(
            parse_line("get-ssh-group-retry-plan --window 11 --tab 12 --run 4").unwrap(),
            (
                None,
                Request::GetSshGroupRetryPlan {
                    window_id: 11,
                    tab_id: 12,
                    run_id: 4
                }
            )
        ));
        assert!(matches!(
            parse_line("retry-ssh-group-run --window 11 --tab 12 --run 4 --pane 8 --pane 5").unwrap(),
            (None, Request::RetrySshGroupRun { window_id: 11, tab_id: 12, run_id: 4, pane_ids })
                if pane_ids == [8, 5]
        ));
        assert!(matches!(
            parse_line("wait-ssh-group-approval --window 11 --tab 12 --run 4 --timeout 8").unwrap(),
            (
                None,
                Request::WaitSshGroupApproval {
                    window_id: 11,
                    tab_id: 12,
                    run_id: 4,
                    timeout_seconds: 8
                }
            )
        ));
        assert!(matches!(
            parse_line("--pid 7 get-ssh-group-run --tab 12 --run 4 --window 11").unwrap(),
            (
                Some(7),
                Request::GetSshGroupRun {
                    window_id: 11,
                    tab_id: 12,
                    run_id: 4
                }
            )
        ));
        assert!(matches!(
            parse_line("interrupt-ssh-group-command --window 11 --tab 12 --run 4 --pane 8")
                .unwrap(),
            (
                None,
                Request::InterruptSshGroupCommand {
                    window_id: 11,
                    tab_id: 12,
                    run_id: 4,
                    pane_id: 8,
                }
            )
        ));
        for invalid in [
            "--pane 7 list-ssh-groups",
            "list-ssh-groups --window 2",
            "get-ssh-group-roster --tab 2",
            "get-ssh-group-roster --window 2 --tab 3 --run 1",
            "get-ssh-group-roster --window 2 --tab 3 --pane 1",
            "wait-ssh-group-ready --window 2 --tab 3 --run 1",
            "wait-ssh-group-ready --window 2 --tab 3 --pane 0",
            "wait-ssh-group-ready --window 2 --tab 3 --pane 8 --pane 8",
            "wait-ssh-group-ready --window 2 --tab 3 --timeout 0",
            "wait-ssh-group-ready --window 2 --tab 3 --timeout 3601",
            "get-ssh-group-run --window 2 --tab 3",
            "get-ssh-group-run --window 2 --tab 0 --run 4",
            "get-ssh-group-run --window 2 --tab 3 --run 4 --run 5",
            "get-ssh-group-run --window 2 --tab 3 --run 4 --pane 7",
            "get-ssh-group-run --window 2 --tab 3 --run 4 --timeout 1",
            "get-ssh-group-retry-plan --window 2 --tab 3",
            "get-ssh-group-retry-plan --window 2 --tab 3 --run 4 --pane 7",
            "retry-ssh-group-run --window 2 --tab 3 --run 4",
            "retry-ssh-group-run --window 2 --tab 3 --run 4 --pane 7 --pane 7",
            "interrupt-ssh-group-command --window 2 --tab 3 --run 4",
            "interrupt-ssh-group-command --window 2 --tab 3 --run 4 --pane 0",
            "interrupt-ssh-group-command --window 2 --tab 3 --pane 7",
            "interrupt-ssh-group-command --window 2 --tab 3 --run 4 --pane 7 --pane 8",
            "wait-ssh-group-run --window 2 --tab 3 --run 4 --timeout 0",
            "wait-ssh-group-run --window 2 --tab 3 --run 4 --timeout 3601",
            "wait-ssh-group-approval --window 2 --tab 3 --run 4 --timeout 3601",
            "wait-ssh-group-approval --window 2 --tab 3 --run 4 --require-success",
            "wait-ssh-group-output --window 2 --tab 3 --run 4",
            "wait-ssh-group-output --window 2 --tab 3 --run 4 --pane 0 ready",
            "wait-ssh-group-output --window 2 --tab 3 --run 4 --timeout 3601 ready",
            "wait-ssh-group-output --window 2 --tab 3 --run 4 --after-line -1 ready",
            "wait-ssh-group-output --window 2 --tab 3 --run 4 --after-line 0 --after-line 3 ready",
            "get-ssh-group-output --window 2 --tab 3 --run 4 --limit 0",
            "get-ssh-group-output --window 2 --tab 3 --run 4 --limit 129",
            "get-ssh-group-output --window 2 --tab 3 --run 4 --limit 1 --limit 2",
            "get-ssh-group-output --window 2 --tab 3 --run 4 unexpected",
            "follow-ssh-group-output --window 2 --tab 3 --run 4 --timeout 0",
            "follow-ssh-group-output --window 2 --tab 3 --run 4 --limit 1",
        ] {
            assert!(parse_line(invalid).is_err(), "{invalid}");
        }
        assert!(matches!(
            parse_line("get-ssh-group-output --window 11 --tab 12 --run 4 --pane 8 --after-line 5 --limit 16").unwrap(),
            (None, Request::GetSshGroupOutput {
                window_id: 11, tab_id: 12, run_id: 4, pane: Some(8), after_line: Some(5), limit: 16
            })
        ));
        assert!(matches!(
            parse_line("follow-ssh-group-output --window 11 --tab 12 --run 4 --pane 8 --after-line 5 --timeout 60").unwrap(),
            (None, Request::FollowSshGroupOutput {
                window_id: 11, tab_id: 12, run_id: 4, pane: Some(8), after_line: Some(5), timeout_seconds: 60
            })
        ));
    }

    #[test]
    fn ssh_group_follow_reports_a_broken_control_pipe_as_failure() {
        let transport = io::Error::new(io::ErrorKind::BrokenPipe, "control pipe closed");
        let error = follow_exit_code(Err(transport.into())).unwrap_err();
        let reply = Reply::from_result(Err(error));

        assert_eq!(cli_exit_code(&reply, None), ExitCode::FAILURE);
        assert_eq!(
            serde_json::to_value(reply).unwrap(),
            serde_json::json!({"version": control::VERSION, "ok": false, "error": "control pipe closed"})
        );
    }

    #[test]
    fn ssh_group_follow_tolerates_only_broken_stdout_writes_and_flushes() {
        struct FailingStdout {
            fail_on_flush: bool,
            error_kind: io::ErrorKind,
        }

        impl Write for FailingStdout {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                if self.fail_on_flush {
                    Ok(bytes.len())
                } else {
                    Err(self.error_kind.into())
                }
            }

            fn flush(&mut self) -> io::Result<()> {
                Err(self.error_kind.into())
            }
        }

        let reply = Reply::from_result(Ok(serde_json::json!({"kind": "line"})));
        for fail_on_flush in [false, true] {
            let mut stdout = FailingStdout {
                fail_on_flush,
                error_kind: io::ErrorKind::BrokenPipe,
            };
            let result = write_follow_reply(&mut stdout, &reply).map(|()| false);
            assert_eq!(follow_exit_code(result).unwrap(), ExitCode::SUCCESS);

            stdout.error_kind = io::ErrorKind::PermissionDenied;
            let result = write_follow_reply(&mut stdout, &reply).map(|()| false);
            let error = follow_exit_code(result).unwrap_err();
            assert_eq!(
                error.downcast_ref::<io::Error>().unwrap().kind(),
                io::ErrorKind::PermissionDenied
            );
        }
    }

    #[test]
    fn playback_requires_one_pane_and_at_most_one_action() {
        use w11term::session::ReplayAction;
        let cli = |line: &str| parse(line.split_ascii_whitespace().map(str::to_owned));
        for (tail, expected) in [
            ("", ReplayAction::Status),
            ("--pause", ReplayAction::Pause),
            ("--resume", ReplayAction::Resume),
            ("--step", ReplayAction::Step),
        ] {
            assert!(
                matches!(cli(&format!("--pid 42 playback --pane 7 {tail}")).unwrap(),
                (Some(42), Request::Playback { pane: 7, action }) if action == expected)
            );
        }
        for args in [
            "playback",
            "playback --pane 1 --step --step",
            "playback --pane 1 --step --resume",
            "playback --pane 1 --all-panes",
            "playback --pane 1 32",
            "inspect --pane 1 --pause",
        ] {
            assert!(cli(args).is_err(), "{args}");
        }
        let request: Request = serde_json::from_str(r#"{"verb":"playback","pane":7}"#).unwrap();
        assert!(matches!(
            request,
            Request::Playback {
                pane: 7,
                action: ReplayAction::Status
            }
        ));
    }

    #[test]
    fn diagnostic_tool_check_requires_one_pane_and_no_capture_options() {
        let parse_line = |line: &str| parse(line.split_ascii_whitespace().map(str::to_owned));
        for line in [
            "--pid 42 check-diagnostic-tools --pane 7",
            "--pane 7 check-diagnostic-tools --pid 42",
        ] {
            let (pid, request) = parse_line(line).unwrap();
            assert_eq!(pid, Some(42));
            assert_eq!(
                serde_json::to_value(request).unwrap(),
                serde_json::json!({"verb": "check-diagnostic-tools", "pane": 7})
            );
        }
        for line in [
            "check-diagnostic-tools",
            "check-diagnostic-tools --pane 0",
            "--pane 7 check-diagnostic-tools --pane 8",
            "--pid 1 check-diagnostic-tools --pane 7 --pid 2",
            "check-diagnostic-tools --pane 7 --stream-kib 64",
            "check-diagnostic-tools --pane 7 --install",
            "check-diagnostic-tools --pane 7 perf",
        ] {
            assert!(parse_line(line).is_err(), "{line}");
        }
    }

    #[test]
    fn inspect_requires_a_pane_and_accepts_the_optional_process_id() {
        let parse_line = |line: &str| parse(line.split_ascii_whitespace().map(str::to_owned));
        assert!(matches!(
            parse_line("--pid 42 inspect --pane 7").unwrap(),
            (Some(42), Request::Inspect { pane: 7 })
        ));
        assert!(matches!(
            parse_line("--pane 7 inspect").unwrap(),
            (None, Request::Inspect { pane: 7 })
        ));
        for line in [
            "inspect",
            "inspect --pane a",
            "inspect --pane 1 --all-panes",
            "inspect --pane 1 extra",
            "inspect --pane 2 --stdin",
        ] {
            assert!(parse_line(line).is_err(), "{line}");
        }
    }

    #[test]
    fn running_output_requires_an_exact_positive_start_token_and_pane() {
        let parse_line = |line: &str| parse(line.split_ascii_whitespace().map(str::to_owned));
        let (pid, request) =
            parse_line("--pid 42 get-running-output --pane 8 --start-token 27").unwrap();
        let json = serde_json::to_value(request).unwrap();
        assert_eq!(pid, Some(42));
        assert_eq!(
            json,
            serde_json::json!({"verb":"get-running-output","pane":8,"start_token":27})
        );
        assert!(matches!(
            serde_json::from_value(json).unwrap(),
            Request::GetRunningOutput { pane: 8, start_token } if start_token.get() == 27
        ));
        for line in [
            "get-running-output --pane 8",
            "get-running-output --start-token 27",
            "get-running-output --pane 0 --start-token 27",
            "get-running-output --pane 8 --start-token 0",
            "get-running-output --pane 8 --start-token -1",
            "get-running-output --pane 8 --start-token 27 --start-token 28",
            "get-running-output --pane 8 --pane 9 --start-token 27",
        ] {
            assert!(parse_line(line).is_err(), "{line}");
        }
    }

    #[test]
    fn running_output_wait_accepts_match_options_and_valid_timeout() {
        let parse_line = |line: &str| parse(line.split_ascii_whitespace().map(str::to_owned));
        let (_, request) = parse_line("wait-running-output --pane 8 --start-token 27 --regex --match-case --timeout 7 -- ^ready$").unwrap();
        assert_eq!(
            serde_json::to_value(request).unwrap(),
            serde_json::json!({"verb":"wait-running-output","pane":8,"start_token":27,"pattern":"^ready$","regex":true,"match_case":true,"timeout_seconds":7})
        );
        for line in [
            "wait-running-output --pane 8 --start-token 0 ready",
            "wait-running-output --pane 8 --start-token 27",
            "wait-running-output --pane 8 --start-token 27 --timeout 0 ready",
            "wait-running-output --pane 8 --start-token 27 --timeout 3601 ready",
            "wait-running-output --pane 8 --start-token 27 --timeout 1 --timeout 2 ready",
            "get-running-output --pane 8 --start-token 27 --regex ready",
        ] {
            assert!(parse_line(line).is_err(), "{line}");
        }
    }

    #[test]
    fn interrupt_command_requires_a_positive_pane_and_start_token() {
        let parse_line = |line: &str| parse(line.split_ascii_whitespace().map(str::to_owned));
        let (pid, request) =
            parse_line("--pid 42 interrupt-command --pane 8 --start-token 27").unwrap();
        assert_eq!(pid, Some(42));
        assert_eq!(
            serde_json::to_value(request).unwrap(),
            serde_json::json!({"verb":"interrupt-command","pane":8,"start_token":27})
        );
        for line in [
            "interrupt-command --pane 8",
            "interrupt-command --start-token 27",
            "interrupt-command --pane 0 --start-token 27",
            "interrupt-command --pane 8 --start-token 0",
            "interrupt-command --pane 8 --start-token 27 --start-token 28",
            "interrupt-command --pane 8 --pane 9 --start-token 27",
            "interrupt-command --pane 8 --start-token 27 --connection-generation 1",
        ] {
            assert!(parse_line(line).is_err(), "{line}");
        }
    }

    #[test]
    fn wait_command_start_token_is_exclusive_and_preserves_success_checks() {
        let parse_line = |line: &str| parse(line.split_ascii_whitespace().map(str::to_owned));
        let invocation = parse_invocation(
            "--pid 9 wait-command --pane 8 --start-token 27 --timeout 7 --require-success"
                .split_ascii_whitespace()
                .map(str::to_owned),
        )
        .unwrap();
        assert_eq!(invocation.pid, Some(9));
        assert_eq!(invocation.success_check, Some(SuccessCheck::Command));
        assert_eq!(
            serde_json::to_value(invocation.request).unwrap(),
            serde_json::json!({"verb":"wait-command-capture","pane":8,"start_token":27,"timeout_seconds":7})
        );
        for line in [
            "wait-command --pane 8 --start-token 0",
            "wait-command --pane 0 --start-token 27",
            "wait-command --pane 8 --start-token 27 --after-id 4",
            "wait-command --pane 8 --start-token 27 --connection-generation 1",
            "wait-command --pane 8 --start-token 27 --command build",
            "wait-command --pane 8 --start-token 27 --start-token 28",
            "wait-command --pane 8 --start-token 27 --timeout 0",
        ] {
            assert!(parse_line(line).is_err(), "{line}");
        }
    }

    #[test]
    fn ssh_disconnect_wait_requires_one_observed_generation_and_a_bounded_timeout() {
        let parse_line = |line: &str| parse(line.split_ascii_whitespace().map(str::to_owned));
        for (args, seconds) in [("", 30), (" --timeout 3600", 3600)] {
            let line =
                format!("--pid 9 wait-ssh-disconnected --pane 7 --connection-generation 4{args}");
            assert!(
                matches!(parse_line(&line).unwrap(), (Some(9), Request::WaitSshDisconnected {
                pane: 7, connection_generation, timeout_seconds
            }) if connection_generation.get() == 4 && timeout_seconds == seconds)
            );
        }
        for args in [
            "--connection-generation 4",
            "--pane 0 --connection-generation 4",
            "--pane 7",
            "--pane 7 --after-generation 4",
            "--pane 7 --connection-generation 0",
            "--pane 7 --connection-generation 4 --connection-generation 5",
            "--pane 7 --connection-generation 4 --pane 8",
            "--pane 7 --connection-generation 4 --timeout 0",
            "--pane 7 --connection-generation 4 --timeout 3601",
            "--pane 7 --connection-generation 4 --timeout 1 --timeout 2",
        ] {
            assert!(
                parse_line(&format!("wait-ssh-disconnected {args}")).is_err(),
                "{args}"
            );
        }
    }

    #[test]
    fn single_pane_ssh_wait_accepts_a_generation_floor_and_valid_timeout() {
        let parse_line = |line: &str| parse(line.split_ascii_whitespace().map(str::to_owned));
        assert!(matches!(
            parse_line("--pid 9 wait-ssh-connected --pane 7").unwrap(),
            (
                Some(9),
                Request::WaitSshConnected {
                    pane: 7,
                    after_generation: 0,
                    timeout_seconds: 30
                }
            )
        ));
        assert!(matches!(
            parse_line("wait-ssh-connected --pane 7 --after-generation 4 --timeout 15").unwrap(),
            (
                None,
                Request::WaitSshConnected {
                    pane: 7,
                    after_generation: 4,
                    timeout_seconds: 15
                }
            )
        ));
        for line in [
            "wait-ssh-connected",
            "wait-ssh-connected --pane 0",
            "wait-ssh-connected --pane 7 --pane 8",
            "wait-ssh-connected --pane 7 --after-generation -1",
            "wait-ssh-connected --pane 7 --after-generation 1 --after-generation 2",
            "wait-ssh-connected --pane 7 --timeout 0",
            "wait-ssh-connected --pane 7 --timeout 3601",
            "wait-ssh-connected --pane 7 --timeout 4 --timeout 5",
        ] {
            assert!(parse_line(line).is_err(), "{line}");
        }
    }

    #[test]
    fn pane_exit_wait_accepts_only_its_scoped_options() {
        let parse_line = |line: &str| parse(line.split_ascii_whitespace().map(str::to_owned));
        assert!(matches!(
            parse_line("--pid 9 wait-pane-exit --pane 7").unwrap(),
            (
                Some(9),
                Request::WaitPaneExit {
                    pane: 7,
                    after_exit_token: 0,
                    timeout_seconds: 30
                }
            )
        ));
        assert!(matches!(
            parse_line("wait-pane-exit --pane 7 --after-exit-token 4 --timeout 60").unwrap(),
            (
                None,
                Request::WaitPaneExit {
                    pane: 7,
                    after_exit_token: 4,
                    timeout_seconds: 60
                }
            )
        ));
        for line in [
            "wait-pane-exit",
            "wait-pane-exit --pane 7 --after-exit-token -1",
            "wait-pane-exit --pane 7 --after-exit-token 1 --after-exit-token 2",
            "wait-pane-exit --pane 7 --after-generation 1",
            "wait-pane-exit --pane 7 --timeout 3601",
            "wait-ssh-connected --pane 7 --after-exit-token 1",
        ] {
            assert!(parse_line(line).is_err(), "{line}");
        }
    }

    #[test]
    fn command_runs_requires_one_positive_capture_and_connection() {
        let parse_line = |line: &str| parse(line.split_ascii_whitespace().map(str::to_owned));
        let (pid, request) =
            parse_line("--pane 2 command-runs --id 5 --pid 7 --connection-generation 0").unwrap();
        assert_eq!(pid, Some(7));
        assert_eq!(
            serde_json::to_value(request).unwrap(),
            serde_json::json!({
                "verb":"command-runs","pane":2,"id":5,"connection_generation":0
            })
        );
        for line in [
            "command-runs --id 1 --connection-generation 0",
            "command-runs --pane 0 --id 1 --connection-generation 0",
            "command-runs --pane 1 --id 0 --connection-generation 0",
            "command-runs --pane 1 --connection-generation 0",
            "command-runs --pane 1 --id 1",
            "command-runs --pane 1 --id 1 --connection-generation 0 --connection-generation 1",
            "command-runs --pane 1 --id 1 --connection-generation 0 --id 2",
            "command-runs --pane 1 --id 1 --connection-generation 0 --status failed",
            "command-runs --pane 1 --id 1 --connection-generation 0 --output-file x",
            "--pid 1 command-runs --pane 1 --id 1 --connection-generation 0 --pid 2",
        ] {
            assert!(parse_line(line).is_err(), "{line}");
        }
    }

    #[test]
    fn command_history_requires_the_listed_pane_id_and_generation_for_lookup() {
        use w11term::control::CommandStatus;
        let parse_line = |line: &str| parse(line.split_ascii_whitespace().map(str::to_owned));
        assert!(matches!(
            parse_line("--pane 2 list-commands --pid 7").unwrap(),
            (
                Some(7),
                Request::ListCommands {
                    pane: 2,
                    status: CommandStatus::All
                }
            )
        ));
        for (value, expected) in [
            ("all", CommandStatus::All),
            ("failed", CommandStatus::Failed),
            ("succeeded", CommandStatus::Succeeded),
            ("unknown", CommandStatus::Unknown),
        ] {
            assert!(matches!(
                parse_line(&format!("list-commands --status {value} --pane 2")).unwrap(),
                (None, Request::ListCommands { pane: 2, status }) if status == expected
            ));
        }
        assert!(matches!(
            parse_line("--pid 7 get-command --id 53 --connection-generation 0 --pane 2").unwrap(),
            (
                Some(7),
                Request::GetCommand {
                    pane: 2,
                    id: 53,
                    connection_generation: 0,
                    output_file: None
                }
            )
        ));
        for line in [
            "list-commands",
            "list-commands --pane 2 --id 53",
            "list-commands --pane 2 --connection-generation 1",
            "list-commands --pane 2 --status",
            "list-commands --pane 2 --status running",
            "list-commands --pane 2 --status failed --status succeeded",
            "get-command --pane 2 --id 53 --connection-generation 0 --status failed",
            "get-command --pane 2 --id 53",
            "get-command --pane 2 --connection-generation 0",
            "get-command --id 53 --connection-generation 1",
            "get-command --pane 2 --id 53 --connection-generation -1",
            "get-command --pane 2 --id foo --connection-generation 1",
        ] {
            assert!(parse_line(line).is_err(), "{line}");
        }
    }

    #[test]
    fn wait_command_requires_a_pane_and_explicit_cursor() {
        let parse_line = |line: &str| parse(line.split_ascii_whitespace().map(str::to_owned));
        assert!(matches!(
            parse_line("wait-command --pane 7 --after-id 0 --connection-generation 0 --timeout 2")
                .unwrap(),
            (
                None,
                Request::WaitCommand {
                    pane: 7,
                    after_id: 0,
                    connection_generation: 0,
                    timeout_seconds: 2,
                    command: None,
                    output_file: None
                }
            )
        ));
        for line in [
            "wait-command --pane 7 --connection-generation 0",
            "wait-command --pane 7 --after-id 0",
            "wait-command --after-id 0 --connection-generation 0",
            "wait-command --pane 7 --after-id -1 --connection-generation 0",
            "wait-command --pane 7 --after-id 0 --after-id 1 --connection-generation 0",
            "wait-command --pane 7 --after-id 0 --connection-generation 0 --connection-generation 1",
            "wait-command --pane 7 --after-id 0 --connection-generation 0 --timeout 0",
        ] {
            assert!(parse_line(line).is_err(), "{line}");
        }
    }

    #[test]
    fn exact_command_wait_preserves_text_and_can_check_shell_success() {
        let command = "Build  Ω";
        let invocation = parse_invocation(
            [
                "wait-command",
                "--pane",
                "7",
                "--after-id",
                "5",
                "--connection-generation",
                "1",
                "--command",
                command,
                "--require-success",
            ]
            .into_iter()
            .map(str::to_owned),
        )
        .unwrap();
        assert_eq!(invocation.success_check, Some(SuccessCheck::Command));
        let request = serde_json::to_value(invocation.request).unwrap();
        assert_eq!(request["command"], command);
        assert!(request.get("require_success").is_none());

        for (code, expected) in [
            (Some(0), ExitCode::SUCCESS),
            (Some(17), ExitCode::from(2)),
            (None, ExitCode::from(2)),
        ] {
            let reply = Reply::from_result(Ok(serde_json::json!({"exit_code":code})));
            assert_eq!(cli_exit_code(&reply, Some(SuccessCheck::Command)), expected);
            assert_eq!(cli_exit_code(&reply, None), ExitCode::SUCCESS);
        }
        let timeout = Reply::from_result(Err(anyhow::anyhow!("timeout")));
        assert_eq!(
            cli_exit_code(&timeout, Some(SuccessCheck::Command)),
            ExitCode::FAILURE
        );
    }

    #[test]
    fn command_capture_file_flags_keep_paths_and_require_an_explicit_destination() {
        let destination = "test folder/output.txt";
        for options in [
            ["get-command", "--id", "9"],
            ["wait-command", "--after-id", "8"],
        ] {
            let parse_options = |extra: &[&str]| {
                parse(
                    options
                        .into_iter()
                        .chain(["--pane", "7", "--connection-generation", "1"])
                        .chain(extra.iter().copied())
                        .map(str::to_owned),
                )
            };
            let (_, request) =
                parse_options(&["--overwrite", "--output-file", destination]).unwrap();
            assert_eq!(
                serde_json::to_value(request).unwrap()["output_file"],
                serde_json::json!({"path": std::path::absolute(destination).unwrap(), "overwrite": true})
            );
            for extra in [
                vec!["--overwrite"],
                vec!["--output-file"],
                vec!["--output-file", "--overwrite"],
                vec!["--output-file", ""],
                vec!["--output-file", destination, "--output-file", "duplicate"],
            ] {
                assert!(parse_options(&extra).is_err(), "{options:?} {extra:?}");
            }
        }
    }

    #[test]
    fn find_text_requires_an_explicit_scope_and_keeps_literal_input() {
        let parse_args = |args: &[&str]| parse(args.iter().map(|arg| arg.to_string()));
        assert!(matches!(
            parse_args(&["find-text", "--pane", "7", "--newest-first", "--limit", "2", "--", "--newest-first"]).unwrap().1,
            Request::FindText { pattern, newest_first: true, limit: Some(2), .. } if pattern == "--newest-first"
        ));
        assert!(matches!(
            parse_args(&["find-text", "--pane", "7", "--context", "0", "--", "--context"]).unwrap().1,
            Request::FindText { pattern, context: Some(0), .. } if pattern == "--context"
        ));
        for args in [
            &["find-text", "--all-panes", "--context", "1", "err"][..],
            &["find-text", "--pane", "7", "--context", "51", "err"],
            &["find-text", "--pane", "7", "--context", "-1", "err"],
            &[
                "find-text",
                "--pane",
                "7",
                "--context",
                "1",
                "--context",
                "1",
                "err",
            ],
        ] {
            assert!(parse_args(args).is_err());
        }
        let (pid, request) = parse_args(&[
            "--pid",
            "42",
            "--pane",
            "7",
            "find-text",
            "--",
            "--Some Text",
        ])
        .unwrap();
        assert_eq!(pid, Some(42));
        assert_eq!(
            serde_json::to_value(&request).unwrap(),
            serde_json::json!({"verb":"find-text","pane":7,"all_panes":false,"pattern":"--Some Text"})
        );
        assert!(
            matches!(request, Request::FindText { pattern, pane: Some(7), all_panes: false, newest_first: false, context: None, regex: false, match_case: false, whole_word: false, occurrence: None, offset: None, limit: None } if pattern == "--Some Text")
        );
        let (_, words) = parse_args(&[
            "find-text",
            "--pane",
            "7",
            "--whole-word",
            "--occurrence",
            "2",
            "--",
            "--whole-word",
        ])
        .unwrap();
        assert_eq!(
            serde_json::to_value(words).unwrap(),
            serde_json::json!({"verb":"find-text","pane":7,"all_panes":false,"pattern":"--whole-word","whole_word":true,"occurrence":2})
        );
        assert!(matches!(
            parse_args(&["find-text", "--all-panes", "  x "]).unwrap().1,
            Request::FindText { pattern, pane: None, all_panes: true, .. } if pattern == "  x "
        ));
        assert!(matches!(
            parse_args(&["find-text", "--all-panes", "--match-case", "--regex", "--whole-word", "--", "--Err[0-9]+"]).unwrap().1,
            Request::FindText { pattern, pane: None, all_panes: true, regex: true, match_case: true, whole_word: true, occurrence: None, .. } if pattern == "--Err[0-9]+"
        ));
        assert!(matches!(
            parse_args(&["find-text","--all-panes","--occurrence","10000","--regex","--","--occurrence"]).unwrap().1,
            Request::FindText { pattern, all_panes: true, occurrence: Some(10_000), regex: true, .. } if pattern == "--occurrence"
        ));
        for args in [
            &["find-text", "x"][..],
            &["find-text", "--pane", "3", "--limit", "0", "x"],
            &["find-text", "--pane", "3", "--limit", "65", "x"],
            &["find-text", "--pane", "3", "--offset", "1", "x"],
            &[
                "find-text",
                "--pane",
                "3",
                "--limit",
                "1",
                "--offset",
                "10000",
                "x",
            ],
            &[
                "find-text",
                "--pane",
                "3",
                "--limit",
                "1",
                "--offset",
                "1",
                "--offset",
                "1",
                "x",
            ],
            &[
                "find-text",
                "--pane",
                "3",
                "--limit",
                "1",
                "--limit",
                "1",
                "x",
            ],
            &[
                "find-text",
                "--pane",
                "3",
                "--limit",
                "1",
                "--occurrence",
                "1",
                "x",
            ],
            &["find-text", "--all-panes", "--limit", "1", "x"],
            &["find-text", "--pane", "7", "--all-panes", "x"],
            &["find-text", "--all-panes", ""],
            &["find-text", "--all-panes", "--regex"],
            &["find-text", "--all-panes", "--occurrence", "0", "x"],
            &["find-text", "--all-panes", "--occurrence", "10001", "x"],
            &["find-text", "--pane", "7", "--occurrence", "-1", "x"],
            &[
                "find-text",
                "--pane",
                "7",
                "--occurrence",
                "1",
                "--occurrence",
                "2",
                "x",
            ],
            &["wait-for-text", "--pane", "7", "--occurrence", "1", "x"],
            &["wait-for-text", "--pane", "7", "--match-case", "x"],
            &["wait-for-text", "--pane", "7", "--whole-word", "x"],
        ] {
            assert!(parse_args(args).is_err(), "{args:?}");
        }
    }

    #[test]
    fn paged_search_serializes_the_zero_based_offset_and_respects_the_option_terminator() {
        let (_, request) = parse(
            "find-text --pane 4 --whole-word --offset 9999 --limit 64 -- --limit"
                .split_ascii_whitespace()
                .map(str::to_owned),
        )
        .unwrap();
        assert_eq!(
            serde_json::to_value(request).unwrap(),
            serde_json::json!({"verb":"find-text","pane":4,"all_panes":false,"pattern":"--limit","whole_word":true,"limit":64,"offset":9999})
        );
    }

    #[test]
    fn wait_for_text_accepts_an_optional_positive_connection_generation() {
        let parse_line = |line: &str| parse(line.split_ascii_whitespace().map(str::to_owned));
        let (_, request) =
            parse_line("wait-for-text --pane 7 --connection-generation 4 --regex ready").unwrap();
        assert!(matches!(
            request,
            Request::WaitForText { pane: 7, connection_generation: Some(generation), regex: true, .. }
                if generation.get() == 4
        ));
        let (_, unscoped) = parse_line("wait-for-text --pane 7 ready").unwrap();
        assert!(
            serde_json::to_value(unscoped)
                .unwrap()
                .get("connection_generation")
                .is_none()
        );
        for line in [
            "wait-for-text --pane 7 --connection-generation 0 ready",
            "wait-for-text --pane 7 --connection-generation 1 --connection-generation 2 ready",
            "find-text --pane 7 --connection-generation 4 ready",
        ] {
            assert!(parse_line(line).is_err(), "{line}");
        }
    }

    #[test]
    fn wait_for_text_parses_a_frame_cursor_alongside_connection_scope() {
        let parse_line = |line: &str| parse(line.split_ascii_whitespace().map(str::to_owned));
        let (_, request) =
            parse_line("wait-for-text --pane 7 --after-frame 15 --connection-generation 4 ready")
                .unwrap();
        assert!(matches!(
            request,
            Request::WaitForText {
                pane: 7,
                after_frame: Some(15),
                connection_generation: Some(generation),
                ..
            } if generation.get() == 4
        ));
        for line in [
            "wait-for-text --pane 7 --after-frame -1 ready",
            "wait-for-text --pane 7 --after-frame 1 --after-frame 2 ready",
            "events --pane 7 --after-frame 15",
        ] {
            assert!(parse_line(line).is_err(), "{line}");
        }
    }

    #[test]
    fn close_pane_requires_one_explicit_positive_id() {
        let parse_args = |args: &[&str]| parse(args.iter().map(|arg| arg.to_string()));
        assert!(matches!(
            parse_args(&["--pid", "5", "close-pane", "--pane", "7"]).unwrap(),
            (Some(5), Request::ClosePane { pane: 7 })
        ));
        for args in [
            &["close-pane"][..],
            &["close-pane", "--pane", "0"],
            &["close-pane", "--pane", "3", "--pane", "7"],
            &["--pane", "3", "--pane", "7", "close-pane"],
            &["--pane", "3", "close-pane", "--pane", "7"],
            &["close-pane", "--pane", "7", "--activate"],
        ] {
            assert!(parse_args(args).is_err(), "{args:?}");
        }
    }

    #[test]
    fn events_accepts_one_exact_optional_kind() {
        let parse_args = |args: &[&str]| parse(args.iter().map(|arg| arg.to_string()));
        let (_, request) = parse_args(&[
            "events",
            "--pane",
            "7",
            "--since",
            "42",
            "--kind",
            "bell",
            "--timeout",
            "5",
        ])
        .unwrap();
        assert!(matches!(
            request,
            Request::Events { pane: 7, since: 42, kind: Some(kind), timeout_seconds: 5 }
                if kind == "bell"
        ));
        let (_, unfiltered) = parse_args(&["events", "--pane", "7"]).unwrap();
        assert!(
            serde_json::to_value(unfiltered)
                .unwrap()
                .get("kind")
                .is_none()
        );
        for args in [
            &["events", "--pane", "7", "--kind"][..],
            &["events", "--pane", "7", "--kind", ""],
            &["events", "--pane", "7", "--kind", "bell", "--kind", "sound"],
            &["wait-for-text", "--pane", "7", "--kind", "bell", "ready"],
        ] {
            assert!(parse_args(args).is_err(), "{args:?}");
        }
    }

    #[test]
    fn wait_for_text_resolves_its_optional_screenshot_path() {
        let parse_args = |args: &[&str]| parse(args.iter().map(|arg| arg.to_string()));
        let (_, request) = parse_args(&[
            "wait-for-text",
            "--pane",
            "7",
            "--screenshot",
            "match.png",
            "--",
            "ready",
        ])
        .unwrap();
        assert!(matches!(
            request,
            Request::WaitForText { screenshot_path: Some(path), .. }
                if path == std::path::absolute("match.png").unwrap()
        ));
        let (_, text_only) = parse_args(&["wait-for-text", "--pane", "7", "ready"]).unwrap();
        assert!(
            serde_json::to_value(text_only)
                .unwrap()
                .get("screenshot_path")
                .is_none()
        );
        for args in [
            &["wait-for-text", "--pane", "7", "ready", "--screenshot"][..],
            &[
                "wait-for-text",
                "--pane",
                "7",
                "--screenshot",
                "a",
                "--screenshot",
                "b",
                "ready",
            ],
            &[
                "find-text",
                "--pane",
                "7",
                "--screenshot",
                "match.png",
                "ready",
            ],
        ] {
            assert!(parse_args(args).is_err(), "{args:?}");
        }
    }

    #[test]
    fn raw_bytes_and_required_options() {
        let p = |a: &[&str]| parse(a.iter().map(|s| s.to_string()));
        let (
            _,
            Request::SendText {
                data_base64,
                connection_generation,
                ..
            },
        ) = p(&[
            "send-text",
            "--pane",
            "3",
            "--no-paste",
            "--connection-generation",
            "4",
            "--base64",
            "AAcbW0P/",
        ])
        .unwrap()
        else {
            panic!()
        };
        assert_eq!(STANDARD.decode(data_base64).unwrap(), b"\0\x07\x1b[C\xff");
        assert_eq!(connection_generation.unwrap().get(), 4);
        let (_, unscoped) = p(&["send-text", "--pane", "3", "--no-paste", "hello"]).unwrap();
        let json = serde_json::to_value(unscoped).unwrap();
        assert!(json.get("connection_generation").is_none());
        assert!(p(&["send-text", "--pane", "3", "hello"]).is_err());
        for args in [
            &[
                "send-text",
                "--pane",
                "3",
                "--no-paste",
                "--connection-generation",
                "0",
                "hello",
            ][..],
            &[
                "send-text",
                "--pane",
                "3",
                "--no-paste",
                "--connection-generation",
                "4",
                "--connection-generation",
                "5",
                "hello",
            ],
            &["get-text", "--pane", "3", "--connection-generation", "4"],
        ] {
            assert!(p(args).is_err(), "{args:?}");
        }
        assert!(p(&["get-text"]).is_err());
        assert!(p(&["list", "--file", "missing"]).is_err());
    }
}
