use super::{docker_usage_poll::Poll, inspection, *};
use chrono::{DateTime, Local};
use std::collections::VecDeque;
use w11term::ssh::health::saved::docker_usage::{format_memory_usage, format_percent};
use w11term::ssh::health::{HISTORY_INTERVAL, HISTORY_SLOTS};

#[derive(Clone, Copy)]
pub enum UsageMetric {
    Cpu,
    Memory,
}

impl UsageMetric {
    const ALL: [Self; 2] = [Self::Cpu, Self::Memory];

    fn label(self) -> &'static str {
        match self {
            Self::Cpu => "CPU peak",
            Self::Memory => "Memory peak",
        }
    }
}

#[derive(Default)]
pub(super) struct Usage {
    poll: Poll,
    sample: Option<(DateTime<Local>, Option<Box<ContainerUsage>>)>,
    error: Option<String>,
    history: UsageHistory,
}

impl Usage {
    // Never copy raw docker stats strings or silently reuse a stale reading
    // after a failed poll. Only an explicitly paused sample is stable.
    pub(super) fn paused_excerpt(&self) -> Option<String> {
        if self.poll.enabled() || self.error.is_some() {
            return None;
        }
        let (time, sample) = self.sample.as_ref()?;
        let usage = sample.as_deref()?;
        let mut lines = Vec::new();
        if let Some(cpu) = usage.cpu_basis_points() {
            lines.push(format!("CPU={}", format_percent(cpu)));
        }
        if let Some(bytes) = usage.memory_used_bytes() {
            lines.push(format!("Memory used (approximate)={bytes} bytes"));
        }
        if let Some(memory) = usage.memory_basis_points() {
            lines.push(format!("Memory usage={}", format_percent(memory)));
        }
        if let Some(tasks) = usage.tasks() {
            lines.push(format!("Processes and threads={tasks}"));
        }
        (!lines.is_empty()).then(|| {
            format!(
                "Separate paused usage sample · {}\n{}",
                time.format("%Y-%m-%d %H:%M:%S %:z"),
                lines.join("\n")
            )
        })
    }

    pub fn due(&self) -> bool {
        self.poll.due(Instant::now())
    }

    pub fn cancel_poll(&mut self) {
        // Wait one normal interval after a canceled read. Rapid focus
        // changes must not start a new SSH channel on every switch.
        self.poll.finished(Instant::now());
    }

    pub fn peak_log_event(&self, metric: UsageMetric) -> Option<LogEvent> {
        LogEvent::new(self.history.peak(metric)?.1)
    }

    pub fn monitor(&mut self, enabled: bool) {
        if !enabled && self.poll.enabled() {
            self.history.paused = true;
        }
        self.poll.set_enabled(enabled, Instant::now());
    }

