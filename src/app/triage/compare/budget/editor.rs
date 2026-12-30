//! Edit a snapshot of one target. List and editor callbacks have separate
//! identities so an old selection cannot change the rule under the cursor.
use super::*;

pub(in crate::app::triage::compare) struct Editor {
    pub(super) token: Arc<()>,
    pub(super) index: usize,
    pub(super) text: String,
    target: Budget,
    previous: Option<Arc<Verdict>>,
    readings: Option<String>,
    observed: Option<Result<String, &'static str>>,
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

    pub(in crate::app::triage) fn set_measurement(
        &mut self,
        token: &Weak<()>,
        value: Result<String, &'static str>,
    ) {
        if let Some(edit) = &mut self.editor
            && token.ptr_eq(&Arc::downgrade(&edit.token))
        {
            // The user may have started typing while the worker was measuring.
            edit.observed = Some(value);
        }
    }

    pub(super) fn start_edit(
        &mut self,
        page: &Arc<[usize]>,
        index: usize,
        ctx: &ComponentContext<TerminalApp>,
    ) {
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
        let token = Arc::default();
        let observed = previous
            .as_ref()
            .and_then(|result| result.rows.get(index))
            .map(|row| row.observed_limit.clone());
        if observed.is_none() {
            // A new rule can require parsing every row of a large process
            // report. Keep the edit responsive and discard stale results.
            let model = self.model.clone();
            let measure = target.clone();
            let owner = Arc::downgrade(&token);
            let unavailable = message(Action::BudgetMeasurement(
                owner.clone(),
                Err("Measurement unavailable"),
            ));
            ctx.spawn_background_with_rejection(
                move |_| {
                    message(Action::BudgetMeasurement(
                        owner,
                        model.observed_limit(&measure),
                    ))
                },
                unavailable,
            );
        }
        self.editor = Some(Editor {
            token,
            index,
            text: limits
                .get(index)
                .map(Budget::maximum_text)
                .unwrap_or_default(),
            target,
            previous,
            readings: Some(readings),
            observed,
        });
    }
}

impl Editor {
    // An absent disk or process has no source row to select. Keep the
    // original typed target even when it has disappeared from both reports.
    pub(super) fn from_verdict(result: Arc<Verdict>, index: usize) -> Option<Self> {
        let observed = result.rows.get(index)?.observed_limit.clone();
        let target = result.limits.get(index)?.clone();
        Some(Self {
            token: Arc::default(),
            index,
            text: target.maximum_text(),
            target,
            previous: Some(result),
            readings: None,
            observed: Some(observed),
        })
    }

    pub(super) fn use_observed(&mut self) {
        if let Some(Ok(amount)) = &self.observed {
            self.text.clone_from(amount);
        }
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
        let updated = self.updated();
        let observed = match &self.observed {
            None => "Checking evidence…".to_owned(),
            Some(Err(reason)) => format!("Observed change unavailable · {reason}"),
            Some(Ok(value)) => format!("Observed change · {value} {}", self.target.unit_label()),
        };
        let threshold = self
            .observed
            .as_ref()
            .and_then(|amount| amount.as_ref().ok())
            .and_then(|amount| self.target.with_maximum(amount).ok());
        let help = match (&updated, threshold) {
            (Err(_), _) if self.text.is_empty() => {
                "Enter a nonnegative limit with up to two decimal places.".to_owned()
            }
            (Err(error), _) => error.to_string(),
            (Ok(limits), Some(minimum))
                if limits[self.index].maximum_hundredths < minimum.maximum_hundredths =>
            {
                "This limit would be exceeded. Apply checks all limits against both reports.".into()
            }
            (Ok(_), Some(_)) => {
                "This limit would pass. Apply checks all limits against both reports.".into()
            }
            (Ok(_), None) => "Apply checks all limits against both reports.".into(),
        };
        let use_observed = self.token.clone();
        let mut fields = vec![detail("limit-name", display_output(&self.target.label()))];
        if let Some(readings) = &self.readings {
            fields.push(detail("limit-readings", display_output(readings)));
        }
        fields.extend([
            KeyedView::new(
                "limit-observed",
                Grid::new()
                    .columns([GridLength::STAR, GridLength::Auto])
                    .column_spacing(8.)
                    .children((
                        TextBlock::new()
                            .text(observed)
                            .text_wrapping(TextWrapping::Wrap)
                            .vertical_alignment(VerticalAlignment::Center),
                        Button::new()
                            .automation_name("Use observed change")
                            .grid_column(1)
                            .is_enabled(idle && matches!(self.observed, Some(Ok(_))))
                            .on_click(ctx.callback(move |_| {
                                send(Request::UseObserved(use_observed.clone()))
                            }))
                            .content("Use observed change"),
                    )),
            ),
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
                            .is_enabled(idle && updated.is_ok())
                            .on_click(ctx.callback(move |_| send(Request::Apply(apply.clone()))))
                            .content("Apply limit"),
                    )),
            ),
            detail("limit-help", help),
        ]);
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
