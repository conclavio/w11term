use super::*;
use w11term::ssh::health::{
    HISTORY_SLOTS,
    memory_activity::Metric as MemoryMetric,
    saved::{
        Outcome,
        history::{
            Budgets, CheckReport, DEFAULT_MIN_SAMPLES, DiskBudgets, DiskPeakBudget, DiskPeakMetric,
            MeasurementCheck, MemoryPeakBudget, PeakReport, parse_thousandths,
        },
    },
};

const MINIMUM: &str = "Minimum measured intervals per capture";
const DISK_METRICS: [DiskPeakMetric; 3] = [
    DiskPeakMetric::ReadWait,
    DiskPeakMetric::WriteWait,
    DiskPeakMetric::AverageQueue,
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Target {
    Disk((u32, u32)),
    Memory,
}

impl Target {
    fn title(self) -> &'static str {
        match self {
            Self::Disk(_) => "Disk timing budgets",
            Self::Memory => "Memory activity budgets",
        }
    }

    fn labels(self) -> [&'static str; 3] {
        match self {
            Self::Disk(_) => [
                "Max read wait increase (ms)",
                "Max write wait increase (ms)",
                "Max average queue increase",
            ],
            Self::Memory => [
                "Max swap-in increase (pages/s)",
                "Max swap-out increase (pages/s)",
                "Max major fault increase (faults/s)",
            ],
        }
    }

    fn save_label(self) -> &'static str {
        match self {
            Self::Disk(_) => "Save disk timing budget report…",
            Self::Memory => "Save memory activity budget report…",
        }
    }

    pub(super) fn export_subject(self) -> text_export::Subject {
        match self {
            Self::Disk(_) => text_export::Subject::SshDiskTimingBudget,
            Self::Memory => text_export::Subject::SshMemoryActivityBudget,
        }
    }
}

pub struct Request {
    pub(super) target: Target,
    pub(super) swapped: bool,
    limits: [Option<u64>; 3],
    minimum: usize,
}

impl Request {
    pub(super) fn report<'a>(&self, model: &'a Comparison) -> anyhow::Result<CheckReport<'a>> {
        match self.target {
            Target::Disk(number) => {
                let budgets: Vec<_> = DISK_METRICS
                    .into_iter()
                    .zip(self.limits)
                    .filter_map(|(metric, limit)| {
                        Some(DiskPeakBudget {
                            metric,
                            maximum_increase: limit?,
                        })
                    })
                    .collect();
                model.check_in_order(
                    &[],
                    Some(DiskBudgets {
                        number,
                        budgets: &budgets,
                    }),
                    self.minimum,
                    self.swapped,
                )
            }
            Target::Memory => {
                let budgets: Vec<_> = MemoryMetric::ALL
                    .into_iter()
                    .zip(self.limits)
                    .filter_map(|(metric, limit)| {
                        Some(MemoryPeakBudget {
                            metric,
                            maximum_increase: limit?,
                        })
                    })
                    .collect();
                model.check_budgets(
                    Budgets {
                        memory_activity: &budgets,
                        ..Budgets::default()
                    },
                    self.minimum,
                    self.swapped,
                )
            }
        }
    }
}

pub(super) fn view(
    visit: &Arc<()>,
    model: &Arc<Comparison>,
    draft: &Arc<Mutex<Draft>>,
    target: Target,
    swapped: bool,
    export_idle: bool,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    View::component::<Panel>(Input {
        visit: visit.clone(),
        model: model.clone(),
        draft: draft.clone(),
        target,
        swapped,
        export_idle,
        sender: ctx.sender(),
    })
}

#[derive(Clone)]
struct Input {
    visit: Arc<()>,
    model: Arc<Comparison>,
    draft: Arc<Mutex<Draft>>,
    target: Target,
    swapped: bool,
    export_idle: bool,
    sender: LocalSender<Message>,
}

impl PartialEq for Input {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.visit, &other.visit)
            && self.target == other.target
            && self.swapped == other.swapped
            && self.export_idle == other.export_idle
    }
}

enum Edit {
    Expanded(bool),
    Limit(usize, String),
    Minimum(String),
}

struct Panel {
    draft: Arc<Mutex<Draft>>,
}

impl Component for Panel {
    type Input = Input;
    type Message = Edit;

    fn create(input: &Input, _: &ComponentContext<Self>) -> Self {
        input
            .draft
            .lock()
            .expect("history budget draft")
            .select(input.target);
        Self {
            draft: input.draft.clone(),
        }
    }

    fn input_changed(&mut self, input: &Input, ctx: &ComponentContext<Self>) {
        *self = Self::create(input, ctx);
    }

    fn update(&mut self, edit: Edit, _: &ComponentContext<Self>) {
        let mut draft = self.draft.lock().expect("history budget draft");
        match edit {
            Edit::Expanded(expanded) => draft.expanded = expanded,
            Edit::Limit(index, value) => draft.limits[index] = value,
            Edit::Minimum(value) => draft.minimum = value,
        }
    }

