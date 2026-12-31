mod resources;
mod startup;

use super::{inspection, *};
use w11term::ssh::health::MainExit;

pub(super) fn working_directory(
    app: &TerminalApp,
    visit: &Arc<()>,
    value: &str,
    path: Option<&str>,
    enabled: bool,
    ctx: &ViewContext<TerminalApp>,
) -> KeyedView {
    let open = path.map_or_else(View::empty, |path| {
        let owner = visit.clone();
        let expected = path.to_owned();
        let folder = process_tools::button(
            "Open configured working directory in Files",
            "\u{e838}",
            enabled,
            ctx.callback(move |_| {
                message(Action::OpenServiceDirectory(
                    owner.clone(),
                    expected.clone(),
                    None,
                ))
            }),
        );
        let shell =
            app.shared_ssh_origin()
                .filter(|_| enabled)
                .map_or_else(View::empty, |origin| {
                    process_tools::shell_menu(
                        visit,
                        origin,
                        process_tools::ShellDirectory::Service(path.into()),
                        ctx,
                    )
                });
        StackPanel::new()
            .grid_column(1)
            .orientation(Orientation::Horizontal)
            .children((folder, shell))
    });
    let location = app
        .health
        .process_grid(visit, process_tools::Row::ServiceDirectory, ctx)
        .columns([GridLength::STAR, GridLength::Auto])
        .column_spacing(4.)
        .children((
            StackPanel::new().spacing(1.).children((
                caption("Configured working directory"),
                TextBlock::new()
                    .text(w11term::diagnostic_text::approval_text(value))
                    .text_wrapping(TextWrapping::Wrap)
                    .is_text_selection_enabled(true),
            )),
            open,
        ));
    KeyedView::new("configured-directory", location)
}

pub(super) fn drop_in_menu(
    visit: Arc<()>,
    choices: Vec<(String, Option<String>)>,
    sender: LocalSender<Message>,
) -> View {
    View::component::<DropInMenu>(DropInMenuInput {
        visit,
        choices,
        sender,
    })
}

struct DropInMenu;

#[derive(Clone)]
struct DropInMenuInput {
    visit: Arc<()>,
    choices: Vec<(String, Option<String>)>,
    sender: LocalSender<Message>,
}

impl PartialEq for DropInMenuInput {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.visit, &other.visit) && self.choices == other.choices
    }
}

impl Component for DropInMenu {
    type Input = DropInMenuInput;
    type Message = ();

    fn create(_: &Self::Input, _: &ComponentContext<Self>) -> Self {
        Self
    }

    fn view(&self, input: &Self::Input, _: &mut ViewContext<Self>) -> View {
        let items = input
            .choices
            .iter()
            .enumerate()
            .map(|(index, (label, path))| {
                if path.is_some() {
                    MenuItem::item(index, label)
                } else {
                    MenuItem::disabled(index, label)
                }
            });
        let choices = input.choices.clone();
        let visit = input.visit.clone();
        Button::new()
            .style(ButtonStyle::Subtle)
            .horizontal_alignment(HorizontalAlignment::Left)
            .content("Drop-ins")
            .menu(Menu::new(
                items,
                input.sender.callback(move |label: String| {
                    choices
                        .iter()
                        .find_map(
                            |(name, path)| {
                                if name == &label { path.as_ref() } else { None }
                            },
                        )
                        .map_or(Message::ControlIdle, |path| {
                            message(Action::OpenUnitFile(visit.clone(), path.clone()))
                        })
                }),
            ))
    }
}

// Result applies to the whole unit. There may be no main process, or a
// different process in the unit may have triggered the result.
fn result_hint(result: Option<&str>) -> Option<&'static str> {
    Some(match result? {
        "start-limit-hit" => {
            "Too many starts. Check earlier journal entries for the cause, then StartLimitBurst and StartLimitIntervalSec."
        }
        "oom-kill" => {
            "The OOM killer terminated a service process. Check the kernel journal and compare peak memory with the effective limit."
        }
        "watchdog" => {
            "Check WatchdogSec and the last application messages before the watchdog deadline."
        }
        "timeout" => {
            "A service operation timed out. Check the journal for the affected step and its timeout."
        }
        "protocol" => {
            "The service did not follow its configured protocol. Check the service Type and how the program signals readiness."
        }
        "resources" => {
            "A system operation failed. Check the journal for the specific error and the resource involved."
        }
        "exec-condition" => {
            "Startup was skipped. Check the ExecCondition command and its exit status."
        }
        "signal" => {
            "A signal terminated a service process. Check the journal for the signal and affected process."
        }
        "core-dump" => {
            "A service process dumped core. Check the journal for the executable and crash time."
        }
        _ => return None,
    })
}

