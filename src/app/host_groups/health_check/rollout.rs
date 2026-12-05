use super::*;

const CAPTURE: &str = "Capture current readings";
const REPLACE: &str = "Replace with current readings";
const CLEAR: &str = "Clear rollout baseline";
const CHOOSE_POLICY: &str = "Choose rollout policy…";
const CHANGE_POLICY: &str = "Change rollout policy…";
const CLEAR_POLICY: &str = "Clear rollout policy";
const SAVE_SETUP: &str = "Save rollout setup…";

pub(crate) struct Baseline {
    pub(super) revision: u64,
    report: Arc<report::Report>,
    roster: BTreeMap<u64, String>,
    sampled: usize,
    policy: Option<NamedPolicy>,
    policy_request: Option<Arc<()>>,
    policy_error: Option<String>,
}

pub(super) struct ComparisonInput {
    pub(super) report: Arc<report::Report>,
    pub(super) policy: Option<NamedPolicy>,
}

impl Baseline {
    pub(super) fn capture(revision: u64, report: report::Report, rows: &[Row]) -> Self {
        let roster = rows
            .iter()
            .map(|row| (row.pane, row.names.address().to_owned()))
            .collect();
        let sampled = rows
            .iter()
            .filter(|row| row.reading.as_ref().is_some_and(Result::is_ok))
            .count();
        Self::new(revision, Arc::new(report), roster, sampled, None)
    }

    pub(super) fn restore(
        revision: u64,
        report: Arc<report::Report>,
        roster: BTreeMap<u64, String>,
        policy: Option<NamedPolicy>,
    ) -> anyhow::Result<Self> {
        let sampled = report.match_rollout_roster(roster.values().map(String::as_str))?;
        Ok(Self::new(revision, report, roster, sampled, policy))
    }

    pub(super) fn new(
        revision: u64,
        report: Arc<report::Report>,
        roster: BTreeMap<u64, String>,
        sampled: usize,
        policy: Option<NamedPolicy>,
    ) -> Self {
        Self {
            revision,
            report,
            roster,
            sampled,
            policy,
            policy_request: None,
            policy_error: None,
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

    pub(super) fn policy_loading(&self) -> bool {
        self.policy_request.is_some()
    }

    pub(super) fn begin_policy(&mut self) -> Option<Arc<()>> {
        if self.policy_loading() {
            return None;
        }
        let ticket = Arc::new(());
        self.policy_request = Some(ticket.clone());
        self.policy_error = None;
        Some(ticket)
    }

    pub(super) fn finish_policy(
        &mut self,
        ticket: &Arc<()>,
        result: Result<Option<NamedPolicy>, String>,
    ) {
        if !self
            .policy_request
            .as_ref()
            .is_some_and(|pending| Arc::ptr_eq(pending, ticket))
        {
            return;
        }
        self.policy_request = None;
        match result {
            Ok(Some(policy)) => self.policy = Some(policy),
            Ok(None) => {}
            Err(error) => {
                self.policy_error = Some(format!("Could not open rollout policy. {error}"))
            }
        }
    }

    pub(super) fn clear_policy(&mut self) {
        if !self.policy_loading() {
            self.policy = None;
            self.policy_error = None;
        }
    }

    pub(super) fn comparison_input(&self) -> Option<ComparisonInput> {
        (!self.policy_loading()).then(|| ComparisonInput {
            report: Arc::clone(&self.report),
            policy: self.policy.clone(),
        })
    }

    pub(super) fn caption(&self) -> String {
        format!(
            "Rollout baseline · {} · {} of {} hosts sampled",
            self.report.caption(),
            self.sampled,
            self.roster.len()
        )
    }

    pub(super) fn policy_caption(&self) -> Option<String> {
        self.policy
            .as_ref()
            .map(|policy| format!("Rollout policy · {}", policy.name))
    }
}

pub(super) fn toolbar(
    id: TabId,
    revision: u64,
    idle: bool,
    can_use_report: bool,
    export_busy: bool,
    baseline: Option<&Baseline>,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    if baseline.is_none() && !can_use_report {
        return View::empty();
    }
    let policy_loading = baseline.is_some_and(Baseline::policy_loading);
    let scope = Scope {
        id,
        revision,
        baseline: baseline.map(|baseline| baseline.revision),
        idle: idle && !policy_loading,
        policy_loading,
        export_busy,
        has_policy: baseline.is_some_and(|baseline| baseline.policy.is_some()),
        can_capture: can_use_report
            && !policy_loading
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
                StackPanel::new()
                    .grid_column(1)
                    .vertical_alignment(VerticalAlignment::Center)
                    .spacing(3.0)
                    .children((
                        rollout_text(baseline.caption()),
                        baseline
                            .policy_caption()
                            .map_or_else(View::empty, |caption| rollout_text(caption).into()),
                        baseline
                            .policy_error
                            .as_ref()
                            .map_or_else(View::empty, |error| rollout_text(error.clone()).into()),
                    ))
            }),
        ))
}

fn rollout_text(text: String) -> TextBlock {
    TextBlock::new()
        .text(text)
        .text_wrapping(TextWrapping::Wrap)
}

#[derive(Clone, Copy, PartialEq)]
struct Scope {
    id: TabId,
    revision: u64,
    baseline: Option<u64>,
    idle: bool,
    policy_loading: bool,
    export_busy: bool,
    can_capture: bool,
    has_policy: bool,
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
            CHOOSE_POLICY | CHANGE_POLICY if self.idle => self
                .baseline
                .map(|baseline| Action::ChooseRolloutPolicy(self.revision, baseline)),
            CLEAR_POLICY if self.idle && self.has_policy => self
                .baseline
                .map(|baseline| Action::ClearRolloutPolicy(self.revision, baseline)),
            SAVE_SETUP if self.idle && self.has_policy && !self.export_busy => self
                .baseline
                .map(|baseline| Action::SaveRolloutSetup(self.revision, baseline)),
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
        let policy = if scope.has_policy {
            CHANGE_POLICY
        } else {
            CHOOSE_POLICY
        };
        let mut items = vec![
            command_menu_item("capture", capture, scope.can_capture),
            command_menu_item("compare", ROLLOUT_CHECK_LABEL, available),
            command_menu_item("clear", CLEAR, available),
        ];
        if scope.baseline.is_some() {
            items.extend([
                MenuItem::separator("policy"),
                command_menu_item("choose-policy", policy, available),
                command_menu_item("clear-policy", CLEAR_POLICY, available && scope.has_policy),
                command_menu_item(
                    "save-setup",
                    SAVE_SETUP,
                    available && scope.has_policy && !scope.export_busy,
                ),
            ]);
        }
        Button::new()
            .automation_name("Rollout baseline actions")
            .is_enabled(!scope.policy_loading)
            .content("Rollout baseline")
            .menu(Menu::new(
                items,
                self.0.callback(move |label: String| scope.activate(&label)),
            ))
    }
}
