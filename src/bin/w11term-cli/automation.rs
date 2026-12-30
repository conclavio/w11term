use super::{Invocation, SuccessCheck};
use anyhow::{Context, Result, bail, ensure};
use w11term::control::{
    CommandOutputFile, CommandStatus, Request, SshGroupExpectedOutput, SshGroupQueueAction,
    SshGroupReportFormat, SshShellDirectory, WorkspaceProfileReplacement, validate_group_panes,
    validate_group_submission, validate_split_percent, validate_ssh_group_recording,
    workspace_profile_replacements,
};
use w11term::options::TabColor;
use w11term::pane_layout::{Axis, Direction};
use w11term::session::{ReplayAction, TextView};
use w11term::tabs::TabTitle;
use w11term::workspace::MAX_WORKSPACE_TABS;
pub const RUNS_HELP: &str = "w11term-cli [--pid PID] command-runs --pane ID --id ID --connection-generation N\n  Show matching runs through this capture and the median of earlier timed successes. Omits commands, paths and output.";
pub const HELP: &str = "w11term-cli [--pid PID] inspect --pane ID\nw11term-cli [--pid PID] get-running-output --pane ID --start-token TOKEN\nw11term-cli [--pid PID] interrupt-command --pane ID --start-token TOKEN\nw11term-cli [--pid PID] wait-running-output --pane ID --start-token TOKEN [--regex] [--match-case] [--timeout SECONDS] [--] TEXT\nw11term-cli [--pid PID] playback --pane ID [--pause | --resume | --step]\nw11term-cli [--pid PID] find-text (--pane ID | --all-panes) [--regex] [--match-case] [--whole-word] [--newest-first] [--context N] [--occurrence N | --limit N [--offset N]] [--] TEXT\nw11term-cli [--pid PID] wait-for-activity --pane ID [--state working|paused|waiting|done|error] [--request permission|question|auth] [--after-activity N] [--connection-generation N] [--timeout SECONDS]\nw11term-cli [--pid PID] wait-for-text --pane ID [--regex] [--timeout SECONDS] [--connection-generation N] [--after-frame N] [--screenshot PATH] [--] TEXT\nw11term-cli [--pid PID] wait-ssh-connected --pane ID [--after-generation N] [--timeout SECONDS]\nw11term-cli [--pid PID] wait-ssh-disconnected --pane ID --connection-generation N [--timeout SECONDS]\nw11term-cli [--pid PID] wait-pane-exit --pane ID [--after-exit-token N] [--timeout SECONDS]\nw11term-cli [--pid PID] events --pane ID [--since CURSOR] [--kind KIND] [--timeout SECONDS]\nw11term-cli [--pid PID] resize --pane ID --cols N --rows N\nw11term-cli [--pid PID] open --profile NAME [--directory PATH] [--window ID|@NAME] [--cols N --rows N] [--activate]\nw11term-cli [--pid PID] open --profile NAME --new-window [--window-name TITLE] [--directory PATH] [--cols N --rows N]\nw11term-cli [--pid PID] close-pane --pane ID\nw11term-cli [--pid PID] split-pane --pane ID --profile NAME --axis columns|rows [--directory PATH] [--activate]\nw11term-cli [--pid PID] open-ssh-shell --pane ID --connection-generation N [--current-directory | --command-directory ID | --directory PATH] [--axis columns|rows] [--activate]\nw11term-cli [--pid PID] move-pane --pane ID --target-pane ID --direction left|right|up|down [--activate]\nw11term-cli [--pid PID] move-tab --pane ID (--window ID|@NAME [--activate] | --new-window [--window-name TITLE])\nw11term-cli [--pid PID] focus-pane --pane ID\nw11term-cli [--pid PID] zoom-pane --pane ID (--on | --off)\nw11term-cli [--pid PID] get-tab-layout --pane ID\nw11term-cli [--pid PID] arrange-panes --pane ID --layout grid|columns|rows|balance|main-left|main-top\nw11term-cli [--pid PID] undo-pane-layout --pane ID --layout-revision N\nw11term-cli [--pid PID] redo-pane-layout --pane ID --layout-revision N\nw11term-cli [--pid PID] apply-workspace-layout --pane ID --layout-revision N --name NAME --tab-index INDEX\nw11term-cli [--pid PID] copy-tab-layout --pane ID --layout-revision N --source-pane ID --source-layout-revision N\nw11term-cli [--pid PID] resize-split --pane ID --target-pane ID --percent N\nw11term-cli [--pid PID] record --pane ID ([--timed] PATH | --stop)\nw11term-cli [--pid PID] save-text --pane ID [--screen | --viewport] [--connection-generation N] PATH [--overwrite]\nw11term-cli [--pid PID] find-command-output --pane ID [--connection-generation N [--id ID]] [--status all|failed|succeeded|unknown] [--regex] [--match-case] [--limit LINES] [--offset LINES] [--context N] [--] TEXT\nw11term-cli [--pid PID] list-commands --pane ID [--status all|failed|succeeded|unknown]\nw11term-cli [--pid PID] get-command --pane ID --id ID --connection-generation N [--output-file PATH [--overwrite]]\nw11term-cli [--pid PID] wait-command --pane ID --after-id ID --connection-generation N [--timeout SECONDS] [--command TEXT] [--require-success] [--output-file PATH [--overwrite]]\nw11term-cli [--pid PID] wait-command --pane ID --start-token TOKEN [--timeout SECONDS] [--require-success] [--output-file PATH [--overwrite]]\nw11term-cli [--pid PID] list-ssh-groups\nw11term-cli [--pid PID] list-saved-ssh-groups --window ID\nw11term-cli [--pid PID] open-ssh-group --window ID --name NAME\nw11term-cli [--pid PID] get-ssh-group-roster --window ID --tab ID\nw11term-cli [--pid PID] wait-ssh-group-ready --window ID --tab ID [--pane ID ...] [--timeout SECONDS]\nw11term-cli [--pid PID] submit-ssh-group-command --window ID --tab ID --pane ID [--pane ID ...] [--dry-run] [--canary PANE] [--parallel N] [--interval-ms MS] [--queue-expiry-ms MS] [--on-failure stop|continue] [--expect-output TEXT [--regex] [--match-case]] [--record-output PATH [--record-max-bytes BYTES]] [--] COMMAND\nw11term-cli [--pid PID] get-ssh-group-run --window ID --tab ID --run ID\nw11term-cli [--pid PID] get-ssh-group-retry-plan --window ID --tab ID --run ID\nw11term-cli [--pid PID] retry-ssh-group-run --window ID --tab ID --run ID --pane ID [--pane ID ...]\nw11term-cli [--pid PID] interrupt-ssh-group-command --window ID --tab ID --run ID --pane ID\nw11term-cli [--pid PID] ssh-group-queue --window ID --tab ID --run ID pause|resume|stop\nw11term-cli [--pid PID] ssh-group-queue --window ID --tab ID --run ID approve-canary --pane ID\nw11term-cli [--pid PID] ssh-group-queue --window ID --tab ID --run ID skip --pane ID\nw11term-cli [--pid PID] save-ssh-group-report --window ID --tab ID --run ID [--format json|text] [--overwrite] [--] PATH\nw11term-cli [--pid PID] wait-ssh-group-run --window ID --tab ID --run ID [--timeout SECONDS] [--require-success]\nw11term-cli [--pid PID] wait-ssh-group-approval --window ID --tab ID --run ID [--timeout SECONDS]\nw11term-cli [--pid PID] get-ssh-group-output --window ID --tab ID --run ID [--pane ID] [--after-line ID] [--limit LINES]\nw11term-cli [--pid PID] wait-ssh-group-output --window ID --tab ID --run ID [--pane ID] [--after-line ID] [--regex] [--match-case] [--timeout SECONDS] [--] TEXT\nw11term-cli [--pid PID] follow-ssh-group-output --window ID --tab ID --run ID [--pane ID] [--after-line ID] [--timeout SECONDS]\nw11term-cli [--pid PID] restart --pane ID --exit-token TOKEN\nw11term-cli [--pid PID] stop-ssh-attempt --pane ID --attempt-token TOKEN\nw11term-cli [--pid PID] retry-ssh-now --pane ID --retry-token TOKEN\nw11term-cli [--pid PID] disconnect-ssh-shell --pane ID --connection-generation N";
pub(super) fn parse(
    verb: &str,
    args: impl Iterator<Item = String>,
    mut pid: Option<u32>,
    mut pane: Option<u64>,
) -> Result<Invocation> {
    let mut args = args.peekable();
    let pane_wait = matches!(
        verb,
        "wait-ssh-connected"
            | "wait-ssh-disconnected"
            | "wait-pane-exit"
            | "wait-command"
            | "wait-for-activity"
    );
    let command_detail = matches!(verb, "get-command" | "wait-command");
    let running_output = matches!(verb, "get-running-output" | "wait-running-output");
    let process_recording = matches!(
        verb,
        "ssh-descriptor-record" | "ssh-process-storage-record" | "ssh-process-memory-record"
    );
    let process_report = process_recording || verb == "ssh-process-memory-snapshot";
    let process_diagnostic = process_report || verb == "ssh-process-threads";
    let group_health = verb == "ssh-group-health-snapshot";
    let guarded_layout = matches!(
        verb,
        "undo-pane-layout" | "redo-pane-layout" | "apply-workspace-layout" | "copy-tab-layout"
    );
    let accepts_tab_index = matches!(
        verb,
        "get-workspace" | "open-workspace" | "apply-workspace-layout"
    );
    let accepts_pane_list = matches!(
        verb,
        "submit-ssh-group-command" | "wait-ssh-group-ready" | "retry-ssh-group-run"
    );
    let accepts_single_pane = pane_wait
        || guarded_layout
        || running_output
        || process_diagnostic
        || matches!(
            verb,
            "close-pane"
                | "list-alerts"
                | "split-pane"
                | "open-ssh-shell"
                | "move-pane"
                | "move-tab"
                | "focus-pane"
                | "zoom-pane"
                | "get-tab-layout"
                | "arrange-panes"
                | "rename-pane"
                | "resize-split"
                | "resize"
                | "events"
                | "find-text"
                | "wait-for-text"
                | "inspect"
                | "rustmush-tui-snapshot"
                | "ssh-health-snapshot"
                | "ssh-health-history"
                | "ssh-health-record"
                | "check-diagnostic-tools"
                | "preview-linux-triage"
                | "linux-triage"
                | "interrupt-command"
                | "playback"
                | "list-commands"
                | "command-runs"
                | "find-command-output"
                | "get-command"
                | "interrupt-ssh-group-command"
                | "ssh-group-queue"
                | "get-ssh-group-output"
                | "wait-ssh-group-output"
                | "follow-ssh-group-output"
                | "restart"
                | "stop-ssh-attempt"
                | "retry-ssh-now"
                | "disconnect-ssh-shell"
                | "save-text"
                | "record"
        );
    if pane.is_some() && !accepts_single_pane {
        match verb {
            "submit-ssh-group-command" => {
                bail!("list recipient panes after submit-ssh-group-command")
            }
            "retry-ssh-group-run" => bail!("put --pane after retry-ssh-group-run"),
            _ => bail!("{verb} does not accept --pane"),
        }
    }
    let mut cols = None;
    let mut rows = None;
    let mut profile = None;
    let mut activate = false;
    let mut all_panes = false;
    let mut occurrence = None;
    let mut offset = None;
    let mut regex = false;
    let mut match_case = false;
    let mut whole_word = false;
    let mut newest_first = false;
    let mut context = None;
    let mut timeout = None;
    let mut wait_after = None;
    let mut activity_state = None;
    let mut activity_request = None;
    let mut success_check = None;
    let mut since = None;
    let mut unread = false;
    let mut alert_filter = None;
    let mut after_arrival = None;
    let mut arrival_ids = Vec::new();
    let mut include_text = false;
    let mut event_kind = None;
    let mut after_line = None;
    let mut after_frame = None;
    let mut screenshot_path = None;
    let mut limit = None;
    let mut text = None;
    let mut stop = false;
    let mut timed = false;
    let mut playback = None;
    let mut overwrite = false;
    let mut text_view = None;
    let mut output_path = None;
    let mut processes = false;
    let mut process_io = false;
    let mut recording_seconds = None;
    let mut triage_limit = None;
    let mut oom_evidence_file = None;
    let mut process_pid = None;
    let mut process_start_ticks = None;
    let mut exit_token = None;
    let mut attempt_token = None;
    let mut retry_token = None;
    let mut command_id = None;
    let mut start_token = None;
    let mut command_match = None;
    let mut status = None;
    let mut connection_generation = None;
    let mut window_id = None;
    let mut group_window_id = None;
    let mut tab_id = None;
    let mut run_id = None;
    let mut pane_ids = Vec::new();
    let mut dry_run = false;
    let mut canary_pane_id = None;
    let mut parallel_limit = None;
    let mut interval_ms = None;
    let mut queue_expiry_ms = None;
    let mut stop_on_failure = None;
    let mut expected_query = None;
    let mut record_output = None;
    let mut record_max_bytes = None;
    let mut name = None;
    let mut new_name = None;
    let mut new_window = false;
    let mut window_name = None;
    let mut tab_index = None;
    let mut skip_ssh_commands = false;
    let mut axis = None;
    let mut arrangement = None;
    let mut layout_revision = None;
    let mut source_pane = None;
    let mut source_layout_revision = None;
    let mut shell_directory = None;
    let mut profile_directory = None;
    let mut target_pane = None;
    let mut direction = None;
    let mut enabled = None;
    let mut percent = None;
    let mut ordered_tabs = Vec::new();
    let mut tab_position = None;
    let mut reset = false;
    let mut color = None;
    let mut workspace_replacements = Vec::new();
    let mut report_format = None;
    while let Some(arg) = args.next() {
        let value = |args: &mut dyn Iterator<Item = String>| {
            args.next()
                // A missing name must never swallow a restore restriction.
                .filter(|value| {
                    !accepts_tab_index
                        || !matches!(value.as_str(), "--tab-index" | "--skip-ssh-commands")
                })
                .with_context(|| format!("{arg} requires a value"))
        };
        match arg.as_str() {
            "--pid"
                if (matches!(
                    verb,
                    "arrange-panes" | "check-diagnostic-tools" | "command-runs"
                ) || guarded_layout)
                    && pid.is_some() =>
            {
                bail!("specify --pid only once")
            }
            "--pid" => pid = Some(value(&mut args)?.parse()?),
            "--pane" if accepts_pane_list => pane_ids.push(value(&mut args)?.parse()?),
            "--pane" if accepts_single_pane => {
                ensure!(pane.is_none(), "specify --pane only once");
                pane = Some(value(&mut args)?.parse()?);
            }
            "--pane" => bail!("{verb} does not accept --pane"),
            "--dry-run" if verb == "submit-ssh-group-command" => dry_run = true,
            "--canary" if verb == "submit-ssh-group-command" => {
                ensure!(canary_pane_id.is_none(), "specify --canary only once");
                canary_pane_id = Some(value(&mut args)?.parse()?);
            }
            "--parallel" if verb == "submit-ssh-group-command" => {
                ensure!(parallel_limit.is_none(), "specify --parallel only once");
                parallel_limit = Some(
                    value(&mut args)?
                        .parse()
                        .context("--parallel requires a positive integer")?,
                );
            }
            "--interval-ms" if verb == "submit-ssh-group-command" => {
                ensure!(interval_ms.is_none(), "specify --interval-ms only once");
                interval_ms = Some(
                    value(&mut args)?
                        .parse()
                        .context("--interval-ms requires nonnegative milliseconds")?,
                );
            }
            "--queue-expiry-ms" if verb == "submit-ssh-group-command" => {
                ensure!(
                    queue_expiry_ms.is_none(),
                    "specify --queue-expiry-ms only once"
                );
                queue_expiry_ms = Some(
                    value(&mut args)?
                        .parse()
                        .context("--queue-expiry-ms requires nonnegative milliseconds")?,
                );
            }
            "--on-failure" if verb == "submit-ssh-group-command" => {
                ensure!(stop_on_failure.is_none(), "specify --on-failure only once");
                stop_on_failure = Some(match value(&mut args)?.as_str() {
                    "stop" => true,
                    "continue" => false,
                    _ => bail!("--on-failure requires stop or continue"),
                });
            }
            "--expect-output" if verb == "submit-ssh-group-command" => {
                ensure!(
                    expected_query.is_none(),
                    "specify --expect-output only once"
                );
                expected_query = Some(value(&mut args)?);
            }
            "--record-output" if verb == "submit-ssh-group-command" => {
                ensure!(record_output.is_none(), "specify --record-output only once");
                let path = value(&mut args)?;
                ensure!(
                    !path.is_empty(),
                    "--record-output requires a destination path"
                );
                record_output = Some(std::path::absolute(path)?);
            }
            "--record-max-bytes" if verb == "submit-ssh-group-command" => {
                ensure!(
                    record_max_bytes.is_none(),
                    "specify --record-max-bytes only once"
                );
                record_max_bytes = Some(
                    value(&mut args)?
                        .parse()
                        .context("--record-max-bytes requires a byte count")?,
                );
            }
            "--all-panes" if verb == "find-text" => all_panes = true,
            "--whole-word" if verb == "find-text" => whole_word = true,
            "--newest-first" if verb == "find-text" => newest_first = true,
            "--context" if matches!(verb, "find-text" | "find-command-output") => {
                ensure!(context.is_none(), "specify --context only once");
                context = Some(
                    value(&mut args)?
                        .parse()
                        .context("--context requires a nonnegative integer")?,
                );
            }
            "--occurrence" if verb == "find-text" => {
                ensure!(occurrence.is_none(), "specify --occurrence only once");
                let number = value(&mut args)?
                    .parse::<usize>()
                    .context("--occurrence requires a positive integer")?;
                occurrence = Some(number);
            }
            "--offset" if matches!(verb, "find-text" | "find-command-output") => {
                ensure!(offset.is_none(), "specify --offset only once");
                offset = Some(
                    value(&mut args)?
                        .parse()
                        .context("--offset requires a nonnegative integer")?,
                );
            }
            "--cols" if matches!(verb, "open" | "resize") => {
                cols = Some(value(&mut args)?.parse()?)
            }
            "--rows" if matches!(verb, "open" | "resize") => {
                rows = Some(value(&mut args)?.parse()?)
            }
            "--profile" if verb == "open" => profile = Some(value(&mut args)?),
            "--profile" if verb == "split-pane" => {
                ensure!(profile.is_none(), "specify --profile only once");
                profile = Some(value(&mut args)?);
            }
            "--directory" if matches!(verb, "open" | "split-pane") => {
                ensure!(profile_directory.is_none(), "specify --directory only once");
                profile_directory = Some(w11term::options::resolve_launch_directory(value(
                    &mut args,
                )?)?);
            }
            "--directory" | "--current-directory" | "--command-directory"
                if verb == "open-ssh-shell" =>
            {
                ensure!(
                    shell_directory.is_none(),
                    "choose only one of --directory, --current-directory or --command-directory"
                );
                shell_directory = Some(match arg.as_str() {
                    "--current-directory" => SshShellDirectory::Current,
                    "--command-directory" => SshShellDirectory::command(&value(&mut args)?)?,
                    _ => SshShellDirectory::absolute(value(&mut args)?)?,
                });
            }
            "--axis" if matches!(verb, "split-pane" | "open-ssh-shell") => {
                ensure!(axis.is_none(), "specify --axis only once");
                axis = Some(match value(&mut args)?.as_str() {
                    "columns" => Axis::Columns,
                    "rows" => Axis::Rows,
                    _ => bail!("--axis requires columns or rows"),
                });
            }
            "--layout-revision" if guarded_layout => {
                ensure!(
                    layout_revision.is_none(),
                    "specify --layout-revision only once"
                );
                layout_revision = Some(
                    value(&mut args)?
                        .parse::<u64>()
                        .context("--layout-revision requires a positive integer")?,
                );
            }
            "--source-pane" | "--source-layout-revision" if verb == "copy-tab-layout" => {
                let field = if arg == "--source-pane" {
                    &mut source_pane
                } else {
                    &mut source_layout_revision
                };
                ensure!(field.is_none(), "specify {arg} only once");
                *field = Some(
                    value(&mut args)?
                        .parse::<std::num::NonZeroU64>()
                        .with_context(|| format!("{arg} requires a positive integer"))?
                        .get(),
                );
            }
            "--layout" if verb == "arrange-panes" => {
                use w11term::control::PaneArrangement;
                ensure!(arrangement.is_none(), "specify --layout only once");
                arrangement = Some(match value(&mut args)?.as_str() {
                    "grid" => PaneArrangement::Grid,
                    "columns" => PaneArrangement::Columns,
                    "rows" => PaneArrangement::Rows,
                    "balance" => PaneArrangement::Balance,
                    "main-left" => PaneArrangement::MainLeft,
                    "main-top" => PaneArrangement::MainTop,
                    _ => bail!(
                        "--layout requires grid, columns, rows, balance, main-left, or main-top"
                    ),
                });
            }
            "--target-pane" if matches!(verb, "move-pane" | "resize-split") => {
                ensure!(target_pane.is_none(), "specify --target-pane only once");
                target_pane = Some(value(&mut args)?.parse()?);
            }
            "--direction" if verb == "move-pane" => {
                ensure!(direction.is_none(), "specify --direction only once");
                direction = Some(match value(&mut args)?.as_str() {
                    "left" => Direction::Left,
                    "right" => Direction::Right,
                    "up" => Direction::Up,
                    "down" => Direction::Down,
                    _ => bail!("--direction requires left, right, up, or down"),
                });
            }
            "--on" | "--off" if matches!(verb, "zoom-pane" | "pin-tab") => {
                ensure!(enabled.is_none(), "specify exactly one of --on or --off");
                enabled = Some(arg == "--on");
            }
            "--percent" if verb == "resize-split" => {
                ensure!(percent.is_none(), "specify --percent only once");
                let size = value(&mut args)?.parse()?;
                validate_split_percent(size)?;
                percent = Some(size);
            }
            "--name"
                if matches!(
                    verb,
                    "open-ssh-group"
                        | "open-workspace"
                        | "apply-workspace-layout"
                        | "save-workspace"
                        | "get-workspace"
                        | "rename-workspace"
                        | "repair-workspace"
                        | "find-window"
                        | "rename-window"
                        | "rename-tab"
                        | "rename-pane"
                ) =>
            {
                ensure!(name.is_none(), "specify --name only once");
                name = Some(value(&mut args)?);
            }
            "--to" if verb == "rename-workspace" => {
                ensure!(new_name.is_none(), "specify --to only once");
                new_name = Some(value(&mut args)?);
            }
            "--replace" if verb == "repair-workspace" => {
                let missing = value(&mut args)?;
                let replacement = args
                    .next()
                    .context("--replace requires a replacement profile name")?;
                workspace_replacements.push(WorkspaceProfileReplacement {
                    missing,
                    replacement,
                });
            }
            "--reset"
                if matches!(
                    verb,
                    "rename-window" | "rename-tab" | "rename-pane" | "set-tab-color"
                ) =>
            {
                ensure!(!reset, "specify --reset only once");
                reset = true;
            }
            "--color" if verb == "set-tab-color" => {
                ensure!(color.is_none(), "specify --color only once");
                let name = value(&mut args)?;
                color = Some(
                    TabColor::ALL
                        .into_iter()
                        .find(|color| color.label().eq_ignore_ascii_case(&name))
                        .context(
                            "--color requires none, red, orange, yellow, green, blue, or purple",
                        )?,
                );
            }
            "--activate"
                if matches!(
                    verb,
                    "open"
                        | "open-workspace"
                        | "split-pane"
                        | "open-ssh-shell"
                        | "move-pane"
                        | "move-tab"
                ) =>
            {
                activate = true
            }
            "--window-name" if matches!(verb, "open" | "open-workspace" | "move-tab") => {
                ensure!(window_name.is_none(), "specify --window-name only once");
                window_name =
                    Some(TabTitle::try_from(value(&mut args)?).map_err(anyhow::Error::msg)?);
            }
            "--new-window" if matches!(verb, "open" | "open-workspace" | "move-tab") => {
                ensure!(!new_window, "specify --new-window only once");
                new_window = true;
            }
            "--tab-index" if accepts_tab_index => {
                ensure!(tab_index.is_none(), "specify --tab-index only once");
                let index = value(&mut args)?
                    .parse::<usize>()
                    .context("--tab-index requires a zero-based saved tab index")?;
                ensure!(
                    index < MAX_WORKSPACE_TABS,
                    "--tab-index must be between 0 and {}",
                    MAX_WORKSPACE_TABS - 1
                );
                tab_index = Some(index);
            }
            "--skip-ssh-commands" if verb == "open-workspace" => {
                ensure!(!skip_ssh_commands, "specify --skip-ssh-commands only once");
                skip_ssh_commands = true;
            }
            "--regex"
                if matches!(
                    verb,
                    "find-text"
                        | "find-command-output"
                        | "wait-for-text"
                        | "wait-running-output"
                        | "wait-ssh-group-output"
                        | "submit-ssh-group-command"
                ) =>
            {
                regex = true
            }
            "--match-case"
                if matches!(
                    verb,
                    "find-text"
                        | "find-command-output"
                        | "wait-running-output"
                        | "wait-ssh-group-output"
                        | "submit-ssh-group-command"
                ) =>
            {
                match_case = true
            }
            "--require-success" if verb == "wait-ssh-group-run" => {
                success_check = Some(SuccessCheck::SshGroup)
            }
            "--require-success" if verb == "wait-command" => {
                success_check = Some(SuccessCheck::Command)
            }
            "--command" if verb == "wait-command" => {
                ensure!(command_match.is_none(), "specify --command only once");
                command_match = Some(value(&mut args)?);
            }
            "--timeout"
                if pane_wait
                    || group_health
                    || matches!(
                        verb,
                        "wait-for-text"
                            | "find-window"
                            | "list-alerts"
                            | "wait-running-output"
                            | "events"
                            | "wait-ssh-group-run"
                            | "wait-ssh-group-approval"
                            | "wait-ssh-group-ready"
                            | "wait-ssh-group-output"
                            | "follow-ssh-group-output"
                    ) =>
            {
                if pane_wait
                    || group_health
                    || matches!(verb, "wait-running-output" | "find-window" | "list-alerts")
                {
                    ensure!(timeout.is_none(), "specify --timeout only once");
                }
                timeout = Some(value(&mut args)?.parse()?)
            }
            "--state" if verb == "wait-for-activity" => {
                ensure!(activity_state.is_none(), "specify --state only once");
                activity_state = Some(
                    serde_json::from_value(value(&mut args)?.into())
                        .context("--state expects working, paused, waiting, done or error")?,
                );
            }
            "--request" if verb == "wait-for-activity" => {
                ensure!(activity_request.is_none(), "specify --request only once");
                activity_request = Some(
                    serde_json::from_value(value(&mut args)?.into())
                        .context("--request expects permission, question or auth")?,
                );
            }
            "--after-generation" | "--after-exit-token" | "--after-id" | "--after-activity"
                if matches!(
                    (verb, arg.as_str()),
                    ("wait-ssh-connected", "--after-generation")
                        | ("wait-for-activity", "--after-activity")
                        | ("wait-pane-exit", "--after-exit-token")
                        | ("wait-command", "--after-id")
                ) =>
            {
                ensure!(wait_after.is_none(), "specify {arg} only once");
                wait_after = Some(
                    value(&mut args)?
                        .parse()
                        .with_context(|| format!("{arg} requires a nonnegative integer"))?,
                );
            }
            "--since" if verb == "events" => since = Some(value(&mut args)?.parse()?),
            "--arrival" if verb == "mark-alerts-read" => {
                let id = value(&mut args)?
                    .parse::<u64>()
                    .context("--arrival expects an ID from list-alerts")?;
                ensure!(!arrival_ids.contains(&id), "provide each --arrival ID once");
                arrival_ids.push(id);
            }
            "--filter" if verb == "list-alerts" => {
                ensure!(alert_filter.is_none(), "specify --filter only once");
                let query = value(&mut args)?;
                ensure!(!query.starts_with("--"), "--filter requires an alert query");
                alert_filter = Some(query);
            }
            "--after-arrival" if verb == "list-alerts" => {
                ensure!(after_arrival.is_none(), "specify --after-arrival only once");
                after_arrival = Some(
                    value(&mut args)?
                        .parse()
                        .context("--after-arrival expects an ID from list-alerts")?,
                );
            }
            "--unread" if verb == "list-alerts" => {
                ensure!(!unread, "specify --unread only once");
                unread = true;
            }
            "--include-text" if verb == "list-alerts" => {
                ensure!(!include_text, "specify --include-text only once");
                include_text = true;
            }
            "--kind" if verb == "events" => {
                ensure!(event_kind.is_none(), "specify --kind only once");
                let kind = value(&mut args)?;
                ensure!(!kind.is_empty(), "--kind requires a nonempty event kind");
                event_kind = Some(kind);
            }
            "--after-frame" if verb == "wait-for-text" => {
                ensure!(after_frame.is_none(), "specify --after-frame only once");
                after_frame = Some(
                    value(&mut args)?
                        .parse()
                        .context("--after-frame requires a frame generation")?,
                );
            }
            "--screenshot" if verb == "wait-for-text" => {
                ensure!(screenshot_path.is_none(), "specify --screenshot only once");
                screenshot_path = Some(std::path::absolute(value(&mut args)?)?);
            }
            "--after-line"
                if matches!(
                    verb,
                    "wait-ssh-group-output" | "get-ssh-group-output" | "follow-ssh-group-output"
                ) =>
            {
                let id = value(&mut args)?
                    .parse()
                    .context("--after-line requires a line ID")?;
                ensure!(
                    after_line.replace(id).is_none(),
                    "specify --after-line only once"
                );
            }
            "--limit"
                if matches!(
                    verb,
                    "get-ssh-group-output" | "find-text" | "find-command-output"
                ) =>
            {
                let count = value(&mut args)?
                    .parse()
                    .context("--limit requires a positive integer")?;
                ensure!(limit.replace(count).is_none(), "specify --limit only once");
            }
            "--stop" if verb == "record" => stop = true,
            "--timed" if verb == "record" => timed = true,
            "--pause" | "--resume" | "--step" if verb == "playback" => {
                ensure!(playback.is_none(), "choose one playback action");
                playback = Some(match arg.as_str() {
                    "--pause" => ReplayAction::Pause,
                    "--resume" => ReplayAction::Resume,
                    _ => ReplayAction::Step,
                });
            }
            "--screen" | "--viewport" if verb == "save-text" => {
                ensure!(
                    text_view.is_none(),
                    "choose only one of --screen or --viewport"
                );
                text_view = Some(if arg == "--screen" {
                    TextView::Screen
                } else {
                    TextView::Viewport
                });
            }
            "--overwrite"
                if command_detail || matches!(verb, "save-text" | "save-ssh-group-report") =>
            {
                overwrite = true
            }
            "--processes" if verb == "ssh-health-snapshot" => {
                ensure!(!processes, "specify --processes only once");
                processes = true;
            }
            "--process-io" if verb == "ssh-health-snapshot" => {
                ensure!(!process_io, "specify --process-io only once");
                process_io = true;
            }
            "--stream-kib" if matches!(verb, "preview-linux-triage" | "linux-triage") => {
                ensure!(triage_limit.is_none(), "specify --stream-kib only once");
                let kib = value(&mut args)?
                    .parse()
                    .context("--stream-kib requires 16, 64 or 256")?;
                triage_limit = Some(
                    w11term::ssh::TriageStreamLimit::from_kib(kib)
                        .context("--stream-kib requires 16, 64 or 256")?,
                );
            }
            "--seconds" if verb == "ssh-health-record" || process_recording => {
                ensure!(recording_seconds.is_none(), "specify --seconds only once");
                let seconds = value(&mut args)?
                    .parse()
                    .context("--seconds requires an integer duration")?;
                w11term::ssh::health::validate_record_duration(seconds)?;
                recording_seconds = Some(seconds);
            }
            "--oom-evidence-file" if verb == "ssh-health-record" => {
                ensure!(
                    oom_evidence_file.is_none(),
                    "specify --oom-evidence-file only once"
                );
                let path = value(&mut args)?;
                ensure!(
                    !path.is_empty() && !path.starts_with("--"),
                    "--oom-evidence-file requires a destination path"
                );
                oom_evidence_file = Some(std::path::absolute(path)?);
                success_check = Some(SuccessCheck::OomEvidence);
            }
            "--process-pid" if process_diagnostic => {
                ensure!(process_pid.is_none(), "specify --process-pid only once");
                process_pid = Some(
                    value(&mut args)?
                        .parse()
                        .context("--process-pid requires a positive Linux PID")?,
                );
            }
            "--process-start-ticks" if process_diagnostic => {
                ensure!(
                    process_start_ticks.is_none(),
                    "specify --process-start-ticks only once"
                );
                process_start_ticks = Some(value(&mut args)?.parse().context(
                    "--process-start-ticks requires the Linux process start time in ticks",
                )?);
            }
            "--output-file"
                if command_detail
                    || process_report
                    || group_health
                    || matches!(
                        verb,
                        "linux-triage"
                            | "ssh-health-snapshot"
                            | "ssh-health-history"
                            | "ssh-health-record"
                    ) =>
            {
                ensure!(output_path.is_none(), "specify --output-file only once");
                let path = value(&mut args)?;
                ensure!(
                    !path.is_empty() && !path.starts_with("--"),
                    "--output-file requires a destination path"
                );
                output_path = Some(std::path::absolute(path)?);
            }
            "--format" if verb == "save-ssh-group-report" => {
                ensure!(report_format.is_none(), "specify --format only once");
                report_format = Some(match value(&mut args)?.as_str() {
                    "json" => SshGroupReportFormat::Json,
                    "text" => SshGroupReportFormat::Text,
                    _ => bail!("--format expects json or text"),
                });
            }
            "--exit-token" if verb == "restart" => exit_token = Some(value(&mut args)?.parse()?),
            "--attempt-token" if verb == "stop-ssh-attempt" => {
                ensure!(attempt_token.is_none(), "specify --attempt-token only once");
                attempt_token = Some(value(&mut args)?.parse::<std::num::NonZeroU64>()?.into());
            }
            "--retry-token" if verb == "retry-ssh-now" => {
                ensure!(retry_token.is_none(), "specify --retry-token only once");
                retry_token = Some(value(&mut args)?.parse::<std::num::NonZeroU64>()?.into());
            }
            "--id" if matches!(verb, "get-command" | "find-command-output" | "command-runs") => {
                ensure!(command_id.is_none(), "specify --id only once");
                command_id = Some(value(&mut args)?.parse()?);
            }
            "--start-token"
                if running_output || matches!(verb, "wait-command" | "interrupt-command") =>
            {
                ensure!(start_token.is_none(), "specify --start-token only once");
                start_token = Some(
                    value(&mut args)?
                        .parse::<std::num::NonZeroU64>()
                        .context("--start-token requires a positive integer")?,
                );
            }
            "--status" if matches!(verb, "list-commands" | "find-command-output") => {
                ensure!(status.is_none(), "specify --status only once");
                status = Some(
                    serde_json::from_value::<CommandStatus>(value(&mut args)?.into())
                        .context("--status expects all, failed, succeeded or unknown")?,
                );
            }
            "--connection-generation" if verb == "command-runs" => {
                ensure!(
                    connection_generation.is_none(),
                    "specify --connection-generation only once"
                );
                connection_generation = Some(value(&mut args)?.parse()?)
            }
            "--connection-generation" if verb == "get-command" => {
                connection_generation = Some(value(&mut args)?.parse()?)
            }
            "--connection-generation"
                if process_diagnostic
                    || matches!(
                        verb,
                        "find-command-output"
                            | "disconnect-ssh-shell"
                            | "save-text"
                            | "open-ssh-shell"
                            | "wait-ssh-disconnected"
                            | "wait-for-activity"
                            | "wait-for-text"
                            | "wait-command"
                            | "linux-triage"
                            | "rustmush-tui-snapshot"
                            | "ssh-health-snapshot"
                            | "ssh-health-history"
                            | "ssh-health-record"
                    ) =>
            {
                ensure!(
                    connection_generation.is_none(),
                    "specify --connection-generation only once"
                );
                connection_generation = Some(value(&mut args)?.parse()?);
            }
            "--window"
                if matches!(
                    verb,
                    "open"
                        | "open-workspace"
                        | "save-workspace"
                        | "get-workspace"
                        | "repair-workspace"
                        | "move-tab"
                        | "list-alerts"
                        | "mark-alerts-read"
                        | "list-tabs"
                        | "reorder-tabs"
                        | "set-tab-position"
                        | "rename-window"
                        | "rename-tab"
                        | "pin-tab"
                        | "set-tab-color"
                ) =>
            {
                ensure!(window_id.is_none(), "specify --window only once");
                window_id = Some(value(&mut args)?.parse()?);
            }
            "--window" | "--tab" | "--run"
                if (matches!(verb, "open-ssh-group" | "list-saved-ssh-groups")
                    && arg == "--window")
                    || (matches!(
                        verb,
                        "rename-tab"
                            | "pin-tab"
                            | "set-tab-color"
                            | "set-tab-position"
                            | "list-alerts"
                    ) && arg == "--tab")
                    || (group_health && arg != "--run")
                    || matches!(
                        verb,
                        "get-ssh-group-roster"
                            | "get-ssh-group-run"
                            | "get-ssh-group-retry-plan"
                            | "retry-ssh-group-run"
                            | "interrupt-ssh-group-command"
                            | "get-ssh-group-output"
                            | "follow-ssh-group-output"
                            | "wait-ssh-group-run"
                            | "wait-ssh-group-approval"
                            | "wait-ssh-group-ready"
                            | "wait-ssh-group-output"
                            | "submit-ssh-group-command"
                            | "save-ssh-group-report"
                            | "ssh-group-queue"
                    ) =>
            {
                ensure!(
                    !matches!(
                        verb,
                        "get-ssh-group-roster"
                            | "wait-ssh-group-ready"
                            | "submit-ssh-group-command"
                    ) || arg != "--run",
                    "{verb} does not accept --run"
                );
                let id: u64 = value(&mut args)?
                    .parse()
                    .with_context(|| format!("{arg} requires a positive integer"))?;
                ensure!(id != 0, "{arg} requires a positive integer");
                let slot = match arg.as_str() {
                    "--window" => &mut group_window_id,
                    "--tab" => &mut tab_id,
                    _ => &mut run_id,
                };
                ensure!(slot.replace(id).is_none(), "specify {arg} only once");
            }
            "--position" if verb == "set-tab-position" => {
                ensure!(tab_position.is_none(), "specify --position only once");
                tab_position = Some(value(&mut args)?.parse()?);
            }
            "--tab" if verb == "reorder-tabs" => {
                let id: u64 = value(&mut args)?
                    .parse()
                    .context("--tab requires a positive integer")?;
                ensure!(id != 0, "--tab requires a positive integer");
                ordered_tabs.push(id);
            }
            "--" if verb == "submit-ssh-group-command" => {
                ensure!(text.is_none(), "provide one quoted shell command line");
                text = Some(args.next().context("missing shell command after --")?);
                ensure!(
                    args.next().is_none(),
                    "provide one quoted shell command line"
                );
            }
            "--" if verb == "save-ssh-group-report" => {
                ensure!(text.is_none(), "provide one report destination");
                text = Some(args.next().context("missing report destination after --")?);
                ensure!(args.next().is_none(), "provide one report destination");
            }
            "--" if matches!(
                verb,
                "find-text"
                    | "find-command-output"
                    | "wait-for-text"
                    | "wait-running-output"
                    | "wait-ssh-group-output"
            ) =>
            {
                ensure!(text.is_none(), "only one pattern is accepted");
                text = Some(value(&mut args)?);
                ensure!(args.next().is_none(), "unexpected argument after pattern");
            }
            _ if !arg.starts_with("--")
                && matches!(
                    verb,
                    "find-text"
                        | "find-command-output"
                        | "wait-for-text"
                        | "wait-running-output"
                        | "wait-ssh-group-output"
                        | "record"
                        | "save-text"
                        | "save-ssh-group-report"
                        | "ssh-group-queue"
                        | "submit-ssh-group-command"
                ) =>
            {
                ensure!(text.is_none(), "only one pattern/path is accepted");
                text = Some(arg);
            }
            _ => bail!("unsupported {verb} option {arg}"),
        }
    }
    ensure!(
        !command_detail || !overwrite || output_path.is_some(),
        "--overwrite requires --output-file"
    );
    let output_file = output_path.map(|path| CommandOutputFile { path, overwrite });
    ensure!(
        window_name.is_none() || new_window,
        "--window-name requires --new-window"
    );
    let request = match verb {
        "open" => {
            let profile = profile.context("--profile is required")?;
            if new_window {
                ensure!(
                    window_id.is_none() && !activate,
                    "--new-window cannot be combined with --window or --activate"
                );
                Request::OpenProfileWindow {
                    profile,
                    window_name,
                    directory: profile_directory,
                    cols,
                    rows,
                }
            } else {
                Request::Open {
                    profile,
                    directory: profile_directory,
                    window_id,
                    cols,
                    rows,
                    activate,
                }
            }
        }
        "find-window" => {
            ensure!(
                timeout.is_none_or(|seconds| (1..=3600).contains(&seconds)),
                "--timeout must be 1..=3600 seconds"
            );
            Request::FindWindow {
                name: TabTitle::try_from(name.context("--name is required")?)
                    .map_err(anyhow::Error::msg)?,
                timeout_seconds: timeout,
            }
        }
        "mark-alerts-read" => {
            ensure!(
                !arrival_ids.is_empty(),
                "provide --arrival ID from list-alerts"
            );
            Request::MarkAlertsRead {
                window_id: window_id.context("--window is required (from list-windows)")?,
                arrival_ids,
            }
        }
        "list-alerts" => {
            let options = w11term::control::AlertList {
                window_id: window_id.context("--window is required (from list-windows)")?,
                pane,
                tab_id,
                unread,
                include_text,
                filter: alert_filter,
                after_arrival,
                timeout_seconds: timeout,
            };
            options.validate()?;
            Request::ListAlerts(options)
        }
        "list-tabs" => Request::ListTabs {
            window_id: window_id.context("--window is required (from list-windows)")?,
        },
        "set-tab-position" => Request::SetTabPosition {
            window_id: window_id.context("--window is required (from list-windows)")?,
            tab_id: tab_id.context("--tab is required (from list-tabs)")?,
            position: tab_position.context("--position is required")?,
        },
        "reorder-tabs" => {
            ensure!(
                !ordered_tabs.is_empty(),
                "provide all tab IDs in order with --tab"
            );
            Request::ReorderTabs {
                window_id: window_id.context("--window is required (from list-windows)")?,
                tab_ids: ordered_tabs,
            }
        }
        "get-workspace" => Request::GetWorkspace {
            name: name
                .filter(|name| !name.trim().is_empty())
                .context("provide a saved workspace name with --name")?,
            window_id,
            tab_index,
        },
        "rename-workspace" => Request::RenameWorkspace {
            name: name
                .filter(|name| !name.trim().is_empty())
                .context("provide a saved workspace name with --name")?,
            new_name: new_name
                .filter(|name| !name.trim().is_empty())
                .context("provide a new workspace name with --to")?,
        },
        "repair-workspace" => {
            workspace_profile_replacements(&workspace_replacements)?;
            Request::RepairWorkspace {
                window_id: window_id.context("--window is required (from list-windows)")?,
                name: name
                    .filter(|name| !name.trim().is_empty())
                    .context("provide a saved workspace name with --name")?,
                replacements: workspace_replacements,
            }
        }
        "save-workspace" => Request::SaveWorkspace {
            window_id: window_id.context("--window is required (from list-windows)")?,
            name: name
                .filter(|name| !name.trim().is_empty())
                .context("provide a new workspace name with --name")?,
        },
        "open-workspace" => {
            let name = name.context("--name is required")?;
            ensure!(!name.trim().is_empty(), "provide a saved workspace name");
            if new_window {
                ensure!(
                    window_id.is_none() && !activate,
                    "--new-window cannot be combined with --window or --activate"
                );
                Request::OpenWorkspaceWindow {
                    name,
                    window_name,
                    tab_index,
                    skip_ssh_commands,
                }
            } else {
                Request::OpenWorkspace {
                    window_id: window_id
                        .context("--window (from list-windows) or --new-window is required")?,
                    name,
                    activate,
                    tab_index,
                    skip_ssh_commands,
                }
            }
        }
        "close-pane" => Request::ClosePane {
            pane: pane
                .filter(|id| *id > 0)
                .context("provide a positive --pane ID")?,
        },
        "open-ssh-shell" => Request::OpenSshShell {
            pane: pane
                .filter(|id| *id > 0)
                .context("provide a positive --pane ID")?,
            connection_generation: connection_generation
                .and_then(std::num::NonZeroU64::new)
                .context("provide a positive --connection-generation from wait-ssh-connected")?,
            directory: shell_directory,
            axis,
            activate,
        },
        "split-pane" => Request::SplitPane {
            directory: profile_directory,
            pane: pane
                .filter(|id| *id > 0)
                .context("provide a positive --pane ID")?,
            profile: profile
                .filter(|name| !name.trim().is_empty())
                .context("--profile is required")?,
            axis: axis.context("--axis columns or rows is required")?,
            activate,
        },
        "move-pane" => {
            let pane = pane
                .filter(|id| *id > 0)
                .context("provide a positive --pane ID")?;
            let target_pane = target_pane
                .filter(|id| *id > 0)
                .context("provide a positive --target-pane ID")?;
            ensure!(pane != target_pane, "choose a different target pane");
            Request::MovePane {
                pane,
                target_pane,
                direction: direction.context("--direction left, right, up, or down is required")?,
                activate,
            }
        }
        "move-tab" => {
            ensure!(
                new_window != window_id.is_some(),
                "provide exactly one of --window ID or --new-window"
            );
            ensure!(
                !new_window || !activate,
                "--new-window already selects the moved tab"
            );
            Request::MoveTab {
                pane: pane
                    .filter(|id| *id > 0)
                    .context("provide a positive --pane ID")?,
                window_id,
                new_window,
                window_name,
                activate,
            }
        }
        "focus-pane" => Request::FocusPane {
            pane: pane
                .filter(|id| *id > 0)
                .context("provide a positive --pane ID")?,
        },
        "zoom-pane" => Request::ZoomPane {
            pane: pane
                .filter(|id| *id > 0)
                .context("provide a positive --pane ID")?,
            zoomed: enabled.context("specify --on or --off")?,
        },
        "rename-window" | "rename-tab" | "rename-pane" => {
            ensure!(
                reset != name.is_some(),
                "provide exactly one of --name NAME or --reset"
            );
            let name = name
                .map(|name| TabTitle::try_from(name).map_err(anyhow::Error::msg))
                .transpose()?;
            if verb == "rename-window" {
                Request::RenameWindow {
                    window_id: window_id.context("--window is required (from list-windows)")?,
                    name,
                }
            } else if verb == "rename-tab" {
                Request::RenameTab {
                    window_id: window_id.context("--window is required (from list-windows)")?,
                    tab_id: tab_id.context("--tab is required (from list-tabs)")?,
                    name,
                }
            } else {
                Request::RenamePane {
                    pane: pane
                        .filter(|id| *id > 0)
                        .context("provide a positive --pane ID")?,
                    name,
                }
            }
        }
        "pin-tab" | "set-tab-color" => {
            let window_id = window_id.context("--window is required (from list-windows)")?;
            let tab_id = tab_id.context("--tab is required (from list-tabs)")?;
            if verb == "pin-tab" {
                Request::PinTab {
                    window_id,
                    tab_id,
                    pinned: enabled.context("specify --on or --off")?,
                }
            } else {
                ensure!(
                    reset != color.is_some(),
                    "provide exactly one of --color NAME or --reset"
                );
                Request::SetTabColor {
                    window_id,
                    tab_id,
                    color,
                }
            }
        }
        "get-tab-layout" => Request::GetTabLayout {
            pane: pane
                .filter(|id| *id > 0)
                .context("provide a positive --pane ID")?,
        },
        "arrange-panes" => {
            ensure!(pid != Some(0), "provide a positive --pid");
            Request::ArrangePanes {
                pane: pane
                    .filter(|id| *id > 0)
                    .context("provide a positive --pane ID")?,
                layout: arrangement.context(
                    "--layout grid, columns, rows, balance, main-left, or main-top is required",
                )?,
            }
        }
        _ if guarded_layout => {
            ensure!(pid != Some(0), "provide a positive --pid");
            let pane = pane
                .filter(|id| *id > 0)
                .context("provide a positive --pane ID")?;
            let layout_revision = layout_revision
                .filter(|revision| *revision > 0)
                .context("provide a positive --layout-revision from get-tab-layout")?;
            if verb == "apply-workspace-layout" {
                let name = name.context("provide a saved workspace name with --name")?;
                w11term::workspace::validate_name(&name)?;
                Request::ApplyWorkspaceLayout {
                    pane,
                    layout_revision,
                    name,
                    tab_index: tab_index
                        .context("provide a zero-based saved tab index with --tab-index")?,
                }
            } else if verb == "copy-tab-layout" {
                let source_pane = source_pane.context("provide a --source-pane ID")?;
                ensure!(source_pane != pane, "choose panes in two different tabs");
                Request::CopyTabLayout {
                    pane,
                    layout_revision,
                    source_pane,
                    source_layout_revision: source_layout_revision
                        .context("provide --source-layout-revision from get-tab-layout")?,
                }
            } else if verb == "undo-pane-layout" {
                Request::UndoPaneLayout {
                    pane,
                    layout_revision,
                }
            } else {
                Request::RedoPaneLayout {
                    pane,
                    layout_revision,
                }
            }
        }
        "resize-split" => {
            let pane = pane
                .filter(|id| *id > 0)
                .context("provide a positive --pane ID")?;
            let target_pane = target_pane
                .filter(|id| *id > 0)
                .context("provide a positive --target-pane ID")?;
            ensure!(
                pane != target_pane,
                "choose two different panes in the same tab"
            );
            Request::ResizeSplit {
                pane,
                target_pane,
                percent: percent.context("--percent is required")?,
            }
        }
        "resize" => Request::Resize {
            pane: pane.context("--pane is required")?,
            cols: cols.context("--cols is required")?,
            rows: rows.context("--rows is required")?,
        },
        "events" => Request::Events {
            pane: pane.context("--pane is required")?,
            since: since.unwrap_or(0),
            kind: event_kind,
            timeout_seconds: timeout.unwrap_or(0),
        },
        "find-text" => {
            ensure!(
                all_panes != pane.is_some(),
                "specify --pane ID or --all-panes"
            );
            let pattern = text.context("search text or regular expression is required")?;
            ensure!(!pattern.is_empty(), "search text is empty");
            ensure!(
                pattern.len() <= w11term::search::MAX_QUERY_BYTES,
                "search text exceeds {} UTF-8 bytes",
                w11term::search::MAX_QUERY_BYTES
            );
            w11term::control::FindResults::from_flags(
                all_panes, occurrence, offset, limit, context,
            )?;
            Request::FindText {
                pattern,
                pane,
                all_panes,
                newest_first,
                context,
                occurrence,
                offset,
                limit,
                regex,
                match_case,
                whole_word,
            }
        }
        "wait-for-activity" => {
            let pane = pane.context("--pane is required")?;
            let timeout_seconds = timeout.unwrap_or(30);
            w11term::events::activity::validate_wait(
                pane,
                activity_state,
                activity_request,
                wait_after,
                timeout_seconds,
            )?;
            Request::WaitForActivity {
                pane,
                state: activity_state,
                request: activity_request,
                after_activity: wait_after,
                connection_generation: connection_generation
                    .map(std::num::NonZeroU64::try_from)
                    .transpose()
                    .context("--connection-generation requires a positive integer")?,
                timeout_seconds,
            }
        }
        "wait-for-text" => Request::WaitForText {
            pane: pane.context("--pane is required")?,
            pattern: text.context("a literal pattern or regular expression is required")?,
            regex,
            connection_generation: connection_generation
                .map(std::num::NonZeroU64::try_from)
                .transpose()
                .context("--connection-generation requires a positive integer")?,
            after_frame,
            screenshot_path,
            timeout_seconds: timeout.unwrap_or(30),
        },
        "wait-ssh-connected" | "wait-ssh-disconnected" | "wait-pane-exit" => {
            let pane = pane
                .filter(|id| *id > 0)
                .context("provide a positive --pane ID")?;
            let timeout_seconds = timeout.unwrap_or(30);
            ensure!(
                (1..=3600).contains(&timeout_seconds),
                "wait timeout must be 1..=3600 seconds"
            );
            if verb == "wait-ssh-connected" {
                Request::WaitSshConnected {
                    pane,
                    after_generation: wait_after.unwrap_or(0),
                    timeout_seconds,
                }
            } else if verb == "wait-ssh-disconnected" {
                Request::WaitSshDisconnected {
                    pane,
                    connection_generation: connection_generation
                        .and_then(std::num::NonZeroU64::new)
                        .context(
                            "provide a positive --connection-generation from wait-ssh-connected",
                        )?,
                    timeout_seconds,
                }
            } else {
                Request::WaitPaneExit {
                    pane,
                    after_exit_token: wait_after.unwrap_or(0),
                    timeout_seconds,
                }
            }
        }
        "inspect" => Request::Inspect {
            pane: pane.context("--pane is required")?,
        },
        "rustmush-tui-snapshot" => Request::RustmushTuiSnapshot {
            pane: pane
                .filter(|pane| *pane > 0)
                .context("provide a positive --pane ID")?,
            connection_generation: connection_generation
                .map(std::num::NonZeroU64::try_from)
                .transpose()
                .context("--connection-generation requires a positive integer")?,
        },
        "ssh-health-snapshot" => Request::SshHealthSnapshot {
            pane: pane
                .filter(|pane| *pane > 0)
                .context("provide a positive --pane ID")?,
            connection_generation: connection_generation
                .map(std::num::NonZeroU64::try_from)
                .transpose()
                .context("--connection-generation requires a positive integer")?,
            processes,
            process_io,
            output_file: output_file.map(|file| file.path),
        },
        "ssh-group-health-snapshot" => {
            use w11term::ssh::health::group::{
                default_snapshot_timeout, validate_snapshot_timeout,
            };
            let timeout_seconds = timeout.unwrap_or_else(default_snapshot_timeout);
            validate_snapshot_timeout(timeout_seconds)?;
            Request::SshGroupHealthSnapshot {
                window_id: group_window_id
                    .and_then(std::num::NonZeroU64::new)
                    .context("--window is required (from list-ssh-groups)")?,
                tab_id: tab_id
                    .and_then(std::num::NonZeroU64::new)
                    .context("--tab is required (from list-ssh-groups)")?,
                timeout_seconds,
                output_file: output_file.map(|file| file.path),
                expected_roster: None,
                expected_rollout_roster: None,
                wait_connected_seconds: None,
            }
        }
        "ssh-health-history" => Request::SshHealthHistory {
            pane: pane
                .filter(|pane| *pane > 0)
                .context("provide a positive --pane ID")?,
            connection_generation: connection_generation
                .map(std::num::NonZeroU64::try_from)
                .transpose()
                .context("--connection-generation requires a positive integer")?,
            output_file: output_file.map(|file| file.path),
        },
        "ssh-health-record" => Request::SshHealthRecord {
            pane: pane
                .filter(|pane| *pane > 0)
                .context("provide a positive --pane ID")?,
            seconds: recording_seconds.context("--seconds is required")?,
            connection_generation: connection_generation
                .map(std::num::NonZeroU64::try_from)
                .transpose()
                .context("--connection-generation requires a positive integer")?,
            output_file: output_file.map(|file| file.path),
            oom_evidence_file,
        },
        "ssh-descriptor-record"
        | "ssh-process-storage-record"
        | "ssh-process-threads"
        | "ssh-process-memory-snapshot"
        | "ssh-process-memory-record" => {
            let pane = pane
                .filter(|pane| *pane > 0)
                .context("provide a positive --pane ID")?;
            let connection_generation = std::num::NonZeroU64::try_from(
                connection_generation
                    .context("provide --connection-generation from ssh-health-snapshot")?,
            )
            .context("--connection-generation requires a positive integer")?;
            let process_pid = process_pid.context("--process-pid is required")?;
            let process_start_ticks =
                process_start_ticks.context("--process-start-ticks is required")?;
            let output_file = output_file.map(|file| file.path);
            let seconds = || recording_seconds.context("--seconds is required");
            match verb {
                "ssh-process-threads" => Request::SshProcessThreads {
                    pane,
                    connection_generation,
                    process_pid,
                    process_start_ticks,
                },
                "ssh-process-memory-snapshot" => Request::SshProcessMemorySnapshot {
                    pane,
                    connection_generation,
                    process_pid,
                    process_start_ticks,
                    output_file,
                },
                "ssh-descriptor-record" => Request::SshDescriptorRecord {
                    pane,
                    seconds: seconds()?,
                    connection_generation,
                    process_pid,
                    process_start_ticks,
                    output_file,
                },
                "ssh-process-memory-record" => Request::SshProcessMemoryRecord {
                    pane,
                    seconds: seconds()?,
                    connection_generation,
                    process_pid,
                    process_start_ticks,
                    output_file,
                },
                _ => Request::SshProcessStorageRecord {
                    pane,
                    seconds: seconds()?,
                    connection_generation,
                    process_pid,
                    process_start_ticks,
                    output_file,
                },
            }
        }
        "check-diagnostic-tools" => Request::CheckDiagnosticTools {
            pane: pane
                .filter(|pane| *pane > 0)
                .context("provide a positive --pane ID")?,
        },
        "preview-linux-triage" => Request::LinuxTriage {
            stream_kib: triage_limit
                .filter(|limit| *limit != Default::default())
                .map(|limit| limit.kib()),
            pane: pane
                .filter(|pane| *pane > 0)
                .context("provide a positive --pane ID")?,
            connection_generation: None,
            output_file: None,
        },
        "linux-triage" => Request::LinuxTriage {
            stream_kib: triage_limit
                .filter(|limit| *limit != Default::default())
                .map(|limit| limit.kib()),
            pane: pane
                .filter(|pane| *pane > 0)
                .context("provide a positive --pane ID")?,
            connection_generation: Some(
                connection_generation
                    .and_then(std::num::NonZeroU64::new)
                    .context("provide --connection-generation from preview-linux-triage")?,
            ),
            output_file: Some(
                output_file
                    .map(|file| file.path)
                    .context("provide --output-file for the triage report")?,
            ),
        },
        "interrupt-command" => Request::InterruptCommand {
            pane: pane
                .filter(|id| *id > 0)
                .context("provide a positive --pane ID")?,
            start_token: start_token
                .context("--start-token is required (from inspect or command-started)")?,
        },
        "get-running-output" | "wait-running-output" => {
            let pane = pane
                .filter(|id| *id > 0)
                .context("provide a positive --pane ID")?;
            let start_token = start_token
                .context("--start-token is required (from inspect or command-started)")?;
            if verb == "get-running-output" {
                Request::GetRunningOutput { pane, start_token }
            } else {
                let pattern = text.context("search text or regular expression is required")?;
                ensure!(!pattern.is_empty(), "search text is empty");
                ensure!(
                    pattern.len() <= w11term::search::MAX_QUERY_BYTES,
                    "search text exceeds {} UTF-8 bytes",
                    w11term::search::MAX_QUERY_BYTES
                );
                let timeout_seconds = timeout.unwrap_or(30);
                ensure!(
                    (1..=3600).contains(&timeout_seconds),
                    "--timeout must be 1..=3600 seconds"
                );
                Request::WaitRunningOutput {
                    pane,
                    start_token,
                    pattern,
                    regex,
                    match_case,
                    timeout_seconds,
                }
            }
        }
        "playback" => Request::Playback {
            pane: pane.context("--pane is required")?,
            action: playback.unwrap_or_default(),
        },
        "find-command-output" => {
            let query = w11term::control::FindCommandOutput {
                pane: pane.context("--pane is required")?,
                pattern: text.context("search text or regular expression is required")?,
                regex,
                match_case,
                status: status.unwrap_or_default(),
                id: command_id,
                context,
                connection_generation,
                offset: offset.unwrap_or_default(),
                limit,
            };
            query.validate()?;
            Request::FindCommandOutput(query)
        }
        "list-commands" => Request::ListCommands {
            pane: pane.context("--pane is required")?,
            status: status.unwrap_or_default(),
        },
        "command-runs" => Request::CommandRuns {
            pane: pane
                .and_then(std::num::NonZeroU64::new)
                .context("--pane requires a positive ID")?,
            id: command_id
                .and_then(std::num::NonZeroU64::new)
                .context("--id requires a positive capture ID")?,
            connection_generation: connection_generation
                .context("--connection-generation is required (from list-commands)")?,
        },
        "get-command" => Request::GetCommand {
            pane: pane.context("--pane is required")?,
            id: command_id.context("--id is required (from list-commands)")?,
            connection_generation: connection_generation
                .context("--connection-generation is required (from list-commands)")?,
            output_file,
        },
        "wait-command" => {
            let timeout_seconds = timeout.unwrap_or(30);
            ensure!(
                (1..=3600).contains(&timeout_seconds),
                "--timeout must be 1..=3600 seconds"
            );
            let pane = pane.context("--pane is required")?;
            if let Some(start_token) = start_token {
                ensure!(pane > 0, "provide a positive --pane ID");
                ensure!(
                    wait_after.is_none()
                        && connection_generation.is_none()
                        && command_match.is_none(),
                    "--start-token cannot be combined with --after-id, --connection-generation, or --command"
                );
                Request::WaitCommandCapture {
                    pane,
                    start_token,
                    timeout_seconds,
                    output_file,
                }
            } else {
                Request::WaitCommand {
                    pane,
                    after_id: wait_after
                        .context("--after-id is required (use latest_id from list-commands)")?,
                    connection_generation: connection_generation
                        .context("--connection-generation is required (from list-commands)")?,
                    timeout_seconds,
                    output_file,
                    command: command_match,
                }
            }
        }
        "list-ssh-groups" => Request::ListSshGroups,
        "list-saved-ssh-groups" => Request::ListSavedSshGroups {
            window_id: group_window_id.context("--window is required (from list-ssh-groups)")?,
        },
        "open-ssh-group" => {
            let name = name.context("--name is required")?;
            ensure!(!name.trim().is_empty(), "provide a saved SSH group name");
            Request::OpenSshGroup {
                window_id: group_window_id
                    .context("--window is required (from list-ssh-groups)")?,
                name,
            }
        }
        "submit-ssh-group-command" => {
            let command = text.context("provide one quoted shell command line")?;
            validate_group_submission(&pane_ids, &command, canary_pane_id)?;
            validate_ssh_group_recording(record_output.as_deref(), record_max_bytes)?;
            ensure!(
                expected_query.is_some() || (!regex && !match_case),
                "--regex and --match-case require --expect-output for a group submission"
            );
            Request::SubmitSshGroupCommand {
                window_id: group_window_id
                    .context("--window is required (from list-ssh-groups)")?,
                tab_id: tab_id.context("--tab is required (from list-ssh-groups)")?,
                pane_ids,
                command,
                dry_run,
                canary_pane_id,
                parallel_limit,
                interval_ms,
                queue_expiry_ms,
                stop_on_failure,
                expect_output: expected_query.map(|query| SshGroupExpectedOutput {
                    query,
                    regex,
                    match_case,
                }),
                record_output,
                record_max_bytes,
            }
        }
        "save-ssh-group-report" => {
            let path = text.context("save-ssh-group-report requires a destination path")?;
            Request::SaveSshGroupReport {
                window_id: group_window_id
                    .context("--window is required (from list-ssh-groups)")?,
                tab_id: tab_id.context("--tab is required (from list-ssh-groups)")?,
                run_id: run_id.context("--run is required (from list-ssh-groups)")?,
                path: std::path::absolute(path)?,
                format: report_format.unwrap_or_default(),
                overwrite,
            }
        }
        "retry-ssh-group-run" => {
            validate_group_panes(&pane_ids)?;
            Request::RetrySshGroupRun {
                window_id: group_window_id
                    .context("--window is required (from list-ssh-groups)")?,
                tab_id: tab_id.context("--tab is required (from list-ssh-groups)")?,
                run_id: run_id.context("--run is required (from list-ssh-groups)")?,
                pane_ids,
            }
        }
        "interrupt-ssh-group-command" => Request::InterruptSshGroupCommand {
            window_id: group_window_id.context("--window is required (from list-ssh-groups)")?,
            tab_id: tab_id.context("--tab is required (from list-ssh-groups)")?,
            run_id: run_id.context("--run is required (from list-ssh-groups)")?,
            pane_id: pane
                .filter(|pane| *pane != 0)
                .context("--pane is required (from get-ssh-group-run)")?,
        },
        "ssh-group-queue" => {
            let action = match (text.as_deref(), pane) {
                (Some("pause"), None) => SshGroupQueueAction::Pause,
                (Some("resume"), None) => SshGroupQueueAction::Resume,
                (Some("stop"), None) => SshGroupQueueAction::Stop,
                (Some("approve-canary"), Some(pane_id @ 1..)) => {
                    SshGroupQueueAction::ApproveCanary { pane_id }
                }
                (Some("skip"), Some(pane_id @ 1..)) => SshGroupQueueAction::Skip { pane_id },
                (Some(action @ ("approve-canary" | "skip")), _) => {
                    bail!("{action} requires --pane with a positive pane ID")
                }
                (Some("pause" | "resume" | "stop"), Some(_)) => {
                    bail!("--pane requires approve-canary or skip")
                }
                _ => bail!(
                    "ssh-group-queue requires an action of pause, resume, stop, approve-canary, or skip"
                ),
            };
            Request::SshGroupQueue {
                window_id: group_window_id
                    .context("--window is required (from list-ssh-groups)")?,
                tab_id: tab_id.context("--tab is required (from list-ssh-groups)")?,
                run_id: run_id.context("--run is required (from list-ssh-groups)")?,
                action,
            }
        }
        "get-ssh-group-roster"
        | "get-ssh-group-run"
        | "get-ssh-group-retry-plan"
        | "get-ssh-group-output"
        | "follow-ssh-group-output"
        | "wait-ssh-group-run"
        | "wait-ssh-group-approval"
        | "wait-ssh-group-output"
        | "wait-ssh-group-ready" => {
            let window_id =
                group_window_id.context("--window is required (from list-ssh-groups)")?;
            let tab_id = tab_id.context("--tab is required (from list-ssh-groups)")?;
            if verb == "get-ssh-group-roster" {
                return Ok(Invocation::new(
                    pid,
                    Request::GetSshGroupRoster { window_id, tab_id },
                ));
            }
            let timeout_seconds = timeout.unwrap_or(30);
            ensure!(
                (1..=3600).contains(&timeout_seconds),
                "SSH group wait timeout must be 1..=3600 seconds"
            );
            if verb == "wait-ssh-group-ready" {
                let pane_ids = if pane_ids.is_empty() {
                    None
                } else {
                    validate_group_panes(&pane_ids)?;
                    Some(pane_ids)
                };
                return Ok(Invocation::new(
                    pid,
                    Request::WaitSshGroupReady {
                        window_id,
                        tab_id,
                        pane_ids,
                        timeout_seconds,
                    },
                ));
            }
            let run_id = run_id.context("--run is required (from list-ssh-groups)")?;
            if verb == "follow-ssh-group-output" {
                ensure!(pane != Some(0), "--pane requires a positive integer");
                Request::FollowSshGroupOutput {
                    window_id,
                    tab_id,
                    run_id,
                    pane,
                    after_line,
                    timeout_seconds,
                }
            } else if verb == "get-ssh-group-output" {
                let max = w11term::control::MAX_SSH_GROUP_OUTPUT_LINES;
                let limit = limit.unwrap_or(max);
                ensure!(
                    (1..=max).contains(&limit),
                    "SSH group output limit must be 1..={max} lines"
                );
                ensure!(pane != Some(0), "--pane requires a positive integer");
                Request::GetSshGroupOutput {
                    window_id,
                    tab_id,
                    run_id,
                    pane,
                    after_line,
                    limit,
                }
            } else if verb == "wait-ssh-group-output" {
                let pattern = text.context("search text or regular expression is required")?;
                ensure!(!pattern.is_empty(), "search text is empty");
                ensure!(
                    pattern.len() <= w11term::search::MAX_QUERY_BYTES,
                    "search text exceeds {} UTF-8 bytes",
                    w11term::search::MAX_QUERY_BYTES
                );
                ensure!(pane != Some(0), "--pane requires a positive integer");
                Request::WaitSshGroupOutput {
                    window_id,
                    tab_id,
                    run_id,
                    pane,
                    after_line,
                    pattern,
                    regex,
                    match_case,
                    timeout_seconds,
                }
            } else if verb == "wait-ssh-group-run" {
                Request::WaitSshGroupRun {
                    window_id,
                    tab_id,
                    run_id,
                    timeout_seconds,
                }
            } else if verb == "wait-ssh-group-approval" {
                Request::WaitSshGroupApproval {
                    window_id,
                    tab_id,
                    run_id,
                    timeout_seconds,
                }
            } else if verb == "get-ssh-group-retry-plan" {
                Request::GetSshGroupRetryPlan {
                    window_id,
                    tab_id,
                    run_id,
                }
            } else {
                Request::GetSshGroupRun {
                    window_id,
                    tab_id,
                    run_id,
                }
            }
        }
        "restart" => Request::Restart {
            pane: pane.context("--pane is required")?,
            exit_token: exit_token.context("--exit-token is required (from events)")?,
        },
        "stop-ssh-attempt" => Request::StopSshAttempt {
            pane: pane.context("--pane is required")?,
            attempt_token: attempt_token
                .context("--attempt-token is required (from list or events)")?,
        },
        "retry-ssh-now" => Request::RetrySshNow {
            pane: pane.context("--pane is required")?,
            retry_token: retry_token.context("--retry-token is required (from list or events)")?,
        },
        "disconnect-ssh-shell" => Request::DisconnectSshShell {
            pane: pane.context("--pane is required")?,
            connection_generation: connection_generation
                .and_then(std::num::NonZeroU64::new)
                .context("--connection-generation must be positive (from list)")?,
        },
        "save-text" => Request::SaveText {
            pane: pane.context("--pane is required")?,
            path: std::path::absolute(text.context("save-text requires a destination path")?)?,
            view: text_view,
            connection_generation: connection_generation
                .map(|n| {
                    std::num::NonZeroU64::new(n).context("--connection-generation must be positive")
                })
                .transpose()?,
            overwrite,
        },
        "record" => {
            ensure!(stop != text.is_some(), "provide PATH or --stop");
            ensure!(!timed || !stop, "--timed requires a recording path");
            Request::Record {
                pane: pane.context("--pane is required")?,
                path: text.map(std::path::absolute).transpose()?,
                timed,
            }
        }
        _ => bail!("unknown automation command"),
    };
    Ok(Invocation {
        success_check,
        ..Invocation::new(pid, request)
    })
}
#[cfg(test)]
mod tests {
    use super::*;

