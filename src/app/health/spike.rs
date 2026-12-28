use super::*;
mod logs;
pub use logs::Request;
pub(super) use w11term::events::HealthSpike as Hit;
pub use w11term::ssh::health::spike::Metric;
use w11term::ssh::health::{PressureSeries, spike::Rule};

const METRICS: [Metric; 11] = [
    Metric::Cpu,
    Metric::Core,
    Metric::Ram,
    Metric::Swap,
    Metric::Root,
    Metric::Oom,
    Metric::Pressure(PressureSeries::CpuSome),
    Metric::Pressure(PressureSeries::MemorySome),
    Metric::Pressure(PressureSeries::MemoryFull),
    Metric::Pressure(PressureSeries::IoSome),
    Metric::Pressure(PressureSeries::IoFull),
];
// Keep the fractional PSI choices exact, including values under one percent.
const LIMITS: &[u16] = &[
    100, 500, 1000, 2000, 2500, 3000, 4000, 5000, 6000, 7000, 7500, 8000, 8500, 9000, 9500, 9900,
    10000,
];
const PRESSURE_LIMITS: &[u16] = &[
    10, 25, 50, 100, 200, 500, 1000, 1500, 2000, 2500, 5000, 7500, 9000, 10000,
];

fn limits(metric: Metric) -> &'static [u16] {
    match metric {
        Metric::Oom => &[],
        Metric::Pressure(_) => PRESSURE_LIMITS,
        _ => LIMITS,
    }
}

fn label(metric: Metric) -> String {
    match metric {
        Metric::Cpu => "Total CPU",
        Metric::Core => "Any CPU core",
        Metric::Ram => "RAM used",
        Metric::Swap => "Swap used",
        Metric::Root => "Root disk used",
        Metric::Oom => "New OOM kill",
        Metric::Pressure(series) => return format!("PSI · {}", series.label()),
    }
    .into()
}

fn waiting_label(rule: Rule, reading: Option<&Reading>) -> String {
    let mut label = format!("Watching · {}", description(rule));
    if let Metric::Pressure(series) = rule.metric
        && let Some(sample) = reading
        && series.readings(&sample.snapshot.pressure).is_none()
    {
        label.push_str(" · No reading");
    }
    label
}

