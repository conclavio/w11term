use super::{inspection, *};
use w11term::ssh::health::MainExit;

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
