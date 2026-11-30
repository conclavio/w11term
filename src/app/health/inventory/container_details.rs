use super::*;
use chrono::{DateTime, Local};
use w11term::ssh::health::HISTORY_INTERVAL;

pub(super) struct Inspection {
    id: ContainerId,
    pub visit: Arc<()>,
    pub requested: bool,
    details: Option<Box<ContainerDetails>>,
    error: Option<String>,
    name: String,
    usage: Usage,
}

#[derive(Default)]
struct Usage {
    next: Option<Instant>,
    sample: Option<(DateTime<Local>, Option<Box<ContainerUsage>>)>,
    error: Option<String>,
}

impl Inspection {
    pub fn new(id: ContainerId, name: String) -> Self {
        Self {
            id,
            visit: Arc::new(()),
            requested: true,
            details: None,
            error: None,
            name,
            usage: Usage::default(),
        }
    }

    pub fn next_request(&mut self) -> Option<Request> {
        if std::mem::take(&mut self.requested) {
            return Some(Request::ContainerDetails(self.id.clone()));
        }
        self.usage
            .next
            .filter(|&next| Instant::now() >= next)
            .map(|_| Request::ContainerUsage(self.id.clone()))
    }

    pub fn monitor_usage(&mut self, enabled: bool) {
        self.usage.next = enabled.then(Instant::now);
    }

    pub fn finish(&mut self, request: &Request, result: Result<Data, String>) {
        match (request, result) {
            (Request::ContainerDetails(_), Ok(Data::ContainerDetails(details))) => {
                self.details = Some(details);
                self.error = None;
            }
            (Request::ContainerDetails(_), Err(error)) => self.error = Some(error),
            (Request::ContainerUsage(_), Ok(Data::ContainerUsage(usage))) => {
                self.usage.sample = Some((Local::now(), usage));
                self.usage.error = None;
            }
            (Request::ContainerUsage(_), Err(error)) => self.usage.error = Some(error),
            _ => return,
        }
        if matches!(request, Request::ContainerUsage(_)) && self.usage.next.is_some() {
            self.usage.next = Some(Instant::now() + HISTORY_INTERVAL);
        }
    }

    pub fn fields(
        &self,
        pending: Option<&Request>,
        ctx: &ViewContext<TerminalApp>,
    ) -> Vec<KeyedView> {
        let details = self.details.as_deref();
        let name = details
            .map(|details| details.name.trim_start_matches('/'))
            .filter(|name| !name.is_empty())
            .unwrap_or(&self.name);
        let mut fields = vec![KeyedView::new(
            "identity",
            detail(
                &diagnostics::safe_text(name),
                &format!("ID {}", self.id.full()),
            ),
        )];
        if matches!(pending, Some(Request::ContainerDetails(_))) || self.requested {
            fields.push(KeyedView::new(
                "loading",
                caption("Reading container details…"),
            ));
        }
        if let Some(error) = &self.error {
            let error = diagnostics::safe_text(error);
            let text = if details.is_some() {
                format!("Previous result · {error}")
            } else {
                error
            };
            fields.push(KeyedView::new("error", caption(&text)));
        }
        if let Some(details) = details {
            self.usage.fields(&mut fields, &self.visit, ctx);
            fields.extend(container_fields(details));
        }
        fields
    }
}

impl Usage {
    fn fields(&self, fields: &mut Vec<KeyedView>, visit: &Arc<()>, ctx: &ViewContext<TerminalApp>) {
        let enabled = self.next.is_some();
        let visit = visit.clone();
        fields.push(KeyedView::new(
            "monitor-usage",
            Button::new()
                .style(ButtonStyle::Subtle)
                .horizontal_alignment(HorizontalAlignment::Left)
                .on_click(ctx.callback(move |_| {
                    message(Action::MonitorContainerUsage(visit.clone(), !enabled))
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
                let memory = match usage.memory_percent.as_str() {
                    "--" => usage.memory.clone(),
                    percent => format!("{} ({percent})", usage.memory),
                };
                lines.extend([
                    format!("CPU · {}", usage.cpu),
                    format!("Memory · {memory}"),
                    format!("Network received / sent · {}", usage.network),
                    format!("Block I/O read / written · {}", usage.block_io),
                    format!("Processes and threads · {}", usage.pids),
                ]);
            } else {
                lines.push("No usage reported for this container".into());
            }
        } else if enabled && self.error.is_none() {
            lines.push("Reading container usage…".into());
        }
        if !lines.is_empty() {
            fields.push(group("Usage", lines, ""));
        }
    }
}

fn container_fields(details: &ContainerDetails) -> Vec<KeyedView> {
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
        ("Restart policy", details.restart_policy.as_deref()),
        ("Logging driver", details.logging_driver.as_deref()),
        ("CPU set", details.cpuset.as_deref()),
    ] {
        if let Some(value) = reported(value) {
            configuration.push(format!("{label} · {value}"));
        }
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
            let mode = match mount.read_write {
                Some(true) => "Read/write",
                Some(false) => "Read-only",
                None => "Mode unavailable",
            };
            let target = match reported(mount.source.as_deref()) {
                Some(source) => format!("{source} → {}", mount.destination),
                None => mount.destination.clone(),
            };
            format!("{} · {target} · {mode}", mount.kind)
        })
        .collect();
    vec![
        group("Runtime", runtime, "No runtime information reported"),
        group("Configuration", configuration, "No configuration reported"),
        group("Networks", networks, "No networks reported"),
        group("Ports", ports, "No ports reported"),
        group("Mounts", mounts, "No mounts reported"),
    ]
}

fn reported(value: Option<&str>) -> Option<&str> {
    value.filter(|value| !value.is_empty())
}

fn local_time(value: &str) -> Option<String> {
    let instant = DateTime::parse_from_rfc3339(value).ok()?;
    if instant.timestamp() < 0 {
        return None;
    }
    Some(
        instant
            .with_timezone(&Local)
            .format("%Y-%m-%d %H:%M:%S %:z")
            .to_string(),
    )
}

fn group(label: &'static str, lines: Vec<String>, empty: &str) -> KeyedView {
    let value = if lines.is_empty() {
        empty.into()
    } else {
        lines
            .iter()
            .map(|line| diagnostics::safe_text(line))
            .collect::<Vec<_>>()
            .join("\n")
    };
    KeyedView::new(
        label,
        StackPanel::new().spacing(2.0).children((
            TextBlock::new().text(label),
            TextBlock::new()
                .automation_id(format!("docker-details-{}", label.to_ascii_lowercase()))
                .text(value)
                .text_wrapping(TextWrapping::Wrap)
                .is_text_selection_enabled(true),
        )),
    )
}
