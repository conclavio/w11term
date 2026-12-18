use super::{DateTime, FixedOffset, HISTORY_VERSION, POLL, Slot, Window};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use chrono::SecondsFormat;
use serde::Serialize;
use serde_json::{Value, json};
use std::io::{self, Write};
use w11term::ssh::health::saved::{
    HISTORY_KIND,
    history::{HISTORY_FILE_LIMIT, SavedOomIncrease},
};

#[derive(Serialize)]
struct Document<'a> {
    kind: &'static str,
    schema_version: u8,
    endpoint: Endpoint<'a>,
    sampled_at: String,
    stale: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    boot_id: Option<&'a str>,
    bucket_seconds: u64,
    buckets: Vec<Bucket>,
}

#[derive(Serialize)]
struct Endpoint<'a> {
    host: &'a str,
    user: &'a str,
    port: u16,
}

#[derive(Serialize)]
struct Bucket {
    seconds_before_latest_interval: u64,
    last_sampled_at: Option<String>,
    peaks: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    oom_kills_since_boot: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    oom_increase: Option<SavedOomIncrease>,
}

impl Document<'_> {
    fn write(&self, mut output: impl Write, limit: u64) -> io::Result<()> {
        // Dense histories can exceed the reader's cap from indentation alone.
        // Validate the entire document, including its LF, before writing it.
        let mut bytes = serde_json::to_vec_pretty(self).map_err(io::Error::other)?;
        if bytes.len() as u64 >= limit {
            bytes.clear();
            serde_json::to_writer(&mut bytes, self).map_err(io::Error::other)?;
            if bytes.len() as u64 >= limit {
                return Err(io::Error::other(format!(
                    "SSH Health history exceeds {limit} bytes"
                )));
            }
        }
        bytes.push(b'\n');
        output.write_all(&bytes)?;
        output.flush()
    }
}

impl Window {
    pub(in crate::app::health) fn write_report(
        &self,
        (host, user, port): (&str, &str, u16),
        sampled_at: DateTime<FixedOffset>,
        stale: bool,
        output: impl Write,
    ) -> io::Result<()> {
        self.report((host, user, port), sampled_at, stale)
            .write(output, HISTORY_FILE_LIMIT)
    }

    pub(in crate::app::health) fn report_document(
        &self,
        endpoint: (&str, &str, u16),
        sampled_at: DateTime<FixedOffset>,
        stale: bool,
    ) -> serde_json::Result<Value> {
        serde_json::to_value(self.report(endpoint, sampled_at, stale))
    }

    fn report<'a>(
        &'a self,
        (host, user, port): (&'a str, &'a str, u16),
        sampled_at: DateTime<FixedOffset>,
        stale: bool,
    ) -> Document<'a> {
        let bucket_seconds = POLL.as_secs();
        let buckets = self
            .intervals()
            .map(|(age, slot)| Bucket {
                seconds_before_latest_interval: age,
                last_sampled_at: slot.and_then(|slot| slot.last_sampled_at).map(timestamp),
                peaks: slot.map(|slot| measurements(slot)),
                oom_kills_since_boot: slot.and_then(|slot| slot.oom_kills_since_boot),
                oom_increase: slot.and_then(|slot| slot.oom_increase).map(Into::into),
            })
            .collect();
        Document {
            kind: HISTORY_KIND,
            schema_version: HISTORY_VERSION,
            endpoint: Endpoint { host, user, port },
            sampled_at: timestamp(sampled_at),
            stale,
            boot_id: self.boot_id.as_deref(),
            bucket_seconds,
            buckets,
        }
    }
}

