//! Compare only consecutive successful inspections. Keep formatted changes
//! locally, without retaining another complete systemctl or Docker response.
use super::{inspection::Details, *};
use chrono::{DateTime, Local};
use w11term::{
    diagnostic_text::{approval_text_preview, signed_delta},
    ssh::health::MainExit,
};

#[derive(Default)]
pub(super) struct History {
    sampled: Option<DateTime<Local>>,
    comparison: Option<Comparison>,
}

enum Comparison {
    ChangedUnit,
    SameTarget {
        before: DateTime<Local>,
        rows: Vec<String>,
    },
}

impl History {
    pub(super) fn record(&mut self, previous: Option<&Details>, current: &Details) {
        let before = self.sampled.replace(Local::now());
        self.comparison = match (before, previous, current) {
            (Some(before), Some(Details::Service(old)), Details::Service(new)) => {
                if old.unit == new.unit {
                    Some(Comparison::SameTarget {
                        before,
                        rows: service_rows(old, new),
                    })
                } else {
                    // The requested alias can stay the same across a unit replacement.
                    Some(Comparison::ChangedUnit)
                }
            }
            (Some(before), Some(Details::Container(old)), Details::Container(new)) => {
                // ContainerDetails is parsed against this inspection's immutable full ID.
                Some(Comparison::SameTarget {
                    before,
                    rows: docker_rows(old, new),
                })
            }
            _ => None,
        };
    }

    pub(super) fn view(&self) -> Option<KeyedView> {
        let (before, rows) = match self.comparison.as_ref()? {
            Comparison::ChangedUnit => {
                return Some(KeyedView::new(
                    "changed-unit",
                    caption("Canonical service changed · Comparison reset"),
                ));
            }
            Comparison::SameTarget { before, rows } => (before, rows),
        };
        if rows.is_empty() {
            return Some(KeyedView::new(
                "unchanged",
                caption("No changes in tracked fields"),
            ));
        }
        let stamp = "%Y-%m-%d %H:%M:%S %:z";
        let text = format!(
            "Before · {}\nAfter · {}\n\n{}",
            before.format(stamp),
            self.sampled?.format(stamp),
            rows.join("\n")
        );
        Some(KeyedView::new(
            "inspection-changes",
            View::component::<ChangeList>((rows.len(), text)),
        ))
    }
}

#[derive(Default)]
struct ChangeList {
    expanded: bool,
}

impl Component for ChangeList {
    type Input = (usize, String);
    type Message = bool;

    fn create(_: &Self::Input, _: &ComponentContext<Self>) -> Self {
        Self::default()
    }

    fn update(&mut self, expanded: bool, _: &ComponentContext<Self>) {
        self.expanded = expanded;
    }

    fn view(&self, (count, text): &Self::Input, ctx: &mut ViewContext<Self>) -> View {
        const NAME: &str = "Changes since last inspection";
        let content = if self.expanded {
            View::from(caption(text).is_text_selection_enabled(true))
        } else {
            View::empty()
        };
        Expander::new()
            .automation_name(NAME)
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .is_expanded(self.expanded)
            .on_is_expanded_changed(ctx.callback(std::convert::identity))
            .slots([
                SlotView::new(ExpanderSlot::Header, caption(&format!("{NAME} · {count}"))),
                SlotView::new(ExpanderSlot::Content, content),
            ])
    }
}

#[derive(Default)]
struct Rows(Vec<String>);

impl Rows {
    fn field(&mut self, name: &str, before: Option<String>, after: Option<String>) {
        if before != after {
            let display = |v: Option<String>| {
                v.map_or_else(|| "Unavailable".into(), |s| approval_text_preview(&s, 96))
            };
            self.0
                .push(format!("{name} · {} → {}", display(before), display(after)));
        }
    }

    fn numbers(
        &mut self,
        name: &str,
        before: Option<u64>,
        after: Option<u64>,
        format: fn(u64) -> String,
    ) {
        match (before, after) {
            (Some(a), Some(b)) if a != b => self.0.push(format!(
                "{name} · {} → {} ({})",
                format(a),
                format(b),
                signed_delta(a, b, format)
            )),
            _ => self.field(name, before.map(format), after.map(format)),
        }
    }

    fn restarts(&mut self, before: Option<u64>, after: Option<u64>) {
        if let (Some(a), Some(b)) = (before, after)
            && b < a
        {
            self.0
                .push(format!("Restarts · {a} → {b} (counter decreased)"));
        } else {
            self.numbers("Restarts", before, after, |n| n.to_string());
        }
    }
}