    pub fn finish(&mut self, result: Result<Option<Box<ContainerUsage>>, String>) {
        let now = Instant::now();
        let sampled_at = Local::now();
        self.history.push(
            now,
            sampled_at,
            result.as_ref().ok().and_then(Option::as_deref),
        );
        match result {
            Ok(usage) => {
                self.sample = Some((sampled_at, usage));
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
        self.poll.finished(now);
    }

    pub fn fields(
        &self,
        fields: &mut Vec<KeyedView>,
        visit: &Arc<()>,
        can_open_logs: bool,
        ctx: &ViewContext<TerminalApp>,
    ) {
        let enabled = self.poll.enabled();
        let monitor_visit = visit.clone();
        fields.push(KeyedView::new(
            "monitor-usage",
            Button::new()
                .style(ButtonStyle::Subtle)
                .horizontal_alignment(HorizontalAlignment::Left)
                .on_click(ctx.callback(move |_| {
                    message(Action::MonitorContainerUsage(
                        monitor_visit.clone(),
                        !enabled,
                    ))
                }))
                .content(if enabled {
                    "Pause live usage"
                } else if self.sample.is_some() || self.error.is_some() {
                    "Resume live usage"
                } else {
                    "Start live usage"
                }),
        ));
        let mut lines = Vec::new();
        if let Some(error) = &self.error {
            lines.push(format!("Sampling failed · {error}"));
        }
        if let Some((sampled_at, sample)) = &self.sample {
            let label = if enabled { "Last sampled" } else { "Paused" };
            let time = sampled_at.format("%Y-%m-%d %H:%M:%S %:z");
            lines.push(format!("{label} · {time}"));
            if let Some(usage) = sample {
                let memory =
                    format_memory_usage(&usage.memory_display(), usage.memory_basis_points());
                let tasks = usage
                    .tasks()
                    .map_or_else(|| "Unavailable".into(), |tasks| tasks.to_string());
                lines.extend([
                    format!("CPU · {}", usage.cpu_display()),
                    format!("Memory · {memory}"),
                    format!("Network received / sent · {}", usage.network_display()),
                    format!("Block I/O read / written · {}", usage.block_io_display()),
                    format!("Processes and threads · {tasks}"),
                ]);
            } else {
                lines.push("No usage reported for this container".into());
            }
        } else if enabled && self.error.is_none() {
            lines.push("Reading container usage…".into());
        }
        if !lines.is_empty() {
            fields.push(inspection::group("docker", "Usage", lines, ""));
        }
        self.history.fields(fields, visit, can_open_logs, ctx);
    }
}

#[derive(Default)]
struct UsageHistory {
    samples: VecDeque<Option<UsageReading>>,
    previous: Option<Instant>,
    paused: bool,
}

#[derive(Clone, Copy)]
struct UsageReading {
    at: DateTime<Local>,
    values: [Option<u64>; 2],
}

impl UsageHistory {
    fn push(&mut self, now: Instant, sampled_at: DateTime<Local>, usage: Option<&ContainerUsage>) {
        let skipped = self.previous.map_or(0, |previous| {
            (now.duration_since(previous).as_secs() / HISTORY_INTERVAL.as_secs()).saturating_sub(1)
        });
        let gaps = skipped
            .max(u64::from(self.paused))
            .min((HISTORY_SLOTS - 1) as u64) as usize;
        let sample = usage.map(|usage| UsageReading {
            at: sampled_at,
            values: [usage.cpu_basis_points(), usage.memory_basis_points()],
        });
        let discarded = (self.samples.len() + gaps + 1).saturating_sub(HISTORY_SLOTS);
        self.samples.drain(..discarded);
        self.samples.extend(std::iter::repeat_n(None, gaps));
        self.samples.push_back(sample);
        self.previous = Some(now);
        self.paused = false;
    }

    fn peak(&self, metric: UsageMetric) -> Option<(u64, DateTime<Local>)> {
        self.samples
            .iter()
            .flatten()
            .filter_map(|sample| Some((sample.values[metric as usize]?, sample.at)))
            .max_by_key(|&(value, _)| value)
    }

    fn fields(
        &self,
        fields: &mut Vec<KeyedView>,
        visit: &Arc<()>,
        can_open_logs: bool,
        ctx: &ViewContext<TerminalApp>,
    ) {
        let mut available = [false; 2];
        for (metric, name) in UsageMetric::ALL
            .into_iter()
            .zip(["CPU", "Memory limit usage"])
        {
            let Some((peak, at)) = self.peak(metric) else {
                continue;
            };
            let points: Vec<_> = self
                .samples
                .iter()
                .map(|sample| sample.and_then(|sample| sample.values[metric as usize]))
                .collect();
            let Some(chart) =
                resource_history::chart(name, points, peak.max(10_000), 12.0, format_percent)
            else {
                continue;
            };
            let caption = format!(
                "{name} peak · {} at {}",
                format_percent(peak),
                at.format("%Y-%m-%d %H:%M:%S %:z")
            );
            fields.push(KeyedView::new(
                name,
                StackPanel::new().spacing(2.0).children((
                    TextBlock::new()
                        .text(caption)
                        .text_wrapping(TextWrapping::Wrap),
                    chart,
                )),
            ));
            available[metric as usize] = LogEvent::new(at).is_some();
        }
        if available.contains(&true) {
            fields.push(KeyedView::new(
                "logs-around-usage-peak",
                View::component::<PeakLogsMenu>(PeakLogsMenuInput {
                    visit: visit.clone(),
                    enabled: can_open_logs,
                    available,
                    sender: ctx.sender(),
                }),
            ));
        }
    }
}

#[derive(Clone)]
struct PeakLogsMenuInput {
    visit: Arc<()>,
    enabled: bool,
    available: [bool; 2],
    sender: LocalSender<Message>,
}

impl PartialEq for PeakLogsMenuInput {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.visit, &other.visit)
            && self.enabled == other.enabled
            && self.available == other.available
    }
}