fn measurements(slot: &Slot) -> Value {
    let cores: Vec<_> = slot
        .cores
        .iter()
        .map(|(id, percent)| json!({"id": id, "percent": percent}))
        .collect();
    let links: Vec<_> = slot
        .network
        .iter()
        .map(|(id, (receive, transmit))| {
            let mut row = json!({
                "name": String::from_utf8_lossy(&id.name),
                "name_bytes_base64": encoded_if_non_utf8(&id.name),
                "ifindex": id.index,
                "receive_bytes_per_second": receive,
                "transmit_bytes_per_second": transmit
            });
            if let Some(peaks) = slot.packet_problem_peaks.get(id) {
                row["packet_problem_peaks"] = json!(peaks);
            }
            row
        })
        .collect();
    let devices: Vec<_> = slot
        .block
        .iter()
        .map(|(id, usage)| {
            let (major, minor) = id.number;
            let mut row = json!({
                "device_number": format!("{major}:{minor}"),
                "device_sequence": id.sequence,
                "name": String::from_utf8_lossy(&id.name),
                "name_bytes_base64": encoded_if_non_utf8(&id.name),
                "busy_percent": usage.busy_percent,
                "read_bytes_per_second": usage.read_bytes_per_second,
                "write_bytes_per_second": usage.write_bytes_per_second
            });
            if usage.timing.has_values() {
                row["timing"] = json!(usage.timing);
            }
            row
        })
        .collect();
    let [cpu, memory, memory_full, io, io_full] = slot
        .pressure
        .map(|metric| metric.map(|points| f64::from(points) / 100.0));
    let mut result = json!({
        "cpu": {"total_percent": slot.total, "logical_cpus": cores},
        "memory": {
            "ram_used_percent": slot.memory.ram,
            "swap_used_percent": slot.memory.swap
        },
        "pressure": {
            "window_seconds": 10,
            "cpu_some_percent": cpu,
            "memory_some_percent": memory,
            "memory_full_percent": memory_full,
            "io_some_percent": io,
            "io_full_percent": io_full
        },
        "network": {"interfaces": links},
        "block_io": {"devices": devices}
    });
    if slot.memory_activity.available() {
        result["memory"]["activity"] = json!(slot.memory_activity);
    }
    result
}

fn timestamp(time: DateTime<FixedOffset>) -> String {
    time.to_rfc3339_opts(SecondsFormat::Millis, false)
}

fn encoded_if_non_utf8(bytes: &[u8]) -> Option<String> {
    std::str::from_utf8(bytes)
        .is_err()
        .then(|| STANDARD.encode(bytes))
}

#[cfg(test)]
mod tests {
    use super::super::{History, MemoryUsage, disk, network};
    use super::*;
    use std::time::Instant;
    use w11term::ssh::health::{BlockIoUsage, OomIncrease, PacketProblems};

    fn network_window() -> (Window, DateTime<FixedOffset>) {
        let sampled = DateTime::parse_from_rfc3339("2026-11-01T01:59:58-07:00").unwrap();
        let mut history = History::default();
        history.advance(Instant::now(), 100);
        history.add(Some(0), [].into_iter(), MemoryUsage::default());
        let slot = history.current_slot().unwrap();
        slot.last_sampled_at = Some(sampled);
        // A name may be reused with a new ifindex during the same interval.
        let link = |index| network::InterfaceId {
            name: (&b"eth\xff"[..]).into(),
            index,
        };
        for index in 1..=3 {
            slot.network.insert(link(index), (0, 2048));
        }
        slot.packet_problem_peaks.insert(
            link(1),
            PacketProblems {
                receive_errors: u64::MAX,
                receive_drops: 2,
                transmit_errors: 3,
                transmit_drops: 4,
            },
        );
        slot.packet_problem_peaks
            .insert(link(2), PacketProblems::default());
        (history.window(), sampled)
    }

    #[test]
    fn packet_peaks_round_trip_by_raw_interface_and_keep_zero_distinct_from_unknown() {
        let (window, sampled) = network_window();
        let endpoint = ("host", "alice", 22);
        let doc = window.report_document(endpoint, sampled, false).unwrap();
        let links = &doc["buckets"][23]["peaks"]["network"]["interfaces"];
        assert_eq!(
            links[0]["packet_problem_peaks"],
            json!({
                "receive_errors": u64::MAX, "receive_drops": 2,
                "transmit_errors": 3, "transmit_drops": 4
            })
        );
        assert_eq!(
            links[1]["packet_problem_peaks"],
            json!(PacketProblems::default())
        );
        assert!(links[2].get("packet_problem_peaks").is_none());
        let bytes = serde_json::to_vec(&doc).unwrap();
        let reopened = super::super::import::Opened::parse(&bytes).unwrap();
        assert_eq!(
            window.measured[0].packet_problem_peaks,
            reopened.window.measured[0].packet_problem_peaks
        );
        assert_eq!(
            reopened
                .window
                .report_document(endpoint, sampled, false)
                .unwrap(),
            doc
        );

        let mut legacy = doc;
        for link in legacy["buckets"][23]["peaks"]["network"]["interfaces"]
            .as_array_mut()
            .unwrap()
        {
            link.as_object_mut().unwrap().remove("packet_problem_peaks");
        }
        let reopened =
            super::super::import::Opened::parse(&serde_json::to_vec(&legacy).unwrap()).unwrap();
        assert!(reopened.window.measured[0].packet_problem_peaks.is_empty());
    }

