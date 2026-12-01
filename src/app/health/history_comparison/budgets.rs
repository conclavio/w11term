use super::*;
use w11term::ssh::health::{
    HISTORY_SLOTS,
    saved::{
        Outcome,
        history::{
            CheckReport, DEFAULT_MIN_SAMPLES, DiskBudgets, DiskCheck, DiskPeakBudget,
            DiskPeakMetric, PeakReport, parse_disk_limit,
        },
    },
};

const TITLE: &str = "Disk timing budgets";
const SAVE: &str = "Save disk timing budget report…";
const MINIMUM: &str = "Minimum measured intervals per capture";
const LIMITS: [(DiskPeakMetric, &str); 3] = [
    (DiskPeakMetric::ReadWait, "Max read wait increase (ms)"),
    (DiskPeakMetric::WriteWait, "Max write wait increase (ms)"),
    (DiskPeakMetric::AverageQueue, "Max average queue increase"),
];

pub struct Request {
    pub(super) number: (u32, u32),
    pub(super) swapped: bool,
    limits: Vec<DiskPeakBudget>,
    minimum: usize,
}

impl Request {
    pub(super) fn report<'a>(&self, model: &'a Comparison) -> anyhow::Result<CheckReport<'a>> {
        model.check_in_order(
            &[],
            Some(DiskBudgets {
                number: self.number,
                budgets: &self.limits,
            }),
            self.minimum,
            self.swapped,
        )
    }
}

pub(super) fn view(
    visit: &Arc<()>,
    model: &Arc<Comparison>,
    draft: &Arc<Mutex<Draft>>,
    device: Option<(u32, u32)>,
    swapped: bool,
    export_idle: bool,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    View::component::<Panel>(Input {
        visit: visit.clone(),
        model: model.clone(),
        draft: draft.clone(),
        device,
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
    device: Option<(u32, u32)>,
    swapped: bool,
    export_idle: bool,
    sender: LocalSender<Message>,
}

impl PartialEq for Input {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.visit, &other.visit)
            && self.device == other.device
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
            .expect("disk timing budget draft")
            .select(input.device);
        Self {
            draft: input.draft.clone(),
        }
    }

    fn input_changed(&mut self, input: &Input, ctx: &ComponentContext<Self>) {
        *self = Self::create(input, ctx);
    }

    fn update(&mut self, edit: Edit, _: &ComponentContext<Self>) {
        let mut draft = self.draft.lock().expect("disk timing budget draft");
        match edit {
            Edit::Expanded(expanded) => draft.expanded = expanded,
            Edit::Limit(index, value) => draft.limits[index] = value,
            Edit::Minimum(value) => draft.minimum = value,
        }
    }

    fn view(&self, input: &Input, ctx: &mut ViewContext<Self>) -> View {
        let Some((major, minor)) = input.device else {
            return View::empty();
        };
        let draft = self.draft.lock().expect("disk timing budget draft");
        let content = if draft.expanded {
            let limit = |index: usize| {
                field(
                    LIMITS[index].1,
                    &draft.limits[index],
                    "Optional",
                    ctx.callback(move |value| Edit::Limit(index, value)),
                )
            };
            StackPanel::new().spacing(6.0).children((
                caption(&format!("Device {major}:{minor}")),
                limit(0),
                limit(1),
                limit(2),
                field(MINIMUM, &draft.minimum, "", ctx.callback(Edit::Minimum)),
                draft.result(input, (major, minor)),
            ))
        } else {
            View::empty()
        };
        Expander::new()
            .automation_name(TITLE)
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .is_expanded(draft.expanded)
            .on_is_expanded_changed(ctx.callback(Edit::Expanded))
            .slots([
                SlotView::new(ExpanderSlot::Header, TextBlock::new().text(TITLE)),
                SlotView::new(ExpanderSlot::Content, content),
            ])
    }
}

pub(super) struct Draft {
    device: Option<(u32, u32)>,
    expanded: bool,
    limits: [String; 3],
    minimum: String,
}

impl Default for Draft {
    fn default() -> Self {
        Self {
            device: None,
            expanded: false,
            limits: Default::default(),
            minimum: DEFAULT_MIN_SAMPLES.to_string(),
        }
    }
}

impl Draft {
    fn select(&mut self, device: Option<(u32, u32)>) {
        if device.is_some() && self.device != device {
            *self = Self {
                device,
                expanded: self.expanded,
                ..Self::default()
            };
        }
    }

    fn request(&self, number: (u32, u32), swapped: bool) -> Result<Option<Request>, String> {
        let minimum = self
            .minimum
            .trim()
            .parse::<usize>()
            .ok()
            .filter(|count| (1..=HISTORY_SLOTS).contains(count))
            .ok_or_else(|| {
                format!("Minimum measured intervals must be from 1 to {HISTORY_SLOTS}.")
            })?;
        let limits = LIMITS
            .into_iter()
            .zip(&self.limits)
            .filter(|(_, value)| !value.trim().is_empty())
            .map(|((metric, label), value)| {
                let maximum_increase = parse_disk_limit(value.trim())
                    .map_err(|error| format!("{label} · {error}."))?;
                Ok(DiskPeakBudget {
                    metric,
                    maximum_increase,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        Ok((!limits.is_empty()).then_some(Request {
            number,
            swapped,
            limits,
            minimum,
        }))
    }

    fn result(&self, input: &Input, number: (u32, u32)) -> View {
        let request = match self.request(number, input.swapped) {
            Ok(Some(request)) => request,
            Ok(None) => return caption("Enter at least one disk timing limit.").into(),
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
        let save =
            Button::new()
                .automation_name(SAVE)
                .horizontal_alignment(HorizontalAlignment::Left)
                .is_enabled(input.export_idle)
                .on_click(input.sender.callback(move |_| {
                    message(Action::SaveDiskBudget(visit.clone(), request.clone()))
                }))
                .content(SAVE);
        StackPanel::new().spacing(6.0).keyed_children(
            std::iter::once(KeyedView::new("outcome", TextBlock::new().text(headline)))
                .chain(report.disk_checks().iter().map(check_row))
                .chain(std::iter::once(KeyedView::new("save", save))),
        )
    }
}

fn check_row(check: &DiskCheck) -> KeyedView {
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
        check.metric.label(),
        StackPanel::new().spacing(2.0).children((
            caption(&format!("{} · {outcome}", check.metric.label())),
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
