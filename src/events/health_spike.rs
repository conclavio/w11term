//! A threshold alert carries only the triggering value and the limit.
//! Keep the host, process list, device names and history out of the event.
use super::Events;
use crate::ssh::health::{
    BlockIoTiming, PressureSeries, memory_activity::Metric as Activity, spike::format_rate_limit,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "metric", rename_all = "snake_case")]
pub enum HealthSpike {
    Cpu {
        percent: u8,
        limit: u8,
    },
    Core {
        core: u32,
        percent: u8,
        limit: u8,
    },
    #[serde(rename = "disk-busy")]
    DeviceBusy {
        major: u32,
        minor: u32,
        percent: u8,
        limit: u8,
    },
    #[serde(rename = "disk-read-wait")]
    DeviceReadWait {
        major: u32,
        minor: u32,
        wait_micros: u64,
        limit_micros: u64,
    },
    #[serde(rename = "disk-write-wait")]
    DeviceWriteWait {
        major: u32,
        minor: u32,
        wait_micros: u64,
        limit_micros: u64,
    },
    Ram {
        percent: u8,
        limit: u8,
    },
    #[serde(rename = "swap-in")]
    SwapIn {
        rate_thousandths: u64,
        limit_thousandths: u64,
    },
    #[serde(rename = "swap-out")]
    SwapOut {
        rate_thousandths: u64,
        limit_thousandths: u64,
    },
    #[serde(rename = "major-page-faults")]
    MajorPageFaults {
        rate_thousandths: u64,
        limit_thousandths: u64,
    },
    #[serde(rename = "ram-available")]
    RamAvailable {
        available_bytes: u64,
        limit_bytes: u64,
    },
    Swap {
        percent: u8,
        limit: u8,
    },
    Root {
        percent: u8,
        limit: u8,
    },
    #[serde(rename = "root-inodes")]
    RootInodes {
        percent: u8,
        limit: u8,
    },
    Mount {
        mount_id: u32,
        percent: u8,
        limit: u8,
    },
    #[serde(rename = "mount-inodes")]
    MountInodes {
        mount_id: u32,
        percent: u8,
        limit: u8,
    },
    #[serde(rename = "mount-free")]
    MountFree {
        mount_id: u32,
        available_bytes: u64,
        limit_bytes: u64,
    },
    #[serde(rename = "mount-free-inodes")]
    MountFreeInodes {
        mount_id: u32,
        free_inodes: u64,
        limit_inodes: u64,
    },
    Oom {
        count: u64,
    },
    #[serde(rename = "network-rx")]
    NetworkRx {
        ifindex: u32,
        bytes_per_second: u64,
        limit_bytes_per_second: u64,
    },
    #[serde(rename = "network-tx")]
    NetworkTx {
        ifindex: u32,
        bytes_per_second: u64,
        limit_bytes_per_second: u64,
    },
    #[serde(rename = "packet-problems")]
    PacketProblems {
        ifindex: u32,
        receive_errors: u64,
        receive_drops: u64,
        transmit_errors: u64,
        transmit_drops: u64,
    },
    Pressure {
        series: PressureSeries,
        basis_points: u16,
        limit_basis_points: u16,
    },
}