    #[test]
    fn rejects_incomplete_or_invalid_packet_counts_and_duplicate_interface_rows() {
        let (window, sampled) = network_window();
        let doc = window
            .report_document(("host", "alice", 22), sampled, false)
            .unwrap();
        let invalid = |doc: &Value| {
            super::super::import::Opened::parse(&serde_json::to_vec(doc).unwrap()).is_err()
        };
        for bad in [
            None,
            Some(json!(-1)),
            Some(json!(0.5)),
            Some(json!("1")),
            Some(Value::Null),
        ] {
            let mut changed = doc.clone();
            let first = &mut changed["buckets"][23]["peaks"]["network"]["interfaces"][0];
            let counters = &mut first["packet_problem_peaks"];
            if let Some(value) = bad {
                counters["receive_errors"] = value;
            } else {
                counters.as_object_mut().unwrap().remove("receive_errors");
            }
            assert!(invalid(&changed));
        }
        let mut repeated = doc;
        repeated["buckets"][23]["peaks"]["network"]["interfaces"][2]["ifindex"] = json!(1);
        assert!(invalid(&repeated));
    }

    #[test]
    fn compact_history_fits_exactly_or_fails_before_writing_any_bytes() {
        let (window, sampled) = network_window();
        let doc = window.report(("host", "alice", 22), sampled, false);
        let mut compact = serde_json::to_vec(&doc).unwrap();
        compact.push(b'\n');
        let limit = compact.len() as u64;
        let mut bytes = Vec::new();
        doc.write(&mut bytes, limit).unwrap();
        assert_eq!(bytes, compact);
        assert!(super::super::import::Opened::parse(&bytes).is_ok());
        bytes.clear();
        assert!(doc.write(&mut bytes, limit - 1).is_err());
        assert!(bytes.is_empty());
    }

    #[test]
    fn saved_history_round_trips_an_oom_window_and_requires_its_boot() {
        let start = Instant::now();
        let from = DateTime::parse_from_rfc3339("2026-11-01T01:59:58-07:00").unwrap();
        let observed = DateTime::parse_from_rfc3339("2026-11-01T01:00:01-08:00").unwrap();
        let later = observed + chrono::Duration::seconds(1);
        let reported = OomIncrease::observe(Some(2), [from, from], [observed, observed]).unwrap();
        let mut history = History {
            boot_id: Some("9bad41f7-3825-4cc5-b7e9-28eba53a1615".into()),
            ..History::default()
        };
        history.advance(start, 100);
        history.add(Some(25), [].into_iter(), MemoryUsage::default());
        let slot = history.current_slot().unwrap();
        slot.last_sampled_at = Some(later);
        slot.record_oom(reported);
        let next = OomIncrease::observe(Some(3), [observed; 2], [later; 2]).unwrap();
        let combined = slot.record_oom(next).unwrap();
        assert_eq!(next.kills.get(), 3);
        assert_eq!(combined.kills.get(), 5);
        let mut report = history
            .window()
            .report_document(("host", "alice", 22), later, false)
            .unwrap();
        let parse =
            |doc: &Value| super::super::import::Opened::parse(&serde_json::to_vec(doc).unwrap());
        let reopened = parse(&report).unwrap();
        let (_, slot) = reopened.window.intervals().last().unwrap();
        assert_eq!(slot.unwrap().oom_increase, Some(combined));
        assert_eq!(reopened.window.oom_age(combined), Some(0));
        assert_eq!(reopened.window.observed_oom_kills(), 5);

        let mut malformed = report.clone();
        malformed["buckets"][23]["oom_increase"]["from"] =
            json!(timestamp(later + chrono::Duration::seconds(1)));
        assert!(parse(&malformed).is_err());
        report["boot_id"] = Value::Null;
        assert!(parse(&report).is_err());
        report["buckets"][23]
            .as_object_mut()
            .unwrap()
            .remove("oom_increase");
        let legacy = parse(&report).unwrap();
        let (_, slot) = legacy.window.intervals().last().unwrap();
        assert!(slot.unwrap().oom_increase.is_none());
    }

