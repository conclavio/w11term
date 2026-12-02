use super::*;

pub(super) struct Resolution {
    pub(super) current: String,
    pub(super) plan: Arc<MergePlan>,
    pub(super) previous: Mode,
    pub(super) choices: Vec<Option<Side>>,
    pub(super) index: usize,
}

impl Resolution {
    pub(super) fn new(current: String, plan: Arc<MergePlan>, previous: Mode) -> Self {
        Self {
            choices: vec![None; plan.conflicts.len()],
            current,
            plan,
            previous,
            index: 0,
        }
    }

    pub(super) fn ready(&self) -> bool {
        self.choices.iter().all(Option::is_some)
    }

    pub(super) fn view(
        &self,
        available: bool,
        message: impl Fn(Action) -> Message + Copy + 'static,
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
        let button = |label: &str, enabled: bool, action: Action| {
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
            KeyedView::new(
                "draft",
                version("Draft conflict text", "Draft", text(&item.draft)),
            ),
            KeyedView::new(
                "remote",
                version("Remote conflict text", "Current remote", text(&item.remote)),
            ),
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
                    Some(Side::Draft) => "Draft selected",
                    Some(Side::Remote) => "Current remote selected",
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
                            "Use draft",
                            true,
                            Action::ChooseConflict(plan.clone(), index, Side::Draft),
                        ),
                        button(
                            "Use remote",
                            true,
                            Action::ChooseConflict(plan.clone(), index, Side::Remote),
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
                            Action::VisitConflict(plan.clone(), index.saturating_sub(1)),
                        ),
                        button(
                            "Next conflict",
                            index + 1 < self.choices.len(),
                            Action::VisitConflict(plan, index + 1),
                        ),
                    ]),
            ));
        }
        StackPanel::new().spacing(6.0).keyed_children(rows)
    }
}