    fn view(&self, input: &Input, ctx: &mut ViewContext<Self>) -> View {
        let title = input.target.title();
        let draft = self.draft.lock().expect("history budget draft");
        let content = if draft.expanded {
            let labels = input.target.labels();
            let limit = |index: usize| {
                field(
                    labels[index],
                    &draft.limits[index],
                    "Optional",
                    ctx.callback(move |value| Edit::Limit(index, value)),
                )
            };
            StackPanel::new().spacing(6.0).children((
                match input.target {
                    Target::Disk((major, minor)) => {
                        caption(&format!("Device {major}:{minor}")).into()
                    }
                    Target::Memory => View::empty(),
                },
                limit(0),
                limit(1),
                limit(2),
                field(MINIMUM, &draft.minimum, "", ctx.callback(Edit::Minimum)),
                draft.result(input),
            ))
        } else {
            View::empty()
        };
        Expander::new()
            .automation_name(title)
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .is_expanded(draft.expanded)
            .on_is_expanded_changed(ctx.callback(Edit::Expanded))
            .slots([
                SlotView::new(ExpanderSlot::Header, TextBlock::new().text(title)),
                SlotView::new(ExpanderSlot::Content, content),
            ])
    }
}

pub(super) struct Draft {
    target: Option<Target>,
    expanded: bool,
    limits: [String; 3],
    minimum: String,
}

impl Default for Draft {
    fn default() -> Self {
        Self {
            target: None,
            expanded: false,
            limits: Default::default(),
            minimum: DEFAULT_MIN_SAMPLES.to_string(),
        }
    }
}

impl Draft {
    fn select(&mut self, target: Target) {
        if self.target != Some(target) {
            *self = Self {
                target: Some(target),
                expanded: self.expanded,
                ..Self::default()
            };
        }
    }

    fn request(&self, target: Target, swapped: bool) -> Result<Option<Request>, String> {
        let minimum = self
            .minimum
            .trim()
            .parse::<usize>()
            .ok()
            .filter(|count| (1..=HISTORY_SLOTS).contains(count))
            .ok_or_else(|| {
                format!("Minimum measured intervals must be from 1 to {HISTORY_SLOTS}.")
            })?;
        let mut limits = [None; 3];
        for ((limit, label), value) in limits.iter_mut().zip(target.labels()).zip(&self.limits) {
            if !value.trim().is_empty() {
                *limit = Some(
                    parse_thousandths(value.trim())
                        .map_err(|error| format!("{label} · {error}."))?,
                );
            }
        }
        Ok(limits.iter().any(Option::is_some).then_some(Request {
            target,
            swapped,
            limits,
            minimum,
        }))
    }

    fn result(&self, input: &Input) -> View {
        let request = match self.request(input.target, input.swapped) {
            Ok(Some(request)) => request,
            Ok(None) => {
                return caption(match input.target {
                    Target::Disk(_) => "Enter at least one disk timing limit.",
                    Target::Memory => "Enter at least one memory activity limit.",
                })
                .into();
            }
            Err(error) => return caption(&error).into(),
        };
        let report = match request.report(&input.model) {
            Ok(report) => report,
            Err(error) => return caption(&display(&error.to_string())).into(),
        };
        let headline = match report.outcome {
            Outcome::Passed => "Budgets passed",
            Outcome::Exceeded => "Budget exceeded",
            Outcome::Inconclusive => "Budget check inconclusive",
        };
        let visit = input.visit.clone();
        let request = Arc::new(request);
        let save_label = input.target.save_label();
        let save = Button::new()
            .automation_name(save_label)
            .horizontal_alignment(HorizontalAlignment::Left)
            .is_enabled(input.export_idle)
            .on_click(
                input
                    .sender
                    .callback(move |_| message(Action::SaveBudget(visit.clone(), request.clone()))),
            )
            .content(save_label);
        StackPanel::new().spacing(6.0).keyed_children(
            std::iter::once(KeyedView::new("outcome", TextBlock::new().text(headline)))
                .chain(
                    report
                        .disk_checks()
                        .iter()
                        .map(|check| check_row(check, check.metric.label())),
                )
                .chain(
                    report
                        .memory_activity_checks()
                        .iter()
                        .map(|check| check_row(check, check.metric.label())),
                )
                .chain(std::iter::once(KeyedView::new("save", save))),
        )
    }
}

fn check_row<M>(check: &MeasurementCheck<M>, label: &str) -> KeyedView {
    let outcome = match check.outcome {
        Outcome::Passed => "Passed",
        Outcome::Exceeded => "Exceeded",
        Outcome::Inconclusive => "Inconclusive",
    };
    let value = |number| check.unit.format_value(number, false);
    let peak = |reading: Option<&PeakReport<String>>| {
        reading.map_or_else(
            || "Unavailable (0 measured)".into(),
            |reading| {
                format!(
                    "{} ({} measured)",
                    value(reading.value),
                    reading.measured_intervals
                )
            },
        )
    };
    let change = check.observed_increase.map_or_else(
        || "Increase unavailable".into(),
        |increase| format!("Increase {}", value(increase)),
    );
    KeyedView::new(
        label,
        StackPanel::new().spacing(2.0).children((
            caption(&format!("{label} · {outcome}")),
            caption(&format!(
                "Before {} · After {}",
                peak(check.before.as_ref()),
                peak(check.after.as_ref())
            )),
            caption(&format!(
                "{change} · Limit {}",
                value(check.maximum_increase)
            )),
            check
                .reason()
                .map_or_else(View::empty, |reason| caption(reason).into()),
        )),
    )
}

fn field(label: &str, value: &str, placeholder: &str, changed: Callback<String>) -> View {
    StackPanel::new().spacing(2.0).children((
        caption(label),
        TextBox::new()
            .automation_name(label)
            .placeholder_text(placeholder)
            .text(value)
            .on_text_changed(changed),
    ))
}
