use super::{CpuUsage, PacketProblemReading, ProcessScope, Processes, Snapshot, Target};
use anyhow::{Context, Result, bail};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use chrono::{DateTime, FixedOffset, Local, SecondsFormat};
use serde_json::{Value, json};
use std::{
    io::{self, BufWriter, Write},
    sync::Arc,
    time::Duration,
};

#[derive(Debug)]
pub struct ReportSample {
    pub snapshot: Arc<Snapshot>,
    pub timestamp: DateTime<FixedOffset>,
}

#[derive(serde::Serialize)]
struct Endpoint {
    user: String,
    host: String,
    port: u16,
}

pub struct Report {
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
    pub(super) fn group_reading(&self) -> super::group::Reading {
        super::group::Reading {
            uptime_seconds: self.snapshot.uptime_seconds,
            cpu_percent: self.cpu,
            memory_used: self.snapshot.memory.used(),
            memory_total: self.snapshot.memory.total,
            load_one_minute: self.snapshot.load[0],
            root_space: self.snapshot.root_space(),
            root_inodes: self.snapshot.root_inodes(),
            sampled_at: self.sampled_at,
        }
    }

    pub fn new(
        (host, user, port): (&str, &str, u16),
        current: ReportSample,
        previous: Option<ReportSample>,
        cpu: CpuUsage,
        stale: bool,
    ) -> Self {
        let previous =
            previous.filter(|before| current.snapshot.can_compare_counters(&before.snapshot));
        Self {
            endpoint: Endpoint {
                host: host.into(),
                user: user.into(),
                port,
            },
            snapshot: current.snapshot,
            sampled_at: current.timestamp,
            previous_sampled_at: previous.as_ref().map(|sample| sample.timestamp),
            previous: previous.map(|sample| sample.snapshot),
            stale,
            cpu: cpu.total,
            cores: cpu.cores,
        }
    }

    pub fn write(&self, output: impl Write) -> io::Result<()> {
        let mut output = BufWriter::new(output);
        serde_json::to_writer_pretty(&mut output, &self.document()).map_err(io::Error::other)?;
        output.write_all(b"\n")?;
        output.flush()
    }

    pub fn document(&self) -> Value {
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
                "space": mount.space,
                "inodes": mount.inodes
            })
        }).collect();
        let mut report = json!({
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
                "swap_free_bytes": memory.swap_free,
                "oom_kills_since_boot": current.oom_kills,
                "oom_kills_since_previous_sample": self.previous.as_deref()
                    .and_then(|before| current.oom_kill_delta(before))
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
        });
        if let Some(coverage) = current.mount_coverage {
            report["mount_coverage"] = json!(coverage);
        }
        if let Some(coverage) = current.capacity_coverage {
            report["capacity_coverage"] = json!(coverage);
        }
        let activity = current.memory_activity(self.previous.as_deref());
        if activity.available() {
            report["memory"]["activity"] = json!(activity);
        }
        report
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
                let interval = device.usage.map(|usage| {
                    let mut interval = json!({
                        "read_bytes_per_second": usage.read_bytes_per_second,
                        "write_bytes_per_second": usage.write_bytes_per_second,
                        "busy_percent": usage.busy_percent
                    });
                    if usage.timing.has_values() {
                        interval["timing"] = json!(usage.timing);
                    }
                    interval
                });
                json!({
                    "device_number": format!("{major}:{minor}"),
                    "name": String::from_utf8_lossy(device.name),
                    "name_bytes_base64": encoded_if_non_utf8(device.name),
                    "in_flight": device.in_flight,
                    "interval": interval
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
        let storage = sample.readable_storage();
        let entries: Vec<_> = readings
            .iter()
            .map(|(process, cpu)| {
                let mut entry = json!({
                    "pid": process.pid,
                    "name": process.name,
                    "start_ticks": process.start_ticks(),
                    "resident_bytes": process.resident_bytes,
                    "cpu_tenths_percent": cpu,
                    "major_millifaults_per_second": readings.major_millifaults_per_second(process)
                });
                if let Some(parent) = process.parent_pid {
                    entry["parent_pid"] = json!(parent);
                }
                if storage.is_some() {
                    entry["storage_io"] =
                        readings
                            .storage_rates(process)
                            .map_or(Value::Null, |rates| {
                                json!({
                                    "read_bytes_per_second": rates.read,
                                    "write_bytes_per_second": rates.write,
                                })
                            });
                }
                entry
            })
            .collect();
        let mut report = json!({
            "state": if sample.partial { "partial" } else { "complete" },
            "cpu_baseline_partial": previous.map(|sample| sample.partial),
            "entries": entries
        });
        if let Some(readable) = storage {
            let elapsed = readings.storage_elapsed();
            report["storage_io"] = json!({
                "readable_processes": readable,
                "interval_seconds": elapsed.map(|interval| interval.as_secs_f64()),
                "baseline_partial": elapsed.and(previous).map(|sample| sample.partial),
            });
        }
        report
    }
}

impl Target {
    pub(crate) async fn collect_report(&self, processes: ProcessScope) -> Result<Report> {
        let first = self
            .sample(processes)
            .await
            .context("Taking the first SSH Health sample")?;
        let previous = ReportSample {
            snapshot: Arc::new(first),
            timestamp: Local::now().fixed_offset(),
        };
        let mut lease = self.lease.clone();
        tokio::select! {
            biased;
            _ = lease.changed() => bail!("The selected SSH connection closed or changed"),
            _ = tokio::time::sleep(Duration::from_secs(1)) => {}
        }
        let second = self
            .sample(processes)
            .await
            .context("Taking the second SSH Health sample")?;
        let current = ReportSample {
            snapshot: Arc::new(second),
            timestamp: Local::now().fixed_offset(),
        };
        let usage = current.snapshot.cpu_usage(Some(&previous.snapshot));
        let (host, user, port, _) = self.link.verified_endpoint();
        Ok(Report::new(
            (host, user, port),
            current,
            Some(previous),
            usage,
            false,
        ))
    }
}

fn encoded_if_non_utf8(bytes: &[u8]) -> Option<String> {
    std::str::from_utf8(bytes)
        .is_err()
        .then(|| STANDARD.encode(bytes))
}
