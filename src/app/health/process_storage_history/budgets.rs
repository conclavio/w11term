use super::*;
use w11term::ssh::health::{
    process_io::history::budget::{self, Check, PeakSummary},
    saved::{Outcome, history::DEFAULT_MIN_SAMPLES},
};

const TITLE: &str = "Peak budgets";
const LIMITS: [&str; 2] = [
    "Max read peak increase (B/s)",
    "Max write peak increase (B/s)",
];
const DIRECTIONS: [&str; 2] = ["Read", "Write"];
const MINIMUM: &str = "Minimum measured buckets per capture";

pub(super) fn view(visit: &Arc<()>, reports: [&Report; 2]) -> View {
    let readings = [StorageDirection::Read, StorageDirection::Write]
        .map(|direction| reports.map(|report| PeakSummary::from(&report.coverage(direction))));
    View::component::<Panel>(Input {
        visit: visit.clone(),
        readings,
    })
}

#[derive(Clone)]
struct Input {
    visit: Arc<()>,
    readings: [[PeakSummary; 2]; 2],
}

impl PartialEq for Input {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.visit, &other.visit) && self.readings == other.readings
    }
}

enum Action {
    Expanded(bool),
    Limit(usize, String),
    Minimum(String),
}

struct Panel {
    expanded: bool,
    limits: [String; 2],
    minimum: String,
}

impl Default for Panel {
    fn default() -> Self {
        Self {
            expanded: false,
            limits: Default::default(),
            minimum: DEFAULT_MIN_SAMPLES.to_string(),
        }
    }
}

impl Component for Panel {
    type Input = Input;
    type Message = Action;

    fn create(_: &Input, _: &ComponentContext<Self>) -> Self {
        Self::default()
    }

    fn input_changed(&mut self, _: &Input, _: &ComponentContext<Self>) {
        *self = Self::default();
    }

    fn update(&mut self, action: Action, _: &ComponentContext<Self>) {
        match action {
            Action::Expanded(expanded) => self.expanded = expanded,
            Action::Limit(index, value) => self.limits[index] = value,
            Action::Minimum(value) => self.minimum = value,
        }
    }

    fn view(&self, input: &Input, ctx: &mut ViewContext<Self>) -> View {
        let limit = |index: usize| {
            field(
                LIMITS[index],
                &self.limits[index],
                "Optional",
                ctx.callback(move |value| Action::Limit(index, value)),
            )
        };
        Expander::new()
            .automation_name(TITLE)
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .is_expanded(self.expanded)
            .on_is_expanded_changed(ctx.callback(Action::Expanded))
            .slots([
                SlotView::new(ExpanderSlot::Header, TextBlock::new().text(TITLE)),
                SlotView::new(
                    ExpanderSlot::Content,
                    StackPanel::new().spacing(8.0).children((
                        comparison::pair(limit(0), limit(1)),
                        field(MINIMUM, &self.minimum, "", ctx.callback(Action::Minimum)),
                        self.result(input),
                    )),
                ),
            ])
    }
}

impl Panel {
    fn result(&self, input: &Input) -> View {
        let checks = match self.checks(input) {
            Ok(checks) if checks.is_empty() => {
                return caption("Enter a read or write limit.").into();
            }
            Ok(checks) => checks,
            Err(error) => return caption(&error).into(),
        };
        let outcome = budget::combined_outcome(checks.iter().map(|entry| entry.check.outcome));
        let overall = match outcome {
            Outcome::Passed => "Budgets passed",
            Outcome::Exceeded => "Budget exceeded",
            Outcome::Inconclusive => "Budget check inconclusive",
        };
        let heading = KeyedView::new("outcome", TextBlock::new().text(overall));
        let reasons = checks.into_iter().map(|entry| {
            let [before, after] = entry.coverage;
            let label = match entry.check.outcome {
                Outcome::Passed => "Passed",
                Outcome::Exceeded => "Exceeded",
                Outcome::Inconclusive => "Inconclusive",
            };
            let increase = entry.check.observed_increase.map_or_else(
                || "Increase unavailable".into(),
                |increase| format!("Increase {increase} B/s"),
            );
            KeyedView::new(
                entry.direction,
                StackPanel::new().spacing(2.0).children((
                    caption(&format!("{} · {label}", entry.direction)),
                    caption(&format!(
                        "{increase} · Limit {} B/s · Before {} measured · After {} measured",
                        entry.limit, before.measured_buckets, after.measured_buckets,
                    )),
                )),
            )
        });
        StackPanel::new()
            .spacing(6.0)
            .keyed_children(std::iter::once(heading).chain(reasons))
    }

    fn checks(&self, input: &Input) -> Result<Vec<Entry>, String> {
        let minimum = self
            .minimum
            .trim()
            .parse::<usize>()
            .ok()
            .filter(|minimum| (1..=HISTORY_SLOTS).contains(minimum))
            .ok_or_else(|| {
                format!("Minimum measured buckets must be from 1 to {HISTORY_SLOTS}.")
            })?;
        self.limits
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
                let coverage = input.readings[index];
                Ok(Entry {
                    direction: DIRECTIONS[index],
                    limit,
                    coverage,
                    check: budget::check_peak(coverage, limit, minimum),
                })
            })
            .collect()
    }
}

struct Entry {
    direction: &'static str,
    limit: u64,
    coverage: [PeakSummary; 2],
    check: Check,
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
