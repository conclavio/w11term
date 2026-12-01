use super::*;
use w11term::ssh::health::{
    process_io::history::budget::BudgetReport,
    saved::{Outcome, history::DEFAULT_MIN_SAMPLES},
};

const TITLE: &str = "Peak budgets";
const SAVE: &str = "Save budget report…";
const LIMITS: [&str; 2] = [
    "Max read peak increase (B/s)",
    "Max write peak increase (B/s)",
];
const DIRECTIONS: [&str; 2] = ["Read", "Write"];
const STORAGE_DIRECTIONS: [StorageDirection; 2] = [StorageDirection::Read, StorageDirection::Write];
const MINIMUM: &str = "Minimum measured buckets per capture";

pub(super) fn view(
    visit: &Visit,
    reports: [&Arc<Report>; 2],
    export_idle: bool,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    View::component::<Panel>(Input {
        visit: visit.token.clone(),
        draft: visit.budgets.clone(),
        reports: reports.map(Arc::clone),
        export_idle,
        sender: ctx.sender(),
    })
}

#[derive(Clone)]
struct Input {
    visit: Arc<()>,
    draft: Draft,
    reports: [Arc<Report>; 2],
    export_idle: bool,
    sender: LocalSender<Message>,
}

impl PartialEq for Input {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.visit, &other.visit) && self.export_idle == other.export_idle
    }
}

enum Action {
    Expanded(bool),
    Limit(usize, String),
    Minimum(String),
}

pub(super) type Draft = Rc<RefCell<Fields>>;

pub(super) struct Fields {
    expanded: bool,
    limits: [String; 2],
    minimum: String,
}

impl Default for Fields {
    fn default() -> Self {
        Self {
            expanded: false,
            limits: Default::default(),
            minimum: DEFAULT_MIN_SAMPLES.to_string(),
        }
    }
}

struct Panel(Draft);

impl Component for Panel {
    type Input = Input;
    type Message = Action;

    fn create(input: &Input, _: &ComponentContext<Self>) -> Self {
        Self(input.draft.clone())
    }

    fn input_changed(&mut self, input: &Input, _: &ComponentContext<Self>) {
        self.0 = input.draft.clone();
    }

    fn update(&mut self, action: Action, _: &ComponentContext<Self>) {
        let mut fields = self.0.borrow_mut();
        match action {
            Action::Expanded(expanded) => fields.expanded = expanded,
            Action::Limit(index, value) => fields.limits[index] = value,
            Action::Minimum(value) => fields.minimum = value,
        }
    }

    fn view(&self, input: &Input, ctx: &mut ViewContext<Self>) -> View {
        let fields = self.0.borrow();
        let limit = |index: usize| {
            field(
                LIMITS[index],
                &fields.limits[index],
                "Optional",
                ctx.callback(move |value| Action::Limit(index, value)),
            )
        };
        Expander::new()
            .automation_name(TITLE)
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .is_expanded(fields.expanded)
            .on_is_expanded_changed(ctx.callback(Action::Expanded))
            .slots([
                SlotView::new(ExpanderSlot::Header, TextBlock::new().text(TITLE)),
                SlotView::new(
                    ExpanderSlot::Content,
                    StackPanel::new().spacing(8.0).children((
                        comparison::pair(limit(0), limit(1)),
                        field(MINIMUM, &fields.minimum, "", ctx.callback(Action::Minimum)),
                        fields.result(input),
                    )),
                ),
            ])
    }
}

impl Fields {
    fn result(&self, input: &Input) -> View {
        let report = match self.report(input) {
            Ok(None) => return caption("Enter a read or write limit.").into(),
            Ok(Some(report)) => Arc::new(report),
            Err(error) => return caption(&error).into(),
        };
        let overall = match report.outcome {
            Outcome::Passed => "Budgets passed",
            Outcome::Exceeded => "Budget exceeded",
            Outcome::Inconclusive => "Budget check inconclusive",
        };
        let heading = KeyedView::new("outcome", TextBlock::new().text(overall));
        let reasons = report.checks.iter().map(|entry| {
            let direction = match entry.direction {
                StorageDirection::Read => DIRECTIONS[0],
                StorageDirection::Write => DIRECTIONS[1],
            };
            let label = match entry.outcome {
                Outcome::Passed => "Passed",
                Outcome::Exceeded => "Exceeded",
                Outcome::Inconclusive => "Inconclusive",
            };
            let increase = entry.observed_peak_increase_bytes_per_second.map_or_else(
                || "Increase unavailable".into(),
                |increase| format!("Increase {increase} B/s"),
            );
            KeyedView::new(
                direction,
                StackPanel::new().spacing(2.0).children((
                    caption(&format!("{direction} · {label}")),
                    caption(&format!(
                        "{increase} · Limit {} B/s · Before {} measured · After {} measured",
                        entry.maximum_peak_increase_bytes_per_second,
                        entry.before.measured_buckets,
                        entry.after.measured_buckets,
                    )),
                )),
            )
        });
        let visit = input.visit.clone();
        let captured = report.clone();
        let save = KeyedView::new(
            "save",
            Button::new()
                .automation_name(SAVE)
                .horizontal_alignment(HorizontalAlignment::Left)
                .is_enabled(input.export_idle)
                .on_click(input.sender.callback(move |_| {
                    history_message(HistoryAction::SaveBudgetReport(
                        visit.clone(),
                        captured.clone(),
                    ))
                }))
                .content(SAVE),
        );
        StackPanel::new().spacing(6.0).keyed_children(
            std::iter::once(heading)
                .chain(reasons)
                .chain(std::iter::once(save)),
        )
    }

    fn report(&self, input: &Input) -> Result<Option<BudgetReport>, String> {
        let minimum = self
            .minimum
            .trim()
            .parse::<usize>()
            .ok()
            .filter(|minimum| (1..=HISTORY_SLOTS).contains(minimum))
            .ok_or_else(|| {
                format!("Minimum measured buckets must be from 1 to {HISTORY_SLOTS}.")
            })?;
        let limits = self
            .limits
            .iter()
            .enumerate()
            .filter(|(_, text)| !text.trim().is_empty())
            .map(|(index, text)| {
                let limit = text.trim().parse::<u64>().map_err(|_| {
                    format!(
                        "{} limit must be a nonnegative whole number of bytes per second.",
                        DIRECTIONS[index]
                    )
                })?;
                Ok((STORAGE_DIRECTIONS[index], limit))
            })
            .collect::<Result<Vec<_>, String>>()?;
        if limits.is_empty() {
            return Ok(None);
        }
        BudgetReport::new(input.reports.each_ref().map(Arc::as_ref), &limits, minimum)
            .map(Some)
            .map_err(|error| format!("{error:#}"))
    }
}

fn field(label: &str, value: &str, placeholder: &str, changed: Callback<String>) -> View {
    StackPanel::new().spacing(4.0).children((
        caption(label),
        TextBox::new()
            .automation_name(label)
            .placeholder_text(placeholder)
            .text(value)
            .on_text_changed(changed),
    ))
}