impl HealthSpike {
    pub fn description(self) -> String {
        let activity = |metric: Activity, rate, limit| {
            format!(
                "{} · {} · Limit {}",
                metric.label(),
                metric.format(rate),
                metric.format(limit)
            )
        };
        let (name, percent, limit) = match self {
            Self::Cpu { percent, limit } => ("Total CPU".into(), percent, limit),
            Self::Core {
                core,
                percent,
                limit,
            } => (format!("CPU {core}"), percent, limit),
            Self::DeviceBusy {
                major,
                minor,
                percent,
                limit,
            } => {
                return format!("Device {major}:{minor} · {percent}% busy · Limit {limit}%");
            }
            Self::DeviceReadWait {
                major,
                minor,
                wait_micros,
                limit_micros,
            }
            | Self::DeviceWriteWait {
                major,
                minor,
                wait_micros,
                limit_micros,
            } => {
                let direction = if matches!(self, Self::DeviceReadWait { .. }) {
                    "Read"
                } else {
                    "Write"
                };
                return format!(
                    "Device {major}:{minor} · {direction} wait {} · Limit {}",
                    BlockIoTiming::format_wait(wait_micros),
                    BlockIoTiming::format_wait(limit_micros)
                );
            }
            Self::Ram { percent, limit } => ("RAM used".into(), percent, limit),
            Self::RamAvailable {
                available_bytes,
                limit_bytes,
            } => {
                return format!(
                    "RAM available · {} · Limit {}",
                    crate::byte_count::exact(available_bytes),
                    crate::byte_count::exact(limit_bytes)
                );
            }
            Self::Swap { percent, limit } => ("Swap used".into(), percent, limit),
            Self::SwapIn {
                rate_thousandths,
                limit_thousandths,
            } => return activity(Activity::SwapIn, rate_thousandths, limit_thousandths),
            Self::SwapOut {
                rate_thousandths,
                limit_thousandths,
            } => return activity(Activity::SwapOut, rate_thousandths, limit_thousandths),
            Self::MajorPageFaults {
                rate_thousandths,
                limit_thousandths,
            } => return activity(Activity::MajorFaults, rate_thousandths, limit_thousandths),
            Self::Root { percent, limit } => ("Root disk used".into(), percent, limit),
            Self::RootInodes { percent, limit } => ("Root inodes used".into(), percent, limit),
            Self::Mount {
                mount_id,
                percent,
                limit,
            } => (format!("Mount {mount_id} disk used"), percent, limit),
            Self::MountInodes {
                mount_id,
                percent,
                limit,
            } => (format!("Mount {mount_id} inodes used"), percent, limit),
            Self::MountFree {
                mount_id,
                available_bytes,
                limit_bytes,
            } => {
                return format!(
                    "Mount {mount_id} · {} available · Limit {}",
                    crate::byte_count::exact(available_bytes),
                    crate::byte_count::exact(limit_bytes)
                );
            }
            Self::MountFreeInodes {
                mount_id,
                free_inodes,
                limit_inodes,
            } => {
                return format!(
                    "Mount {mount_id} · {free_inodes} free inodes · Limit {limit_inodes}"
                );
            }
            Self::Oom { count: 1 } => return "1 new OOM kill".into(),
            Self::Oom { count } => return format!("{count} new OOM kills"),
            Self::NetworkRx {
                ifindex,
                bytes_per_second,
                limit_bytes_per_second,
            }
            | Self::NetworkTx {
                ifindex,
                bytes_per_second,
                limit_bytes_per_second,
            } => {
                let direction = if matches!(self, Self::NetworkRx { .. }) {
                    "RX"
                } else {
                    "TX"
                };
                return format!(
                    "Interface {ifindex} · {direction} {} · Limit {}",
                    format_rate_limit(bytes_per_second),
                    format_rate_limit(limit_bytes_per_second),
                );
            }
            Self::PacketProblems {
                ifindex,
                receive_errors,
                receive_drops,
                transmit_errors,
                transmit_drops,
            } => {
                return format!(
                    "Interface {ifindex} · RX errors +{receive_errors} · RX drops +{receive_drops} · TX errors +{transmit_errors} · TX drops +{transmit_drops}"
                );
            }
            Self::Pressure {
                series,
                basis_points,
                limit_basis_points,
            } => {
                return format!(
                    "{} · 10 s {:.2}% · Limit {:.2}%",
                    series.label(),
                    f64::from(basis_points) / 100.,
                    f64::from(limit_basis_points) / 100.
                );
            }
        };
        format!("{name} {percent}% · Limit {limit}%")
    }
}

