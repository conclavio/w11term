use super::*;

const POLICIES: [(ContainerRestartPolicy, &str); 4] = [
    (ContainerRestartPolicy::Never, "Never"),
    (ContainerRestartPolicy::OnFailure(0), "On failure"),
    (ContainerRestartPolicy::Always, "Always"),
    (ContainerRestartPolicy::UnlessStopped, "Unless stopped"),
];

pub enum Edit {
    Select(usize),
    Retries(String),
}

pub(super) struct Draft {
    pub visit: Arc<()>,
    current: ContainerRestartPolicy,
    selected: usize,
    retries: String,
}

impl Draft {
    pub(super) fn new(current: ContainerRestartPolicy) -> Self {
        let selected = match current {
            ContainerRestartPolicy::Never => 0,
            ContainerRestartPolicy::OnFailure(_) => 1,
            ContainerRestartPolicy::Always => 2,
            ContainerRestartPolicy::UnlessStopped => 3,
        };
        let retries = match current {
            ContainerRestartPolicy::OnFailure(retries) if retries > 0 => retries.to_string(),
            _ => String::new(),
        };
        Self {
            visit: Arc::new(()),
            current,
            selected,
            retries,
        }
    }

    pub(super) fn edit(&mut self, edit: Edit) {
        match edit {
            Edit::Select(index) if index < POLICIES.len() => self.selected = index,
            Edit::Select(_) => {}
            Edit::Retries(retries) => self.retries = retries,
        }
    }

    fn next(&self) -> Result<ContainerRestartPolicy, std::num::ParseIntError> {
        let policy = POLICIES[self.selected].0;
        let retries = self.retries.trim();
        match policy {
            ContainerRestartPolicy::OnFailure(_) if !retries.is_empty() => {
                Ok(ContainerRestartPolicy::OnFailure(retries.parse()?))
            }
            policy => Ok(policy),
        }
    }

    pub(super) fn change(
        &self,
        id: &ContainerId,
        current: ContainerRestartPolicy,
    ) -> Option<ContainerRestartChange> {
        if current != self.current {
            return None;
        }
        ContainerRestartChange::new(id.clone(), current, self.next().ok()?)
    }

    pub(super) fn fields(
        &self,
        id: &ContainerId,
        enabled: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> Vec<KeyedView> {
        let select = self.visit.clone();
        let edit = self.visit.clone();
        let mut fields = vec![
            KeyedView::new(
                "current-policy",
                caption(&format!("Current policy · {}", self.current)),
            ),
            KeyedView::new("new-policy", caption("New restart policy")),
            KeyedView::new(
                "policy-selector",
                ComboBox::new()
                    .automation_name("New restart policy")
                    .horizontal_alignment(HorizontalAlignment::Stretch)
                    .items_source(POLICIES.map(|(_, label)| label))
                    .selected_index(Some(self.selected))
                    .is_enabled(enabled)
                    .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                        index.map_or(Message::ControlIdle, |index| {
                            message(Action::EditContainerRestartPolicy(
                                select.clone(),
                                Edit::Select(index),
                            ))
                        })
                    })),
            ),
        ];
        if matches!(
            POLICIES[self.selected].0,
            ContainerRestartPolicy::OnFailure(_)
        ) {
            fields.extend([
                KeyedView::new("retry-label", caption("Maximum retries (optional)")),
                KeyedView::new(
                    "retry-limit",
                    TextBox::new()
                        .automation_name("Maximum retries")
                        .placeholder_text("No retry limit")
                        .is_enabled(enabled)
                        .text(&self.retries)
                        .on_text_changed(ctx.callback(move |value| {
                            message(Action::EditContainerRestartPolicy(
                                edit.clone(),
                                Edit::Retries(value),
                            ))
                        })),
                ),
            ]);
            if self.next().is_err() {
                fields.push(KeyedView::new(
                    "retry-error",
                    caption("Enter a whole number from 0 to 4,294,967,295."),
                ));
            }
        }
        fields.push(KeyedView::new(
            "review-policy",
            inventory_control::restart_policy_review_button(
                &self.visit,
                self.change(id, self.current),
                enabled,
                ctx,
            ),
        ));
        fields
    }
}