fn description(rule: Rule) -> String {
    match rule.metric {
        Metric::Oom => label(rule.metric),
        Metric::Pressure(series) => format!(
            "{} · 10 s ≥ {}%",
            series.label(),
            f64::from(rule.limit_bp) / 100.
        ),
        _ => format!("{} ≥ {}%", label(rule.metric), rule.limit_bp / 100),
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct WatchOptions {
    across_tabs: bool,
    processes: bool,
}

#[derive(Default)]
pub(super) enum Watch {
    #[default]
    Off,
    Editing(Rule, WatchOptions),
    Waiting(Rule, WatchOptions),
    Held(Hit),
}

#[derive(Clone, Copy)]
pub enum Edit {
    Open,
    Choose(Metric),
    Limit(Metric, u16),
    AcrossTabs(bool),
    Processes(bool),
    Arm,
    Cancel,
}

impl Watch {
    pub(super) fn across_tabs(&self) -> bool {
        matches!(self, Self::Waiting(_, options) if options.across_tabs)
    }

    pub(super) fn process_scope(&self) -> ProcessScope {
        if matches!(self, Self::Waiting(_, options) if options.processes) {
            ProcessScope::Storage
        } else {
            ProcessScope::None
        }
    }

    pub(super) fn background_label(&self, reading: Option<&Reading>) -> Option<String> {
        let Self::Waiting(
            rule,
            WatchOptions {
                across_tabs: true, ..
            },
        ) = *self
        else {
            return None;
        };
        Some(waiting_label(rule, reading))
    }

    pub(super) fn edit(&mut self, edit: Edit) {
        match (&mut *self, edit) {
            (Self::Off, Edit::Open) => {
                *self = Self::Editing(
                    Rule {
                        metric: Metric::Cpu,
                        limit_bp: 9000,
                    },
                    WatchOptions::default(),
                )
            }
            (Self::Waiting(rule, options), Edit::Open) => *self = Self::Editing(*rule, *options),
            (Self::Editing(_, options), Edit::AcrossTabs(value)) => options.across_tabs = value,
            (Self::Editing(_, options), Edit::Processes(value)) => options.processes = value,
            (Self::Editing(rule, _), Edit::Choose(metric)) => {
                let pressure = matches!(metric, Metric::Pressure(_));
                if pressure != matches!(rule.metric, Metric::Pressure(_)) {
                    rule.limit_bp = if pressure { 500 } else { 9000 };
                }
                rule.metric = metric;
            }
            (Self::Editing(rule, _), Edit::Limit(metric, value))
                if rule.metric == metric && limits(metric).contains(&value) =>
            {
                rule.limit_bp = value
            }
            (Self::Editing(rule, options), Edit::Arm) => *self = Self::Waiting(*rule, *options),
            (_, Edit::Cancel) => self.cancel_wait(),
            _ => {}
        }
    }

    pub(super) fn cancel_wait(&mut self) {
        if !matches!(self, Self::Held(_)) {
            *self = Self::Off;
        }
    }

    pub(super) fn release(&mut self) {
        if matches!(self, Self::Held(_)) {
            *self = Self::Off;
        }
    }

    pub(super) fn observe(&mut self, reading: &Reading) -> Option<Hit> {
        let Self::Waiting(rule, _) = self else {
            return None;
        };
        let hit = rule.check(
            &reading.snapshot,
            reading.previous_snapshot.as_deref(),
            reading.cpu,
            &reading.core_usage,
        )?;
        *self = Self::Held(hit);
        Some(hit)
    }
}

impl Panel {
    pub(super) fn edit_spike(&mut self, edit: Edit) {
        let previous = self.process_scope();
        self.spike.edit(edit);
        if self.spike.process_scope() == ProcessScope::Storage
            && self
                .pending
                .as_ref()
                .is_some_and(|p| p.processes != ProcessScope::Storage)
        {
            // A probe begun before opting in cannot satisfy the request.
            self.pending = None;
        }
        self.adjust_process_sampling(previous);
    }

    pub(super) fn spike_source(&self) -> Option<flame_graph::Connection> {
        let Connection { pane, generation } = self.connection?;
        (self.section() == Some(Section::Overview) && !self.sampling.paused())
            .then_some(flame_graph::Connection { pane, generation })
    }

    pub(super) fn spike_view(&self, ctx: &ViewContext<TerminalApp>) -> Option<KeyedView> {
        let connection = self.connection?;
        if let Watch::Held(hit) = self.spike {
            return Some(KeyedView::new(
                "held-spike",
                View::component::<logs::Actions>(logs::Input {
                    source: connection,
                    sample: Arc::downgrade(&self.reading.as_ref()?.snapshot),
                    hit,
                    sender: ctx.sender(),
                }),
            ));
        }
        let source = self.spike_source()?;
        let message = move |edit| Message::Health(Action::Spike(source, edit));
        let cancel = title_tools::button("Cancel health watch")
            .grid_column(if matches!(self.spike, Watch::Editing(..)) {
                2
            } else {
                1
            })
            .width(30.)
            .height(28.)
            .on_click(ctx.callback(move |_| message(Edit::Cancel)))
            .content(
                FontIcon::new()
                    .glyph("\u{e711}")
                    .tooltip_with(title_tools::below("Cancel health watch")),
            );
        match self.spike {
            Watch::Waiting(rule, options) => Some(KeyedView::new(
                "waiting-spike",
                Grid::new()
                    .columns([GridLength::STAR, GridLength::Auto])
                    .children((
                        caption(&format!(
                            "{}{}",
                            waiting_label(rule, self.reading.as_ref()),
                            if options.across_tabs {
                                " · Across tabs"
                            } else {
                                ""
                            }
                        ))
                        .vertical_alignment(VerticalAlignment::Center),
                        cancel,
                    )),
            )),
            Watch::Editing(rule, options) => {
                let metric = ComboBox::new()
                    .automation_name("Health watch metric")
                    .horizontal_alignment(HorizontalAlignment::Stretch)
                    .items_source(METRICS.map(label))
                    .selected_index(METRICS.iter().position(|&m| m == rule.metric))
                    .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                        index
                            .and_then(|i| METRICS.get(i))
                            .map_or(Message::ControlIdle, |&metric| {
                                message(Edit::Choose(metric))
                            })
                    }));
                let limits = limits(rule.metric);
                let threshold: View = if limits.is_empty() {
                    View::empty()
                } else {
                    ComboBox::new()
                        .grid_column(1)
                        .automation_name("Health watch threshold")
                        .items_source(
                            limits
                                .iter()
                                .map(|&n| format!("≥ {}%", f64::from(n) / 100.)),
                        )
                        .selected_index(limits.iter().position(|&n| n == rule.limit_bp))
                        .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                            index
                                .and_then(|i| limits.get(i))
                                .map_or(Message::ControlIdle, |&n| {
                                    message(Edit::Limit(rule.metric, n))
                                })
                        }))
                        .into()
                };
                Some(KeyedView::new(
                    "edit-spike",
                    StackPanel::new().spacing(6.).children((
                        Grid::new()
                            .columns([GridLength::STAR, GridLength::Auto])
                            .column_spacing(6.)
                            .children((metric, threshold)),
                        CheckBox::new()
                            .automation_name("Include process CPU, memory and I/O")
                            .is_checked(options.processes)
                            .on_is_checked_changed(
                                ctx.callback(move |enabled| message(Edit::Processes(enabled))),
                            )
                            .content("Include process CPU, memory and I/O"),
                        CheckBox::new()
                            .automation_name("Keep watching across tabs")
                            .is_enabled(self.recent.has_watch_slot())
                            .is_checked(options.across_tabs)
                            .on_is_checked_changed(
                                ctx.callback(move |enabled| message(Edit::AcrossTabs(enabled))),
                            )
                            .content(if self.recent.has_watch_slot() {
                                "Keep watching across tabs"
                            } else {
                                "Three background watches active"
                            }),
                        Grid::new()
                            .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
                            .column_spacing(4.)
                            .children((
                                caption(match rule.metric {
                                    Metric::Pressure(
                                        PressureSeries::MemoryFull | PressureSeries::IoFull,
                                    ) => "10 s average · All active tasks stalled",
                                    Metric::Pressure(_) => {
                                        "10 s average · At least one task stalled"
                                    }
                                    _ => "Pause on the next matching sample",
                                })
                                .vertical_alignment(VerticalAlignment::Center),
                                Button::new()
                                    .grid_column(1)
                                    .automation_name("Start health watch")
                                    .on_click(ctx.callback(move |_| message(Edit::Arm)))
                                    .content("Watch"),
                                cancel,
                            )),
                    )),
                ))
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requesting_process_evidence_retires_a_light_probe_only_when_armed() {
        let mut panel = Panel::default();
        let (cancel, mut receiver) = oneshot::channel();
        panel.pending = Some(Pending {
            source: Connection {
                pane: 1,
                generation: 2,
            },
            ticket: Arc::new(()),
            _cancel: cancel,
            processes: ProcessScope::None,
            slot_at: Instant::now(),
            started_at: chrono::Local::now().fixed_offset(),
        });
        panel.edit_spike(Edit::Open);
        panel.edit_spike(Edit::Processes(true));
        assert!(panel.pending.is_some() && panel.process_scope() == ProcessScope::None);
        panel.edit_spike(Edit::Arm);
        assert!(panel.pending.is_none() && panel.process_scope() == ProcessScope::Storage);
        assert!(matches!(
            receiver.try_recv(),
            Err(oneshot::error::TryRecvError::Closed)
        ));
        panel.edit_spike(Edit::Open);
        assert!(panel.process_scope() == ProcessScope::None);
        panel.edit_spike(Edit::Arm);
        assert!(panel.process_scope() == ProcessScope::Storage);
        panel.edit_spike(Edit::Cancel);
        assert!(panel.process_scope() == ProcessScope::None);
    }

    #[test]
    fn switching_scales_does_not_accept_callbacks_from_an_old_threshold_picker() {
        let mut watch = Watch::Off;
        let pressure = Metric::Pressure(PressureSeries::IoFull);
        for edit in [
            Edit::Open,
            Edit::Choose(pressure),
            Edit::Limit(Metric::Cpu, 9000),
        ] {
            watch.edit(edit);
        }
        assert!(matches!(
            watch,
            Watch::Editing(Rule { limit_bp: 500, .. }, _)
        ));
        watch.edit(Edit::Limit(pressure, 25));
        watch.edit(Edit::Choose(Metric::Pressure(PressureSeries::MemorySome)));
        assert!(matches!(
            watch,
            Watch::Editing(Rule { limit_bp: 25, .. }, _)
        ));
        watch.edit(Edit::Choose(Metric::Ram));
        watch.edit(Edit::Limit(pressure, 25));
        assert!(matches!(
            watch,
            Watch::Editing(Rule { limit_bp: 9000, .. }, _)
        ));
    }

    #[test]
    fn edits_disarm_and_stale_start_cannot_restore_a_canceled_watch() {
        let mut watch = Watch::Off;
        for edit in [
            Edit::Open,
            Edit::Choose(Metric::Swap),
            Edit::Limit(Metric::Swap, 5000),
            Edit::Arm,
        ] {
            watch.edit(edit);
        }
        watch.release();
        assert!(matches!(
            watch,
            Watch::Waiting(
                _,
                WatchOptions {
                    across_tabs: false,
                    ..
                }
            )
        ));
        watch.edit(Edit::Open);
        assert!(matches!(
            watch,
            Watch::Editing(
                Rule {
                    metric: Metric::Swap,
                    limit_bp: 5000
                },
                WatchOptions {
                    across_tabs: false,
                    ..
                }
            )
        ));
        watch.edit(Edit::Cancel);
        watch.edit(Edit::Arm);
        assert!(matches!(watch, Watch::Off));
        watch = Watch::Held(Hit::Oom { count: 1 });
        watch.cancel_wait();
        assert!(matches!(watch, Watch::Held(_)));
        watch.release();
        assert!(matches!(watch, Watch::Off));
    }

    #[test]
    fn pending_watch_only_follows_shells_of_one_verified_transport() {
        let mut panel = Panel {
            open: true,
            ..Panel::default()
        };
        let first = Connection {
            pane: 1,
            generation: 1,
        };
        let second = Connection {
            pane: 2,
            generation: 2,
        };
        panel.select_live(first, "u@host".into(), 11);
        panel.spike.edit(Edit::Open);
        panel.spike.edit(Edit::Arm);
        panel.suspend_live();
        assert!(panel.spike_source().is_none());
        panel.select_live(second, "u@host".into(), 11);
        assert!(matches!(
            panel.spike,
            Watch::Waiting(
                _,
                WatchOptions {
                    across_tabs: false,
                    ..
                }
            )
        ));
        assert_eq!(panel.spike_source().unwrap().pane, 2);
        panel.select_live(first, "u@host".into(), 12);
        assert!(matches!(panel.spike, Watch::Off));
        panel.set_sampling_paused(true);
        assert!(panel.spike_source().is_none());
    }
}
