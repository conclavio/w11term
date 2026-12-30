use super::*;
mod logs;
pub use logs::Request;
pub(super) use w11term::events::HealthSpike as Hit;
use w11term::ssh::health::PressureSeries;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Metric {
    Cpu,
    Core,
    Ram,
    Swap,
    Root,
    Oom,
    Pressure(PressureSeries),
}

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

impl Metric {
    fn limits(self) -> &'static [u16] {
        match self {
            Self::Oom => &[],
            Self::Pressure(_) => PRESSURE_LIMITS,
            _ => LIMITS,
        }
    }

    fn label(self) -> String {
        match self {
            Self::Cpu => "Total CPU",
            Self::Core => "Any CPU core",
            Self::Ram => "RAM used",
            Self::Swap => "Swap used",
            Self::Root => "Root disk used",
            Self::Oom => "New OOM kill",
            Self::Pressure(series) => return format!("PSI · {}", series.label()),
        }
        .into()
    }
}

#[derive(Clone, Copy)]
pub(super) struct Rule {
    metric: Metric,
    limit_bp: u16,
}

impl Rule {
    fn waiting_label(self, reading: Option<&Reading>) -> String {
        let mut label = format!("Watching · {}", self.description());
        if let Metric::Pressure(series) = self.metric
            && let Some(sample) = reading
            && series.readings(&sample.snapshot.pressure).is_none()
        {
            label.push_str(" · No reading");
        }
        label
    }

    fn description(self) -> String {
        match self.metric {
            Metric::Oom => self.metric.label(),
            Metric::Pressure(series) => format!(
                "{} · 10 s ≥ {}%",
                series.label(),
                f64::from(self.limit_bp) / 100.
            ),
            _ => format!("{} ≥ {}%", self.metric.label(), self.limit_bp / 100),
        }
    }

    fn check(self, reading: &Reading) -> Option<Hit> {
        let memory = &reading.snapshot.memory;
        let percentage = match self.metric {
            Metric::Cpu => reading.cpu,
            Metric::Core => return self.busiest(&reading.core_usage),
            Metric::Ram => resource_history::MemoryUsage::new(memory).ram,
            Metric::Swap => resource_history::MemoryUsage::new(memory).swap,
            Metric::Root => reading.root_used_percent(),
            Metric::Pressure(series) => return self.pressure(series, &reading.snapshot.pressure),
            // The history and the journal link retain older incidents. Only a
            // change between these two comparable probes should stop sampling.
            Metric::Oom => {
                let before = reading.previous_snapshot.as_ref()?;
                let kills = reading.snapshot.oom_kill_delta(before)?;
                return (kills > 0).then_some(Hit::Oom { count: kills });
            }
        };
        self.percentage(percentage, None)
    }

    fn pressure(
        self,
        series: PressureSeries,
        data: &w11term::ssh::health::PressureStalls,
    ) -> Option<Hit> {
        let basis_points = series.ten_second_basis_points(data)?;
        (basis_points >= self.limit_bp).then_some(Hit::Pressure {
            series,
            basis_points,
            limit_basis_points: self.limit_bp,
        })
    }

    fn busiest(self, cores: &[(u32, Option<u8>)]) -> Option<Hit> {
        let (id, usage) = cores
            .iter()
            .filter_map(|&(id, value)| Some((id, value?)))
            .max_by_key(|&(id, usage)| (usage, std::cmp::Reverse(id)))?;
        self.percentage(Some(usage), Some(id))
    }

    fn percentage(self, percentage: Option<u8>, core: Option<u32>) -> Option<Hit> {
        let limit = (self.limit_bp / 100) as u8;
        let percent = percentage.filter(|&value| value >= limit)?;
        Some(match self.metric {
            Metric::Cpu => Hit::Cpu { percent, limit },
            Metric::Core => Hit::Core {
                core: core?,
                percent,
                limit,
            },
            Metric::Ram => Hit::Ram { percent, limit },
            Metric::Swap => Hit::Swap { percent, limit },
            Metric::Root => Hit::Root { percent, limit },
            Metric::Oom | Metric::Pressure(_) => return None,
        })
    }
}

impl Reading {
    pub(super) fn root_used_percent(&self) -> Option<u8> {
        self.snapshot
            .mounts
            .iter()
            .rev()
            .find(|item| item.path.is_root())
            .and_then(|item| item.space.as_ref())
            .and_then(|space| space.used_percent())
    }
}

#[derive(Default)]
pub(super) enum Watch {
    #[default]
    Off,
    Editing(Rule),
    Waiting(Rule),
    Held(Hit),
}

#[derive(Clone, Copy)]
pub enum Edit {
    Open,
    Choose(Metric),
    Limit(Metric, u16),
    Arm,
    Cancel,
}