struct PeakLogsMenu;

impl Component for PeakLogsMenu {
    type Input = PeakLogsMenuInput;
    type Message = ();

    fn create(_: &Self::Input, _: &ComponentContext<Self>) -> Self {
        Self
    }

    fn view(&self, input: &Self::Input, _: &mut ViewContext<Self>) -> View {
        let visit = input.visit.clone();
        let metrics = UsageMetric::ALL
            .into_iter()
            .zip(input.available)
            .filter_map(|(metric, available)| available.then_some(metric));
        Button::new()
            .style(ButtonStyle::Subtle)
            .horizontal_alignment(HorizontalAlignment::Left)
            .is_enabled(input.enabled)
            .content("Logs around peak")
            .menu(Menu::new(
                metrics
                    .clone()
                    .map(|metric| MenuItem::item(metric.label(), metric.label())),
                input.sender.callback(move |label: String| {
                    metrics
                        .clone()
                        .find(|metric| metric.label() == label)
                        .map_or(Message::ControlIdle, |metric| {
                            message(Action::OpenContainerUsageLogs(visit.clone(), metric))
                        })
                }),
            ))
    }
}

pub(super) fn fields(
    details: &ContainerDetails,
    image_picker: Option<KeyedView>,
    network_picker: Option<KeyedView>,
    volume_picker: Option<KeyedView>,
) -> Vec<KeyedView> {
    let mut runtime = vec![format!("State · {}", details.status)];
    if let Some(health) = reported(details.health.as_deref()) {
        runtime.push(format!("Health · {health}"));
    }
    if let Some(restarts) = details.restarts {
        runtime.push(format!("Restarts · {restarts}"));
    }
    if let Some(code) = details.exit_code
        && (matches!(details.status.as_str(), "exited" | "dead") || code != 0)
    {
        runtime.push(format!("Exit code · {code}"));
    }
    if details.oom_killed == Some(true) {
        runtime.push("Killed by the out-of-memory handler".into());
    }
    for (label, value) in [
        ("Created", details.created.as_deref()),
        ("Last started", details.started.as_deref()),
        ("Last finished", details.finished.as_deref()),
    ] {
        if let Some(time) = value.and_then(local_time) {
            runtime.push(format!("{label} · {time}"));
        }
    }
    let mut configuration = vec![
        format!(
            "CPU limit · {}",
            match details.cpu_limit() {
                Some(cpus) => format!("{cpus} cores"),
                None if details.reports_cpu_limit() => "Not set".into(),
                None => "Unavailable".into(),
            }
        ),
        format!(
            "Memory limit · {}",
            match details.memory {
                Some(0) => "Not set".into(),
                Some(limit) => bytes(limit),
                None => "Unavailable".into(),
            }
        ),
    ];
    for (label, value) in [
        ("Image", details.image.as_deref()),
        ("Image ID", details.image_id.as_deref()),
        ("Logging driver", details.logging_driver.as_deref()),
        ("CPU set", details.cpuset.as_deref()),
    ] {
        if let Some(value) = reported(value) {
            configuration.push(format!("{label} · {value}"));
        }
    }
    if let Some(policy) = details.restart_policy() {
        configuration.push(format!("Restart policy · {policy}"));
    } else if let Some(name) = reported(details.restart_policy_name()) {
        configuration.push(format!("Restart policy · {name}"));
    }
    if details.auto_remove == Some(true) {
        configuration.push("Auto-removal · Enabled".into());
    }
    let mut networks = details
        .networks
        .iter()
        .map(|network| {
            let mut line = network.name.clone();
            for address in [network.ipv4.as_deref(), network.ipv6.as_deref()]
                .into_iter()
                .filter_map(|address| reported(address))
            {
                line.push_str(" · ");
                line.push_str(address);
            }
            line
        })
        .collect::<Vec<_>>();
    if let Some(mode) = reported(details.network_mode.as_deref()) {
        networks.insert(0, format!("Mode · {mode}"));
    }
    let mut ports = Vec::new();
    for (port, bindings) in details.ports.iter().flatten() {
        match bindings.as_deref() {
            None | Some([]) => ports.push(format!("{port} · Exposed only")),
            Some(bindings) => ports.extend(bindings.iter().map(|binding| {
                let host = match binding.host_ip.as_str() {
                    "" => "*".into(),
                    ip if ip.contains(':') => format!("[{ip}]"),
                    ip => ip.into(),
                };
                format!("{host}:{} → {port}", binding.host_port)
            })),
        }
    }
    let mounts = details
        .mounts
        .iter()
        .map(|mount| {
            let mode = mount_mode(mount.read_write);
            let target = match reported(mount.source.as_deref()) {
                Some(source) => format!("{source} → {}", mount.destination),
                None => mount.destination.clone(),
            };
            if let Some(name) = mount.volume_name() {
                format!("{} · {} · {target} · {mode}", mount.kind, name.as_str())
            } else {
                format!("{} · {target} · {mode}", mount.kind)
            }
        })
        .collect();
    let group = |label, lines, empty| inspection::group("docker", label, lines, empty);
    [
        group("Runtime", runtime, "No runtime information reported"),
        group("Configuration", configuration, "No configuration reported"),
    ]
    .into_iter()
    .chain(image_picker)
    .chain([group("Networks", networks, "No networks reported")])
    .chain(network_picker)
    .chain([
        group("Ports", ports, "No ports reported"),
        group("Mounts", mounts, "No mounts reported"),
    ])
    .chain(volume_picker)
    .collect()
}

