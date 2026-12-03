use super::*;

pub(super) struct Resolution {
    pub(super) current: String,
    pub(super) previous: Mode,
    pub(super) conflicts: Choices,
}

impl Resolution {
    pub(super) fn new(current: String, plan: Arc<MergePlan>, previous: Mode) -> Self {
        Self {
            current,
            previous,
            conflicts: Choices::new(plan),
        }
    }
}

#[derive(Clone)]
pub(crate) enum ChoiceAction {
    Choose(Arc<MergePlan>, usize, Side),
    Visit(Arc<MergePlan>, usize),
}

pub(in crate::app::file_drawer) enum Labels {
    Remote,
    Saved,
}

#[derive(Clone)]
pub(in crate::app::file_drawer) struct Choices {
    plan: Arc<MergePlan>,
    choices: Vec<Option<Side>>,
    index: usize,
}

impl Choices {
    pub(in crate::app::file_drawer) fn new(plan: Arc<MergePlan>) -> Self {
        Self {
            choices: vec![None; plan.conflicts.len()],
            plan,
            index: 0,
        }
    }

    pub(in crate::app::file_drawer) fn ready(&self) -> bool {
        self.choices.iter().all(Option::is_some)
    }

    pub(in crate::app::file_drawer) fn select(&mut self, action: ChoiceAction) {
        match action {
            ChoiceAction::Choose(plan, index, side)
                if Arc::ptr_eq(&plan, &self.plan) && self.index == index =>
            {
                if let Some(choice) = self.choices.get_mut(index) {
                    *choice = Some(side);
                }
            }
            ChoiceAction::Visit(plan, index)
                if Arc::ptr_eq(&plan, &self.plan) && index < self.choices.len() =>
            {
                self.index = index;
            }
            _ => {}
        }
    }

    pub(in crate::app::file_drawer) fn render(&self) -> Result<String> {
        self.plan.render(&self.choices)
    }

    pub(in crate::app::file_drawer) fn view(
        &self,
        available: bool,
        labels: Labels,
        message: impl Fn(ChoiceAction) -> Message + Clone + 'static,
        context: &ViewContext<TerminalApp>,
    ) -> View {
        let item = &self.plan.conflicts[self.index];
        let range = &item.original_lines;
        let location = if range.is_empty() {
            format!("before original line {}", range.start + 1)
        } else if range.len() == 1 {
            format!("original line {}", range.start + 1)
        } else {
            format!("original lines {}–{}", range.start + 1, range.end)
        };
        let heading = format!(
            "Conflict {} of {} · {location}",
            self.index + 1,
            self.plan.conflicts.len()
        );
        let (draft, remote) = match labels {
            Labels::Remote => (
                (
                    "Draft conflict text",
                    "Draft",
                    "Use draft",
                    "Draft selected",
                ),
                (
                    "Remote conflict text",
                    "Current remote",
                    "Use remote",
                    "Current remote selected",
                ),
            ),
            Labels::Saved => (
                (
                    "Selected copy conflict text",
                    "Selected copy",
                    "Use selected copy",
                    "Selected copy chosen",
                ),
                (
                    "Comparison copy conflict text",
                    "Comparison copy",
                    "Use comparison copy",
                    "Comparison copy chosen",
                ),
            ),
        };
        let button = |label: &str, enabled: bool, action: ChoiceAction| {
            let message = message.clone();
            Button::new()
                .automation_name(label)
                .is_enabled(available && enabled)
                .on_click(context.callback(move |_| message(action.clone())))
                .content(label)
        };
        let version = |name, title, text| {
            StackPanel::new().spacing(3.0).children((
                TextBlock::new().text(title),
                ScrollViewer::new().max_height(74.0).content(
                    TextBlock::new()
                        .automation_name(name)
                        .is_text_selection_enabled(true)
                        .text_wrapping(TextWrapping::Wrap)
                        .text(text),
                ),
            ))
        };
        let text = |value: &str| {
            if value.is_empty() {
                "Empty section".into()
            } else {
                value.to_owned()
            }
        };
        let plan = self.plan.clone();
        let index = self.index;
        let selected = self.choices[index];
        let mut rows = vec![
            KeyedView::new("heading", TextBlock::new().text(heading)),
            KeyedView::new("draft", version(draft.0, draft.1, text(&item.draft))),
            KeyedView::new("remote", version(remote.0, remote.1, text(&item.remote))),
            KeyedView::new(
                "original",
                Expander::new().automation_name("Original text").slots([
                    SlotView::new(ExpanderSlot::Header, TextBlock::new().text("Original text")),
                    SlotView::new(
                        ExpanderSlot::Content,
                        ScrollViewer::new().max_height(74.0).content(
                            TextBlock::new()
                                .automation_name("Original conflict text")
                                .is_text_selection_enabled(true)
                                .text_wrapping(TextWrapping::Wrap)
                                .text(text(&item.original)),
                        ),
                    ),
                ]),
            ),
            KeyedView::new(
                "choice",
                TextBlock::new().text(match selected {
                    Some(Side::Draft) => draft.3,
                    Some(Side::Remote) => remote.3,
                    None => "Choose a version for this section.",
                }),
            ),
            KeyedView::new(
                "versions",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(6.0)
                    .children([
                        button(
                            draft.2,
                            true,
                            ChoiceAction::Choose(plan.clone(), index, Side::Draft),
                        ),
                        button(
                            remote.2,
                            true,
                            ChoiceAction::Choose(plan.clone(), index, Side::Remote),
                        ),
                    ]),
            ),
        ];
        if self.choices.len() > 1 {
            rows.push(KeyedView::new(
                "navigation",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(6.0)
                    .children([
                        button(
                            "Previous conflict",
                            index > 0,
                            ChoiceAction::Visit(plan.clone(), index.saturating_sub(1)),
                        ),
                        button(
                            "Next conflict",
                            index + 1 < self.choices.len(),
                            ChoiceAction::Visit(plan, index + 1),
                        ),
                    ]),
            ));
        }
        StackPanel::new().spacing(6.0).keyed_children(rows)
    }
}