impl Events {
    pub fn record_health_spike(&self, generation: u64, spike: HealthSpike) {
        let mut data = serde_json::json!(spike);
        data["connection"] = generation.into();
        self.record_health_match(generation, "ssh-health-spike", data);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::{Inbox, NoticeCategory, SshConnectionPhase};
    use serde_json::json;

    #[test]
    fn memory_activity_events_preserve_fractional_readings_and_units() {
        for (metric, label) in [
            ("swap-in", "Swap in · 1.025 pages/s · Limit 0.200 pages/s"),
            ("swap-out", "Swap out · 1.025 pages/s · Limit 0.200 pages/s"),
            (
                "major-page-faults",
                "Major page faults · 1.025 faults/s · Limit 0.200 faults/s",
            ),
        ] {
            let json = json!({"metric":metric,"rate_thousandths":1025,"limit_thousandths":200});
            let hit: HealthSpike = serde_json::from_value(json.clone()).unwrap();
            assert_eq!(hit.description(), label);
            assert_eq!(json!(hit), json);
        }
    }

    #[test]
    fn available_ram_is_reported_in_bytes_without_host_or_process_details() {
        let hit = HealthSpike::RamAvailable {
            available_bytes: 1025,
            limit_bytes: 1 << 30,
        };
        assert_eq!(hit.description(), "RAM available · 1025 B · Limit 1 GiB");
        let json =
            json!({"metric":"ram-available","available_bytes":1025,"limit_bytes":1073741824});
        assert_eq!(json!(hit), json);
        assert_eq!(serde_json::from_value::<HealthSpike>(json).unwrap(), hit);
    }

    #[test]
    fn an_alert_belongs_only_to_the_connection_that_produced_it() {
        let inbox = Inbox::new(|| {});
        let pane = Events::default();
        pane.connect_inbox(5, "Loopback", &inbox);
        let hit = HealthSpike::Core {
            core: 12,
            percent: 97,
            limit: 95,
        };
        pane.record_health_spike(1, hit);
        pane.terminal_connected(2, true);
        pane.record_health_spike(1, hit);
        assert_eq!(inbox.unread_count(), 0);
        pane.record_health_spike(2, hit);
        pane.set_ssh_connection_phase(SshConnectionPhase::Disconnected);
        pane.record_health_spike(2, hit);
        let rows = inbox.rows();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0].message,
            "SSH Health paused · CPU 12 97% · Limit 95%"
        );
        assert!(rows[0].category == NoticeCategory::Ssh);
        assert!(inbox.acknowledge_wake().flash_taskbar);
        let hits: Vec<_> = pane
            .since(0)
            .events
            .into_iter()
            .filter(|event| event.kind == "ssh-health-spike")
            .map(|event| event.data)
            .collect();
        assert_eq!(
            hits,
            [json!({"connection":2,"metric":"core","core":12,"percent":97,"limit":95})]
        );
    }

    #[test]
    fn device_busy_alerts_identify_only_the_device_number_and_percentages() {
        let hit = HealthSpike::DeviceBusy {
            major: 8,
            minor: 0,
            percent: 91,
            limit: 75,
        };
        let data = json!({
            "metric": "disk-busy", "major": 8, "minor": 0, "percent": 91, "limit": 75
        });
        assert_eq!(json!(hit), data);
        assert_eq!(serde_json::from_value::<HealthSpike>(data).unwrap(), hit);
        assert_eq!(hit.description(), "Device 8:0 · 91% busy · Limit 75%");
    }

    #[test]
    fn disk_wait_alerts_show_milliseconds_and_keep_exact_microseconds_on_the_pipe() {
        for (metric, direction, hit) in [
            (
                "disk-read-wait",
                "Read",
                HealthSpike::DeviceReadWait {
                    major: 8,
                    minor: 0,
                    wait_micros: 12345,
                    limit_micros: 10000,
                },
            ),
            (
                "disk-write-wait",
                "Write",
                HealthSpike::DeviceWriteWait {
                    major: 8,
                    minor: 0,
                    wait_micros: 12345,
                    limit_micros: 10000,
                },
            ),
        ] {
            let data = json!({
                "metric": metric, "major": 8, "minor": 0, "wait_micros": 12345, "limit_micros": 10000
            });
            assert_eq!(json!(hit), data);
            assert_eq!(serde_json::from_value::<HealthSpike>(data).unwrap(), hit);
            assert_eq!(
                hit.description(),
                format!("Device 8:0 · {direction} wait 12.345 ms · Limit 10.000 ms")
            );
        }
    }

    #[test]
    fn inode_alerts_identify_the_counter_in_the_inbox_and_on_the_pipe() {
        let hit = HealthSpike::RootInodes {
            percent: 100,
            limit: 95,
        };
        let data = json!({"metric":"root-inodes","percent":100,"limit":95});
        assert_eq!(json!(hit), data);
        assert_eq!(serde_json::from_value::<HealthSpike>(data).unwrap(), hit);
        assert_eq!(hit.description(), "Root inodes used 100% · Limit 95%");
    }

    #[test]
    fn pressure_alerts_keep_two_decimal_places_in_the_inbox_and_exact_values_in_json() {
        let hit = HealthSpike::Pressure {
            series: PressureSeries::IoFull,
            basis_points: 51,
            limit_basis_points: 50,
        };
        assert_eq!(hit.description(), "I/O full · 10 s 0.51% · Limit 0.50%");
        assert_eq!(
            json!(hit),
            json!({
                "metric":"pressure", "series":"io_full", "basis_points":51, "limit_basis_points":50
            })
        );
    }

    #[test]
    fn throughput_alerts_report_direction_and_exact_rates_without_the_interface_name() {
        for (metric, direction, hit) in [
            (
                "network-rx",
                "RX",
                HealthSpike::NetworkRx {
                    ifindex: 7,
                    bytes_per_second: 1025,
                    limit_bytes_per_second: 1024,
                },
            ),
            (
                "network-tx",
                "TX",
                HealthSpike::NetworkTx {
                    ifindex: 7,
                    bytes_per_second: 1025,
                    limit_bytes_per_second: 1024,
                },
            ),
        ] {
            let data = json!({
                "metric": metric, "ifindex": 7,
                "bytes_per_second": 1025, "limit_bytes_per_second": 1024
            });
            assert_eq!(json!(hit), data);
            assert_eq!(serde_json::from_value::<HealthSpike>(data).unwrap(), hit);
            assert_eq!(
                hit.description(),
                format!("Interface 7 · {direction} 1025 B/s · Limit 1 KiB/s")
            );
        }
    }

    #[test]
    fn packet_alerts_share_only_the_index_and_interval_counts() {
        let hit = HealthSpike::PacketProblems {
            ifindex: 7,
            receive_errors: 0,
            receive_drops: 3,
            transmit_errors: 1,
            transmit_drops: 4,
        };
        let data = json!({
            "metric":"packet-problems", "ifindex":7, "receive_errors":0,
            "receive_drops":3, "transmit_errors":1, "transmit_drops":4
        });
        assert_eq!(json!(hit), data);
        assert_eq!(serde_json::from_value::<HealthSpike>(data).unwrap(), hit);
        assert_eq!(
            hit.description(),
            "Interface 7 · RX errors +0 · RX drops +3 · TX errors +1 · TX drops +4"
        );
    }

    #[test]
    fn oom_has_a_count_instead_of_a_percentage() {
        let hit = HealthSpike::Oom { count: 1 };
        assert_eq!(json!(hit), json!({"metric":"oom","count":1}));
        assert_eq!(hit.description(), "1 new OOM kill");
        assert_eq!(
            HealthSpike::Oom { count: 3 }.description(),
            "3 new OOM kills"
        );
    }
}
