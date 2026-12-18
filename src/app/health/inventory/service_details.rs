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
        let shell = app
            .shared_ssh_origin()
            .filter(|_| enabled)
            .map_or_else(View::empty, |origin| {
                process_tools::shell_menu(visit, origin, Some(path), ctx)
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

    let mut usage = Vec::new();
    if let Some(memory) = details.memory {
        usage.push(format!("Memory · {}", bytes(memory)));
    }
    if let Some(nanos) = details.cpu_nanos {
        usage.push(format!(
            "CPU time · {:.3} s",
            Duration::from_nanos(nanos).as_secs_f64()
        ));
    }
    if let Some(tasks) = details.tasks {
        usage.push(format!("Tasks · {tasks}"));
    }
    let configuration = [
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
