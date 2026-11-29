use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use chrono::{DateTime, FixedOffset, SecondsFormat};
use serde_json::{Value, json};
use std::io::{self, BufWriter, Write};
use w11term::ssh::health::PacketProblemReading;

const SAVE: &str = "Save SSH Health snapshot…";
const COMPARE: &str = "Compare with saved SSH Health snapshot…";

#[derive(serde::Serialize)]
struct Endpoint {
    user: String,
    host: String,
    port: u16,
}

pub(super) struct Report {
    endpoint: Endpoint,
    snapshot: Arc<Snapshot>,
    previous: Option<Arc<Snapshot>>,
    sampled_at: DateTime<FixedOffset>,
    previous_sampled_at: Option<DateTime<FixedOffset>>,
    stale: bool,
    cpu: Option<u8>,
    cores: Arc<[(u32, Option<u8>)]>,
}

impl Report {
    fn write(&self, output: impl Write) -> io::Result<()> {
        let mut output = BufWriter::new(output);
        serde_json::to_writer_pretty(&mut output, &self.document()).map_err(io::Error::other)?;
        output.write_all(b"\n")?;
        output.flush()
    }

    pub(super) fn document(&self) -> Value {
        let current = &self.snapshot;
        let memory = &current.memory;
        let pressure = &current.pressure;
        let [one, five, fifteen] = current.load;
        let stamp =
            |time: DateTime<FixedOffset>| time.to_rfc3339_opts(SecondsFormat::Millis, false);
        let cores: Vec<_> = self
            .cores
            .iter()
            .map(|(id, percent)| json!({"id": id, "percent": percent}))
            .collect();
        let mounts: Vec<_> = current.mounts.iter().map(|mount| {
            json!({
                "id": mount.id,
                "path": mount.path.display(),
                "path_bytes_base64": encoded_if_non_utf8(mount.path.as_bytes()),
                "filesystem": mount.filesystem,
                "device_number": mount.device_number.map(|(major, minor)| format!("{major}:{minor}")),
                "space": mount.space.as_ref().map(|space| json!({
                    "total_bytes": space.total,
                    "used_bytes": space.used,
                    "available_bytes": space.available
                }))
            })
        }).collect();
        json!({
            "kind": "w11term-ssh-health",
            "schema_version": 1,
            "endpoint": self.endpoint,
            "sampled_at": stamp(self.sampled_at),
            "previous_sampled_at": self.previous_sampled_at.map(stamp),
            "stale": self.stale,
            "uptime_seconds": current.uptime_seconds,
            "load_average": {"one_minute": one, "five_minutes": five, "fifteen_minutes": fifteen},
            "cpu": {"total_percent": self.cpu, "logical_cpus": cores},
            "memory": {
                "total_bytes": memory.total,
                "available_bytes": memory.available,
                "used_bytes": memory.used(),
                "free_bytes": memory.free,
                "cache_bytes": memory.cache,
                "buffers_bytes": memory.buffers,
                "in_use_excluding_cache_bytes": memory.in_use_excluding_cache(),
                "swap_total_bytes": memory.swap_total,
                "swap_free_bytes": memory.swap_free
            },
            "pressure": {
                "windows_seconds": [10, 60, 300],
                "cpu_some_percent": pressure.cpu_some,
                "memory_some_percent": pressure.memory.some,
                "memory_full_percent": pressure.memory.full,
                "io_some_percent": pressure.io.some,
                "io_full_percent": pressure.io.full
            },
            "mounts": mounts,
            "block_io": self.block_io(),
            "network": self.network(),
            "processes": self.processes()
        })
    }

    fn block_io(&self) -> Option<Value> {
        let sample = self.snapshot.block_io.as_ref()?;
        let previous = self
            .previous
            .as_ref()
            .and_then(|prior| prior.block_io.as_ref());
        let devices: Vec<_> = sample
            .readings(previous)
            .map(|device| {
                let (major, minor) = device.identifier;
                json!({
                    "device_number": format!("{major}:{minor}"),
                    "name": String::from_utf8_lossy(device.name),
                    "name_bytes_base64": encoded_if_non_utf8(device.name),
                    "in_flight": device.in_flight,
                    "interval": device.usage.map(|usage| json!({
                        "read_bytes_per_second": usage.read_bytes_per_second,
                        "write_bytes_per_second": usage.write_bytes_per_second,
                        "busy_percent": usage.busy_percent
                    }))
                })
            })
            .collect();
        Some(json!({"partial": sample.partial, "devices": devices}))
    }