    #[test]
    fn writes_gaps_and_zero_peaks_across_a_clock_change_with_raw_device_identities() {
        let before = DateTime::parse_from_rfc3339("2026-11-01T01:59:55-07:00").unwrap();
        let after = DateTime::parse_from_rfc3339("2026-11-01T01:00:05-08:00").unwrap();
        let mut history = History::default();
        let start = Instant::now();
        let memory = MemoryUsage {
            ram: Some(25),
            swap: None,
        };
        let link = network::InterfaceId {
            index: 9,
            name: (&b"eth\xff"[..]).into(),
        };
        let device = disk::Device {
            number: (8, 1),
            sequence: 58,
            name: b"sda1".to_vec(),
        };
        history.advance(start, 100);
        history.add(Some(52), [(0, 0)].into_iter(), memory);
        let slot = history.current_slot().unwrap();
        slot.last_sampled_at = Some(before);
        slot.add_network([(&link, (2048, 0))].into_iter());
        let usage = BlockIoUsage {
            read_bytes_per_second: 128,
            write_bytes_per_second: 0,
            busy_percent: 75,
            timing: w11term::ssh::health::BlockIoTiming {
                read_wait_micros: Some(8750),
                write_wait_micros: None,
                average_queue_thousandths: Some(0),
            },
        };
        slot.add_block([(&device, usage)].into_iter());
        history.advance(start + POLL * 2, 110);
        history.add(None, std::iter::empty(), memory);
        history.current_slot().unwrap().last_sampled_at = Some(after);

        let mut bytes = Vec::new();
        history
            .window()
            .write_report(("example.test", "operator", 2222), after, true, &mut bytes)
            .unwrap();
        let reopened = super::super::import::Opened::parse(&bytes).unwrap();
        assert!(reopened.stale);
        assert_eq!(reopened.sampled_at, after);
        assert_eq!(
            &reopened.window.network_series(&link)[21..],
            &[Some((2048, 0)), None, None]
        );
        assert_eq!(
            &reopened.window.block_series(&device)[21..],
            &[Some(usage), None, None]
        );
        assert_eq!(
            &reopened.window.cpu_series(Some(0))[21..],
            &[Some(0), None, None]
        );
        let mut report: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(report["kind"], "w11term-ssh-health-history");
        assert_eq!(
            report["endpoint"],
            json!({"host": "example.test", "user": "operator", "port": 2222})
        );
        assert_eq!(report["stale"], true);
        assert_eq!(report["sampled_at"], "2026-11-01T01:00:05.000-08:00");
        let buckets = report["buckets"].as_array().unwrap();
        assert_eq!(buckets.len(), 24);
        assert_eq!(buckets[0]["seconds_before_latest_interval"], 115);
        assert_eq!(
            buckets[22],
            json!({"seconds_before_latest_interval": 5, "last_sampled_at": null, "peaks": null})
        );
        assert_eq!(
            buckets[21]["last_sampled_at"],
            "2026-11-01T01:59:55.000-07:00"
        );
        let peaks = &buckets[21]["peaks"];
        assert_eq!(
            peaks["cpu"]["logical_cpus"][0],
            json!({"id": 0, "percent": 0})
        );
        assert!(peaks["memory"]["swap_used_percent"].is_null());
        assert_eq!(peaks["network"]["interfaces"][0]["ifindex"], 9);
        assert_eq!(
            peaks["network"]["interfaces"][0]["name_bytes_base64"],
            "ZXRo/w=="
        );
        assert_eq!(
            peaks["network"]["interfaces"][0]["transmit_bytes_per_second"],
            0
        );
        assert_eq!(peaks["block_io"]["devices"][0]["device_sequence"], 58);
        assert_eq!(
            peaks["block_io"]["devices"][0]["timing"],
            json!({"read_wait_micros": 8750, "write_wait_micros": null, "average_queue_thousandths": 0})
        );
        assert_eq!(buckets[23]["last_sampled_at"], report["sampled_at"]);
        assert!(buckets[23]["peaks"]["cpu"]["total_percent"].is_null());

        report["buckets"][23]["peaks"]["memory"]["ram_used_percent"] = json!(101);
        let invalid = super::super::import::Opened::parse(&serde_json::to_vec(&report).unwrap());
        assert!(
            invalid
                .err()
                .unwrap()
                .to_string()
                .contains("percentage outside 0–100%")
        );
    }
}
