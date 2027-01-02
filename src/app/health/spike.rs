use super::*;
pub(super) mod after_spike;
mod devices;
mod logs;
mod packets;
pub use logs::Request;
pub(super) use w11term::events::HealthSpike as Hit;
pub use w11term::ssh::health::spike::Metric;
use w11term::ssh::health::{
    BlockIoTiming, DiskUnit, Mount, PressureSeries,
    memory_activity::Metric as Activity,
    spike::{
        InterfaceKey, Limit, MountKey, Rule, Streak, format_free_limit, format_rate_limit,
        parse_activity_limit, parse_free_limit, parse_rate_limit, parse_wait_limit,
    },
};

const COUNTS: [u16; 5] = [1, 2, 3, 6, 12];
const AFTER_SECONDS: [u16; 4] = [0, 15, 30, 60];

const METRICS: [Metric; 24] = [
    Metric::Cpu,
    Metric::Core,
    Metric::Ram,
    Metric::RamAvailable,
    Metric::Swap,
    Metric::MemoryActivity(Activity::SwapIn),
    Metric::MemoryActivity(Activity::SwapOut),
    Metric::MemoryActivity(Activity::MajorFaults),
    Metric::Root,
    Metric::RootInodes,
    Metric::Mount(DiskUnit::Space, None),
    Metric::Mount(DiskUnit::Inodes, None),
    Metric::AnyDeviceBusy,
    Metric::DeviceReadWait(None),
    Metric::DeviceWriteWait(None),
    Metric::Oom,
    Metric::PacketProblems(None),
    Metric::NetworkRx(None),
    Metric::NetworkTx(None),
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

fn is_rate(metric: Metric) -> bool {
    matches!(metric, Metric::NetworkRx(_) | Metric::NetworkTx(_))
}

fn minimum_editor(metric: Metric) -> bool {
    is_rate(metric) || devices::is_wait(metric) || matches!(metric, Metric::MemoryActivity(_))
}

fn supports_streak(metric: Metric) -> bool {
    !matches!(metric, Metric::Oom | Metric::PacketProblems(_))
}

fn limits(metric: Metric) -> &'static [u16] {
    match metric {
        Metric::Oom
        | Metric::MemoryActivity(_)
        | Metric::PacketProblems(_)
        | Metric::NetworkRx(_)
        | Metric::NetworkTx(_)
        | Metric::DeviceReadWait(_)
        | Metric::DeviceWriteWait(_) => &[],
        Metric::Pressure(_) => PRESSURE_LIMITS,
        _ => LIMITS,
    }
}

fn label(metric: Metric) -> String {
    match metric {
        Metric::Cpu => "Total CPU",
        Metric::Core => "Any CPU core",
        Metric::Ram => "RAM used",
        Metric::RamAvailable => "RAM available",
        Metric::Swap => "Swap used",
        Metric::MemoryActivity(metric) => metric.label(),
        Metric::Root => "Root disk used",
        Metric::RootInodes => "Root inodes used",
        Metric::Mount(DiskUnit::Space, _) => "Mount disk used",
        Metric::Mount(DiskUnit::Inodes, _) => "Mount inodes used",
        Metric::Oom => "New OOM kill",
        Metric::PacketProblems(_) => "New packet errors or drops",
        Metric::NetworkRx(_) => "Network receive rate",
        Metric::NetworkTx(_) => "Network transmit rate",
        Metric::AnyDeviceBusy | Metric::DeviceBusy(_) => "Disk I/O busy",
        Metric::DeviceReadWait(_) => "Disk read wait",
        Metric::DeviceWriteWait(_) => "Disk write wait",
        Metric::Pressure(series) => return format!("PSI · {}", series.label()),
    }
    .into()
}

fn mount_path(mount: &Mount) -> String {
    w11term::diagnostic_text::approval_text_preview(&mount.path.display(), 120)
}

fn metric_choice(metric: Metric) -> Metric {
    match metric {
        Metric::Mount(unit, _) => Metric::Mount(unit, None),
        Metric::PacketProblems(_) => Metric::PacketProblems(None),
        Metric::NetworkRx(_) => Metric::NetworkRx(None),
        Metric::NetworkTx(_) => Metric::NetworkTx(None),
        metric => devices::with_device(metric, None),
    }
}

const FREE_CHOICES: [DiskUnit; 2] = [DiskUnit::Space, DiskUnit::Inodes];

fn free_label(unit: DiskUnit) -> &'static str {
    match unit {
        DiskUnit::Space => "Mount space available",
        DiskUnit::Inodes => "Mount inodes free",
    }
}

fn free_setting(rule: Rule) -> Option<(DiskUnit, u64)> {
    match (rule.metric, rule.limit) {
        (Metric::RamAvailable, Limit::AtMost(amount)) => Some((DiskUnit::Space, amount)),
        (Metric::Mount(unit, _), Limit::AtMost(amount)) => Some((unit, amount)),
        _ => None,
    }
}

fn measured(mount: &Mount, unit: DiskUnit, limit: Limit) -> bool {
    match limit {
        Limit::BasisPoints(_) => mount.watch_percent(unit).is_some(),
        Limit::AtMost(_) => mount.watch_free(unit).is_some(),
        Limit::BytesPerSecond(_) | Limit::Micros(_) | Limit::Activity(_) => false,
    }
}

fn can_arm(rule: Rule, sample: Option<&Snapshot>) -> bool {
    match rule.metric {
        Metric::Mount(unit, Some(key)) => sample
            .and_then(|snapshot| key.resolve(snapshot))
            .is_some_and(|mount| measured(mount, unit, rule.limit)),
        Metric::PacketProblems(Some(key)) => sample.is_some_and(|s| packets::measured(s, key)),
        Metric::AnyDeviceBusy => sample.is_some_and(|s| s.watch_devices().next().is_some()),
        Metric::DeviceBusy(key) | Metric::DeviceReadWait(key) | Metric::DeviceWriteWait(key) => {
            key.zip(sample).is_some_and(|(key, sample)| {
                key.resolve(sample).is_some() && devices::available(sample, rule.metric, key)
            })
        }
        Metric::NetworkRx(key) | Metric::NetworkTx(key) => key
            .zip(sample)
            .is_some_and(|(key, sample)| key.resolve(sample).is_some()),
        Metric::PacketProblems(None) | Metric::Mount(_, None) => false,
        _ => true,
    }
}

