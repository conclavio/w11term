use super::*;
use chrono::{DateTime, FixedOffset};
use std::collections::{BTreeSet, VecDeque};
use w11term::ssh::health::spike::MemoryUsage;
use w11term::ssh::health::{
    BlockIoTiming, BlockIoUsage, MAX_BLOCK_DEVICES, MAX_INTERFACES, OomIncrease, PacketProblems,
    PressureStalls, memory_activity, saved::history::HISTORY_VERSION,
};

const SLOTS: usize = w11term::ssh::health::HISTORY_SLOTS;
const LONG_INTERVAL: Duration = Duration::from_secs(12);
type PacketCounter = (&'static str, fn(PacketProblems) -> u64);
const PACKET_COUNTERS: [PacketCounter; 4] = [
    ("RX errors", |p| p.receive_errors),
    ("RX drops", |p| p.receive_drops),
    ("TX errors", |p| p.transmit_errors),
    ("TX drops", |p| p.transmit_drops),
];

pub struct NetworkPeak {
    pub(super) link: network::InterfaceId,
    pub(super) metric: &'static str,
    pub(super) count: u64,
    pub(super) sampled: DateTime<FixedOffset>,
    interval: usize,
}

mod export;
mod import;
mod live;
pub(super) use live::Links;
pub use live::Peak;
mod packet_problems;
mod process_peaks;
pub(in crate::app::health) mod saved_view;

#[derive(Default)]
pub(super) struct History {
    origin: Option<Instant>,
    previous: Option<Instant>,
    uptime: Option<u64>,
    boot_id: Option<Arc<str>>,
    slot: u64,
    measured: VecDeque<Arc<Slot>>,
}

#[derive(Clone)]
struct Slot {
    number: u64,
    processes: process_peaks::Peaks,
    last_sampled_at: Option<DateTime<FixedOffset>>,
    total: Option<u8>,
    cores: BTreeMap<u32, u8>,
    memory: MemoryUsage,
    memory_activity: memory_activity::Rates,
    oom_kills_since_boot: Option<u64>,
    oom_increase: Option<OomIncrease>,
    network: BTreeMap<network::InterfaceId, (u64, u64)>,
    packet_problem_peaks: BTreeMap<network::InterfaceId, PacketProblems>,
    block: BTreeMap<disk::Device, BlockIoUsage>,
    pressure: [Option<u16>; pressure::METRICS.len()],
}

impl Slot {
    fn record_oom(&mut self, increase: OomIncrease) -> Option<OomIncrease> {
        self.oom_increase = match self.oom_increase {
            Some(before) => before.combine(increase),
            None => Some(increase),
        };
        self.oom_increase
    }

    fn add_pressure(&mut self, sample: &PressureStalls) {
        for (peak, value) in self
            .pressure
            .iter_mut()
            .zip(pressure::ten_second_basis_points(sample))
        {
            *peak = (*peak).max(value);
        }
    }

    fn add_network<'a>(
        &mut self,
        rates: impl Iterator<Item = (&'a network::InterfaceId, (u64, u64))> + Clone,
    ) {
        retain_peaks(&mut self.network, rates, MAX_INTERFACES, |peak, rates| {
            peak.0 = peak.0.max(rates.0);
            peak.1 = peak.1.max(rates.1);
        });
    }

    fn add_block<'a>(
        &mut self,
        readings: impl Iterator<Item = (&'a disk::Device, BlockIoUsage)> + Clone,
    ) {
        retain_peaks(
            &mut self.block,
            readings,
            MAX_BLOCK_DEVICES,
            |peak, usage| {
                peak.busy_percent = peak.busy_percent.max(usage.busy_percent);
                peak.read_bytes_per_second =
                    peak.read_bytes_per_second.max(usage.read_bytes_per_second);
                peak.write_bytes_per_second = peak
                    .write_bytes_per_second
                    .max(usage.write_bytes_per_second);
                peak.timing.read_wait_micros = peak
                    .timing
                    .read_wait_micros
                    .max(usage.timing.read_wait_micros);
                peak.timing.write_wait_micros = peak
                    .timing
                    .write_wait_micros
                    .max(usage.timing.write_wait_micros);
                peak.timing.average_queue_thousandths = peak
                    .timing
                    .average_queue_thousandths
                    .max(usage.timing.average_queue_thousandths);
            },
        );
    }
}

fn retain_peaks<'a, K: Clone + Ord + 'a, V: Copy>(
    peaks: &mut BTreeMap<K, V>,
    readings: impl Iterator<Item = (&'a K, V)> + Clone,
    limit: usize,
    merge: impl Fn(&mut V, V),
) {
    for (id, value) in readings.clone() {
        peaks
            .entry(id.clone())
            .and_modify(|peak| merge(peak, value))
            .or_insert(value);
    }
    // Repeated refreshes can see different devices in the same interval.
    if peaks.len() > limit {
        let active: BTreeSet<_> = readings.map(|(id, _)| id).collect();
        peaks.retain(|id, _| active.contains(id));
    }
}

#[derive(Clone)]
pub(super) struct Window {
    latest: u64,
    measured: Arc<[Arc<Slot>]>,
    boot_id: Option<Arc<str>>,
}

pub(super) struct Sample {
    pub(super) total: Option<u8>,
    pub(super) cores: Arc<[(u32, Option<u8>)]>,
    pub(super) oom_interval: Option<OomIncrease>,
    pub(super) window: Window,
}

pub(super) struct Observation<'a> {
    pub(super) timestamp: DateTime<FixedOffset>,
    pub(super) oom_increase: Option<OomIncrease>,
    pub(super) rankings: Option<&'a Rankings>,
}

pub(super) struct SampleTime {
    pub(super) slot_at: Instant,
    pub(super) observed_at: Instant,
}

impl SampleTime {
    fn recorded(at: Instant) -> Self {
        Self {
            slot_at: at,
            observed_at: at,
        }
    }
}

impl History {
    pub(super) fn interrupt(&mut self) {
        self.previous = None;
    }

    pub(super) fn fresh_at(&self, now: Instant) -> bool {
        self.previous
            .is_some_and(|previous| now.saturating_duration_since(previous) <= LONG_INTERVAL)
    }

    fn advance_sample(&mut self, time: SampleTime, uptime: u64) -> bool {
        if self.uptime.is_some_and(|old| uptime < old) {
            *self = Self::default();
        }
        self.uptime = Some(uptime);
        let origin = *self.origin.get_or_insert(time.slot_at);
        self.slot = time.slot_at.saturating_duration_since(origin).as_secs() / POLL.as_secs();
        let first = self.slot.saturating_sub(SLOTS as u64 - 1);
        while self
            .measured
            .front()
            .is_some_and(|slot| slot.number < first)
        {
            self.measured.pop_front();
        }
        let consecutive = self.fresh_at(time.observed_at);
        self.previous = Some(time.observed_at);
        consecutive
    }

    #[cfg(test)]
    fn advance(&mut self, at: Instant, uptime: u64) -> bool {
        self.advance_sample(SampleTime::recorded(at), uptime)
    }

    fn add(
        &mut self,
        total: Option<u8>,
        cores: impl Iterator<Item = (u32, u8)>,
        memory: MemoryUsage,
    ) {
        let mut cores = cores.peekable();
        if total.is_none()
            && cores.peek().is_none()
            && memory.ram.is_none()
            && memory.swap.is_none()
        {
            return;
        }
        if self
            .measured
            .back()
            .is_none_or(|slot| slot.number != self.slot)
        {
            self.measured.push_back(Arc::new(Slot {
                number: self.slot,
                processes: Default::default(),
                last_sampled_at: None,
                total,
                cores: cores.collect(),
                memory,
                memory_activity: memory_activity::Rates::default(),
                oom_kills_since_boot: None,
                oom_increase: None,
                network: BTreeMap::new(),
                packet_problem_peaks: BTreeMap::new(),
                block: BTreeMap::new(),
                pressure: [None; pressure::METRICS.len()],
            }));
            return;
        }
        let slot = Arc::make_mut(self.measured.back_mut().unwrap());
        slot.total = slot.total.max(total);
        slot.memory.ram = slot.memory.ram.max(memory.ram);
        slot.memory.swap = slot.memory.swap.max(memory.swap);
        for (id, usage) in cores {
            slot.cores
                .entry(id)
                .and_modify(|peak| *peak = (*peak).max(usage))
                .or_insert(usage);
        }
    }

    fn current_slot(&mut self) -> Option<&mut Slot> {
        self.measured
            .back_mut()
            .filter(|slot| slot.number == self.slot)
            .map(Arc::make_mut)
    }

    fn window(&self) -> Window {
        Window {
            latest: self.slot,
            measured: self.measured.iter().cloned().collect(),
            boot_id: self.boot_id.clone(),
        }
    }

    pub(super) fn observe<'a>(
        &mut self,
        time: SampleTime,
        observation: Observation<'_>,
        snapshot: &Snapshot,
        previous: Option<&Snapshot>,
        network: impl Iterator<Item = (&'a network::InterfaceId, network::Interval)> + Clone,
        block: impl Iterator<Item = (&'a disk::Device, BlockIoUsage)> + Clone,
    ) -> Sample {
        if self.boot_id != snapshot.boot_id {
            *self = Self::default();
        }
        let consecutive = self.advance_sample(time, snapshot.uptime_seconds);
        self.boot_id.clone_from(&snapshot.boot_id);
        let previous = previous.filter(|_| consecutive);
        let Observation {
            timestamp,
            oom_increase,
            rankings,
        } = observation;
        let w11term::ssh::health::CpuUsage { total, cores } = snapshot.cpu_usage(previous);
        let memory = MemoryUsage::new(&snapshot.memory);
        self.add(
            total,
            cores
                .iter()
                .filter_map(|&(id, usage)| usage.map(|usage| (id, usage))),
            memory,
        );
        let mut oom_interval = None;
        if let Some(slot) = self.current_slot() {
            slot.last_sampled_at = Some(timestamp);
            slot.processes.observe(
                timestamp,
                [slot.total, slot.memory.ram],
                [total, memory.ram],
                rankings,
            );
            slot.memory_activity
                .retain_peaks(snapshot.memory_activity(previous));
            slot.oom_kills_since_boot = snapshot.oom_kills;
            oom_interval = oom_increase.and_then(|increase| slot.record_oom(increase));
            slot.add_pressure(&snapshot.pressure);
            if consecutive {
                slot.add_traffic(network);
                slot.add_block(block);
            }
        }
        Sample {
            total,
            cores,
            oom_interval,
            window: self.window(),
        }
    }
}

pub(super) fn from_recording(
    recording: &w11term::ssh::health::Recording,
) -> Option<(Window, DateTime<FixedOffset>)> {
    let mut history = History::default();
    let mut previous: Option<&Snapshot> = None;
    let mut latest = None;
    for (index, sample) in recording.samples.iter().enumerate() {
        let Some(sample) = sample else {
            history.interrupt();
            previous = None;
            continue;
        };
        let snapshot = &sample.snapshot;
        let network: Vec<_> = snapshot
            .network
            .as_ref()
            .zip(previous.and_then(|before| before.network.as_ref()))
            .into_iter()
            .flat_map(|(now, before)| {
                now.identities().filter_map(move |(name, index)| {
                    let interval = network::Interval {
                        rates: now.rates(before, name)?,
                        problems: now.packet_problems(Some(before), name),
                    };
                    Some((
                        network::InterfaceId {
                            name: name.into(),
                            index,
                        },
                        interval,
                    ))
                })
            })
            .collect();
        let block: Vec<_> = snapshot
            .block_io
            .as_ref()
            .zip(previous.and_then(|before| before.block_io.as_ref()))
            .into_iter()
            .flat_map(|(now, before)| now.readings(Some(before)))
            .filter_map(|reading| {
                let usage = reading.usage?;
                Some((
                    disk::Device {
                        number: reading.identifier,
                        sequence: reading.sequence,
                        name: reading.name.to_vec(),
                    },
                    usage,
                ))
            })
            .collect();
        let ready = history.observe(
            SampleTime::recorded(recording.start + POLL * index as u32),
            Observation {
                timestamp: sample.timestamp,
                oom_increase: sample.oom_increase,
                rankings: None,
            },
            snapshot,
            previous,
            network.iter().map(|(id, interval)| (id, *interval)),
            block.iter().map(|(id, usage)| (id, *usage)),
        );
        latest = Some((ready.window, sample.timestamp));
        previous = Some(snapshot);
    }
    latest
}

impl Window {
    pub(super) fn spike_baseline(&self, original: &Self) -> Option<usize> {
        let trigger = original.measured.last()?;
        if trigger.number != original.latest
            || self.measured.last()?.number <= trigger.number
            || self.boot_id != original.boot_id
        {
            return None;
        }
        // A new history can reuse slot numbers. Even a second reading in the
        // trigger slot replaces its Arc when it updates the interval peaks.
        self.intervals()
            .position(|(_, slot)| slot.is_some_and(|slot| Arc::ptr_eq(slot, trigger)))
    }

    pub(super) fn observed_oom_kills(&self) -> u128 {
        self.measured
            .iter()
            .filter_map(|slot| slot.oom_increase)
            .map(|increase| u128::from(increase.kills.get()))
            .sum()
    }

    pub(super) fn oom_age(&self, increase: OomIncrease) -> Option<u64> {
        self.intervals()
            .find_map(|(age, slot)| (slot?.oom_increase == Some(increase)).then_some(age))
    }

    pub(super) fn coverage(&self) -> String {
        format!(
            "{} of {SLOTS} sampled intervals · {} seconds each",
            self.measured.len(),
            POLL.as_secs()
        )
    }

    fn intervals(&self) -> impl ExactSizeIterator<Item = (u64, Option<&Arc<Slot>>)> {
        let mut measured = self.measured.iter().peekable();
        (0..SLOTS).rev().map(move |distance| {
            let age = distance as u64;
            let number = self.latest.checked_sub(age);
            (
                age * POLL.as_secs(),
                measured.next_if(|slot| Some(slot.number) == number),
            )
        })
    }

    fn series<T: Copy>(&self, reading: impl Fn(&Slot) -> Option<T>) -> [Option<T>; SLOTS] {
        let mut series = [None; SLOTS];
        for slot in &*self.measured {
            let offset = (self.latest - slot.number) as usize;
            series[SLOTS - 1 - offset] = reading(slot);
        }
        series
    }

    fn cpu_series(&self, core: Option<u32>) -> [Option<u8>; SLOTS] {
        self.series(|slot| match core {
            Some(id) => slot.cores.get(&id).copied(),
            None => slot.total,
        })
    }

    fn activity_caption(review: View, linked: bool) -> View {
        let label = if linked {
            "2 min · Dots mark gaps · Select a chart to inspect its peak"
        } else {
            "Last 2 minutes · Dots mark missing intervals"
        };
        Grid::new()
            .columns([GridLength::STAR, GridLength::Auto])
            .column_spacing(4.0)
            .children((
                caption(label)
                    .text_wrapping(TextWrapping::Wrap)
                    .vertical_alignment(VerticalAlignment::Center),
                Grid::new().grid_column(1).children((review,)),
            ))
    }

    pub(super) fn cpu_overview(&self, review: View, links: Option<Links<'_>>) -> View {
        StackPanel::new().spacing(3.0).children((
            TextBlock::new().text("Recent CPU usage"),
            Self::activity_caption(review, links.is_some()),
            chart_row("Total CPU", self.cpu_chart("Total CPU", None, 12.0, links)),
        ))
    }

    fn cpu_chart(
        &self,
        name: &str,
        core: Option<u32>,
        font_size: f64,
        links: Option<Links<'_>>,
    ) -> View {
        percent_chart(
            name,
            self.cpu_series(core),
            font_size,
            links.map(|link| (link, live::Target::Cpu(core))),
        )
        .unwrap_or_else(|| {
            if core.is_none() {
                caption("Waiting for CPU history…").into()
            } else {
                View::empty()
            }
        })
    }

    pub(super) fn memory_overview(&self, review: View, links: Option<Links<'_>>) -> View {
        let row = |name, points| {
            percent_chart(
                name,
                points,
                12.0,
                links.map(|link| (link, live::Target::Memory)),
            )
            .map_or_else(View::empty, |plot| chart_row(name, plot))
        };
        let activity = memory_activity::Metric::ALL
            .into_iter()
            .filter_map(|metric| {
                let points = self.series(|slot| slot.memory_activity.get(metric));
                let scale = points.iter().flatten().copied().max()?.max(1);
                let name = metric.label();
                let plot = plot_chart(
                    name,
                    points,
                    scale,
                    12.0,
                    |value| metric.format(value),
                    links.map(|link| (link, live::Target::Memory)),
                )?;
                Some(KeyedView::new(name, chart_row(name, plot)))
            });
        StackPanel::new().spacing(3.0).keyed_children(
            [
                KeyedView::new("caption", Self::activity_caption(review, links.is_some())),
                KeyedView::new("ram", row("RAM used", self.series(|slot| slot.memory.ram))),
                KeyedView::new(
                    "swap",
                    row("Swap used", self.series(|slot| slot.memory.swap)),
                ),
            ]
            .into_iter()
            .chain(activity),
        )
    }

    fn pressure_series(&self, metric: usize) -> [Option<u16>; SLOTS] {
        self.series(|slot| slot.pressure[metric])
    }

    pub(super) fn pressure_overview(&self, links: Option<Links<'_>>) -> Option<View> {
        let series: [_; pressure::METRICS.len()] =
            std::array::from_fn(|metric| self.pressure_series(metric));
        let scale = u64::from(series.iter().flatten().copied().flatten().max()?).max(100);
        let rows = pressure::METRICS
            .into_iter()
            .zip(series)
            .enumerate()
            .filter_map(|(metric, (name, points))| {
                let plot = plot_chart(
                    name,
                    points.map(|point| point.map(u64::from)),
                    scale,
                    12.0,
                    pressure_percent,
                    links.map(|link| (link, live::Target::Pressure(metric))),
                )?;
                Some(KeyedView::new(name, chart_row(name, plot)))
            });
        let caption = caption(&format!(
            "Last 2 minutes · 10 s averages · Scale 0–{}",
            pressure_percent(scale)
        ));
        Some(
            StackPanel::new()
                .spacing(3.0)
                .keyed_children(std::iter::once(KeyedView::new("scale", caption)).chain(rows)),
        )
    }

    fn network_series(&self, id: &network::InterfaceId) -> [Option<(u64, u64)>; SLOTS] {
        self.series(|slot| slot.network.get(id).copied())
    }

    pub(super) fn network_overview(
        &self,
        id: &network::InterfaceId,
        name: &str,
        links: Option<Links<'_>>,
    ) -> View {
        let link = links.map(|links| {
            (
                links,
                live::Target::Network {
                    id: id.clone(),
                    from_row: true,
                },
            )
        });
        let Some([receive, transmit]) =
            rate_charts(name, ["RX", "TX"], self.network_series(id), link.clone())
        else {
            return caption("Waiting for comparable traffic samples…").into();
        };
        StackPanel::new().spacing(3.0).children((
            caption("Last 2 minutes · Shared RX/TX scale"),
            receive,
            transmit,
            self.packet_charts(id, name, link),
        ))
    }

    fn block_series(&self, id: &disk::Device) -> [Option<BlockIoUsage>; SLOTS] {
        self.series(|slot| slot.block.get(id).copied())
    }

    pub(super) fn block_overview(
        &self,
        id: &disk::Device,
        name: &str,
        links: Option<Links<'_>>,
    ) -> View {
        let link = links.map(|links| (links, live::Target::Disk(id.clone())));
        let series = self.block_series(id);
        let rates = series.map(|point| {
            point.map(|usage| (usage.read_bytes_per_second, usage.write_bytes_per_second))
        });
        let Some([read, write]) = rate_charts(name, ["Read", "Write"], rates, link.clone()) else {
            return caption("Waiting for comparable disk samples…").into();
        };
        let busy = percent_chart(
            &format!("{name} busy"),
            series.map(|point| point.map(|usage| usage.busy_percent)),
            12.0,
            link.clone(),
        )
        .map_or_else(View::empty, |plot| chart_row("Busy", plot));
        let [read_wait, write_wait, queue] = block_timing_charts(name, series, link);
        StackPanel::new().spacing(3.0).children((
            caption("Last 2 minutes · Shared read/write scale"),
            busy,
            read,
            write,
            read_wait,
            write_wait,
            queue,
        ))
    }
}

type ChartLink<'a> = (Links<'a>, live::Target);

fn block_timing_charts(
    name: &str,
    series: [Option<BlockIoUsage>; SLOTS],
    link: Option<ChartLink<'_>>,
) -> [View; 3] {
    let read_wait = series.map(|point| point?.timing.read_wait_micros);
    let write_wait = series.map(|point| point?.timing.write_wait_micros);
    let queue = series.map(|point| point?.timing.average_queue_thousandths);
    let wait_scale = read_wait
        .into_iter()
        .chain(write_wait)
        .flatten()
        .max()
        .unwrap_or(0)
        .max(1);
    let queue_scale = queue.into_iter().flatten().max().unwrap_or(0).max(1);
    let row = |label: &str, points, scale, format_value: fn(u64) -> String| {
        plot_chart(
            &format!("{name} {label}"),
            points,
            scale,
            12.0,
            format_value,
            link.clone(),
        )
        .map_or_else(View::empty, |plot| chart_row(label, plot))
    };
    [
        row(
            "Read wait",
            read_wait,
            wait_scale,
            BlockIoTiming::format_wait,
        ),
        row(
            "Write wait",
            write_wait,
            wait_scale,
            BlockIoTiming::format_wait,
        ),
        row("Avg queue", queue, queue_scale, BlockIoTiming::format_queue),
    ]
}

fn pressure_percent(basis_points: u64) -> String {
    format!("{}%", pressure_decimal(basis_points))
}

pub(super) fn pressure_decimal(basis_points: u64) -> String {
    format!("{}.{:02}", basis_points / 100, basis_points % 100)
}

fn rate_charts(
    name: &str,
    labels: [&str; 2],
    series: [Option<(u64, u64)>; SLOTS],
    link: Option<ChartLink<'_>>,
) -> Option<[View; 2]> {
    let scale = series
        .iter()
        .flatten()
        .map(|&(first, second)| first.max(second))
        .max()?
        .max(1);
    let row = |label, points| {
        plot_chart(
            &format!("{name} {label}"),
            points,
            scale,
            12.0,
            |rate| format!("{}/s", bytes(rate)),
            link.clone(),
        )
        .map_or_else(View::empty, |plot| chart_row(label, plot))
    };
    let [first, second] = labels;
    Some([
        row(first, series.map(|point| point.map(|(rate, _)| rate))),
        row(second, series.map(|point| point.map(|(_, rate)| rate))),
    ])
}

pub(super) fn chart_row(name: &str, plot: View) -> View {
    chart_grid().children((
        caption(name)
            .text_wrapping(TextWrapping::Wrap)
            .vertical_alignment(VerticalAlignment::Center),
        Border::new().grid_column(1).content(plot),
    ))
}

fn chart_grid() -> Grid {
    Grid::new()
        .columns([GridLength::Pixel(80.0), GridLength::STAR])
        .column_spacing(6.0)
}

fn percent_chart(
    name: &str,
    points: [Option<u8>; SLOTS],
    font_size: f64,
    link: Option<ChartLink<'_>>,
) -> Option<View> {
    plot_chart(
        name,
        points.map(|point| point.map(u64::from)),
        100,
        font_size,
        |usage| format!("{usage}%"),
        link,
    )
}

pub(in crate::app) fn chart(
    name: &str,
    points: impl AsRef<[Option<u64>]>,
    scale: u64,
    font_size: f64,
    format_value: impl Fn(u64) -> String,
) -> Option<View> {
    plot_chart(name, points, scale, font_size, format_value, None)
}

fn plot_chart(
    name: &str,
    points: impl AsRef<[Option<u64>]>,
    scale: u64,
    font_size: f64,
    format_value: impl Fn(u64) -> String,
    link: Option<ChartLink<'_>>,
) -> Option<View> {
    let points = points.as_ref();
    let (interval, peak) = live::highest(points)?;
    let peak = format_value(peak);
    let label = format!("{name} history · Peak {peak}");
    let height = (font_size * 1.8).round();
    let bars = points.iter().enumerate().map(|(i, value)| {
        let bar = Border::new().grid_column(i as i32).corner_radius(1.0);
        let bar = if let Some(value) = *value {
            let ratio = value as f64 / scale.max(1) as f64;
            bar.height((ratio * height).clamp(if value == 0 { 1.0 } else { 2.0 }, height))
                .vertical_alignment(VerticalAlignment::Bottom)
                .background(Color::rgb(137, 195, 240))
        } else {
            bar.width(2.0)
                .height(2.0)
                .vertical_alignment(VerticalAlignment::Center)
                .horizontal_alignment(HorizontalAlignment::Center)
                .background(Color::rgb(132, 149, 167))
        };
        KeyedView::new(i, bar)
    });
    let observed = points
        .iter()
        .position(Option::is_some)
        .unwrap_or(points.len());
    let samples: Vec<_> = points[observed..]
        .iter()
        .map(|point| point.map_or_else(|| "–".into(), &format_value))
        .collect();
    let action = if link.is_some() {
        "\nInspect this peak in history · Pauses live sampling"
    } else {
        ""
    };
    let plot = Border::new()
        .automation_name(if link.is_none() { label.as_str() } else { "" })
        .height(height)
        .background(Color::rgb(32, 35, 39))
        .vertical_alignment(VerticalAlignment::Center)
        .content(
            Grid::new()
                .columns((0..points.len()).map(|_| GridLength::STAR))
                .column_spacing(1.0)
                .keyed_children(bars),
        )
        .tooltip_with(title_tools::below(format!(
            "{label}{action}\nOldest to newest\n{}",
            samples.join("  ")
        )));
    Some(match link {
        Some((link, target)) => link.button(target, interval, &label, plot, height),
        None => plot,
    })
}

// A virtual repeater sizes each realized child to its intrinsic width. Keep
// the charts on the same stretch grid as the total and bound large hosts by page.
pub(super) fn core_rows(
    reading: &Reading,
    page: usize,
    ctx: &ViewContext<TerminalApp>,
    links: Option<Links<'_>>,
) -> View {
    const COUNT: usize = 16;
    let data = &reading.core_usage;
    let pages = data.len().div_ceil(COUNT);
    let page = page.min(pages.saturating_sub(1));
    let mut rows = Vec::new();
    if pages > 1 {
        let step = |label: &'static str, target, enabled| {
            Button::new()
                .is_enabled(enabled)
                .on_click(ctx.callback(move |_| Message::Health(Action::CorePage(target))))
                .content(label)
        };
        rows.push(KeyedView::new(
            "pages",
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(6.0)
                .children((
                    step("Previous", page.saturating_sub(1), page > 0),
                    caption(&format!("{} / {pages}", page + 1))
                        .vertical_alignment(VerticalAlignment::Center),
                    step("Next", page + 1, page + 1 < pages),
                )),
        ));
    }
    for &(id, value) in data.iter().skip(page * COUNT).take(COUNT) {
        let name = format!("CPU {id}");
        rows.push(KeyedView::new(
            name.clone(),
            chart_grid().children((
                detail(&name, &percent(value)),
                Border::new()
                    .grid_column(1)
                    .content(reading.history.cpu_chart(&name, Some(id), 12.0, links)),
            )),
        ));
    }
    StackPanel::new().keyed_children(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spike_comparison_requires_the_original_measured_slot_and_a_later_measurement() {
        let start = Instant::now();
        let sample = |history: &mut History, seconds| {
            history.advance(start + Duration::from_secs(seconds), 100 + seconds);
            history.add(Some(90), std::iter::empty(), MemoryUsage::default());
            history.window()
        };
        let mut history = History::default();
        let trigger = sample(&mut history, 0);
        let unrelated = sample(&mut History::default(), 0);
        assert_eq!(trigger.spike_baseline(&trigger), None);
        history.advance(start + POLL, 105);
        let missing = history.window();
        assert_eq!(missing.spike_baseline(&trigger), None);
        let after = sample(&mut history, 15);
        assert_eq!(after.spike_baseline(&missing), None);
        assert_eq!(after.spike_baseline(&unrelated), None);
        assert_eq!(after.spike_baseline(&trigger), Some(SLOTS - 4));
        let expired = sample(&mut history, POLL.as_secs() * SLOTS as u64);
        assert_eq!(expired.spike_baseline(&trigger), None);

        let mut history = History::default();
        let first = sample(&mut history, 0);
        let refreshed = sample(&mut history, 1);
        let later = sample(&mut history, 5);
        assert_eq!(later.spike_baseline(&first), None);
        assert_eq!(later.spike_baseline(&refreshed), Some(SLOTS - 2));
    }

    #[test]
    fn live_oom_evidence_matches_the_whole_interval_and_ages_out_once() {
        let start = Instant::now();
        let time = DateTime::parse_from_rfc3339("2026-11-01T01:59:58-07:00").unwrap();
        let mut history = History::default();
        let mut record = |seconds, kills| {
            let at = time + chrono::Duration::seconds(seconds);
            let previous = at - chrono::Duration::seconds(1);
            let increase = OomIncrease::observe(Some(kills), [previous; 2], [at; 2]);
            history.advance(
                start + Duration::from_secs(seconds as u64),
                100 + seconds as u64,
            );
            history.add(Some(10), std::iter::empty(), MemoryUsage::default());
            let slot = history.current_slot().unwrap();
            let interval = increase.and_then(|increase| slot.record_oom(increase));
            (history.window(), interval)
        };
        let (baseline, _) = record(0, 0);
        assert_eq!(baseline.observed_oom_kills(), 0);
        let (first, before) = record(1, 2);
        let (second, incident) = record(2, 3);
        let incident = incident.unwrap();
        assert_eq!(incident.from, time);
        assert_eq!(incident.observed_at, time + chrono::Duration::seconds(2));
        assert_eq!(incident.kills.get(), 5);
        assert_eq!(second.oom_age(incident), Some(0));
        assert_eq!(second.oom_age(before.unwrap()), None);
        assert_eq!(first.observed_oom_kills(), 2);
        let (quiet, fresh) = record(3, 0);
        assert!(fresh.is_none());
        assert_eq!(quiet.oom_age(incident), Some(0));
        assert_eq!(quiet.observed_oom_kills(), 5);
        let (later, _) = record(10, 1);
        assert_eq!(later.oom_age(incident), Some(10));
        assert_eq!(later.observed_oom_kills(), 6);
        let expires = POLL.as_secs() as i64 * SLOTS as i64;
        let (last, _) = record(expires, 0);
        assert_eq!(last.oom_age(incident), None);
        assert_eq!(last.observed_oom_kills(), 1);
        assert_eq!(record(expires + 10, 0).0.observed_oom_kills(), 0);
    }

    #[test]
    fn scheduled_slots_and_observation_intervals_are_independent() {
        let start = Instant::now();
        let mut history = History::default();
        for (slot, observed, value, consecutive) in [
            (0, 200, 10, false),
            (5, 13_100, 20, false),
            (20, 21_000, 30, true),
            (20, 22_000, 40, true),
        ] {
            assert_eq!(
                history.advance_sample(
                    SampleTime {
                        slot_at: start + Duration::from_secs(slot),
                        observed_at: start + Duration::from_millis(observed),
                    },
                    100 + observed / 1_000,
                ),
                consecutive,
            );
            history.add(Some(value), std::iter::empty(), MemoryUsage::default());
        }
        assert_eq!(
            &history.window().cpu_series(None)[SLOTS - 5..],
            &[Some(10), Some(20), None, None, Some(40)],
        );
    }

    #[test]
    fn frozen_live_coverage_counts_intervals_not_refreshes() {
        let start = Instant::now();
        let mut history = History::default();
        for seconds in [0, 1, 15] {
            history.advance(start + Duration::from_secs(seconds), 100 + seconds);
            history.add(Some(15), std::iter::empty(), MemoryUsage::default());
        }
        let frozen = history.window();
        history.advance(start + Duration::from_secs(20), 120);
        history.add(Some(90), std::iter::empty(), MemoryUsage::default());
        assert_eq!(
            frozen.coverage(),
            "2 of 24 sampled intervals · 5 seconds each"
        );
        assert_eq!(
            history.window().coverage(),
            "3 of 24 sampled intervals · 5 seconds each"
        );
        assert_eq!(
            &frozen.cpu_series(None)[SLOTS - 4..],
            &[Some(15), None, None, Some(15)]
        );
    }

    #[test]
    fn retains_peaks_in_each_slot_without_filling_gaps_or_reusing_other_cores() {
        let start = Instant::now();
        let mut history = History::default();
        assert!(!history.advance(start, 500));
        assert!(history.advance(start + Duration::from_secs(1), 501));
        history.add(
            Some(25),
            [(2, 100), (7, 0)].into_iter(),
            MemoryUsage::default(),
        );
        let frozen = history.window();
        history.add(
            Some(12),
            [(2, 0), (7, 17)].into_iter(),
            MemoryUsage::default(),
        );
        assert_eq!(history.window().cpu_series(None)[SLOTS - 1], Some(25));
        assert_eq!(history.window().cpu_series(Some(7))[SLOTS - 1], Some(17));
        assert_eq!(frozen.cpu_series(Some(7))[SLOTS - 1], Some(0));

        history.interrupt();
        assert!(!history.advance(start + Duration::from_secs(6), 506));
        assert!(history.advance(start + Duration::from_secs(11), 511));
        history.add(Some(0), [(7, 0)].into_iter(), MemoryUsage::default());
        let window = history.window();
        assert_eq!(
            &window.cpu_series(None)[SLOTS - 3..],
            &[Some(25), None, Some(0)]
        );
        assert_eq!(
            &window.cpu_series(Some(2))[SLOTS - 3..],
            &[Some(100), None, None]
        );
        assert_eq!(
            &window.cpu_series(Some(7))[SLOTS - 3..],
            &[Some(17), None, Some(0)]
        );
    }

    #[test]
    fn restarts_the_baseline_after_a_long_pause_and_drops_old_or_rebooted_data() {
        let start = Instant::now();
        let mut history = History::default();
        assert!(!history.advance(start, 900));
        assert!(history.advance(start + Duration::from_secs(5), 905));
        history.add(Some(80), std::iter::empty(), MemoryUsage::default());
        assert!(!history.advance(start + Duration::from_secs(25), 925));
        assert_eq!(history.window().cpu_series(None)[SLOTS - 5], Some(80));
        assert!(!history.advance(start + Duration::from_secs(125), 1025));
        assert_eq!(history.window().cpu_series(None), [None; SLOTS]);

        assert!(history.advance(start + Duration::from_secs(130), 1030));
        history.add(Some(30), std::iter::empty(), MemoryUsage::default());
        assert!(!history.advance(start + Duration::from_secs(135), 3));
        assert_eq!(history.window().cpu_series(None), [None; SLOTS]);
    }

    #[test]
    fn memory_peaks_survive_cooling_and_distinguish_disabled_swap_from_idle_swap() {
        let start = Instant::now();
        let mut history = History::default();
        let mut memory = w11term::ssh::health::Memory {
            total: 8,
            available: 5,
            free: 0,
            buffers: 0,
            cache: 0,
            swap_total: 4,
            swap_free: 4,
        };
        history.advance(start, 10);
        history.add(None, std::iter::empty(), MemoryUsage::new(&memory));
        let initial = history.window();
        assert_eq!(initial.series(|slot| slot.memory.ram)[SLOTS - 1], Some(38));
        assert_eq!(initial.series(|slot| slot.memory.swap)[SLOTS - 1], Some(0));
        assert_eq!(initial.cpu_series(None)[SLOTS - 1], None);

        memory.available = 2;
        memory.swap_free = 1;
        history.advance(start + Duration::from_secs(1), 11);
        history.add(None, std::iter::empty(), MemoryUsage::new(&memory));
        memory.available = 5;
        memory.swap_total = 0;
        memory.swap_free = 0;
        history.advance(start + Duration::from_secs(2), 12);
        history.add(None, std::iter::empty(), MemoryUsage::new(&memory));
        history.advance(start + Duration::from_secs(11), 21);
        history.add(None, std::iter::empty(), MemoryUsage::new(&memory));
        let cooled = history.window();
        assert_eq!(
            &cooled.series(|slot| slot.memory.ram)[SLOTS - 3..],
            &[Some(75), None, Some(38)]
        );
        assert_eq!(
            &cooled.series(|slot| slot.memory.swap)[SLOTS - 3..],
            &[Some(75), None, None]
        );

        history.advance(start + Duration::from_secs(16), 1);
        assert_eq!(
            history.window().series(|slot| slot.memory.swap),
            [None; SLOTS]
        );
        assert_eq!(
            history.window().series(|slot| slot.memory.ram),
            [None; SLOTS]
        );
    }

    #[test]
    fn network_peaks_preserve_zero_gaps_and_interface_replacement() {
        let start = Instant::now();
        let mut history = History::default();
        let original = network::InterfaceId {
            name: (&b"eth0"[..]).into(),
            index: 2,
        };
        let replacement = network::InterfaceId {
            index: 3,
            ..original.clone()
        };
        let memory = MemoryUsage {
            ram: Some(1),
            swap: None,
        };

        history.advance(start, 300);
        history.add(None, std::iter::empty(), memory);
        history
            .current_slot()
            .unwrap()
            .add_network([(&original, (u64::MAX, 0))].into_iter());
        let frozen = history.window();
        history.add(None, std::iter::empty(), memory);
        history
            .current_slot()
            .unwrap()
            .add_network([(&original, (100, 50))].into_iter());

        history.advance(start + POLL, 305);
        history.add(None, std::iter::empty(), memory);
        assert_eq!(history.window().network_series(&replacement), [None; SLOTS]);

        history.advance(start + POLL * 2, 310);
        history.add(None, std::iter::empty(), memory);
        history
            .current_slot()
            .unwrap()
            .add_network([(&replacement, (0, 0))].into_iter());
        let current = history.window();
        assert_eq!(
            &current.network_series(&original)[SLOTS - 3..],
            &[Some((u64::MAX, 50)), None, None]
        );
        assert_eq!(
            &current.network_series(&replacement)[SLOTS - 3..],
            &[None, None, Some((0, 0))]
        );
        assert_eq!(
            frozen.network_series(&original)[SLOTS - 1],
            Some((u64::MAX, 0))
        );
    }

    #[test]
    fn pressure_keeps_exact_ten_second_peaks_without_filling_missing_metrics() {
        use w11term::ssh::health::ResourceStalls;

        let mut history = History::default();
        let start = Instant::now();
        let memory = MemoryUsage {
            ram: Some(1),
            swap: None,
        };
        let mut reading = PressureStalls {
            cpu_some: Some([0.01, 40.0, 80.0]),
            memory: ResourceStalls {
                some: None,
                full: Some([0.0, 20.0, 30.0]),
            },
            ..Default::default()
        };

        history.advance(start, 300);
        history.add(None, std::iter::empty(), memory);
        history.current_slot().unwrap().add_pressure(&reading);

        reading.cpu_some = Some([0.09, 12.0, 35.0]);
        history.current_slot().unwrap().add_pressure(&reading);
        history
            .current_slot()
            .unwrap()
            .add_pressure(&PressureStalls::default());

        history.advance(start + POLL, 305);
        history.add(None, std::iter::empty(), memory);
        history
            .current_slot()
            .unwrap()
            .add_pressure(&PressureStalls::default());

        history.advance(start + POLL * 2, 310);
        history.add(None, std::iter::empty(), memory);
        reading.cpu_some = Some([0.0, 10.0, 10.0]);
        history.current_slot().unwrap().add_pressure(&reading);
        let window = history.window();
        assert_eq!(
            &window.pressure_series(0)[SLOTS - 3..],
            &[Some(9), None, Some(0)]
        );
        assert_eq!(
            &window.pressure_series(2)[SLOTS - 3..],
            &[Some(0), None, Some(0)]
        );
        assert_eq!(window.pressure_series(1), [None; SLOTS]);
        assert_eq!(window.pressure_series(4), [None; SLOTS]);

        history.advance(start + POLL * 3, 1);
        assert_eq!(history.window().pressure_series(0), [None; SLOTS]);
    }

    #[test]
    fn disk_history_keeps_independent_peaks_and_rejects_a_reused_device_number() {
        let start = Instant::now();
        let mut history = History::default();
        let original = disk::Device {
            number: (8, 0),
            sequence: 4,
            name: b"sda".to_vec(),
        };
        let replacement = disk::Device {
            sequence: 5,
            ..original.clone()
        };
        let memory = MemoryUsage {
            ram: Some(1),
            swap: None,
        };
        let usage = |busy_percent, read_bytes_per_second, write_bytes_per_second| BlockIoUsage {
            busy_percent,
            read_bytes_per_second,
            write_bytes_per_second,
            timing: BlockIoTiming::default(),
        };

        history.advance(start, 300);
        history.add(None, std::iter::empty(), memory);
        let slot = history.current_slot().unwrap();
        let read = BlockIoUsage {
            timing: BlockIoTiming {
                read_wait_micros: Some(8750),
                average_queue_thousandths: Some(2500),
                ..Default::default()
            },
            ..usage(68, 4_096, 0)
        };
        let write = BlockIoUsage {
            timing: BlockIoTiming {
                write_wait_micros: Some(0),
                average_queue_thousandths: Some(500),
                ..Default::default()
            },
            ..usage(20, 0, 8_192)
        };
        slot.add_block([(&original, read)].into_iter());
        slot.add_block([(&original, write)].into_iter());

        history.advance(start + POLL, 305);
        history.add(None, std::iter::empty(), memory);
        history.advance(start + POLL * 2, 310);
        history.add(None, std::iter::empty(), memory);
        let idle = usage(0, 0, 0);
        history
            .current_slot()
            .unwrap()
            .add_block([(&replacement, idle)].into_iter());
        let window = history.window();
        assert_eq!(
            &window.block_series(&original)[SLOTS - 3..],
            &[
                Some(BlockIoUsage {
                    timing: BlockIoTiming {
                        write_wait_micros: Some(0),
                        ..read.timing
                    },
                    ..usage(68, 4_096, 8_192)
                }),
                None,
                None,
            ]
        );
        assert_eq!(
            &window.block_series(&replacement)[SLOTS - 3..],
            &[None, None, Some(idle)]
        );
    }
}