pub(super) fn fields(details: &ServiceDetails) -> Vec<KeyedView> {
    let mut runtime = Vec::new();
    for (label, value) in [
        ("Load state", details.load.as_deref()),
        ("State", details.active.as_deref()),
        ("Substate", details.sub.as_deref()),
        ("Last result", details.result.as_deref()),
    ] {
        if let Some(value) = value {
            runtime.push(format!("{label} · {value}"));
        }
    }
    if let Some(hint) = result_hint(details.result.as_deref()) {
        runtime.push(hint.to_owned());
    }
    // The service supplies this message. Keep its text visually separate
    // from systemd's result and from the main process exit status.
    if let Some(status) = &details.status_text {
        let preview = w11term::diagnostic_text::approval_text_preview(status, 240);
        runtime.push(format!("Service message · {preview}"));
    }
    if let Some(errno) = details.status_errno {
        runtime.push(format!("Service-reported errno · {errno}"));
    }
    if let Some(pid) = details.main_pid {
        runtime.push(format!("Main PID · {pid}"));
    }
    if let Some(exit) = &details.main_exit {
        runtime.push(match exit {
            MainExit::Exited(code) => format!("Main process exit code · {code}"),
            MainExit::Killed(signal) => format!("Main process killed by signal · {signal}"),
            MainExit::Dumped(signal) => format!("Main process dumped core on signal · {signal}"),
        });
        if let Some(hint) = startup::hint(details.result.as_deref(), exit) {
            runtime.push(hint);
        }
    }
    if let Some(restarts) = details.restarts {
        runtime.push(format!("Automatic restarts · {restarts}"));
    }
    for (label, instant) in [
        ("Last started", details.started),
        ("Last exited", details.finished),
    ] {
        if let Some(instant) = instant {
            runtime.push(format!("{label} · {}", inspection::local_time(instant)));
        }
    }

    let usage = resources::lines(details);
    let configuration = [
        (
            "Unit files changed on disk",
            (details.needs_daemon_reload == Some(true)).then_some(
                "Review the changes before running systemctl daemon-reload. The loaded settings may differ.",
            ),
        ),
        ("Type", details.service_type.as_deref()),
        ("Service user", details.user.as_deref()),
        ("Service group", details.group.as_deref()),
        (
            "DynamicUser",
            (details.dynamic_user == Some(true)).then_some("yes"),
        ),
        ("Restart policy", details.restart_policy.as_deref()),
        ("Unit file state", details.unit_state.as_deref()),
        ("Unit file", details.unit_file.as_deref()),
        ("Control group", details.control_group.as_deref()),
    ]
    .into_iter()
    .filter_map(|(label, value)| value.map(|value| format!("{label} · {value}")))
    .collect();
    vec![
        inspection::group(
            "systemd",
            "Runtime",
            runtime,
            "No runtime information reported",
        ),
        inspection::group("systemd", "Resources", usage, "No resource usage reported"),
        inspection::group(
            "systemd",
            "Configuration",
            configuration,
            "No configuration reported",
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::result_hint;

    #[test]
    fn service_result_points_to_the_next_check_without_a_main_exit() {
        for (result, check) in [
            ("oom-kill", "kernel journal"),
            ("start-limit-hit", "earlier journal entries"),
            ("watchdog", "WatchdogSec"),
            ("timeout", "affected step"),
            ("protocol", "Type"),
            ("resources", "specific error"),
            ("exec-condition", "skipped"),
            ("signal", "affected process"),
            ("core-dump", "executable"),
        ] {
            assert!(
                result_hint(Some(result)).unwrap().contains(check),
                "{result}"
            );
        }
    }

    #[test]
    fn no_extra_hint_for_success_exit_codes_or_unknown_results() {
        for result in [
            None,
            Some("success"),
            Some("exit-code"),
            Some("other"),
            Some("oom-kill-extra"),
        ] {
            assert_eq!(result_hint(result), None);
        }
    }
}