fn service_rows(a: &ServiceDetails, b: &ServiceDetails) -> Vec<String> {
    let mut rows = Rows::default();
    for (label, before, after) in [
        ("State", &a.active, &b.active),
        ("Substate", &a.sub, &b.sub),
        ("Last result", &a.result, &b.result),
        ("Load state", &a.load, &b.load),
        ("Unit file state", &a.unit_state, &b.unit_state),
        ("Restart policy", &a.restart_policy, &b.restart_policy),
    ] {
        rows.field(label, before.clone(), after.clone());
    }
    let exit = |e: &MainExit| match e {
        MainExit::Exited(code) => format!("exit {code}"),
        MainExit::Killed(signal) => format!("signal {signal}"),
        MainExit::Dumped(signal) => format!("core dump, signal {signal}"),
    };
    rows.field(
        "Main process exit",
        a.main_exit.as_ref().map(exit),
        b.main_exit.as_ref().map(exit),
    );
    rows.field(
        "Main PID",
        a.main_pid.map(|p| p.to_string()),
        b.main_pid.map(|p| p.to_string()),
    );
    rows.restarts(a.restarts, b.restarts);
    rows.field(
        "Last started",
        a.started.map(inspection::local_time),
        b.started.map(inspection::local_time),
    );
    rows.field(
        "Last exited",
        a.finished.map(inspection::local_time),
        b.finished.map(inspection::local_time),
    );
    for (name, before, after) in [
        ("Memory", a.memory, b.memory),
        ("Peak memory", a.memory_peak, b.memory_peak),
        ("Memory high", a.memory_high, b.memory_high),
        ("Memory limit", a.memory_max, b.memory_max),
        (
            "Effective memory high",
            a.effective_memory_high,
            b.effective_memory_high,
        ),
        (
            "Effective memory limit",
            a.effective_memory_max,
            b.effective_memory_max,
        ),
        ("Swap", a.swap, b.swap),
        ("Peak swap", a.swap_peak, b.swap_peak),
        ("Swap limit", a.swap_max, b.swap_max),
    ] {
        rows.numbers(name, before, after, bytes);
    }
    for (name, before, after) in [
        ("Tasks", a.tasks, b.tasks),
        ("Task limit", a.tasks_max, b.tasks_max),
        (
            "Effective task limit",
            a.effective_tasks_max,
            b.effective_tasks_max,
        ),
    ] {
        rows.numbers(name, before, after, |n| n.to_string());
    }
    rows.0
}

fn docker_rows(a: &ContainerDetails, b: &ContainerDetails) -> Vec<String> {
    let mut rows = Rows::default();
    rows.field("State", Some(a.status.clone()), Some(b.status.clone()));
    rows.field("Health", a.health.clone(), b.health.clone());
    rows.field(
        "Exit code",
        a.exit_code.map(|v| v.to_string()),
        b.exit_code.map(|v| v.to_string()),
    );
    rows.field(
        "OOM killed",
        a.oom_killed.map(|v| v.to_string()),
        b.oom_killed.map(|v| v.to_string()),
    );
    rows.restarts(a.restarts, b.restarts);
    for (label, before, after) in [
        ("Last started", &a.started, &b.started),
        ("Last exited", &a.finished, &b.finished),
    ] {
        rows.field(
            label,
            before.as_deref().and_then(container_details::local_time),
            after.as_deref().and_then(container_details::local_time),
        );
    }
    let policy = |d: &ContainerDetails| {
        d.restart_policy()
            .map(|p| p.to_string())
            .or_else(|| d.restart_policy_name().map(str::to_owned))
    };
    rows.field("Restart policy", policy(a), policy(b));
    let cpus = |d: &ContainerDetails| {
        d.cpu_limit()
            .map(|v| format!("{v} cores"))
            .or_else(|| d.reports_cpu_limit().then(|| "Not set".into()))
    };
    rows.field("CPU limit", cpus(a), cpus(b));
    if a.memory == Some(0) || b.memory == Some(0) {
        let limit = |n| if n == 0 { "Not set".into() } else { bytes(n) };
        rows.field("Memory limit", a.memory.map(limit), b.memory.map(limit));
    } else {
        rows.numbers("Memory limit", a.memory, b.memory, bytes);
    }
    rows.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn container(memory: Option<u64>, restarts: u64) -> Details {
        Details::Container(
            serde_json::from_value(json!({
                "id": "a".repeat(64), "name": "/web", "status": "running", "mounts": [],
                "networks": [], "memory": memory, "restarts": restarts,
            }))
            .unwrap(),
        )
    }

    #[test]
    fn compares_only_the_previous_success_and_never_counts_unset_as_zero() {
        let mut history = History::default();
        let first = container(None, 10);
        let second = container(Some(0), 0);
        let third = container(Some(4096), 3);
        history.record(None, &first);
        assert!(history.comparison.is_none());
        history.record(Some(&first), &second);
        let Some(Comparison::SameTarget { rows, .. }) = &history.comparison else {
            panic!()
        };
        assert_eq!(
            rows,
            &[
                "Restarts · 10 → 0 (counter decreased)",
                "Memory limit · Unavailable → Not set"
            ]
        );
        history.record(Some(&second), &third);
        let Some(Comparison::SameTarget { rows, .. }) = &history.comparison else {
            panic!()
        };
        assert_eq!(
            rows,
            &["Restarts · 0 → 3 (+3)", "Memory limit · Not set → 4.0 KiB"]
        );
        history.record(Some(&third), &third);
        assert!(
            matches!(history.comparison, Some(Comparison::SameTarget { rows, .. }) if rows.is_empty())
        );
    }

    #[test]
    fn deltas_survive_rounding_and_missing_values_have_no_delta() {
        let mut rows = Rows::default();
        rows.numbers("Memory", Some(1 << 20), Some((1 << 20) - 1), bytes);
        rows.numbers("Limit", Some(0), None, bytes);
        rows.numbers("Tasks", Some(u64::MAX), Some(0), |v| v.to_string());
        assert_eq!(
            rows.0,
            [
                "Memory · 1.0 MiB → 1024.0 KiB (−1 B)",
                "Limit · 0 B → Unavailable",
                "Tasks · 18446744073709551615 → 0 (−18446744073709551615)",
            ]
        );
    }

    #[test]
    fn one_remote_value_cannot_add_another_line_to_the_local_comparison() {
        let mut rows = Rows::default();
        rows.field(
            "State",
            Some("active".into()),
            Some("running\nReset · fake".into()),
        );
        assert_eq!(rows.0[0].lines().count(), 1);
    }
}