pub(super) fn mount_mode(read_write: Option<bool>) -> &'static str {
    match read_write {
        Some(true) => "Read/write",
        Some(false) => "Read-only",
        None => "Mode unavailable",
    }
}

pub(super) fn attachment_picker<T>(
    key: &'static str,
    label: &'static str,
    choices: Vec<(String, T)>,
    enabled: bool,
    select: impl Fn(T) -> Action + 'static,
    ctx: &ViewContext<TerminalApp>,
) -> Option<KeyedView>
where
    T: Clone + 'static,
{
    let view: View = match choices.as_slice() {
        [] => return None,
        [(_, target)] => {
            let target = target.clone();
            Button::new()
                .style(ButtonStyle::Subtle)
                .horizontal_alignment(HorizontalAlignment::Left)
                .is_enabled(enabled)
                .on_click(ctx.callback(move |_| message(select(target.clone()))))
                .content(label)
        }
        _ => {
            let items: Vec<_> = choices.iter().map(|(name, _)| name.clone()).collect();
            ComboBox::new()
                .automation_name(label)
                .placeholder_text(format!("{label}…"))
                .is_enabled(enabled)
                .items_source(items)
                .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                    index
                        .and_then(|index| choices.get(index))
                        .map_or(Message::ControlIdle, |(_, target)| {
                            message(select(target.clone()))
                        })
                }))
                .into()
        }
    };
    Some(KeyedView::new(key, view))
}

fn reported(value: Option<&str>) -> Option<&str> {
    value.filter(|value| !value.is_empty())
}

pub(super) fn local_time(value: &str) -> Option<String> {
    let instant = DateTime::parse_from_rfc3339(value).ok()?;
    (instant.timestamp() >= 0).then(|| inspection::local_time(instant.to_utc()))
}

#[cfg(test)]
mod usage_history_tests {
    use super::*;