fn waiting_label(rule: Rule, options: WatchOptions, reading: Option<&Reading>) -> String {
    let mut label = match options.phase {
        Phase::Baseline | Phase::RecoveryBaseline => {
            format!("Taking a fresh baseline · {}", description(rule, "≥"))
        }
        Phase::Recovery => format!("Waiting for recovery · {}", description(rule, "<")),
        Phase::Watching => format!("Watching · {}", description(rule, "≥")),
    };
    let streak = options.streak;
    if matches!(options.phase, Phase::Watching) && streak.required() > 1 {
        label.push_str(&format!(
            " · {}/{} in a row",
            streak.matched(),
            streak.required()
        ));
    }
    if let Metric::Mount(unit, Some(key)) = rule.metric {
        if let Some(mount) = reading.and_then(|sample| key.resolve(&sample.snapshot)) {
            label.push_str(&format!(" · {}", mount_path(mount)));
            if !measured(mount, unit, rule.limit) {
                label.push_str(" · No reading");
            }
        } else {
            label.push_str(&format!(" · Mount {} unavailable", key.id()));
        }
    } else if metric_choice(rule.metric) == Metric::AnyDeviceBusy || devices::is_wait(rule.metric) {
        devices::status(&mut label, rule, options.phase, reading);
    } else if let Metric::PacketProblems(Some(key))
    | Metric::NetworkRx(Some(key))
    | Metric::NetworkTx(Some(key)) = rule.metric
    {
        if let Some(sample) = reading
            && let Some(name) = key.resolve(&sample.snapshot)
        {
            label.push_str(&format!(" · {}", packets::display(name)));
            if is_rate(rule.metric) {
                if !matches!(options.phase, Phase::Baseline | Phase::RecoveryBaseline) {
                    match rule.interface_rate(&sample.snapshot, sample.previous_snapshot.as_deref())
                    {
                        Some(rate) => label.push_str(&format!(" · Now {}/s", bytes(rate))),
                        None => label.push_str(" · Measuring"),
                    }
                }
            } else if !packets::measured(&sample.snapshot, key) {
                label.push_str(" · No packet counters");
            }
        } else {
            label.push_str(&format!(" · Interface {} unavailable", key.index()));
        }
    } else if reading.is_some_and(|sample| match rule.metric {
        Metric::MemoryActivity(_) => {
            !matches!(options.phase, Phase::Baseline | Phase::RecoveryBaseline)
                && rule
                    .activity_rate(&sample.snapshot, sample.previous_snapshot.as_deref())
                    .is_none()
        }
        Metric::Pressure(series) => series.readings(&sample.snapshot.pressure).is_none(),
        Metric::RootInodes => sample.snapshot.root_inodes().is_none(),
        _ => false,
    }) {
        label.push_str(" · No reading");
    }
    if options.after_seconds > 0 {
        label.push_str(&format!(" · {} s after spike", options.after_seconds));
    }
    label
}

fn description(rule: Rule, comparison: &str) -> String {
    let limit_bp = match rule.limit {
        Limit::Activity(value) => {
            if let Metric::MemoryActivity(metric) = rule.metric {
                return format!("{} {comparison} {}", metric.label(), metric.format(value));
            }
            return label(rule.metric);
        }
        Limit::Micros(value) => {
            return format!(
                "{} {comparison} {}",
                label(rule.metric),
                BlockIoTiming::format_wait(value)
            );
        }
        Limit::BytesPerSecond(value) => {
            return format!(
                "{} {comparison} {}",
                label(rule.metric),
                format_rate_limit(value)
            );
        }
        Limit::BasisPoints(value) => value,
        Limit::AtMost(value) => {
            let (name, unit) = match rule.metric {
                Metric::Mount(unit, _) => (free_label(unit).to_owned(), unit),
                Metric::RamAvailable => (label(rule.metric), DiskUnit::Space),
                _ => return label(rule.metric),
            };
            let sign = if comparison == "<" { ">" } else { "≤" };
            return format!("{name} {sign} {}", format_free_limit(unit, value));
        }
    };
    match rule.metric {
        Metric::Oom | Metric::PacketProblems(_) => label(rule.metric),
        Metric::Pressure(series) => format!(
            "{} · 10 s {comparison} {}%",
            series.label(),
            f64::from(limit_bp) / 100.
        ),
        _ => format!("{} {comparison} {}%", label(rule.metric), limit_bp / 100),
    }
}

#[derive(Clone, Copy, Default)]
enum Phase {
    #[default]
    Watching,
    Baseline,
    // Only a previously triggered gauge must cool down before another alert.
    RecoveryBaseline,
    Recovery,
}

#[derive(Clone, Copy, Default)]
pub(super) struct WatchOptions {
    phase: Phase,
    after_seconds: u16,
    across_tabs: bool,
    processes: bool,
    streak: Streak,
}

#[derive(Clone, Copy)]
pub(super) struct Trigger {
    pub(super) hit: Hit,
    pub(super) rule: Rule,
    pub(super) options: WatchOptions,
}

impl Trigger {
    fn can_rearm(self, recent: &recent::Connections) -> bool {
        !self.options.across_tabs || recent.has_watch_slot()
    }

    fn rearm(self) -> Watch {
        let mut options = self.options;
        options.streak.reset();
        // Interval measurements must exclude activity during the pause.
        options.phase = match self.rule.metric {
            Metric::Oom | Metric::PacketProblems(_) => Phase::Baseline,
            Metric::Cpu
            | Metric::Core
            | Metric::MemoryActivity(_)
            | Metric::NetworkRx(_)
            | Metric::NetworkTx(_)
            | Metric::AnyDeviceBusy
            | Metric::DeviceReadWait(_)
            | Metric::DeviceWriteWait(_)
            | Metric::DeviceBusy(_) => Phase::RecoveryBaseline,
            _ => Phase::Recovery,
        };
        Watch::Waiting(self.rule, options)
    }
}

#[derive(Default)]
pub(super) struct Draft {
    amount: String,
    scan: Option<Arc<()>>,
}

#[derive(Default)]
pub(super) enum Watch {
    #[default]
    Off,
    // Preserve partial and invalid text across samples. Only the parsed
    // value is copied to a running watch or retained incident.
    Editing(Rule, WatchOptions, Draft),
    Waiting(Rule, WatchOptions),
    Collecting(Trigger),
    Held(Trigger),
}

#[derive(Clone)]
pub enum Edit {
    Open,
    Choose(Metric),
    Free(DiskUnit),
    Amount(Metric, String),
    Minimum(Metric, String),
    Mount(DiskUnit, MountKey),
    Interface(Metric, InterfaceKey),
    Device(Metric, Metric),
    Limit(Metric, u16),
    Consecutive(Metric, u16),
    AcrossTabs(bool),
    AfterSeconds(u16),
    Processes(bool),
    Arm,
    Cancel,
}

impl Watch {
    pub(super) fn across_tabs(&self) -> bool {
        matches!(self, Self::Waiting(_, options) | Self::Collecting(Trigger {options, ..}) if options.across_tabs)
    }

    pub(super) fn process_scope(&self) -> ProcessScope {
        if matches!(self, Self::Waiting(_, options) | Self::Collecting(Trigger {options, ..}) if options.processes)
        {
            ProcessScope::Storage
        } else {
            ProcessScope::None
        }
    }

    pub(super) fn background_label(&self, reading: Option<&Reading>) -> Option<String> {
        if self.collecting() {
            return Some(format!(
                "Collecting · {}",
                reading?.after.as_ref()?.progress()
            ));
        }
        let Self::Waiting(rule, options) = *self else {
            return None;
        };
        options
            .across_tabs
            .then(|| waiting_label(rule, options, reading))
    }

    pub(super) fn reset_progress(&mut self) {
        if let Self::Waiting(_, options) = self {
            options.streak.reset();
        }
    }

