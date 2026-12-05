use super::{Action, ROLLOUT_CHECK_LABEL, RolloutOrigin, Row, message, report, *};

const CAPTURE: &str = "Capture current readings";
const REPLACE: &str = "Replace with current readings";
const CLEAR: &str = "Clear rollout baseline";

pub(super) struct Baseline {
    pub(super) revision: u64,
    pub(super) report: Arc<report::Report>,
    roster: BTreeMap<u64, String>,
    sampled: usize,
}

impl Baseline {
    pub(super) fn capture(revision: u64, report: report::Report, rows: &[Row]) -> Self {
        Self {
            revision,
            report: Arc::new(report),
            roster: rows
                .iter()
                .map(|row| (row.pane, row.names.address().to_owned()))
                .collect(),
            sampled: rows
                .iter()
                .filter(|row| row.reading.as_ref().is_some_and(Result::is_ok))
                .count(),
        }
    }

    pub(super) fn matches(&self, shown: &[&Target]) -> bool {
        shown.len() == self.roster.len()
            && shown.iter().all(|target| {
                self.roster
                    .get(&target.pane)
                    .is_some_and(|endpoint| endpoint == target.names.address())
            })
    }

    fn caption(&self) -> String {
        format!(
            "Rollout baseline · {} · {} of {} hosts sampled",
            self.report.caption(),
            self.sampled,
            self.roster.len()
        )
    }
}

pub(super) fn toolbar(
    id: TabId,
    revision: u64,
    idle: bool,
    can_use_report: bool,
    baseline: Option<&Baseline>,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    if baseline.is_none() && !can_use_report {
        return View::empty();
    }
    let scope = Scope {
        id,
        revision,
        baseline: baseline.map(|baseline| baseline.revision),
        idle,
        can_capture: can_use_report
            && baseline.is_none_or(|baseline| baseline.revision != revision),
    };
    Grid::new()
        .columns([GridLength::Auto, GridLength::STAR])
        .column_spacing(8.0)
        .children((
            View::component::<RolloutMenu>(Input {
                sender: ctx.sender(),
                scope,
            }),
            baseline.map_or_else(View::empty, |baseline| {
                TextBlock::new()
                    .grid_column(1)
                    .vertical_alignment(VerticalAlignment::Center)
                    .text(baseline.caption())
                    .text_wrapping(TextWrapping::Wrap)
                    .into()
            }),
        ))
}

#[derive(Clone, Copy, PartialEq)]
struct Scope {
    id: TabId,
    revision: u64,
    baseline: Option<u64>,
    idle: bool,
    can_capture: bool,
}

impl Scope {
    fn activate(self, label: &str) -> Message {
        let action = match label {
            CAPTURE | REPLACE if self.can_capture => Some(Action::PinRollout(self.revision)),
            ROLLOUT_CHECK_LABEL if self.idle => self.baseline.map(|baseline| {
                Action::CheckRollout(baseline, RolloutOrigin::Report(self.revision))
            }),
            CLEAR if self.idle => self
                .baseline
                .map(|baseline| Action::ClearRollout(self.revision, baseline)),
            _ => None,
        };
        action.map_or(Message::ControlIdle, |action| message(self.id, action))
    }
}

#[derive(Clone)]
struct Input {
    sender: LocalSender<Message>,
    scope: Scope,
}

impl PartialEq for Input {
    fn eq(&self, other: &Self) -> bool {
        self.scope == other.scope
    }
}

struct RolloutMenu(LocalSender<Message>);

impl Component for RolloutMenu {
    type Input = Input;
    type Message = ();

    fn create(input: &Input, _: &ComponentContext<Self>) -> Self {
        Self(input.sender.clone())
    }

    fn view(&self, input: &Input, _: &mut ViewContext<Self>) -> View {
        let scope = input.scope;
        let capture = if scope.baseline.is_some() {
            REPLACE
        } else {
            CAPTURE
        };
        let available = scope.idle && scope.baseline.is_some();
        Button::new()
            .automation_name("Rollout baseline actions")
            .content("Rollout baseline")
            .menu(Menu::new(
                [
                    command_menu_item("capture", capture, scope.can_capture),
                    command_menu_item("compare", ROLLOUT_CHECK_LABEL, available),
                    command_menu_item("clear", CLEAR, available),
                ],
                self.0.callback(move |label: String| scope.activate(&label)),
            ))
    }
}