    fn parse_command_line(line: &str) -> Result<Request> {
        super::super::parse_invocation(line.split_ascii_whitespace().map(str::to_owned))
            .map(|invocation| invocation.request)
    }

    #[test]
    fn activity_wait_validates_the_filter_cursor_and_wire_format() {
        let request = parse_command_line("wait-for-activity --pane 7 --state waiting --request permission --after-activity 0 --connection-generation 3 --timeout 10").unwrap();
        let json = serde_json::to_value(&request).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "verb":"wait-for-activity","pane":7,"state":"waiting","request":"permission",
                "after_activity":0,"connection_generation":3,"timeout_seconds":10
            })
        );
        assert!(serde_json::from_value::<Request>(json).is_ok());
        assert!(matches!(
            parse_command_line("wait-for-activity --pane 7 --after-activity 1").unwrap(),
            Request::WaitForActivity {
                state: None,
                timeout_seconds: 30,
                ..
            }
        ));
        for args in [
            "",
            "--state unknown",
            "--state done --request auth",
            "--state waiting --request other",
            "--state done --state error",
            "--state working --after-activity -1",
            "--state working --timeout 3601",
            "--state error --timeout 0",
            "--state done --connection-generation 0",
            "--after-activity 1 --after-activity 2",
            "--state paused --regex",
        ] {
            assert!(
                parse_command_line(&format!("wait-for-activity --pane 7 {args}")).is_err(),
                "{args}"
            );
        }
        assert!(parse_command_line("wait-for-activity --state waiting").is_err());
        assert!(parse_command_line("wait-for-text --pane 7 --after-activity 1 x").is_err());
    }

    #[test]
    fn group_recording_byte_limit_requires_a_destination_and_accepts_the_bounds() {
        let command = "submit-ssh-group-command --window 1 --tab 2 --pane 9";
        for bytes in [4096, 268_435_456] {
            let request = parse_command_line(&format!(
                "{command} --record-max-bytes {bytes} --record-output capture.txt -- ready"
            ))
            .unwrap();
            let wire = serde_json::to_value(request).unwrap();
            assert_eq!(wire["record_max_bytes"], bytes);
            assert!(std::path::Path::new(wire["record_output"].as_str().unwrap()).is_absolute());
        }
        for options in [
            "--record-max-bytes 4096",
            "--record-output capture.txt --record-max-bytes 4095",
            "--record-output capture.txt --record-max-bytes 268435457",
            "--record-output capture.txt --record-max-bytes -1",
            "--record-output capture.txt --record-max-bytes 4096 --record-max-bytes 8192",
        ] {
            assert!(parse_command_line(&format!("{command} {options} -- ready")).is_err());
        }
    }

    #[test]
    fn window_and_tab_targets_reject_unused_pane_options() {
        for (verb, args) in [
            ("list-tabs", "--window 1"),
            ("reorder-tabs", "--window 1 --tab 2 --tab 3"),
            ("set-tab-position", "--window 1 --tab 2 --position first"),
            ("get-workspace", "--name Build"),
            (
                "repair-workspace",
                "--window 1 --name Build --replace Old New",
            ),
            ("save-workspace", "--window 1 --name Build"),
            ("find-window", "--name Build"),
            ("rename-window", "--window 1 --name Build"),
            ("rename-tab", "--window 1 --tab 2 --name Build"),
            ("pin-tab", "--window 1 --tab 2 --on"),
            ("set-tab-color", "--window 1 --tab 2 --color blue"),
        ] {
            let command = format!("{verb} {args}");
            assert!(parse_command_line(&command).is_ok(), "{command}");
            for scoped in [format!("--pane 9 {command}"), format!("{command} --pane 9")] {
                let Err(error) = parse_command_line(&scoped) else {
                    panic!("unexpectedly accepted {scoped}");
                };
                assert_eq!(error.to_string(), format!("{verb} does not accept --pane"));
            }
        }
    }

    #[test]
    fn searches_retained_command_output_with_an_optional_generation_bound_id() {
        let Request::FindCommandOutput(query) = parse_command_line(
            "--pane 7 find-command-output --status failed --id 3 --connection-generation 0 --regex --match-case --offset 4 --limit 6 --context 3 -- --error"
        ).unwrap() else { panic!() };
        assert_eq!(query.pane, 7);
        assert_eq!(query.status, CommandStatus::Failed);
        assert_eq!((query.id, query.connection_generation), (Some(3), Some(0)));
        assert!(query.regex && query.match_case);
        assert_eq!((query.offset, query.limit), (4, Some(6)));
        assert_eq!(query.pattern, "--error");
        assert_eq!(query.context, Some(3));
        for tail in [
            "ready",
            "--pane 0 ready",
            "--pane 3",
            "--pane 3 --id 1 ready",
            "--pane 3 --status running ready",
            "--pane 3 --limit 0 ready",
            "--pane 3 --limit 65 ready",
            "--pane 3 --context 51 ready",
            "--pane 3 --context 2 --context 3 ready",
            "--pane 3 --offset -1 ready",
            "--pane 3 --connection-generation 1 --connection-generation 2 ready",
            "--pane 3 --output-file history.txt ready",
            "--pane 3 ready extra",
        ] {
            assert!(
                parse_command_line(&format!("find-command-output {tail}")).is_err(),
                "{tail}"
            );
        }
    }

    #[test]
    fn pane_sources_and_optional_output_filters_keep_both_option_positions() {
        for command in [
            "--pane 9 move-tab --window 1",
            "move-tab --window 1 --pane 9",
        ] {
            assert!(matches!(
                parse_command_line(command).unwrap(),
                Request::MoveTab {
                    pane: 9,
                    window_id: Some(w11term::control::WindowTarget::Id(1)),
                    ..
                }
            ));
        }
        for (verb, text) in [
            ("get-ssh-group-output", ""),
            ("wait-ssh-group-output", " ready"),
            ("follow-ssh-group-output", ""),
        ] {
            let base = format!("{verb} --window 1 --tab 2 --run 3");
            for (command, expected) in [
                (format!("{base}{text}"), None),
                (format!("--pane 9 {base}{text}"), Some(9)),
                (format!("{base} --pane 9{text}"), Some(9)),
            ] {
                let pane = match parse_command_line(&command).unwrap() {
                    Request::GetSshGroupOutput { pane, .. }
                    | Request::WaitSshGroupOutput { pane, .. }
                    | Request::FollowSshGroupOutput { pane, .. } => pane,
                    _ => panic!("unexpected request for {command}"),
                };
                assert_eq!(pane, expected, "{command}");
            }
            assert!(parse_command_line(&format!("--pane 9 {base} --pane 10{text}")).is_err());
        }
    }

    #[test]
    fn pane_recipient_lists_and_subcommand_checks_remain_scoped() {
        for (verb, required) in [
            ("wait-ssh-group-ready", ""),
            ("retry-ssh-group-run", " --run 3"),
            ("submit-ssh-group-command", " -- ready"),
        ] {
            let command = format!("{verb} --window 1 --tab 2 --pane 9 --pane 10{required}");
            let pane_ids = match parse_command_line(&command).unwrap() {
                Request::WaitSshGroupReady {
                    pane_ids: Some(panes),
                    ..
                }
                | Request::RetrySshGroupRun {
                    pane_ids: panes, ..
                }
                | Request::SubmitSshGroupCommand {
                    pane_ids: panes, ..
                } => panes,
                _ => panic!("unexpected request for {command}"),
            };
            assert_eq!(pane_ids, [9, 10], "{command}");
            assert!(parse_command_line(&format!("--pane 11 {command}")).is_err());
        }
        assert!(matches!(
            parse_command_line("find-text --all-panes ready").unwrap(),
            Request::FindText {
                pane: None,
                all_panes: true,
                ..
            }
        ));
        assert!(parse_command_line("--pane 9 find-text --all-panes ready").is_err());
        assert!(parse_command_line("find-text --pane 9 --all-panes ready").is_err());
        assert!(matches!(
            parse_command_line("--pane 9 ssh-group-queue --window 1 --tab 2 --run 3 skip").unwrap(),
            Request::SshGroupQueue {
                action: SshGroupQueueAction::Skip { pane_id: 9 },
                ..
            }
        ));
        assert!(
            parse_command_line("--pane 9 ssh-group-queue --window 1 --tab 2 --run 3 pause")
                .is_err()
        );
    }

    #[test]
    fn retry_requires_a_pane_and_a_positive_retry_token() {
        let retry = |args: &[&str]| {
            parse(
                "retry-ssh-now",
                args.iter().map(|s| s.to_string()),
                None,
                None,
            )
            .map(|invocation| invocation.request)
        };
        let request = retry(&["--pane", "2", "--retry-token", "7"]).unwrap();
        assert_eq!(
            serde_json::to_value(request).unwrap(),
            serde_json::json!({"verb":"retry-ssh-now","pane":2,"retry_token":7})
        );
        assert!(retry(&["--pane", "2"]).is_err());
        assert!(retry(&["--retry-token", "7"]).is_err());
        assert!(retry(&["--pane", "2", "--retry-token", "0"]).is_err());
    }

    #[test]
    fn disconnect_requires_a_pane_and_a_positive_connection_generation() {
        let disconnect = |args: &[&str]| {
            parse(
                "disconnect-ssh-shell",
                args.iter().map(|s| s.to_string()),
                None,
                None,
            )
            .map(|invocation| invocation.request)
        };
        let request = disconnect(&["--pane", "2", "--connection-generation", "7"]).unwrap();
        assert_eq!(
            serde_json::to_value(request).unwrap(),
            serde_json::json!({"verb":"disconnect-ssh-shell","pane":2,"connection_generation":7})
        );
        assert!(disconnect(&["--pane", "2"]).is_err());
        assert!(disconnect(&["--connection-generation", "7"]).is_err());
        assert!(disconnect(&["--pane", "2", "--connection-generation", "0"]).is_err());
    }

    #[test]
    fn parses_health_snapshots_with_optional_generation_processes_and_destination() {
        let invoke = |args: &[&str]| {
            parse(
                "ssh-health-snapshot",
                args.iter().map(|arg| arg.to_string()),
                None,
                None,
            )
            .map(|invocation| invocation.request)
        };
        assert!(matches!(
            invoke(&["--pane", "7"]).unwrap(),
            Request::SshHealthSnapshot {
                pane: 7,
                connection_generation: None,
                processes: false,
                process_io: false,
                output_file: None
            }
        ));
        assert!(
            matches!(invoke(&["--pane", "7", "--connection-generation", "2", "--processes", "--output-file", "health.json"]).unwrap(),
            Request::SshHealthSnapshot { pane: 7, connection_generation: Some(generation), processes: true, process_io: false, output_file: Some(path) }
                if generation.get() == 2 && path.is_absolute())
        );
        let storage = invoke(&["--pane", "7", "--process-io"]).unwrap();
        assert!(matches!(
            storage,
            Request::SshHealthSnapshot {
                process_io: true,
                ..
            }
        ));
        assert_eq!(serde_json::to_value(storage).unwrap()["process_io"], true);
        for args in [
            &[][..],
            &["--pane", "0"],
            &["--pane", "7", "--pane", "9"],
            &["--pane", "7", "--connection-generation", "0"],
            &["--pane", "7", "--processes", "--processes"],
            &["--pane", "7", "--process-io", "--process-io"],
            &["--pane", "7", "--overwrite"],
        ] {
            assert!(invoke(args).is_err(), "{args:?}");
        }
    }

    #[test]
    fn parses_rustmush_tui_snapshot_requests() {
        let invoke = |args: &[&str]| {
            parse(
                "rustmush-tui-snapshot",
                args.iter().map(|arg| arg.to_string()),
                None,
                None,
            )
        };
        assert!(matches!(
            invoke(&["--pane", "7"]).unwrap().request,
            Request::RustmushTuiSnapshot {
                pane: 7,
                connection_generation: None,
            }
        ));
        assert!(matches!(
            invoke(&["--pane", "7", "--connection-generation", "42"]).unwrap().request,
            Request::RustmushTuiSnapshot {
                pane: 7,
                connection_generation: Some(generation),
            } if generation.get() == 42
        ));
        for args in [
            &[][..],
            &["--pane", "0"],
            &["--pane", "7", "--connection-generation", "0"],
            &["--pane", "7", "--processes"],
        ] {
            assert!(invoke(args).is_err(), "{args:?}");
        }
    }

    #[test]
    fn parses_group_health_snapshots_for_one_window_and_tab() {
        let invoke = |args: &[&str]| {
            parse(
                "ssh-group-health-snapshot",
                args.iter().map(|arg| arg.to_string()),
                None,
                None,
            )
            .map(|invocation| invocation.request)
        };
        let default = invoke(&["--window", "1", "--tab", "3"]).unwrap();
        assert_eq!(
            serde_json::to_value(default).unwrap(),
            serde_json::json!({
                "verb": "ssh-group-health-snapshot",
                "window_id": 1,
                "tab_id": 3,
                "timeout_seconds": 30
            })
        );
        assert!(matches!(
            invoke(&["--window", "1", "--tab", "3", "--timeout", "5", "--output-file", "health.json"]).unwrap(),
            Request::SshGroupHealthSnapshot { timeout_seconds: 5, output_file: Some(path), .. }
                if path.is_absolute()
        ));
        for args in [
            &["--window", "1"][..],
            &["--tab", "3"],
            &["--window", "0", "--tab", "3"],
            &["--window", "1", "--tab", "0"],
            &["--window", "1", "--tab", "3", "--pane", "4"],
            &["--window", "1", "--tab", "3", "--timeout", "0"],
            &["--window", "1", "--tab", "3", "--timeout", "301"],
            &[
                "--window",
                "1",
                "--tab",
                "3",
                "--timeout",
                "5",
                "--timeout",
                "6",
            ],
        ] {
            assert!(invoke(args).is_err(), "{args:?}");
        }
    }

    #[test]
    fn parses_health_history_with_an_optional_generation_and_destination() {
        let invoke = |args: &[&str]| {
            parse(
                "ssh-health-history",
                args.iter().map(|arg| arg.to_string()),
                None,
                None,
            )
            .map(|invocation| invocation.request)
        };
        assert_eq!(
            serde_json::to_value(invoke(&["--pane", "7"]).unwrap()).unwrap(),
            serde_json::json!({"verb":"ssh-health-history","pane":7})
        );
        assert!(matches!(
            invoke(&["--pane", "7", "--connection-generation", "2", "--output-file", "history.json"]).unwrap(),
            Request::SshHealthHistory { pane: 7, connection_generation: Some(generation), output_file: Some(path) }
                if generation.get() == 2 && path.is_absolute()
        ));
        for args in [
            &[][..],
            &["--pane", "0"],
            &["--pane", "7", "--pane", "8"],
            &["--pane", "7", "--connection-generation", "0"],
            &["--pane", "7", "--output-file", "--processes"],
            &["--pane", "7", "--processes"],
            &["--pane", "7", "--overwrite"],
        ] {
            assert!(invoke(args).is_err(), "{args:?}");
        }
    }

    #[test]
    fn parses_timed_health_recording_and_rejects_invalid_intervals() {
        let invoke = |args: &[&str]| {
            parse(
                "ssh-health-record",
                args.iter().map(|a| a.to_string()),
                None,
                None,
            )
            .map(|invocation| invocation.request)
        };
        let request = invoke(&["--pane", "7", "--seconds", "115"]).unwrap();
        assert_eq!(
            serde_json::to_value(request).unwrap(),
            serde_json::json!({"verb":"ssh-health-record","pane":7,"seconds":115})
        );
        assert!(matches!(
            invoke(&["--pane", "7", "--seconds", "5", "--connection-generation", "2", "--output-file", "history.json"]).unwrap(),
            Request::SshHealthRecord { pane: 7, seconds: 5, connection_generation: Some(generation), output_file: Some(path), oom_evidence_file: None }
                if generation.get() == 2 && path.is_absolute()
        ));
        assert!(matches!(
            invoke(&["--pane", "7", "--seconds", "5", "--oom-evidence-file", "incident.w11oom"]).unwrap(),
            Request::SshHealthRecord { oom_evidence_file: Some(path), output_file: None, .. }
                if path.is_absolute() && path.ends_with("incident.w11oom")
        ));
        for args in [
            &["--pane", "7"][..],
            &["--seconds", "5"],
            &["--pane", "7", "--seconds", "0"],
            &["--pane", "7", "--seconds", "6"],
            &["--pane", "7", "--seconds", "120"],
            &["--pane", "7", "--seconds", "5", "--seconds", "10"],
            &[
                "--pane",
                "7",
                "--seconds",
                "5",
                "--connection-generation",
                "0",
            ],
            &["--pane", "7", "--seconds", "5", "--processes"],
            &["--pane", "7", "--seconds", "5", "--oom-evidence-file"],
            &[
                "--pane",
                "7",
                "--seconds",
                "5",
                "--oom-evidence-file",
                "--output-file",
            ],
            &[
                "--pane",
                "7",
                "--seconds",
                "5",
                "--oom-evidence-file",
                "one",
                "--oom-evidence-file",
                "two",
            ],
        ] {
            assert!(invoke(args).is_err(), "{args:?}");
        }
    }

    #[test]
    fn process_recordings_require_a_reviewed_connection_and_process() {
        let invoke = |verb, args: &[&str]| {
            parse(verb, args.iter().map(|arg| arg.to_string()), None, None)
                .map(|invocation| invocation.request)
        };
        let args = [
            "--pane",
            "7",
            "--seconds",
            "5",
            "--connection-generation",
            "4",
            "--process-pid",
            "42",
            "--process-start-ticks",
            "9000",
        ];
        for verb in [
            "ssh-descriptor-record",
            "ssh-process-storage-record",
            "ssh-process-memory-record",
        ] {
            assert_eq!(
                serde_json::to_value(invoke(verb, &args).unwrap()).unwrap(),
                serde_json::json!({
                    "verb":verb,"pane":7,"seconds":5,
                    "connection_generation":4,"process_pid":42,"process_start_ticks":9000
                })
            );
            assert!(invoke(verb, &args[..8]).is_err());
            for index in [1, 3, 5, 7] {
                let mut invalid = args;
                invalid[index] = "0";
                assert!(invoke(verb, &invalid).is_err(), "{invalid:?}");
            }
        }
    }

    #[test]
    fn process_threads_require_the_reviewed_connection_and_process() {
        const VERB: &str = "ssh-process-threads";
        let invoke = |args: &[&str]| {
            parse(VERB, args.iter().map(|arg| arg.to_string()), None, None)
                .map(|invocation| invocation.request)
        };
        let args = [
            "--pane",
            "7",
            "--connection-generation",
            "4",
            "--process-pid",
            "42",
            "--process-start-ticks",
            "9",
        ];
        let expected = serde_json::json!({
            "verb": VERB, "pane": 7, "connection_generation": 4,
            "process_pid": 42, "process_start_ticks": 9
        });
        assert_eq!(
            serde_json::to_value(invoke(&args).unwrap()).unwrap(),
            expected
        );
        let from_wire: Request = serde_json::from_value(expected.clone()).unwrap();
        assert_eq!(serde_json::to_value(from_wire).unwrap(), expected);
        for index in [0, 2, 4, 6] {
            let mut missing = args.to_vec();
            missing.drain(index..index + 2);
            assert!(invoke(&missing).is_err());
            let mut invalid = args;
            invalid[index + 1] = if index == 6 { "-1" } else { "0" };
            assert!(invoke(&invalid).is_err());
            assert!(invoke(&[&args[..], &args[index..index + 2]].concat()).is_err());
        }
        for flag in ["--output-file", "--seconds", "--attach-tid"] {
            assert!(invoke(&[&args[..], &[flag, "1"]].concat()).is_err());
        }
    }

    #[test]
    fn process_memory_snapshot_requires_a_pane_connection_and_process_identity() {
        const VERB: &str = "ssh-process-memory-snapshot";
        let invoke = |args: &[&str]| {
            parse(VERB, args.iter().map(|arg| arg.to_string()), None, None)
                .map(|invocation| invocation.request)
        };
        let args = [
            "--pane",
            "7",
            "--connection-generation",
            "4",
            "--process-pid",
            "42",
            "--process-start-ticks",
            "9",
        ];
        let expected = serde_json::json!({
            "verb": VERB, "pane": 7, "connection_generation": 4,
            "process_pid": 42, "process_start_ticks": 9
        });
        assert_eq!(
            serde_json::to_value(invoke(&args).unwrap()).unwrap(),
            expected
        );
        let from_wire: Request = serde_json::from_value(expected.clone()).unwrap();
        assert_eq!(serde_json::to_value(from_wire).unwrap(), expected);

        for index in [1, 3, 5] {
            let mut invalid = args;
            invalid[index] = "0";
            assert!(invoke(&invalid).is_err());
        }
        assert!(invoke(&args[..6]).is_err());
        for extra in [
            &["--seconds", "5"][..],
            &["--connection-generation", "4"],
            &["--process-pid", "42"],
            &["--output-file"],
            &["--overwrite"],
        ] {
            assert!(invoke(&[&args[..], extra].concat()).is_err(), "{extra:?}");
        }
        assert!(matches!(
            invoke(&[&args[..], &["--output-file", "memory report.json"]].concat()).unwrap(),
            Request::SshProcessMemorySnapshot { output_file: Some(path), .. } if path.is_absolute()
        ));
    }

    #[test]
    fn triage_collection_requires_the_reviewed_generation_and_a_report_path() {
        let invoke = |verb: &str, args: &[&str]| {
            parse(verb, args.iter().map(|arg| arg.to_string()), None, Some(7))
                .map(|invocation| invocation.request)
        };
        assert!(matches!(
            invoke("preview-linux-triage", &[]).unwrap(),
            Request::LinuxTriage {
                pane: 7,
                stream_kib: None,
                connection_generation: None,
                output_file: None
            }
        ));
        let legacy = invoke("preview-linux-triage", &[]).unwrap();
        assert!(
            serde_json::to_value(legacy)
                .unwrap()
                .get("stream_kib")
                .is_none()
        );
        assert!(matches!(
            invoke("preview-linux-triage", &["--stream-kib", "16"]).unwrap(),
            Request::LinuxTriage {
                stream_kib: None,
                ..
            }
        ));
        for kib in ["64", "256"] {
            assert!(matches!(
                invoke("preview-linux-triage", &["--stream-kib", kib]).unwrap(),
                Request::LinuxTriage { stream_kib: Some(size), .. } if size.to_string() == kib));
        }
        for invalid in ["0", "17", "128", "16384", "-1", "large"] {
            assert!(invoke("preview-linux-triage", &["--stream-kib", invalid]).is_err());
        }
        assert!(
            invoke(
                "preview-linux-triage",
                &["--stream-kib", "16", "--stream-kib", "64"]
            )
            .is_err()
        );
        assert!(invoke("ssh-health-snapshot", &["--stream-kib", "64"]).is_err());
        assert!(invoke("linux-triage", &["--output-file", "triage.json"]).is_err());
        assert!(invoke("linux-triage", &["--connection-generation", "2"]).is_err());
        assert!(matches!(
            invoke("linux-triage", &["--connection-generation", "2", "--output-file", "triage.json"]).unwrap(),
            Request::LinuxTriage { pane: 7, stream_kib: None, connection_generation: Some(generation), output_file: Some(path) }
                if generation.get() == 2 && path.is_absolute()
        ));
        assert!(matches!(
            invoke(
                "linux-triage",
                &[
                    "--connection-generation",
                    "2",
                    "--stream-kib",
                    "256",
                    "--output-file",
                    "triage.json"
                ]
            )
            .unwrap(),
            Request::LinuxTriage {
                stream_kib: Some(256),
                ..
            }
        ));
    }
    #[test]
    fn timed_recording_is_opt_in_and_old_record_requests_round_trip() {
        let record =
            |args: &[&str]| parse("record", args.iter().map(|s| s.to_string()), None, Some(7));
        let timed = record(&["--timed", "my capture.vt"]).unwrap().request;
        assert!(
            matches!(timed, Request::Record { pane: 7, timed: true, path: Some(path) } if path.is_absolute())
        );
        assert!(record(&["--timed", "--stop"]).is_err());
        assert!(record(&["--timed"]).is_err());
        let stop = serde_json::json!({"verb":"record","pane":7,"path":null});
        let decoded: Request = serde_json::from_value(stop.clone()).unwrap();
        assert!(matches!(decoded, Request::Record { timed: false, .. }));
        assert_eq!(serde_json::to_value(decoded).unwrap(), stop);
        assert_eq!(
            serde_json::to_value(record(&["--stop"]).unwrap().request).unwrap(),
            stop
        );
    }

    #[test]
    fn rejects_cross_command_flags_and_missing_values() {
        let p = |v, a: &[&str]| {
            parse(v, a.iter().map(|s| s.to_string()), None, None)
                .map(|invocation| (invocation.pid, invocation.request))
        };
        assert!(matches!(
            p("wait-for-text", &["--pane", "1", "--regex", "fps: [0-9]+"])
                .unwrap()
                .1,
            Request::WaitForText { regex: true, .. }
        ));
        assert!(p("events", &["--pane", "1", "--regex"]).is_err());
        assert!(p("resize", &["--pane", "1", "--cols", "120"]).is_err());
        assert!(p("record", &["--pane", "1", "--stop", "file.vt"]).is_err());
        assert!(p("open", &["--profile", "play", "--pane", "1"]).is_err());
        assert!(
            matches!(p("save-text", &["--pane", "2", "shell log.txt"]).unwrap().1,
            Request::SaveText { pane: 2, path, overwrite: false, view: None, connection_generation: None } if path.is_absolute())
        );
        assert!(matches!(
            p("save-text", &["--overwrite", "--pane", "2", "log.txt"])
                .unwrap()
                .1,
            Request::SaveText {
                overwrite: true,
                ..
            }
        ));
        assert!(p("save-text", &["--pane", "2"]).is_err());
        for (flag, view) in [
            ("--screen", TextView::Screen),
            ("--viewport", TextView::Viewport),
        ] {
            let (_, request) = p(
                "save-text",
                &[
                    "--pane",
                    "2",
                    flag,
                    "view.txt",
                    "--connection-generation",
                    "7",
                ],
            )
            .unwrap();
            assert!(
                matches!(request, Request::SaveText {view: Some(v), connection_generation: Some(g), ..} if v == view && g.get() == 7)
            );
            assert!(p("save-text", &["--pane", "2", flag, "--screen", "x"]).is_err());
            assert!(p("record", &["--pane", "2", flag, "x"]).is_err());
        }
        assert!(
            p(
                "save-text",
                &["--pane", "2", "x", "--connection-generation", "0"]
            )
            .is_err()
        );
        assert!(p("record", &["--pane", "2", "--overwrite", "log.txt"]).is_err());
        assert!(matches!(
            p("restart", &["--pane", "2", "--exit-token", "13"])
                .unwrap()
                .1,
            Request::Restart {
                pane: 2,
                exit_token: 13
            }
        ));
        assert!(p("restart", &["--pane", "2"]).is_err());
        assert!(p("restart", &["--exit-token", "2"]).is_err());
        assert!(p("events", &["--pane", "2", "--exit-token", "1"]).is_err());
        let stop = p(
            "stop-ssh-attempt",
            &["--pane", "2", "--attempt-token", "13"],
        )
        .unwrap()
        .1;
        assert_eq!(
            serde_json::to_value(stop).unwrap(),
            serde_json::json!({"verb":"stop-ssh-attempt","pane":2,"attempt_token":13})
        );
        assert!(p("stop-ssh-attempt", &["--pane", "2"]).is_err());
        assert!(p("stop-ssh-attempt", &["--attempt-token", "13"]).is_err());
        assert!(p("stop-ssh-attempt", &["--pane", "2", "--attempt-token", "0"]).is_err());
        assert!(
            p(
                "stop-ssh-attempt",
                &[
                    "--pane",
                    "2",
                    "--attempt-token",
                    "1",
                    "--attempt-token",
                    "2"
                ]
            )
            .is_err()
        );
    }
}