    pub(super) fn edit(&mut self, edit: Edit) {
        match (&mut *self, edit) {
            (Self::Off, Edit::Open) => {
                *self = Self::Editing(
                    Rule {
                        metric: Metric::Cpu,
                        limit: Limit::BasisPoints(9000),
                    },
                    WatchOptions::default(),
                    Draft::default(),
                )
            }
            (Self::Waiting(rule, options), Edit::Open) => {
                options.streak.reset();
                options.phase = Phase::Watching;
                let text = if let Limit::BytesPerSecond(rate) = rule.limit {
                    format_rate_limit(rate)
                } else if let Limit::Micros(wait) = rule.limit {
                    BlockIoTiming::format_wait(wait)
                } else if let Limit::Activity(rate) = rule.limit {
                    format!("{}.{:03}", rate / 1000, rate % 1000)
                } else {
                    free_setting(*rule).map_or_else(String::new, |(unit, amount)| {
                        format_free_limit(unit, amount)
                    })
                };
                *self = Self::Editing(
                    *rule,
                    *options,
                    Draft {
                        amount: text,
                        scan: None,
                    },
                );
            }
            (Self::Editing(_, options, _), Edit::AcrossTabs(value)) => options.across_tabs = value,
            (Self::Editing(_, options, _), Edit::AfterSeconds(seconds))
                if AFTER_SECONDS.contains(&seconds) =>
            {
                options.after_seconds = seconds
            }
            (Self::Editing(_, options, _), Edit::Processes(value)) => options.processes = value,
            (Self::Editing(rule, _, draft), Edit::Free(unit)) => {
                if matches!(rule.metric, Metric::Mount(current, _) if current == unit)
                    && matches!(rule.limit, Limit::AtMost(_))
                {
                    return;
                }
                let key = match rule.metric {
                    Metric::Mount(_, key) => key,
                    _ => None,
                };
                let amount = match unit {
                    DiskUnit::Space => 5 << 30,
                    DiskUnit::Inodes => 1000,
                };
                rule.metric = Metric::Mount(unit, key);
                rule.limit = Limit::AtMost(amount);
                draft.amount = format_free_limit(unit, amount);
            }
            (Self::Editing(rule, _, draft), Edit::Amount(metric, text))
                if free_setting(*rule).is_some() && metric_choice(rule.metric) == metric =>
            {
                draft.amount = text;
            }
            (Self::Editing(rule, _, draft), Edit::Minimum(metric, text))
                if minimum_editor(metric) && metric_choice(rule.metric) == metric =>
            {
                draft.amount = text;
            }
            (Self::Editing(rule, options, draft), Edit::Choose(metric)) => {
                if let Metric::MemoryActivity(new) = metric {
                    let swap = |m| matches!(m, Activity::SwapIn | Activity::SwapOut);
                    if !matches!(rule.metric, Metric::MemoryActivity(old) if swap(old) == swap(new))
                    {
                        draft.amount = "1".into();
                        rule.limit = Limit::Activity(1000);
                    }
                    rule.metric = metric;
                    return;
                }
                if metric == Metric::RamAvailable {
                    if rule.metric != metric {
                        let reserve = 1 << 30;
                        rule.metric = metric;
                        rule.limit = Limit::AtMost(reserve);
                        draft.amount = format_free_limit(DiskUnit::Space, reserve);
                    }
                    return;
                }
                if devices::is_wait(metric) {
                    if !devices::is_wait(rule.metric) {
                        draft.amount = "10".into();
                        rule.limit = Limit::Micros(10_000);
                    }
                    rule.metric = devices::with_device(metric, devices::key(rule.metric));
                    return;
                }
                let link = match rule.metric {
                    Metric::PacketProblems(key)
                    | Metric::NetworkRx(key)
                    | Metric::NetworkTx(key) => key,
                    _ => None,
                };
                if is_rate(metric) {
                    if !is_rate(rule.metric) {
                        let rate = 10 << 20;
                        draft.amount = format_rate_limit(rate);
                        rule.limit = Limit::BytesPerSecond(rate);
                    }
                    rule.metric = if matches!(metric, Metric::NetworkRx(_)) {
                        Metric::NetworkRx(link)
                    } else {
                        Metric::NetworkTx(link)
                    };
                    return;
                }
                draft.amount.clear();
                if matches!(metric, Metric::Oom | Metric::PacketProblems(_)) {
                    options.streak = Streak::default();
                }
                let pressure = matches!(metric, Metric::Pressure(_));
                if !matches!(rule.limit, Limit::BasisPoints(_))
                    || pressure != matches!(rule.metric, Metric::Pressure(_))
                {
                    rule.limit = Limit::BasisPoints(if pressure { 500 } else { 9000 });
                }
                // Preserve the selection when changing the measurement.
                rule.metric = match (rule.metric, metric) {
                    (Metric::Mount(_, key), Metric::Mount(unit, None)) => Metric::Mount(unit, key),
                    (_, Metric::PacketProblems(None)) => Metric::PacketProblems(link),
                    (old, Metric::AnyDeviceBusy) => devices::with_device(metric, devices::key(old)),
                    _ => metric,
                };
            }
            (Self::Editing(rule, _, _), Edit::Mount(unit, key)) if matches!(rule.metric, Metric::Mount(current, _) if current == unit) =>
            {
                rule.metric = Metric::Mount(unit, Some(key));
            }
            (Self::Editing(rule, _, _), Edit::Device(from, to))
                if rule.metric == from
                    && metric_choice(from) == metric_choice(to)
                    && (to == Metric::AnyDeviceBusy || devices::key(to).is_some()) =>
            {
                rule.metric = to;
            }
            (Self::Editing(rule, _, _), Edit::Interface(metric, key))
                if metric_choice(rule.metric) == metric =>
            {
                rule.metric = match metric {
                    Metric::NetworkRx(_) => Metric::NetworkRx(Some(key)),
                    Metric::NetworkTx(_) => Metric::NetworkTx(Some(key)),
                    Metric::PacketProblems(_) => Metric::PacketProblems(Some(key)),
                    _ => return,
                };
            }
            (Self::Editing(rule, _, _), Edit::Limit(metric, value))
                if matches!(rule.limit, Limit::BasisPoints(_))
                    && rule.metric == metric
                    && limits(metric).contains(&value) =>
            {
                rule.limit = Limit::BasisPoints(value)
            }
            (Self::Editing(rule, options, _), Edit::Consecutive(metric, n))
                if metric == rule.metric && supports_streak(metric) && COUNTS.contains(&n) =>
            {
                options.streak = Streak::new(n).expect("positive reading count");
            }
            (Self::Editing(rule, options, draft), Edit::Arm) => {
                if matches!(rule.metric, Metric::MemoryActivity(_)) {
                    let Ok(rate) = parse_activity_limit(&draft.amount) else {
                        return;
                    };
                    rule.limit = Limit::Activity(rate);
                } else if is_rate(rule.metric) {
                    let Ok(rate) = parse_rate_limit(&draft.amount) else {
                        return;
                    };
                    rule.limit = Limit::BytesPerSecond(rate);
                } else if devices::is_wait(rule.metric) {
                    let Ok(wait) = parse_wait_limit(&draft.amount) else {
                        return;
                    };
                    rule.limit = Limit::Micros(wait);
                }
                if minimum_editor(rule.metric)
                    || matches!(
                        rule.metric,
                        Metric::PacketProblems(_) | Metric::AnyDeviceBusy | Metric::DeviceBusy(_)
                    )
                {
                    // Ignore increases from before the watch was started.
                    options.phase = Phase::Baseline;
                }
                if let Some((unit, _)) = free_setting(*rule) {
                    let Ok(value) = parse_free_limit(unit, &draft.amount) else {
                        return;
                    };
                    rule.limit = Limit::AtMost(value);
                }
                *self = Self::Waiting(*rule, *options);
            }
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

    pub(super) fn observe(&mut self, reading: &Reading) -> Option<Trigger> {
        let Self::Waiting(rule, options) = self else {
            return None;
        };
        match options.phase {
            Phase::Baseline => {
                options.phase = Phase::Watching;
                return None;
            }
            Phase::RecoveryBaseline => {
                options.phase = Phase::Recovery;
                return None;
            }
            Phase::Recovery => {
                if rule.recovered(
                    &reading.snapshot,
                    reading.previous_snapshot.as_deref(),
                    reading.cpu,
                    &reading.core_usage,
                ) {
                    options.phase = Phase::Watching;
                }
                return None;
            }
            Phase::Watching => {}
        }
        let hit = options.streak.observe(
            *rule,
            &reading.snapshot,
            reading.previous_snapshot.as_deref(),
            reading.cpu,
            &reading.core_usage,
        )?;
        let trigger = Trigger {
            hit,
            rule: *rule,
            options: *options,
        };
        *self = Self::Held(trigger);
        Some(trigger)
    }
}

impl Panel {
    pub(super) fn show_spike_history(&mut self, trigger: Trigger, reading: &Reading) {
        if matches!(
            trigger.hit,
            Hit::RamAvailable { .. }
                | Hit::SwapIn { .. }
                | Hit::SwapOut { .. }
                | Hit::MajorPageFaults { .. }
        ) {
            self.expanded[Resource::Memory as usize] = true;
            self.prefer_disk_checks = false;
        } else if let Some(id) = trigger.interface(&reading.snapshot) {
            self.expanded[Resource::Network as usize] = true;
            self.network_history = Some(id);
            self.prefer_disk_checks = false;
        } else if let Some(id) = trigger.device(reading) {
            self.expanded[Resource::BlockIo as usize] = true;
            self.disk_history = Some(id);
            self.prefer_disk_checks = false;
        }
    }

    fn rearm_spike(&mut self) {
        if let Watch::Held(trigger) = self.spike
            && trigger.can_rearm(&self.recent)
            && self.sampling.paused()
        {
            let previous = self.process_scope();
            self.spike = trigger.rearm();
            self.set_sampling_paused(false);
            self.adjust_process_sampling(previous);
        }
    }

    pub(super) fn open_scan_watch(&mut self, unit: DiskUnit, key: MountKey, ticket: Arc<()>) {
        if !matches!(self.spike, Watch::Off) {
            return;
        }
        self.edit_spike(Edit::Open);
        self.edit_spike(Edit::Free(unit));
        self.edit_spike(Edit::Mount(unit, key));
        if let Watch::Editing(_, _, draft) = &mut self.spike {
            draft.scan = Some(ticket);
        }
    }

    pub(super) fn inline_scan_watch(&self) -> Option<&Arc<()>> {
        let Watch::Editing(_, _, draft) = &self.spike else {
            return None;
        };
        self.spike_source()?;
        let ticket = draft.scan.as_ref()?;
        self.disk.as_ref()?.is_visit(ticket).then_some(ticket)
    }

    pub(super) fn has_limit_editor(&self) -> bool {
        self.spike_source().is_some()
            && matches!(self.spike, Watch::Editing(rule, _, _) if minimum_editor(rule.metric) || free_setting(rule).is_some())
    }

    pub(super) fn edit_spike(&mut self, edit: Edit) {
        let snapshot = self.reading.as_ref().map(|r| r.snapshot.as_ref());
        // Recheck identity after inventory changes while the picker was open.
        match edit {
            Edit::Device(_, to)
                if devices::key(to).is_some_and(|key| {
                    !snapshot
                        .is_some_and(|s| key.resolve(s).is_some() && devices::available(s, to, key))
                }) =>
            {
                return;
            }
            Edit::Interface(metric, key)
                if !snapshot.is_some_and(|s| {
                    key.resolve(s).is_some() && (is_rate(metric) || packets::measured(s, key))
                }) =>
            {
                return;
            }
            Edit::Mount(unit, key) => {
                let Watch::Editing(rule, _, _) = self.spike else {
                    return;
                };
                if !can_arm(
                    Rule {
                        metric: Metric::Mount(unit, Some(key)),
                        ..rule
                    },
                    snapshot,
                ) {
                    return;
                }
            }
            Edit::Arm if matches!(self.spike, Watch::Editing(rule, _, _) if !can_arm(rule, snapshot)) =>
            {
                return;
            }
            _ => {}
        }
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
        (self.section() == Some(Section::Overview)
            && !self.sampling.paused()
            && !self.spike.collecting())
        .then_some(flame_graph::Connection { pane, generation })
    }

    pub(super) fn spike_view(
        &self,
        app: &TerminalApp,
        ctx: &ViewContext<TerminalApp>,
    ) -> Option<KeyedView> {
        let connection = self.connection?;
        if let Watch::Collecting(trigger) = self.spike {
            let reading = self.reading.as_ref()?;
            return Some(KeyedView::new(
                "collecting-spike",
                StackPanel::new().spacing(4.).children((
                    TextBlock::new()
                        .text(format!("Spike · {}", trigger.hit.description()))
                        .text_wrapping(TextWrapping::Wrap),
                    reading.capture_view(connection, true, ctx)?,
                )),
            ));
        }
        if let Watch::Held(trigger) = self.spike {
            let actions = View::component::<logs::Actions>(logs::Input {
                source: connection,
                sample: Arc::downgrade(&self.reading.as_ref()?.snapshot),
                hit: trigger.hit,
                interface: trigger.interface(&self.reading.as_ref()?.snapshot),
                device: trigger.device(self.reading.as_ref()?).map(|d| d.name),
                capture_idle: app.packet_capture.pending.is_none(),
                can_rearm: trigger.can_rearm(&self.recent),
                sender: ctx.sender(),
            });
            let view = match self.reading.as_ref()?.capture_view(connection, false, ctx) {
                Some(summary) => StackPanel::new().spacing(4.).children((actions, summary)),
                None => actions,
            };
            return Some(KeyedView::new("held-spike", view));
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
                            waiting_label(rule, options, self.reading.as_ref()),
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
            Watch::Editing(rule, options, ref draft) => {
                let draft = &draft.amount;
                let snapshot = self.reading.as_ref().map(|r| r.snapshot.as_ref());
                let available = can_arm(rule, snapshot);
                let free = free_setting(rule);
                let rate = is_rate(rule.metric);
                let wait = devices::is_wait(rule.metric);
                let activity = matches!(rule.metric, Metric::MemoryActivity(_));
                let error = if activity {
                    parse_activity_limit(draft).err()
                } else if rate {
                    parse_rate_limit(draft).err()
                } else if wait {
                    parse_wait_limit(draft).err()
                } else {
                    free.and_then(|(unit, _)| parse_free_limit(unit, draft).err())
                };
                let ready = available && error.is_none();
                let selected = if let (Metric::Mount(unit, _), Some(_)) = (rule.metric, free) {
                    FREE_CHOICES
                        .iter()
                        .position(|&u| u == unit)
                        .map(|i| METRICS.len() + i)
                } else {
                    METRICS
                        .iter()
                        .position(|&m| m == metric_choice(rule.metric))
                };
                let metric = ComboBox::new()
                    .automation_name("Health watch metric")
                    .horizontal_alignment(HorizontalAlignment::Stretch)
                    .items_source(
                        METRICS
                            .map(label)
                            .into_iter()
                            .chain(FREE_CHOICES.map(|unit| free_label(unit).to_owned())),
                    )
                    .selected_index(selected)
                    .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                        index
                            .filter(|&i| Some(i) != selected)
                            .map_or(Message::ControlIdle, |i| {
                                if let Some(&metric) = METRICS.get(i) {
                                    message(Edit::Choose(metric))
                                } else {
                                    FREE_CHOICES
                                        .get(i - METRICS.len())
                                        .map_or(Message::ControlIdle, |&unit| {
                                            message(Edit::Free(unit))
                                        })
                                }
                            })
                    }));
                let limits = limits(rule.metric);
                let threshold: View = if limits.is_empty() || free.is_some() {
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
                        .selected_index(
                            limits
                                .iter()
                                .position(|&n| Limit::BasisPoints(n) == rule.limit),
                        )
                        .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                            index
                                .and_then(|i| limits.get(i))
                                .map_or(Message::ControlIdle, |&n| {
                                    message(Edit::Limit(rule.metric, n))
                                })
                        }))
                        .into()
                };
                let amount_editor: View = if minimum_editor(rule.metric) || free.is_some() {
                    let (placeholder, guidance) = match free {
                        None if activity => (
                            "1",
                            if matches!(rule.metric, Metric::MemoryActivity(Activity::MajorFaults))
                            {
                                "Major faults per second. Enter a positive rate such as 0.2."
                            } else {
                                "Swap pages per second. Enter a positive rate such as 0.2."
                            },
                        ),
                        None if wait => (
                            "10",
                            "Enter milliseconds, for example 2.5 for a 2,500 µs average.",
                        ),
                        None => (
                            "10 MiB/s",
                            "Use bytes per second or a binary unit such as KiB/s or MiB/s.",
                        ),
                        Some((DiskUnit::Space, _)) => (
                            if rule.metric == Metric::RamAvailable {
                                "1 GiB"
                            } else {
                                "5 GiB"
                            },
                            "Use whole bytes or a binary unit such as MiB or GiB.",
                        ),
                        Some((DiskUnit::Inodes, _)) => (
                            "1000",
                            "Use a whole number of free inodes. Zero is allowed.",
                        ),
                    };
                    let help = error.map(|error| error.to_string());
                    StackPanel::new().spacing(3.).children((
                        Grid::new()
                            .columns([GridLength::Auto, GridLength::STAR])
                            .column_spacing(6.)
                            .children((
                                TextBlock::new()
                                    .text(if wait {
                                        "At least (ms)"
                                    } else if rate || activity {
                                        "At least"
                                    } else {
                                        "At most"
                                    })
                                    .vertical_alignment(VerticalAlignment::Center),
                                TextBox::new()
                                    .grid_column(1)
                                    .automation_id(crate::input::HEALTH_INVENTORY_FILTER_TAG)
                                    .automation_name(if wait {
                                        "Health watch wait in milliseconds"
                                    } else if activity {
                                        "Health watch activity limit"
                                    } else if rate {
                                        "Health watch rate limit"
                                    } else {
                                        "Health watch free limit"
                                    })
                                    .placeholder_text(placeholder)
                                    .text(draft)
                                    .on_text_changed(ctx.callback(move |text| {
                                        message(match free {
                                            Some(_) => {
                                                Edit::Amount(metric_choice(rule.metric), text)
                                            }
                                            None => Edit::Minimum(metric_choice(rule.metric), text),
                                        })
                                    })),
                            )),
                        caption(help.as_deref().unwrap_or(guidance)),
                    ))
                } else {
                    View::empty()
                };
                let trigger: View = if !supports_streak(rule.metric) {
                    caption(if rule.metric == Metric::Oom {
                        "Pause on the next new OOM kill"
                    } else {
                        "First increase after a fresh baseline"
                    })
                    .vertical_alignment(VerticalAlignment::Center)
                    .into()
                } else {
                    ComboBox::new()
                        .automation_name("Health watch consecutive readings")
                        .horizontal_alignment(HorizontalAlignment::Stretch)
                        .items_source(COUNTS.map(|n| {
                            if n == 1 {
                                "First match".to_owned()
                            } else {
                                format!("{n} in a row")
                            }
                        }))
                        .selected_index(COUNTS.iter().position(|&n| n == options.streak.required()))
                        .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                            index
                                .and_then(|i| COUNTS.get(i))
                                .map_or(Message::ControlIdle, |&n| {
                                    message(Edit::Consecutive(rule.metric, n))
                                })
                        }))
                        .into()
                };
                let hint: View = match rule.metric {
                    Metric::AnyDeviceBusy
                    | Metric::DeviceBusy(_)
                    | Metric::DeviceReadWait(_)
                    | Metric::DeviceWriteWait(_) => {
                        devices::picker(snapshot, rule.metric, source, ctx)
                    }
                    Metric::PacketProblems(key)
                    | Metric::NetworkRx(key)
                    | Metric::NetworkTx(key) => {
                        packets::picker(snapshot, metric_choice(rule.metric), key, source, ctx)
                    }
                    Metric::Mount(unit, key) => {
                        use std::hash::{DefaultHasher, Hash, Hasher};
                        let mut labels = Vec::new();
                        let mut keys = Vec::new();
                        if let Some(snapshot) = snapshot {
                            // The probe assigns capacity only to the visible mount per raw path.
                            for mount in &snapshot.mounts {
                                if measured(mount, unit, rule.limit) {
                                    labels.push(format!("{} · ID {}", mount_path(mount), mount.id));
                                    keys.push(MountKey::new(snapshot, mount));
                                }
                            }
                        }
                        let selected = keys.iter().position(|&k| Some(k) == key);
                        let current = free.and_then(|_| {
                            let value = key?.resolve(snapshot?)?.watch_free(unit)?;
                            let amount = format_free_limit(unit, value);
                            Some(match unit {
                                DiskUnit::Space => format!("{amount} available now"),
                                DiskUnit::Inodes => format!("{amount} free inodes now"),
                            })
                        });
                        let hint = if keys.is_empty() {
                            "No mounts have a reading for this metric."
                        } else if key.is_some() && !available {
                            "The selected mount is unavailable. Choose a measured mount."
                        } else if free.is_some() {
                            current
                                .as_deref()
                                .unwrap_or("Choose a mount to watch its remaining capacity.")
                        } else if unit == DiskUnit::Inodes {
                            "Choose a mount. 100% means no free inodes remain."
                        } else {
                            "Choose a mount to watch its disk space."
                        };
                        // Replacing the native items resets selection. Recreate the picker only
                        // for inventory changes, never for ordinary percentage updates.
                        let mut version = DefaultHasher::new();
                        keys.hash(&mut version);
                        let picker = ComboBox::new()
                            .automation_name("Health watch mount")
                            .placeholder_text("Choose a mount")
                            .horizontal_alignment(HorizontalAlignment::Stretch)
                            .is_enabled(!keys.is_empty())
                            .items_source(labels)
                            .selected_index(selected)
                            .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                                index
                                    .filter(|&i| Some(i) != selected)
                                    .and_then(|i| keys.get(i))
                                    .map_or(Message::ControlIdle, |&key| {
                                        message(Edit::Mount(unit, key))
                                    })
                            }));
                        StackPanel::new().spacing(3.).keyed_children([
                            KeyedView::new(format!("mount:{}", version.finish()), picker),
                            KeyedView::new("mount-hint", caption(hint)),
                        ])
                    }
                    Metric::RamAvailable => {
                        let hint = snapshot.map_or_else(
                            || "Waiting for a memory reading".to_owned(),
                            |s| {
                                format!(
                                    "{} available now",
                                    format_free_limit(DiskUnit::Space, s.memory.available)
                                )
                            },
                        );
                        caption(&hint).into()
                    }
                    Metric::RootInodes => {
                        caption("Inodes on / · 100% means no free inodes remain").into()
                    }
                    Metric::Pressure(PressureSeries::MemoryFull | PressureSeries::IoFull) => {
                        caption("10 s average · All active tasks stalled").into()
                    }
                    Metric::Pressure(_) => {
                        caption("10 s average · At least one task stalled").into()
                    }
                    _ => View::empty(),
                };
                Some(KeyedView::new(
                    "edit-spike",
                    StackPanel::new().spacing(6.).children((
                        Grid::new()
                            .columns([GridLength::STAR, GridLength::Auto])
                            .column_spacing(6.)
                            .children((metric, threshold)),
                        hint,
                        amount_editor,
                        Grid::new()
                            .columns([GridLength::STAR, GridLength::Auto])
                            .column_spacing(6.)
                            .children((
                                TextBlock::new()
                                    .text("After spike")
                                    .vertical_alignment(VerticalAlignment::Center),
                                ComboBox::new()
                                    .grid_column(1)
                                    .automation_name("Keep sampling after spike")
                                    .items_source(AFTER_SECONDS.map(|seconds| {
                                        if seconds == 0 {
                                            "Freeze immediately".to_owned()
                                        } else {
                                            format!("{seconds} seconds")
                                        }
                                    }))
                                    .selected_index(
                                        AFTER_SECONDS
                                            .iter()
                                            .position(|&n| n == options.after_seconds),
                                    )
                                    .on_selection_changed(ctx.callback(
                                        move |index: Option<usize>| {
                                            index
                                                .and_then(|i| AFTER_SECONDS.get(i))
                                                .map_or(Message::ControlIdle, |&n| {
                                                    message(Edit::AfterSeconds(n))
                                                })
                                        },
                                    )),
                            )),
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
                                trigger,
                                Button::new()
                                    .grid_column(1)
                                    .automation_name("Start health watch")
                                    .is_enabled(ready)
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
    fn disk_wait_keeps_draft_between_directions_and_requires_a_specific_device() {
        let mut panel = Panel::default();
        let read = Metric::DeviceReadWait(None);
        let write = Metric::DeviceWriteWait(None);
        for edit in [
            Edit::Open,
            Edit::Choose(read),
            Edit::Minimum(read, "12.345".into()),
            Edit::Consecutive(read, 2),
            Edit::Choose(write),
            Edit::Minimum(read, "4".into()),
            Edit::Device(write, Metric::AnyDeviceBusy),
            Edit::Arm,
        ] {
            panel.edit_spike(edit);
        }
        let Watch::Editing(rule, options, ref draft) = panel.spike else {
            panic!("A wait watch needs a device with timing counters");
        };
        assert_eq!(rule.metric, write);
        assert_eq!(draft.amount, "12.345");
        assert_eq!(options.streak.required(), 2);
        let watch = &mut panel.spike;
        // Exercise parsing separately from the panel's inventory guard.
        watch.edit(Edit::Minimum(write, "3%".into()));
        watch.edit(Edit::Arm);
        assert!(matches!(watch, Watch::Editing(..)));
        watch.edit(Edit::Minimum(write, "12.345".into()));
        watch.edit(Edit::Arm);
        let Watch::Waiting(rule, options) = watch else {
            panic!()
        };
        assert_eq!(rule.limit, Limit::Micros(12_345));
        assert_eq!(description(*rule, "≥"), "Disk write wait ≥ 12.345 ms");
        assert!(matches!(options.phase, Phase::Baseline));
        watch.edit(Edit::Open);
        assert!(matches!(watch, Watch::Editing(_, _, draft) if draft.amount == "12.345 ms"));
        watch.edit(Edit::Choose(Metric::AnyDeviceBusy));
        watch.edit(Edit::Minimum(write, "4".into()));
        assert!(
            matches!(watch, Watch::Editing(Rule {metric: Metric::AnyDeviceBusy,limit:Limit::BasisPoints(9000)}, _, draft) if draft.amount.is_empty())
        );
    }

    #[test]
    fn disk_watch_needs_inventory_and_ignores_stale_choices() {
        let mut panel = Panel::default();
        let metric = Metric::AnyDeviceBusy;
        for edit in [
            Edit::Open,
            Edit::Choose(metric),
            Edit::Limit(metric, 7500),
            Edit::Consecutive(metric, 2),
            Edit::Device(metric, Metric::Cpu),
            Edit::Arm,
        ] {
            panel.edit_spike(edit);
        }
        let Watch::Editing(rule, options, _) = &panel.spike else {
            panic!("No disk inventory yet");
        };
        assert_eq!(rule.metric, metric);
        assert_eq!(description(*rule, "≥"), "Disk I/O busy ≥ 75%");
        assert_eq!(options.streak.required(), 2);
        panel.spike.edit(Edit::Arm);
        let Watch::Waiting(_, options) = panel.spike else {
            panic!()
        };
        assert!(matches!(options.phase, Phase::Baseline));
        panel.edit_spike(Edit::Cancel);
        panel.edit_spike(Edit::Open);
        panel.edit_spike(Edit::Choose(Metric::Ram));
        panel.edit_spike(Edit::Device(metric, metric));
        assert!(matches!(
            panel.spike,
            Watch::Editing(
                Rule {
                    metric: Metric::Ram,
                    ..
                },
                ..
            )
        ));
    }

    #[test]
    fn network_watch_preserves_exact_drafts_between_directions_and_rejects_stale_edits() {
        let rx = Metric::NetworkRx(None);
        let tx = Metric::NetworkTx(None);
        let mut panel = Panel::default();
        for edit in [
            Edit::Open,
            Edit::Choose(rx),
            Edit::Minimum(rx, "1025 B/s".into()),
            Edit::Consecutive(rx, 3),
            Edit::Choose(tx),
            Edit::Minimum(rx, "5 MiB".into()),
            Edit::Consecutive(rx, 6),
            Edit::Arm,
        ] {
            panel.edit_spike(edit);
        }
        let Watch::Editing(rule, options, ref draft) = panel.spike else {
            panic!("A rate watch needs a measured interface");
        };
        assert_eq!(draft.amount, "1025 B/s");
        assert_eq!(options.streak.required(), 3);
        assert_eq!(rule.metric, tx);
        let watch = &mut panel.spike;
        // Exercise parsing separately from the panel's link check.
        watch.edit(Edit::Minimum(tx, "0".into()));
        watch.edit(Edit::Arm);
        assert!(matches!(watch, Watch::Editing(..)));
        watch.edit(Edit::Minimum(tx, "1025".into()));
        watch.edit(Edit::Arm);
        let Watch::Waiting(rule, options) = *watch else {
            panic!("valid threshold")
        };
        assert_eq!(description(rule, "≥"), "Network transmit rate ≥ 1025 B/s");
        assert!(matches!(options.phase, Phase::Baseline));
        watch.edit(Edit::Open);
        assert!(matches!(watch, Watch::Editing(_, _, draft) if draft.amount == "1025 B/s"));
        watch.edit(Edit::Choose(Metric::Ram));
        watch.edit(Edit::Minimum(tx, "99".into()));
        assert!(
            matches!(watch, Watch::Editing(Rule { metric: Metric::Ram, limit: Limit::BasisPoints(9000) },_, draft) if draft.amount.is_empty())
        );
    }

    #[test]
    fn a_packet_watch_requires_a_link_and_ignores_stale_threshold_controls() {
        let mut panel = Panel::default();
        panel.edit_spike(Edit::Open);
        panel.edit_spike(Edit::Consecutive(Metric::Cpu, 3));
        let packets = Metric::PacketProblems(None);
        panel.edit_spike(Edit::Choose(packets));
        panel.edit_spike(Edit::Consecutive(packets, 2));
        panel.edit_spike(Edit::Consecutive(Metric::Cpu, 6));
        panel.edit_spike(Edit::Arm);
        let Watch::Editing(rule, options, _) = panel.spike else {
            panic!("A stale start callback armed a watch without an interface");
        };
        assert_eq!(rule.metric, packets);
        assert_eq!(options.streak.required(), 1);
        assert!(limits(packets).is_empty());
        assert_eq!(description(rule, "≥"), "New packet errors or drops");
        panel.edit_spike(Edit::Choose(Metric::Ram));
        panel.edit_spike(Edit::Arm);
        assert!(matches!(
            panel.spike,
            Watch::Waiting(
                _,
                WatchOptions {
                    phase: Phase::Watching,
                    ..
                }
            )
        ));
    }

    #[test]
    fn a_mount_watch_cannot_start_without_a_measured_selection() {
        let mut panel = Panel::default();
        panel.edit_spike(Edit::Open);
        panel.edit_spike(Edit::Choose(Metric::Mount(DiskUnit::Space, None)));
        panel.edit_spike(Edit::Arm);
        assert!(matches!(panel.spike, Watch::Editing(..)));
        panel.edit_spike(Edit::Choose(Metric::Mount(DiskUnit::Inodes, None)));
        panel.edit_spike(Edit::Arm);
        assert!(matches!(panel.spike, Watch::Editing(..)));
        panel.edit_spike(Edit::Choose(Metric::RootInodes));
        panel.edit_spike(Edit::Arm);
        assert!(matches!(panel.spike, Watch::Waiting(..)));
    }

    #[test]
    fn rearm_resumes_once_and_retains_collection_options_and_threshold() {
        let mut panel = Panel::default();
        panel.set_sampling_paused(true);
        panel.spike = Watch::Held(Trigger {
            hit: Hit::Ram {
                percent: 81,
                limit: 75,
            },
            rule: Rule {
                metric: Metric::Ram,
                limit: Limit::BasisPoints(7500),
            },
            options: WatchOptions {
                across_tabs: true,
                processes: true,
                streak: Streak::new(3).unwrap(),
                ..Default::default()
            },
        });
        panel.rearm_spike();
        assert!(!panel.sampling.paused());
        assert_eq!(
            panel.spike.background_label(None).unwrap(),
            "Waiting for recovery · RAM used < 75%"
        );
        assert!(panel.spike.process_scope() == ProcessScope::Storage);
        panel.spike.edit(Edit::Open);
        panel.spike.edit(Edit::Arm);
        panel.rearm_spike();
        assert_eq!(
            panel.spike.background_label(None).unwrap(),
            "Watching · RAM used ≥ 75% · 0/3 in a row"
        );
    }

    #[test]
    fn rearm_keeps_the_root_inode_limit_and_waits_for_recovery() {
        let trigger = Trigger {
            hit: Hit::RootInodes {
                percent: 100,
                limit: 99,
            },
            rule: Rule {
                metric: Metric::RootInodes,
                limit: Limit::BasisPoints(9900),
            },
            options: WatchOptions {
                across_tabs: true,
                ..Default::default()
            },
        };
        let mut watch = trigger.rearm();
        assert_eq!(
            watch.background_label(None).unwrap(),
            "Waiting for recovery · Root inodes used < 99%"
        );
        watch.edit(Edit::Open);
        watch.edit(Edit::Arm);
        assert_eq!(
            watch.background_label(None).unwrap(),
            "Watching · Root inodes used ≥ 99%"
        );
    }

    #[test]
    fn rearm_interval_metrics_discard_the_paused_interval() {
        for (metric, hit) in [
            (
                Metric::DeviceReadWait(None),
                Hit::DeviceReadWait {
                    major: 8,
                    minor: 0,
                    wait_micros: 12_345,
                    limit_micros: 10_000,
                },
            ),
            (
                Metric::DeviceWriteWait(None),
                Hit::DeviceWriteWait {
                    major: 8,
                    minor: 0,
                    wait_micros: 11_000,
                    limit_micros: 10_000,
                },
            ),
            (
                Metric::AnyDeviceBusy,
                Hit::DeviceBusy {
                    major: 8,
                    minor: 0,
                    percent: 91,
                    limit: 80,
                },
            ),
            (
                Metric::NetworkTx(None),
                Hit::NetworkTx {
                    ifindex: 7,
                    bytes_per_second: 1025,
                    limit_bytes_per_second: 1024,
                },
            ),
            (
                Metric::Cpu,
                Hit::Cpu {
                    percent: 82,
                    limit: 80,
                },
            ),
            (
                Metric::Core,
                Hit::Core {
                    core: 0,
                    percent: 82,
                    limit: 80,
                },
            ),
            (Metric::Oom, Hit::Oom { count: 1 }),
            (
                Metric::PacketProblems(None),
                Hit::PacketProblems {
                    ifindex: 11,
                    receive_errors: 0,
                    receive_drops: 3,
                    transmit_errors: 1,
                    transmit_drops: 0,
                },
            ),
        ] {
            let trigger = Trigger {
                hit,
                rule: Rule {
                    metric,
                    limit: if is_rate(metric) {
                        Limit::BytesPerSecond(1024)
                    } else if devices::is_wait(metric) {
                        Limit::Micros(10_000)
                    } else {
                        Limit::BasisPoints(if metric == Metric::Oom { 0 } else { 8000 })
                    },
                },
                options: WatchOptions::default(),
            };
            let Watch::Waiting(_, options) = trigger.rearm() else {
                panic!("The watch did not restart");
            };
            if matches!(metric, Metric::Oom | Metric::PacketProblems(_)) {
                assert!(matches!(options.phase, Phase::Baseline));
            } else {
                assert!(matches!(options.phase, Phase::RecoveryBaseline));
            }
        }
    }

    #[test]
    fn matching_count_is_bound_to_its_metric_and_never_delays_oom() {
        let mut watch = Watch::Off;
        for edit in [
            Edit::Open,
            Edit::Choose(Metric::Ram),
            Edit::Consecutive(Metric::Ram, 3),
            Edit::Consecutive(Metric::Ram, 0),
            Edit::Consecutive(Metric::Cpu, 2),
            Edit::AcrossTabs(true),
            Edit::Arm,
        ] {
            watch.edit(edit);
        }
        assert_eq!(
            watch.background_label(None).unwrap(),
            "Watching · RAM used ≥ 90% · 0/3 in a row"
        );
        watch.edit(Edit::Open);
        watch.edit(Edit::Choose(Metric::Oom));
        watch.edit(Edit::Consecutive(Metric::Ram, 3));
        watch.edit(Edit::Consecutive(Metric::Oom, 3));
        watch.edit(Edit::Arm);
        assert_eq!(
            watch.background_label(None).unwrap(),
            "Watching · New OOM kill"
        );
    }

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
            Watch::Editing(
                Rule {
                    limit: Limit::BasisPoints(500),
                    ..
                },
                ..
            )
        ));
        watch.edit(Edit::Limit(pressure, 25));
        watch.edit(Edit::Choose(Metric::Pressure(PressureSeries::MemorySome)));
        assert!(matches!(
            watch,
            Watch::Editing(
                Rule {
                    limit: Limit::BasisPoints(25),
                    ..
                },
                ..
            )
        ));
        watch.edit(Edit::Choose(Metric::Ram));
        watch.edit(Edit::Limit(pressure, 25));
        assert!(matches!(
            watch,
            Watch::Editing(
                Rule {
                    limit: Limit::BasisPoints(9000),
                    ..
                },
                ..
            )
        ));
    }

    #[test]
    fn activity_watch_preserves_swap_limits_and_rearms_from_a_new_baseline() {
        let mut watch = Watch::Off;
        let input = Metric::MemoryActivity(Activity::SwapIn);
        let output = Metric::MemoryActivity(Activity::SwapOut);
        for edit in [
            Edit::Open,
            Edit::Choose(input),
            Edit::Minimum(input, "0".into()),
            Edit::Arm,
        ] {
            watch.edit(edit);
        }
        assert!(matches!(&watch, Watch::Editing(_, _, draft) if draft.amount == "0"));
        for edit in [
            Edit::Minimum(input, "0.2".into()),
            Edit::Choose(output),
            Edit::Minimum(input, "10".into()),
            Edit::Consecutive(output, 2),
            Edit::AcrossTabs(true),
            Edit::Arm,
        ] {
            watch.edit(edit);
        }
        assert_eq!(
            watch.background_label(None).as_deref(),
            Some("Taking a fresh baseline · Swap out ≥ 0.200 pages/s")
        );
        let Watch::Waiting(rule, options) = watch else {
            panic!()
        };
        assert_eq!(options.streak.required(), 2);
        let mut next = Trigger {
            hit: Hit::SwapOut {
                rate_thousandths: 300,
                limit_thousandths: 200,
            },
            rule,
            options,
        }
        .rearm();
        assert!(
            matches!(&next, Watch::Waiting(_, opts) if matches!(opts.phase, Phase::RecoveryBaseline))
        );
        next.edit(Edit::Open);
        assert!(matches!(&next, Watch::Editing(_, _, draft) if draft.amount == "0.200"));
        next.edit(Edit::Choose(Metric::MemoryActivity(Activity::MajorFaults)));
        next.edit(Edit::Arm);
        assert_eq!(
            next.background_label(None).as_deref(),
            Some("Taking a fresh baseline · Major page faults ≥ 1.000 faults/s")
        );
    }

    #[test]
    fn available_ram_watch_uses_bytes_and_never_inherits_a_mount_edit() {
        let mut watch = Watch::Off;
        let ram = Metric::RamAvailable;
        let mount = Metric::Mount(DiskUnit::Space, None);
        for edit in [
            Edit::Open,
            Edit::Free(DiskUnit::Space),
            Edit::Choose(ram),
            Edit::Amount(mount, "8 GiB".into()),
            Edit::Limit(ram, 9000),
        ] {
            watch.edit(edit);
        }
        assert!(
            matches!(&watch, Watch::Editing(rule, _, draft) if draft.amount == "1 GiB"
            && description(*rule, "≥") == "RAM available ≤ 1 GiB")
        );
        watch.edit(Edit::Amount(ram, "1.5 GiB".into()));
        watch.edit(Edit::Choose(ram));
        watch.edit(Edit::Arm);
        assert!(matches!(&watch, Watch::Editing(_, _, draft) if draft.amount == "1.5 GiB"));
        watch.edit(Edit::Amount(ram, "1536MiB".into()));
        watch.edit(Edit::Consecutive(ram, 3));
        watch.edit(Edit::AcrossTabs(true));
        watch.edit(Edit::Arm);
        assert_eq!(
            watch.background_label(None).as_deref(),
            Some("Watching · RAM available ≤ 1536 MiB · 0/3 in a row")
        );
        let Watch::Waiting(rule, options) = watch else {
            panic!()
        };
        let held = Trigger {
            hit: Hit::RamAvailable {
                available_bytes: 0,
                limit_bytes: 1536 << 20,
            },
            rule,
            options,
        };
        let mut watch = held.rearm();
        assert_eq!(
            watch.background_label(None).as_deref(),
            Some("Waiting for recovery · RAM available > 1536 MiB")
        );
        watch.edit(Edit::Open);
        assert!(matches!(&watch, Watch::Editing(_, _, draft) if draft.amount == "1536 MiB"));
        watch.edit(Edit::Free(DiskUnit::Space));
        watch.edit(Edit::Amount(ram, "2 GiB".into()));
        assert!(
            matches!(&watch, Watch::Editing(rule, _, draft) if rule.metric == mount && draft.amount == "5 GiB")
        );
    }

    #[test]
    fn free_limit_edits_validate_the_latest_draft_and_ignore_stale_controls() {
        let mut watch = Watch::Off;
        let space = Metric::Mount(DiskUnit::Space, None);
        let inodes = Metric::Mount(DiskUnit::Inodes, None);
        for edit in [
            Edit::Open,
            Edit::Free(DiskUnit::Space),
            Edit::Amount(space, "1025".into()),
            Edit::Amount(space, "1.5 GiB".into()),
            Edit::Free(DiskUnit::Space),
            Edit::Arm,
        ] {
            watch.edit(edit);
        }
        assert!(matches!(&watch, Watch::Editing(_, _, draft) if draft.amount == "1.5 GiB"));
        for edit in [
            Edit::Amount(space, "1025".into()),
            Edit::Amount(inodes, "10".into()),
            Edit::Limit(Metric::Mount(DiskUnit::Space, None), 5000),
            Edit::Arm,
        ] {
            watch.edit(edit);
        }
        assert!(
            matches!(watch, Watch::Waiting(rule, _) if free_setting(rule) == Some((DiskUnit::Space, 1025)))
        );
        watch.edit(Edit::Open);
        assert!(matches!(&watch, Watch::Editing(_, _, draft) if draft.amount == "1025 B"));
        watch.edit(Edit::Choose(Metric::Mount(DiskUnit::Space, None)));
        watch.edit(Edit::Amount(space, "0".into()));
        assert!(matches!(
            watch,
            Watch::Editing(
                Rule {
                    limit: Limit::BasisPoints(9000),
                    ..
                },
                _,
                _
            )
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
                    limit: Limit::BasisPoints(5000)
                },
                WatchOptions {
                    across_tabs: false,
                    ..
                },
                _
            )
        ));
        watch.edit(Edit::Cancel);
        watch.edit(Edit::Arm);
        assert!(matches!(watch, Watch::Off));
        watch = Watch::Held(Trigger {
            hit: Hit::Oom { count: 1 },
            rule: Rule {
                metric: Metric::Oom,
                limit: Limit::BasisPoints(0),
            },
            options: WatchOptions::default(),
        });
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