impl Watch {
    pub(super) fn edit(&mut self, edit: Edit) {
        match (&mut *self, edit) {
            (Self::Off, Edit::Open) => {
                *self = Self::Editing(Rule {
                    metric: Metric::Cpu,
                    limit_bp: 9000,
                })
            }
            (Self::Waiting(rule), Edit::Open) => *self = Self::Editing(*rule),
            (Self::Editing(rule), Edit::Choose(metric)) => {
                let pressure = matches!(metric, Metric::Pressure(_));
                if pressure != matches!(rule.metric, Metric::Pressure(_)) {
                    rule.limit_bp = if pressure { 500 } else { 9000 };
                }
                rule.metric = metric;
            }
            (Self::Editing(rule), Edit::Limit(metric, value))
                if rule.metric == metric && metric.limits().contains(&value) =>
            {
                rule.limit_bp = value
            }
            (Self::Editing(rule), Edit::Arm) => *self = Self::Waiting(*rule),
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
        let Self::Waiting(rule) = self else {
            return None;
        };
        let hit = rule.check(reading)?;
        *self = Self::Held(hit);
        Some(hit)
    }
}

impl Panel {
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
                View::component::<logs::Logs>(logs::Input {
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
            .grid_column(if matches!(self.spike, Watch::Editing(_)) {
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
            Watch::Waiting(rule) => Some(KeyedView::new(
                "waiting-spike",
                Grid::new()
                    .columns([GridLength::STAR, GridLength::Auto])
                    .children((
                        caption(&rule.waiting_label(self.reading.as_ref()))
                            .vertical_alignment(VerticalAlignment::Center),
                        cancel,
                    )),
            )),
            Watch::Editing(rule) => {
                let metric = ComboBox::new()
                    .automation_name("Health watch metric")
                    .horizontal_alignment(HorizontalAlignment::Stretch)
                    .items_source(METRICS.map(Metric::label))
                    .selected_index(METRICS.iter().position(|&m| m == rule.metric))
                    .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                        index
                            .and_then(|i| METRICS.get(i))
                            .map_or(Message::ControlIdle, |&metric| {
                                message(Edit::Choose(metric))
                            })
                    }));
                let limits = rule.metric.limits();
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
    fn pressure_uses_only_the_selected_ten_second_series_at_full_precision() {
        use w11term::ssh::health::{PressureStalls, ResourceStalls};
        let data = PressureStalls {
            cpu_some: Some([0.49, 80., 90.]),
            memory: ResourceStalls {
                some: Some([0.5, 0., 0.]),
                full: None,
            },
            io: ResourceStalls {
                some: Some([9.75, 0., 0.]),
                full: Some([0., 100., 100.]),
            },
        };
        for (series, expected) in
            PressureSeries::ALL
                .into_iter()
                .zip([None, Some(50), None, Some(975), None])
        {
            let rule = Rule {
                metric: Metric::Pressure(series),
                limit_bp: 50,
            };
            assert_eq!(
                rule.pressure(series, &data),
                expected.map(|basis_points| Hit::Pressure {
                    series,
                    basis_points,
                    limit_basis_points: 50,
                })
            );
        }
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
        assert!(matches!(watch, Watch::Editing(Rule { limit_bp: 500, .. })));
        watch.edit(Edit::Limit(pressure, 25));
        watch.edit(Edit::Choose(Metric::Pressure(PressureSeries::MemorySome)));
        assert!(matches!(watch, Watch::Editing(Rule { limit_bp: 25, .. })));
        watch.edit(Edit::Choose(Metric::Ram));
        watch.edit(Edit::Limit(pressure, 25));
        assert!(matches!(watch, Watch::Editing(Rule { limit_bp: 9000, .. })));
    }

    #[test]
    fn percent_limits_include_equality_but_never_missing_data() {
        let rule = Rule {
            metric: Metric::Ram,
            limit_bp: 7500,
        };
        assert!(rule.percentage(None, None).is_none());
        assert!(rule.percentage(Some(74), None).is_none());
        assert_eq!(
            rule.percentage(Some(75), None).unwrap().description(),
            "RAM used 75% · Limit 75%"
        );
        assert!(rule.percentage(Some(100), None).is_some());
    }

    #[test]
    fn a_single_hot_core_is_enough_and_ties_use_the_lowest_core_id() {
        let rule = Rule {
            metric: Metric::Core,
            limit_bp: 9500,
        };
        assert!(rule.busiest(&[]).is_none());
        assert!(rule.busiest(&[(0, None), (2, Some(94))]).is_none());
        let hit = rule
            .busiest(&[(12, Some(99)), (3, Some(99)), (1, None), (0, Some(5))])
            .unwrap();
        assert_eq!(hit.description(), "CPU 3 99% · Limit 95%");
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
        assert!(matches!(watch, Watch::Waiting(_)));
        watch.edit(Edit::Open);
        assert!(matches!(
            watch,
            Watch::Editing(Rule {
                metric: Metric::Swap,
                limit_bp: 5000
            })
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
        assert!(matches!(panel.spike, Watch::Waiting(_)));
        assert_eq!(panel.spike_source().unwrap().pane, 2);
        panel.select_live(first, "u@host".into(), 12);
        assert!(matches!(panel.spike, Watch::Off));
        panel.set_sampling_paused(true);
        assert!(panel.spike_source().is_none());
    }
}
