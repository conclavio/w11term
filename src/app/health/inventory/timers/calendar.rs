use super::*;

pub(super) struct Preview {
    pub visit: Arc<()>,
    pub requested: bool,
    pub error: Option<String>,
    rules: Vec<String>,
    selected: usize,
    dates: Option<Vec<DateTime<Utc>>>,
}

impl Preview {
    pub(super) fn prepare_for_sibling(&mut self) -> bool {
        if self.requested || self.error.is_some() || self.dates.is_none() {
            return false;
        }
        self.visit = Arc::new(());
        true
    }

    pub(super) fn new(reading: &SystemdTimerDetails) -> Option<Self> {
        let rules: Vec<_> = reading.calendar_rules().map(str::to_owned).collect();
        if rules.is_empty() {
            return None;
        }
        Some(Self {
            visit: Arc::new(()),
            requested: true,
            error: None,
            rules,
            selected: 0,
            dates: None,
        })
    }

    pub(super) fn expression(&self) -> &str {
        &self.rules[self.selected]
    }

    pub(super) fn select(&mut self, index: usize) {
        if index >= self.rules.len() || index == self.selected {
            return;
        }
        self.selected = index;
        self.dates = None;
        self.error = None;
        self.requested = true;
    }

    pub(super) fn finish(&mut self, result: Result<Data, String>) {
        match result {
            Ok(Data::CalendarOccurrences(dates)) => {
                self.dates = Some(dates);
                self.error = None;
            }
            Err(error) => self.error = Some(error),
            _ => {}
        }
    }

    pub(super) fn fields(
        &self,
        timer: &str,
        pending: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> Vec<KeyedView> {
        let loading = self.requested || pending;
        let mut fields = vec![
            KeyedView::new("calendar-timer", detail(timer, "Next calendar occurrences")),
            KeyedView::new(
                "calendar-context",
                caption(
                    "Calendar matches in Windows local time. Timer delays and other rules can affect when it fires.",
                ),
            ),
        ];
        let rule: View = if self.rules.len() == 1 {
            caption(&diagnostics::safe_text(self.expression()))
                .is_text_selection_enabled(true)
                .into()
        } else {
            let visit = self.visit.clone();
            ComboBox::new()
                .automation_name("Calendar rule")
                .horizontal_alignment(HorizontalAlignment::Stretch)
                .items_source(self.rules.iter().map(|rule| diagnostics::safe_text(rule)))
                .selected_index(Some(self.selected))
                .is_enabled(!loading)
                .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                    index.map_or(Message::ControlIdle, |index| {
                        message(super::super::Action::TimerCalendar(
                            visit.clone(),
                            CalendarAction::Select(index),
                        ))
                    })
                }))
                .into()
        };
        fields.push(KeyedView::new("calendar-rule", rule));
        if loading {
            fields.push(KeyedView::new(
                "calendar-loading",
                caption("Calculating calendar occurrences…"),
            ));
        }
        if let Some(error) = &self.error {
            let error = triage::display_output(error);
            let error = if self.dates.is_some() {
                format!("Previous preview · {error}")
            } else {
                error
            };
            fields.push(KeyedView::new("calendar-error", caption(&error)));
        }
        if let Some(dates) = &self.dates {
            if dates.is_empty() {
                fields.push(KeyedView::new(
                    "calendar-empty",
                    caption("This calendar rule has no upcoming occurrences"),
                ));
            }
            fields.extend(dates.iter().enumerate().map(|(index, time)| {
                KeyedView::new(
                    format!("calendar-match:{index}"),
                    caption(&inspection::local_time(*time)).is_text_selection_enabled(true),
                )
            }));
        }
        fields
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sibling_keeps_the_selected_occurrences_and_retires_old_rule_callbacks() {
        let old = Arc::new(());
        let mut preview = Preview {
            visit: old.clone(),
            requested: false,
            error: None,
            rules: vec!["daily".into(), "weekly".into()],
            selected: 1,
            dates: Some(vec![DateTime::UNIX_EPOCH]),
        };
        assert!(preview.prepare_for_sibling());
        assert!(!Arc::ptr_eq(&old, &preview.visit));
        assert_eq!(preview.expression(), "weekly");
        assert_eq!(preview.dates.as_deref().unwrap(), [DateTime::UNIX_EPOCH]);
        preview.finish(Err("refresh failed".into()));
        assert!(!preview.prepare_for_sibling());
        preview.select(0);
        assert!(!preview.prepare_for_sibling());
        preview.requested = false;
        assert!(!preview.prepare_for_sibling());
    }
}