    fn network(&self) -> Option<Value> {
        let sample = self.snapshot.network.as_ref()?;
        let previous = self
            .previous
            .as_ref()
            .and_then(|prior| prior.network.as_ref());
        let interfaces: Vec<_> = sample
            .names()
            .map(|name| {
                let rates = previous.and_then(|prior| sample.rates(prior, name));
                let packets = match sample.packet_problems(previous, name) {
                    PacketProblemReading::Unavailable => json!({"state": "unavailable"}),
                    PacketProblemReading::Measuring => json!({"state": "measuring"}),
                    PacketProblemReading::Counted(counts) => json!({
                        "state": "counted",
                        "receive_errors": counts.receive_errors,
                        "receive_drops": counts.receive_drops,
                        "transmit_errors": counts.transmit_errors,
                        "transmit_drops": counts.transmit_drops
                    }),
                };
                json!({
                    "name": String::from_utf8_lossy(name),
                    "name_bytes_base64": encoded_if_non_utf8(name),
                    "receive_bytes_per_second": rates.map(|(receive, _)| receive),
                    "transmit_bytes_per_second": rates.map(|(_, transmit)| transmit),
                    "packet_problems": packets
                })
            })
            .collect();
        Some(json!({"partial": sample.partial, "interfaces": interfaces}))
    }

    fn processes(&self) -> Value {
        let sample = match &self.snapshot.processes {
            Processes::Sample(sample) => sample,
            Processes::NotRequested => return json!({"state": "not_requested"}),
            Processes::Unavailable => return json!({"state": "unavailable"}),
        };
        let previous = self
            .previous
            .as_ref()
            .and_then(|prior| match &prior.processes {
                Processes::Sample(before) => Some(before),
                _ => None,
            });
        let readings = sample.readings(previous);
        let entries: Vec<_> = readings
            .iter()
            .map(|(process, cpu)| {
                json!({
                    "pid": process.pid,
                    "name": process.name,
                    "start_ticks": process.start_ticks(),
                    "resident_bytes": process.resident_bytes,
                    "cpu_tenths_percent": cpu
                })
            })
            .collect();
        json!({
            "state": if sample.partial { "partial" } else { "complete" },
            "cpu_baseline_partial": previous.map(|sample| sample.partial),
            "entries": entries
        })
    }
}

fn encoded_if_non_utf8(bytes: &[u8]) -> Option<String> {
    std::str::from_utf8(bytes)
        .is_err()
        .then(|| STANDARD.encode(bytes))
}

pub(super) fn snapshot_buttons(
    health: &Panel,
    allowed: bool,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let Some(Connection { pane, generation }) =
        health.connection.filter(|_| health.reading.is_some())
    else {
        return View::empty();
    };
    let source = flame_graph::Connection { pane, generation };
    let allowed = allowed && health.baseline_picker.is_none();
    let button = |label, glyph, action| {
        title_tools::button(label)
            .is_enabled(allowed)
            .on_click(action)
            .content(
                FontIcon::new()
                    .glyph(glyph)
                    .tooltip_with(title_tools::below(label)),
            )
    };
    StackPanel::new()
        .grid_column(1)
        .orientation(Orientation::Horizontal)
        .children((
            button(
                COMPARE,
                "\u{e8ab}",
                ctx.callback(move |_| Message::Health(Action::CompareLive(source))),
            ),
            button(
                SAVE,
                "\u{e74e}",
                ctx.callback(move |_| Message::Health(Action::SaveSnapshot(source))),
            ),
        ))
}

impl TerminalApp {
    pub(super) fn save_health_snapshot(
        &mut self,
        source: flame_graph::Connection,
        ctx: &ComponentContext<Self>,
    ) {
        if self.export.pending.is_some() || self.health.baseline_picker.is_some() {
            return;
        }
        let Some(report) = self.freeze_health_reading(source) else {
            return;
        };
        self.begin_text_export(
            text_export::Subject::SshHealthSnapshot,
            move |file| report.write(file),
            ctx,
        );
    }

    pub(super) fn freeze_health_reading(&self, source: flame_graph::Connection) -> Option<Report> {
        let health = &self.health;
        if !health.open
            || health.saved.is_some()
            || health.inventory.is_some()
            || health.connection
                != Some(Connection {
                    pane: source.pane,
                    generation: source.generation,
                })
        {
            return None;
        }
        let reading = health.reading.as_ref()?;
        let link = self
            .triage_session()
            .filter(|session| session.pane_id == source.pane)?
            .ssh_connection_at(source.generation)?;
        let (host, user, port, _) = link.verified_endpoint();
        Some(Report {
            endpoint: Endpoint {
                host: host.into(),
                user: user.into(),
                port,
            },
            snapshot: reading.snapshot.clone(),
            previous: reading.previous_snapshot.clone(),
            sampled_at: reading.timestamp,
            previous_sampled_at: reading.previous_timestamp,
            stale: health.error.is_some(),
            cpu: reading.cpu,
            cores: reading.core_usage.clone(),
        })
    }
}
