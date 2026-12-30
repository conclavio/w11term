//! Keep the tracked fields of the current and optional pinned inspection in
//! memory. Never retain a second complete systemctl or Docker response.
use super::{inspection::Details, *};
use chrono::{DateTime, Local};
use w11term::{
    diagnostic_text::{approval_text_preview, signed_delta},
    ssh::health::MainExit,
};

const LAST: &str = "Changes since last inspection";
const PINNED: &str = "Changes since pinned inspection";
const STAMP: &str = "%Y-%m-%d %H:%M:%S %:z";

#[derive(Default)]
pub(super) struct History {
    ticket: Arc<()>,
    current: Option<Arc<Reading>>,
    comparison: Option<Comparison>,
    baseline: Option<Baseline>,
}

struct Baseline {
    reading: Arc<Reading>,
    compared: Option<Comparison>,
}

enum Comparison {
    ChangedUnit,
    SameTarget {
        before: DateTime<Local>,
        rows: Vec<String>,
        review: Option<Arc<str>>,
    },
}

pub(super) fn reading_window(
    before: DateTime<chrono::Utc>,
    after: DateTime<chrono::Utc>,
) -> Option<(LogRange, log::Anchors)> {
    if after < before {
        return None;
    }
    // The journal bounds include both displayed seconds. Keep the exact
    // receipt times for local navigation, even within the same second.
    let range = LogRange::new(
        DateTime::from_timestamp(before.timestamp(), 0)?,
        DateTime::from_timestamp(after.timestamp().checked_add(1)?, 0)?,
    )
    .ok()?;
    Some((range, log::Anchors::Inspections { before, after }))
}

impl History {
    pub(super) fn record(&mut self, details: &Details) {
        self.ticket = Arc::new(());
        let current = Arc::new(Reading::new(details));
        if let Some(previous) = self.current.replace(current.clone()) {
            if previous.unit != current.unit {
                // The requested alias can stay the same across a unit replacement.
                self.baseline = None;
                self.comparison = Some(Comparison::ChangedUnit);
                return;
            }
            self.comparison = Some(previous.compare(&current, "Previous inspection"));
            if let Some(pin) = &mut self.baseline {
                pin.compared = Some(pin.reading.compare(&current, "Pinned inspection"));
            }
        }
    }

    pub(super) fn toggle_pin(&mut self, ticket: &Arc<()>) {
        if !Arc::ptr_eq(ticket, &self.ticket) {
            return;
        }
        self.ticket = Arc::new(());
        if self.baseline.take().is_none() {
            self.baseline = self.current.clone().map(|reading| Baseline {
                reading,
                compared: None,
            });
        }
    }

    fn selected(&self) -> Option<&Comparison> {
        if let Some(pin) = &self.baseline {
            return pin.compared.as_ref();
        }
        self.comparison.as_ref()
    }

    fn comparison(&self) -> Option<(DateTime<Local>, &[String])> {
        match self.selected()? {
            Comparison::SameTarget { before, rows, .. } => Some((*before, rows)),
            Comparison::ChangedUnit => None,
        }
    }

    pub(super) fn review(&self) -> Option<Arc<str>> {
        match self.selected()? {
            Comparison::SameTarget { review, .. } => review.clone(),
            Comparison::ChangedUnit => None,
        }
    }

    pub(super) fn ticket(&self) -> &Arc<()> {
        &self.ticket
    }

    pub(super) fn event_window(&self) -> Option<(LogRange, bool)> {
        Some((self.log_range(&self.ticket)?, self.baseline.is_some()))
    }

    pub(super) fn log_range(&self, ticket: &Arc<()>) -> Option<LogRange> {
        self.log_window(ticket).map(|(range, _)| range)
    }

    pub(super) fn log_window(&self, ticket: &Arc<()>) -> Option<(LogRange, log::Anchors)> {
        if !Arc::ptr_eq(ticket, &self.ticket) {
            return None;
        }
        let (first, _) = self.comparison()?;
        let last = self.current.as_ref()?.at;
        reading_window(first.to_utc(), last.to_utc())
    }

