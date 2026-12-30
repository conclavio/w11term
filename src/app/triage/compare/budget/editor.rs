//! Edit a snapshot of one target. List and editor callbacks have separate
//! identities so an old selection cannot change the rule under the cursor.
use super::*;

pub(in crate::app::triage::compare) struct Editor {
    pub(super) token: Arc<()>,
    pub(super) index: usize,
    pub(super) text: String,
    target: Budget,
    previous: Option<Arc<Verdict>>,
    readings: String,
}

impl Comparison {
    pub(in crate::app::triage) fn editing_budget(&self) -> bool {
        self.editor.is_some()
    }

    pub(in crate::app::triage) fn cancel_limit(&mut self) -> bool {
        self.editor.take().is_some()
    }

    pub(in crate::app::triage::compare) fn edit_limit_button(
        &self,
        idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let page = self.page.rows.clone();
        let index = self.selected.unwrap_or(usize::MAX);
        title_tools::toolbar_button(
            "Set budget for selected measurement",
            "\u{e710}",
            idle && !self.inspecting_budget() && self.model.budget_for_row(index).is_some(),
            ctx.callback(move |_| send(Request::Edit(page.clone(), index))),
        )
    }

    pub(super) fn start_edit(&mut self, page: &Arc<[usize]>, index: usize) {
        if self.inspecting_budget()
            || !Arc::ptr_eq(&self.page.rows, page)
            || self.selected != Some(index)
        {
            return;
        }
        let Some(target) = self.model.budget_for_row(index) else {
            return;
        };
        let change = &self.model.changes()[index];
        let readings = format!(
            "Before · {}    After · {}",
            self.model.value(change, 0),
            self.model.value(change, 1)
        );
        let previous = self.budgets.as_ref().map(|review| review.verdict.clone());
        let limits = previous
            .as_ref()
            .map_or(&[][..], |result| result.limits.as_slice());
        let index = limits
            .iter()
            .position(|rule| rule.same_target(&target))
            .unwrap_or(limits.len());
        self.editor = Some(Editor {
            token: Arc::default(),
            index,
            text: limits
                .get(index)
                .map(Budget::maximum_text)
                .unwrap_or_default(),
            target,
            previous,
            readings,
        });
    }
}

impl Editor {
    // An absent disk or process has no source row to select. Keep the
    // original typed target even when it has disappeared from both reports.
    pub(super) fn from_verdict(result: Arc<Verdict>, index: usize) -> Option<Self> {
        let row = result.rows.get(index)?;
        let target = result.limits.get(index)?.clone();
        let readings = match row.observed {
            Some(value) => format!("Observed change · {value:.2} {}", row.unit),
            None => format!(
                "Inconclusive · {}",
                row.reason.unwrap_or("Evidence unavailable")
            ),
        };
        Some(Self {
            token: Arc::default(),
            index,
            text: target.maximum_text(),
            target,
            previous: Some(result),
            readings,
        })
    }

    fn existing(&self) -> Option<&Verdict> {
        self.previous.as_deref().filter(|result| {
            result
                .limits
                .get(self.index)
                .is_some_and(|rule| rule.same_target(&self.target))
        })
    }

    pub(super) fn without_limit(&self) -> Option<Vec<Budget>> {
        let mut limits = self.existing()?.limits.clone();
        limits.remove(self.index);
        Some(limits)
    }

    pub(super) fn updated(&self) -> anyhow::Result<Vec<Budget>> {
        let limit = self.target.with_maximum(&self.text)?;
        let mut limits = self
            .previous
            .as_ref()
            .map(|result| result.limits.clone())
            .unwrap_or_default();
        if self.index == limits.len() {
            limits.push(limit);
        } else {
            limits[self.index] = limit;
        }
        // Enforce the size and uniqueness rules of the reusable file, too.
        Budget::settings_json(&limits)?;
        Ok(limits)
    }

    pub(in crate::app::triage::compare) fn fields(
        &self,
        idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> Vec<KeyedView> {
        let change = self.token.clone();
        let apply = self.token.clone();
        let error = self.updated().err();
        let help = if self.text.is_empty() {
            "Enter a nonnegative limit with up to two decimal places.".to_owned()
        } else if let Some(error) = &error {
            error.to_string()
        } else {
            "Limits use hundredths, even when the readings above are rounded. Apply checks both reports."
                .into()
        };
        let mut fields = vec![
            detail("limit-name", display_output(&self.target.label())),
            detail("limit-readings", display_output(&self.readings)),
            detail(
                "limit-label",
                format!("Maximum change ({})", self.target.unit_label()),
            ),
            KeyedView::new(
                "limit-input",
                Grid::new()
                    .columns([GridLength::STAR, GridLength::Auto])
                    .column_spacing(8.)
                    .children((
                        TextBox::new()
                            .automation_name("Maximum change")
                            .is_enabled(idle)
                            .text(&self.text)
                            .placeholder_text("0.00")
                            .on_text_changed(
                                ctx.callback(move |value| {
                                    send(Request::Type(change.clone(), value))
                                }),
                            ),
                        Button::new()
                            .grid_column(1)
                            .automation_name("Apply limit")
                            .is_enabled(idle && error.is_none())
                            .on_click(ctx.callback(move |_| send(Request::Apply(apply.clone()))))
                            .content("Apply limit"),
                    )),
            ),
            detail("limit-help", help),
        ];
        if let Some(result) = self.existing() {
            let remove = self.token.clone();
            fields.push(KeyedView::new(
                "limit-remove",
                StackPanel::new()
                    .spacing(6.)
                    .children((
                        TextBlock::new()
                            .text(if result.limits.len() == 1 {
                                "Removing the only limit clears the verdict. Saved files stay unchanged."
                            } else {
                                "Removing this limit rechecks the others. Saved files stay unchanged."
                            })
                            .text_wrapping(TextWrapping::Wrap),
                        Button::new()
                            .automation_name("Remove limit")
                            .is_enabled(idle)
                            .on_click(ctx.callback(move |_| send(Request::Remove(remove.clone()))))
                            .content("Remove limit"),
                    )),
            ));
        }
        fields
    }
}