    #[test]
    fn review_uses_only_paused_numeric_measurements_and_skips_failed_refreshes() {
        let mut usage = Usage::default();
        let reading = serde_json::from_value(serde_json::json!({
            "ID": "private", "CPUPerc": "218.75%", "MemUsage": "1MiB / 8MiB",
            "MemPerc": "12.50%", "NetIO": "private", "BlockIO": "private", "PIDs": "private"
        }))
        .unwrap();
        usage.monitor(true);
        usage.finish(Ok(Some(Box::new(reading))));
        assert!(usage.paused_excerpt().is_none());
        usage.monitor(false);
        let text = usage.paused_excerpt().unwrap();
        assert!(text.contains("CPU=218.75%"));
        assert!(text.contains("Memory used (approximate)=1048576 bytes"));
        assert!(text.contains("Memory usage=12.50%"));
        assert!(!text.contains("private"));
        usage.finish(Err("private".into()));
        assert!(usage.paused_excerpt().is_none());
        usage.finish(Ok(None));
        assert!(usage.paused_excerpt().is_none());
    }

    #[test]
    fn shows_multicore_percentages_without_clamping() {
        assert_eq!(format_percent(0), "0.00%");
        assert_eq!(format_percent(21_875), "218.75%");
    }

    #[test]
    fn partially_reported_usage_adds_cpu_without_a_false_memory_point() {
        let mut counters = serde_json::json!({
            "ID": "a".repeat(64), "CPUPerc": "30.00%", "PIDs": "3",
            "MemUsage": "32MiB / 256MiB", "MemPerc": "12.50%"
        });
        let complete = serde_json::from_value(counters.clone()).unwrap();
        counters["CPUPerc"] = serde_json::json!("75.00%");
        counters["MemUsage"] = serde_json::json!("0B / 0B");
        counters["MemPerc"] = serde_json::json!("0.00%");
        let partial = serde_json::from_value(counters).unwrap();
        let start = Instant::now();
        let time = Local::now();
        let next = time + chrono::TimeDelta::seconds(HISTORY_INTERVAL.as_secs() as i64);
        let mut history = UsageHistory::default();
        history.push(start, time, Some(&complete));
        history.push(start + HISTORY_INTERVAL, next, Some(&partial));
        assert_eq!(history.peak(UsageMetric::Cpu), Some((7500, next)));
        assert_eq!(history.peak(UsageMetric::Memory), Some((1250, time)));
        assert_eq!(history.samples[1].unwrap().values, [Some(7500), None]);
    }

    #[test]
    fn retains_recent_samples_and_marks_paused_and_missing_intervals() {
        let now = Instant::now();
        let at = Local::now();
        let mut history = UsageHistory {
            samples: VecDeque::from([Some(UsageReading {
                at,
                values: [Some(0), Some(12)],
            })]),
            previous: Some(now),
            paused: true,
        };
        history.push(now + HISTORY_INTERVAL, at, None);
        assert_eq!(history.samples.len(), 3);
        assert!(history.samples.iter().skip(1).all(Option::is_none));

        history.push(now + HISTORY_INTERVAL * 4, at, None);
        assert_eq!(history.samples.len(), 6);
        assert_eq!(history.peak(UsageMetric::Cpu), Some((0, at)));

        history.push(now + HISTORY_INTERVAL * 150, at, None);
        assert_eq!(history.samples.len(), HISTORY_SLOTS);
        assert!(history.samples.iter().all(Option::is_none));
    }

    #[test]
    fn tracks_each_peak_time_and_prefers_the_latest_equal_reading() {
        let first = Local::now();
        let last = first + chrono::TimeDelta::seconds(5);
        let history = UsageHistory {
            samples: VecDeque::from([
                Some(UsageReading {
                    at: first,
                    values: [Some(21_875), Some(1_250)],
                }),
                None,
                Some(UsageReading {
                    at: last,
                    values: [Some(2_375), Some(1_250)],
                }),
            ]),
            ..UsageHistory::default()
        };
        assert_eq!(history.peak(UsageMetric::Cpu), Some((21_875, first)));
        assert_eq!(history.peak(UsageMetric::Memory), Some((1_250, last)));
        let usage = Usage {
            history,
            ..Usage::default()
        };
        assert_eq!(
            usage.peak_log_event(UsageMetric::Cpu).unwrap().at,
            first.to_utc()
        );
        assert_eq!(
            usage.peak_log_event(UsageMetric::Memory).unwrap().at,
            last.to_utc()
        );
    }
}