    pub(super) fn heading(
        &self,
        identity: View,
        logs: Option<(&Arc<()>, &'static str)>,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let open_logs = if let Some((visit, label)) = logs
            && self.log_range(&self.ticket).is_some()
        {
            let visit = visit.clone();
            let ticket = self.ticket.clone();
            saved::comparison_button(
                label,
                "\u{e8a5}",
                true,
                ctx.callback(move |_| {
                    message(Action::OpenInspectionLogs(visit.clone(), ticket.clone()))
                }),
            )
        } else {
            View::empty()
        };
        let (label, glyph) = if self.baseline.is_some() {
            ("Clear inspection baseline", "\u{e77a}")
        } else {
            ("Use inspection as baseline", "\u{e718}")
        };
        let ticket = self.ticket.clone();
        Grid::new()
            .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
            .column_spacing(4.0)
            .children((
                identity,
                Border::new().grid_column(1).content(open_logs),
                Border::new()
                    .grid_column(2)
                    .content(saved::comparison_button(
                        label,
                        glyph,
                        true,
                        ctx.callback(move |_| {
                            message(Action::ToggleInspectionBaseline(ticket.clone()))
                        }),
                    )),
            ))
    }

    pub(super) fn view(&self, review: Option<snapshot::Input>) -> Option<KeyedView> {
        let Some((before, rows)) = self.comparison() else {
            if let Some(pin) = &self.baseline {
                return Some(KeyedView::new(
                    "baseline",
                    caption(&format!(
                        "Pinned inspection · {}",
                        pin.reading.at.format(STAMP)
                    )),
                ));
            }
            return matches!(self.comparison, Some(Comparison::ChangedUnit)).then(|| {
                KeyedView::new(
                    "changed-unit",
                    caption("Canonical service changed · Comparison reset"),
                )
            });
        };
        let name = if self.baseline.is_some() {
            PINNED
        } else {
            LAST
        };
        if rows.is_empty() {
            let label = if self.baseline.is_some() {
                "No changes since pinned inspection"
            } else {
                "No changes in tracked fields"
            };
            return Some(KeyedView::new("unchanged", caption(label)));
        }
        let text = format!(
            "Before · {}\nAfter · {}\n\n{}",
            before.format(STAMP),
            self.current.as_ref()?.at.format(STAMP),
            rows.join("\n")
        );
        Some(KeyedView::new(
            name,
            View::component::<ChangeList>((name, rows.len(), text, review)),
        ))
    }
}

#[derive(Default)]
struct ChangeList {
    expanded: bool,
}

impl Component for ChangeList {
    type Input = (&'static str, usize, String, Option<snapshot::Input>);
    type Message = bool;

    fn create(_: &Self::Input, _: &ComponentContext<Self>) -> Self {
        Self::default()
    }

    fn update(&mut self, expanded: bool, _: &ComponentContext<Self>) {
        self.expanded = expanded;
    }

    fn view(&self, (name, count, text, review): &Self::Input, ctx: &mut ViewContext<Self>) -> View {
        let content = if self.expanded {
            StackPanel::new().spacing(6.0).children((
                caption(text).is_text_selection_enabled(true),
                review
                    .as_ref()
                    .map_or_else(View::empty, snapshot::Input::comparison_button),
            ))
        } else {
            View::empty()
        };
        Expander::new()
            .automation_name(*name)
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .is_expanded(self.expanded)
            .on_is_expanded_changed(ctx.callback(std::convert::identity))
            .slots([
                SlotView::new(ExpanderSlot::Header, caption(&format!("{name} · {count}"))),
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

struct Reading {
    at: DateTime<Local>,
    // Only the same allowlisted fields as an individual review. Never
    // derive model evidence from the locally displayed comparison strings.
    excerpt: Option<String>,
    // Docker readings are already checked against the inspection's immutable full ID.
    unit: Option<ServiceUnit>,
    fields: Vec<(&'static str, Value)>,
}

enum Value {
    Text(Option<String>),
    Restarts(Option<u64>),
    Memory(Option<u64>),
    Count(Option<u64>),
    DockerLimit(Option<u64>),
}

impl Reading {
    fn new(details: &Details) -> Self {
        let (unit, fields, excerpt) = match details {
            Details::Service(d) => (
                Some(d.unit.clone()),
                service_fields(d),
                d.analysis_excerpt(),
            ),
            Details::Container(d) => (None, docker_fields(d), d.analysis_excerpt()),
        };
        Self {
            at: Local::now(),
            excerpt,
            unit,
            fields,
        }
    }

    fn compare(&self, current: &Self, source: &str) -> Comparison {
        let rows = self.changes(current);
        let review = match (&self.excerpt, &current.excerpt) {
            (Some(before), Some(after)) if !rows.is_empty() => Some(Arc::from(format!(
                "Windows receipt times. Some local fields are intentionally omitted.\n\nBefore · {source} · {}\n{before}\n\nAfter · Current inspection · {}\n{after}",
                self.at.format(STAMP),
                current.at.format(STAMP)
            ))),
            _ => None,
        };
        Comparison::SameTarget {
            before: self.at,
            rows,
            review,
        }
    }

    fn changes(&self, current: &Self) -> Vec<String> {
        use Value::*;
        let mut rows = Rows::default();
        // Each target kind always emits the same fields, including missing values.
        debug_assert_eq!(self.fields.len(), current.fields.len());
        for ((name, old), (label, new)) in self.fields.iter().zip(&current.fields) {
            debug_assert_eq!(name, label);
            match (old, new) {
                (Text(a), Text(b)) => rows.field(name, a.clone(), b.clone()),
                (Restarts(a), Restarts(b)) => rows.restarts(*a, *b),
                (Count(a), Count(b)) => rows.numbers(name, *a, *b, |n| n.to_string()),
                (DockerLimit(a), DockerLimit(b)) if *a == Some(0) || *b == Some(0) => {
                    let limit = |n| if n == 0 { "Not set".into() } else { bytes(n) };
                    rows.field(name, a.map(limit), b.map(limit));
                }
                (Memory(a), Memory(b)) | (DockerLimit(a), DockerLimit(b)) => {
                    rows.numbers(name, *a, *b, bytes);
                }
                _ => unreachable!("inspection field types are fixed"),
            }
        }
        rows.0
    }
}

fn service_fields(d: &ServiceDetails) -> Vec<(&'static str, Value)> {
    use Value::*;
    let exit = d.main_exit.as_ref().map(|e| match e {
        MainExit::Exited(code) => format!("exit {code}"),
        MainExit::Killed(signal) => format!("signal {signal}"),
        MainExit::Dumped(signal) => format!("core dump, signal {signal}"),
    });
    vec![
        ("State", Text(d.active.clone())),
        ("Substate", Text(d.sub.clone())),
        ("Last result", Text(d.result.clone())),
        ("Load state", Text(d.load.clone())),
        ("Unit file state", Text(d.unit_state.clone())),
        ("Restart policy", Text(d.restart_policy.clone())),
        ("Main process exit", Text(exit)),
        ("Main PID", Text(d.main_pid.map(|p| p.to_string()))),
        ("Restarts", Restarts(d.restarts)),
        ("Last started", Text(d.started.map(inspection::local_time))),
        ("Last exited", Text(d.finished.map(inspection::local_time))),
        ("Memory", Memory(d.memory)),
        ("Peak memory", Memory(d.memory_peak)),
        ("Memory high", Memory(d.memory_high)),
        ("Memory limit", Memory(d.memory_max)),
        ("Effective memory high", Memory(d.effective_memory_high)),
        ("Effective memory limit", Memory(d.effective_memory_max)),
        ("Swap", Memory(d.swap)),
        ("Peak swap", Memory(d.swap_peak)),
        ("Swap limit", Memory(d.swap_max)),
        ("Tasks", Count(d.tasks)),
        ("Task limit", Count(d.tasks_max)),
        ("Effective task limit", Count(d.effective_tasks_max)),
    ]
}

fn docker_fields(d: &ContainerDetails) -> Vec<(&'static str, Value)> {
    use Value::*;
    let policy = d
        .restart_policy()
        .map(|p| p.to_string())
        .or_else(|| d.restart_policy_name().map(str::to_owned));
    let cpus = d
        .cpu_limit()
        .map(|v| format!("{v} cores"))
        .or_else(|| d.reports_cpu_limit().then(|| "Not set".into()));
    let time = |s: &Option<String>| Text(s.as_deref().and_then(container_details::local_time));
    vec![
        ("State", Text(Some(d.status.clone()))),
        ("Health", Text(d.health.clone())),
        ("Exit code", Text(d.exit_code.map(|v| v.to_string()))),
        ("OOM killed", Text(d.oom_killed.map(|v| v.to_string()))),
        ("Restarts", Restarts(d.restarts)),
        ("Last started", time(&d.started)),
        ("Last exited", time(&d.finished)),
        ("Restart policy", Text(policy)),
        ("CPU limit", Text(cpus)),
        ("Memory limit", DockerLimit(d.memory)),
    ]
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
    fn inspection_log_bounds_follow_the_visible_pin_and_include_the_final_second() {
        let mut h = History::default();
        let read = |h: &mut History, millis| {
            h.record(&container(None, 0));
            Arc::get_mut(h.current.as_mut().unwrap()).unwrap().at =
                DateTime::from_timestamp_millis(millis)
                    .unwrap()
                    .with_timezone(&Local);
        };
        let bounds = |h: &History| {
            h.log_range(&h.ticket).map(|range| {
                let (a, b) = range.bounds();
                (a.timestamp_millis(), b.timestamp_millis())
            })
        };
        read(&mut h, 1_010);
        assert_eq!(bounds(&h), None);
        h.toggle_pin(&h.ticket.clone());
        assert_eq!(bounds(&h), None);
        read(&mut h, 1_900);
        assert_eq!(bounds(&h), Some((1_000, 2_000)));
        let (_, log::Anchors::Inspections { before, after }) = h.log_window(&h.ticket).unwrap()
        else {
            panic!()
        };
        assert_eq!(
            (before.timestamp_millis(), after.timestamp_millis()),
            (1010, 1900)
        );
        read(&mut h, 3_400);
        let stale = h.ticket.clone();
        read(&mut h, 6_000);
        assert_eq!(h.log_range(&stale), None);
        assert_eq!(bounds(&h), Some((1_000, 7_000)));
        let pin = h.ticket.clone();
        h.toggle_pin(&pin);
        assert_eq!(h.log_range(&pin), None);
        assert_eq!(bounds(&h), Some((3_000, 7_000)));
        read(&mut h, 5_999);
        assert_eq!(bounds(&h), None);
    }

    #[test]
    fn compares_only_the_previous_success_and_never_counts_unset_as_zero() {
        let mut history = History::default();
        let first = container(None, 10);
        let second = container(Some(0), 0);
        let third = container(Some(4096), 3);
        history.record(&first);
        assert!(history.comparison.is_none());
        history.record(&second);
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
        history.record(&third);
        let Some(Comparison::SameTarget { rows, .. }) = &history.comparison else {
            panic!()
        };
        assert_eq!(
            rows,
            &["Restarts · 0 → 3 (+3)", "Memory limit · Not set → 4.0 KiB"]
        );
        history.record(&third);
        assert!(
            matches!(history.comparison, Some(Comparison::SameTarget { rows, .. }) if rows.is_empty())
        );
    }

    #[test]
    fn only_the_original_range_and_related_host_journal_share_inspection_times() {
        let target = InventoryTarget::Container(ContainerId::parse("a".repeat(64)).unwrap());
        let mut inspection = inspection::Inspection::new(target, "web".into());
        inspection.changes.record(&container(None, 1));
        inspection.changes.record(&container(None, 2));
        let ticket = inspection.changes.ticket().clone();
        let (range, anchors) = inspection.changes.log_window(&ticket).unwrap();
        let mut parent = Browser::new(Kind::Docker);
        parent.inspection = Some(inspection);
        let mut logs = Browser::new(Kind::Docker);
        logs.comparison_ticket = Some(ticket);
        logs.return_browser = Some(Box::new(parent));
        assert!(logs.inspection_log().is_none());
        logs.history.loaded = Some(range);
        assert!(logs.inspection_log().unwrap().1 == anchors);
        let mut journal = Browser::historical_host_journal(
            HostJournal::Kernel,
            range,
            "Back to original log",
            JournalFilter::default(),
        );
        journal.return_browser = Some(Box::new(logs));
        journal.history.loaded = Some(range);
        assert!(journal.inspection_log().unwrap().1 == anchors);
        journal.history.loaded = LogRange::around_sample(chrono::DateTime::UNIX_EPOCH);
        assert!(journal.inspection_log().is_none());
        let mut logs = journal.return_browser.take().unwrap();
        logs.comparison_ticket = Some(Arc::new(()));
        assert!(logs.inspection_log().is_none());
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

    #[test]
    fn pin_survives_several_samples_and_unpin_restores_the_latest_delta() {
        let mut h = History::default();
        h.record(&container(None, 1));
        let first = h.ticket.clone();
        h.toggle_pin(&first);
        h.toggle_pin(&first); // Duplicate callback.
        let clear = h.ticket.clone();
        h.record(&container(None, 4));
        h.record(&container(None, 6));
        h.toggle_pin(&clear); // A delayed click for the old reading.
        assert_eq!(h.comparison().unwrap().1, &["Restarts · 1 → 6 (+5)"]);
        h.toggle_pin(&h.ticket.clone());
        assert!(h.baseline.is_none());
        let Some(Comparison::SameTarget { rows, .. }) = &h.comparison else {
            panic!()
        };
        assert_eq!(rows, &["Restarts · 4 → 6 (+2)"]);
        h.toggle_pin(&h.ticket.clone());
        h.record(&container(None, 6));
        assert!(h.comparison().unwrap().1.is_empty());
        assert!(h.review().is_none());
    }

    #[test]
    fn comparison_review_uses_only_the_selected_readings_and_the_public_projection() {
        let mut h = History::default();
        h.record(&container(None, 1));
        assert!(h.review().is_none());
        h.toggle_pin(&h.ticket.clone());
        h.record(&container(None, 3));
        let mut last = container(None, 5);
        let Details::Container(d) = &mut last else {
            unreachable!()
        };
        d.status = "unknown-remote-state".into();
        h.record(&last);
        let pin = h.review().unwrap();
        assert!(pin.contains("Before · Pinned inspection"));
        assert!(pin.contains("RestartCount=1"));
        assert!(!pin.contains("RestartCount=3"));
        assert!(pin.contains("RestartCount=5"));
        assert!(!pin.contains("/web"));
        assert!(!pin.contains("unknown-remote-state"));
        assert!(Arc::ptr_eq(&pin, &h.review().unwrap()));
        h.toggle_pin(&h.ticket.clone());
        let rolling = h.review().unwrap();
        assert!(rolling.contains("Before · Previous inspection"));
        assert!(!rolling.contains("RestartCount=1"));
        assert!(rolling.contains("RestartCount=3"));
        assert!(!Arc::ptr_eq(&pin, &rolling));
    }
}
