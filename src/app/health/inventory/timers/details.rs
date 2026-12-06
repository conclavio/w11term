use super::*;

pub(super) struct Inspector {
    pub(super) visit: Arc<()>,
    pub(super) name: String,
    pub(super) requested: bool,
    pub(super) reading: Option<Box<SystemdTimerDetails>>,
    pub(super) error: Option<String>,
    pub(super) calendar: Option<calendar::Preview>,
}

impl Inspector {
    pub(super) fn new(name: String) -> Self {
        Self {
            visit: Arc::new(()),
            name,
            requested: true,
            reading: None,
            error: None,
            calendar: None,
        }
    }

    pub(super) fn configuration_location<'a>(&self, path: &'a str) -> Option<(&'a str, &'a str)> {
        if self.requested || self.error.is_some() {
            return None;
        }
        self.reading.as_ref()?.configuration_location(path)
    }

    pub(super) fn journal_unit(&self) -> Option<TimerUnit> {
        if self.error.is_some() {
            return None;
        }
        TimerUnit::parse_instance(&self.reading.as_ref()?.timer.name).ok()
    }

    pub(super) fn control_target(&self) -> Option<TimerControlTarget> {
        if self.error.is_some() {
            return None;
        }
        self.reading.as_ref()?.control_target()
    }

    pub(super) fn fields(
        &self,
        pending: bool,
        files_allowed: bool,
        change_allowed: bool,
        service: Option<&ServiceUnit>,
        ctx: &ViewContext<TerminalApp>,
    ) -> Vec<KeyedView> {
        let description = self
            .reading
            .as_ref()
            .and_then(|reading| reading.description.as_deref());
        let mut body = vec![KeyedView::new(
            "timer-name",
            detail(
                &self.name,
                &description.map_or_else(String::new, diagnostics::safe_text),
            ),
        )];
        let loading = self.requested || pending;
        if loading {
            body.push(KeyedView::new(
                "loading",
                caption("Reading systemd timer details…"),
            ));
        }
        if let Some(error) = &self.error {
            let error = triage::display_output(error);
            let label = if self.reading.is_some() {
                format!("Previous result · {error}")
            } else {
                error
            };
            body.push(KeyedView::new("error", caption(&label)));
        }
        let Some(reading) = &self.reading else {
            return body;
        };
        let [next, last] = timer_times(&reading.timer);
        body.extend([
            KeyedView::new("next", caption(&next)),
            KeyedView::new("last", caption(&last)),
        ]);
        if self.journal_unit().is_some() {
            let visit = self.visit.clone();
            body.push(KeyedView::new(
                "timer-journal",
                Button::new()
                    .style(ButtonStyle::Subtle)
                    .horizontal_alignment(HorizontalAlignment::Left)
                    .is_enabled(!loading)
                    .on_click(ctx.callback(move |_| {
                        message(super::super::Action::OpenTimerUnitJournal(visit.clone()))
                    }))
                    .content("Timer journal"),
            ));
        }
        body.extend(activations(
            &reading.timer,
            &self.visit,
            service.is_none(),
            !loading,
            ctx,
        ));
        if self.error.is_none()
            && let Some(trigger) = reading.timer.last
            && LogRange::around_sample(trigger).is_some()
        {
            body.extend(reading.timer.activates.iter().filter_map(|activation| {
                let unit = activation
                    .service
                    .as_ref()
                    .filter(|unit| service.is_none_or(|service| *unit == service))?;
                let visit = self.visit.clone();
                let timer = self.name.clone();
                let unit = unit.clone();
                Some(KeyedView::new(
                    format!("trigger-journal:{}", unit.name()),
                    Button::new()
                        .style(ButtonStyle::Subtle)
                        .horizontal_alignment(HorizontalAlignment::Left)
                        .is_enabled(!loading)
                        .automation_name(format!("Journal around last trigger for {}", unit.name()))
                        .on_click(ctx.callback(move |_| {
                            message(super::super::Action::OpenTimerJournal {
                                visit: visit.clone(),
                                timer: timer.clone(),
                                unit: unit.clone(),
                                trigger: Some(trigger),
                            })
                        }))
                        .content("Journal around last trigger"),
                ))
            }));
        }
        let runtime = [
            ("Load state", reading.load.as_deref()),
            ("Active state", reading.active.as_deref()),
            ("Substate", reading.sub.as_deref()),
            ("Timer result", reading.result.as_deref()),
            ("Unit file state", reading.unit_state.as_deref()),
        ]
        .into_iter()
        .filter_map(|(label, value)| Some(format!("{label} · {}", value?)))
        .collect();
        body.push(inspection::group(
            "timer",
            "Runtime",
            runtime,
            "No runtime information reported",
        ));
        if let Some(timer) = self.control_target() {
            body.push(KeyedView::new(
                "timer-controls",
                inventory_control::buttons(
                    &self.visit,
                    &inventory_control::ControlTarget::Timer(timer),
                    change_allowed && !loading,
                    ctx,
                ),
            ));
        }
        let yes_no = |value: Option<bool>| value.map(|value| if value { "Yes" } else { "No" });
        let schedule = reading
            .rules
            .iter()
            .map(|(directive, expression)| format!("{directive} · {expression}"))
            .chain(
                [
                    ("Accuracy window", reading.accuracy.as_deref()),
                    ("Randomized delay", reading.randomized_delay.as_deref()),
                    ("Persistent", yes_no(reading.persistent)),
                    ("Wake system", yes_no(reading.wake_system)),
                    ("On clock change", yes_no(reading.on_clock_change)),
                    ("On time zone change", yes_no(reading.on_timezone_change)),
                ]
                .into_iter()
                .filter_map(|(label, value)| Some(format!("{label} · {}", value?))),
            )
            .collect();
        body.push(inspection::group(
            "timer",
            "Schedule",
            schedule,
            "No scheduling rules reported",
        ));
        if self.error.is_none() && reading.calendar_rules().next().is_some() {
            let visit = self.visit.clone();
            body.push(KeyedView::new(
                "timer-calendar-preview",
                Button::new()
                    .style(ButtonStyle::Subtle)
                    .horizontal_alignment(HorizontalAlignment::Left)
                    .is_enabled(!loading)
                    .on_click(ctx.callback(move |_| {
                        message(super::super::Action::TimerCalendar(
                            visit.clone(),
                            CalendarAction::Open,
                        ))
                    }))
                    .content("Preview calendar"),
            ));
        }
        let files = reading
            .unit_file
            .iter()
            .map(|path| format!("Unit file · {path}"))
            .chain(
                reading
                    .drop_in_paths
                    .iter()
                    .flatten()
                    .map(|path| format!("Drop-in · {path}")),
            )
            .collect();
        body.push(inspection::group(
            "timer",
            "Configuration",
            files,
            "No configuration files reported",
        ));
        body.extend(inspection::configuration_actions(
            &self.visit,
            reading.unit_file.as_deref(),
            reading.drop_in_paths.as_deref(),
            !loading && files_allowed,
            |path| self.configuration_location(path).is_some(),
            ctx,
        ));
        body
    }
}
