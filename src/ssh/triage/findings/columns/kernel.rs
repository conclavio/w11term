//! Field names for the collector's Linux fallback formats. Keep raw values
//! and only label rows from snapshots accepted by the measurement parsers.
use crate::ssh::triage::{intervals, snapshots};

// https://man7.org/linux/man-pages/man5/proc_stat.5.html
const CPU: &[&str] = &[
    "CPU",
    "user",
    "nice",
    "system",
    "idle",
    "iowait",
    "irq",
    "softirq",
    "steal",
    "guest",
    "guest_nice",
];
// https://docs.kernel.org/admin-guide/iostats.html
const DISK: &[&str] = &[
    "Major",
    "Minor",
    "Device",
    "Reads",
    "Read_merged",
    "Read_sectors",
    "Read_ms",
    "Writes",
    "Write_merged",
    "Write_sectors",
    "Write_ms",
    "In_flight",
    "IO_ms",
    "Weighted_ms",
    "Discards",
    "Discard_merged",
    "Discard_sectors",
    "Discard_ms",
    "Flushes",
    "Flush_ms",
];
const NETWORK: &[&str] = &[
    "Interface",
    "RX_bytes",
    "RX_packets",
    "RX_errs",
    "RX_drop",
    "RX_fifo",
    "RX_frame",
    "RX_compressed",
    "RX_multicast",
    "TX_bytes",
    "TX_packets",
    "TX_errs",
    "TX_drop",
    "TX_fifo",
    "TX_colls",
    "TX_carrier",
    "TX_compressed",
];

pub(super) fn reading<'a>(
    source: &str,
    text: &'a str,
    line: usize,
) -> Option<Vec<(&'a str, &'a str)>> {
    let row = text.lines().nth(line.checked_sub(1)?)?;
    if row.len() > 2048 {
        return None;
    }
    // Validate before assigning positional labels. In particular, /proc/net/dev
    // must have the expected receive and transmit headers in both snapshots.
    match source {
        "/proc/loadavg" => {
            snapshots::observation(source, text)?;
        }
        "/proc/PID/stat" => {
            intervals::process::parse(text)?;
        }
        _ => {
            intervals::observation(source, text)?;
        }
    }
    let words = row.split_ascii_whitespace();
    let headers: &[&str] = match source {
        "/proc/loadavg" => &["1m", "5m", "15m", "Running/total", "Last_PID"],
        "/proc/stat" => CPU,
        "/proc/diskstats" => DISK,
        "/proc/vmstat" => {
            let mut fields = words;
            let name = fields.next()?;
            let units = match name {
                "pgpgin" | "pgpgout" => "KiB",
                "pswpin" | "pswpout" => "Pages",
                "pgmajfault" => "Faults",
                _ => return None,
            };
            return Some(vec![("Counter", name), (units, fields.next()?)]);
        }
        "/proc/net/dev" => {
            let (name, counters) = row.split_once(':')?;
            let fields =
                std::iter::once(name.trim_ascii()).chain(counters.split_ascii_whitespace());
            return Some(NETWORK.iter().copied().zip(fields).collect());
        }
        "/proc/net/snmp" if matches!(line, 2 | 4) => {
            // Each snapshot has its own order. Leave the actual header lines as text.
            let header = text.lines().nth(line - 2)?.strip_prefix("Tcp: ")?;
            if header.len() > 2048 {
                return None;
            }
            let names = std::iter::once("Protocol").chain(header.split_ascii_whitespace());
            return Some(names.zip(words).collect());
        }
        "/proc/PID/stat" => {
            let names: &[&str] = if line == 1 {
                &["Format", "Ticks/s", "Start_s", "End_s", "Matched"]
            } else {
                &[
                    "PID",
                    "Start_ticks",
                    "User_1",
                    "System_1",
                    "User_2",
                    "System_2",
                    "Command",
                ]
            };
            return Some(names.iter().copied().zip(row.split('\t')).collect());
        }
        _ => return None,
    };
    // The disk parser accepts 11, 15 or 17 counters after the device name.
    Some(headers.iter().copied().zip(words).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_and_memory_follow_the_physical_row_and_counter_units() {
        let cpu = "cpu 0 0 0 0 0 0 0 0 0 0\ncpu0 0 0 0 0 0 0 0 0 0 0\n\
                   cpu 1 2 3 4 5 6 7 8 9 10\ncpu0 1 2 3 4 5 6 7 8 9 10\n";
        let cols = reading("/proc/stat", cpu, 4).unwrap();
        assert_eq!(cols[0], ("CPU", "cpu0"));
        assert_eq!(cols[5], ("iowait", "5"));
        assert_eq!(cols[10], ("guest_nice", "10"));
        assert!(reading("/proc/stat", cpu, 0).is_none());
        assert!(reading("/proc/stat", &cpu.replace(" 10\n", "\n"), 1).is_none());
        let memory = "pgpgin 1\npgpgout 2\npswpin 3\npswpout 4\npgmajfault 5\n\
                      pgmajfault 8\npswpout 9\npgpgin 10\npgpgout 11\npswpin 12\n";
        for (line, expected) in [
            (6, ("Faults", "8")),
            (7, ("Pages", "9")),
            (8, ("KiB", "10")),
        ] {
            assert_eq!(reading("/proc/vmstat", memory, line).unwrap()[1], expected);
        }
    }

    #[test]
    fn disk_fields_end_at_the_last_present_group() {
        for (tail, last) in [
            ("", ("Weighted_ms", "11")),
            (" 12 13 14 15", ("Discard_ms", "15")),
            (" 12 13 14 15 16 17", ("Flush_ms", "17")),
        ] {
            let row = format!("8 0 sda 1 2 3 4 5 6 7 8 9 10 11{tail}\n");
            let text = row.repeat(2);
            let cols = reading("/proc/diskstats", &text, 2).unwrap();
            assert_eq!(cols[5], ("Read_sectors", "3"));
            assert_eq!(cols[11], ("In_flight", "9"));
            assert_eq!(cols.last(), Some(&last));
        }
        assert!(
            reading(
                "/proc/diskstats",
                &"8 0 sda 1 2 3 4 5 6 7 8 9 10 11 12\n".repeat(2),
                2
            )
            .is_none()
        );
    }

    #[test]
    fn tcp_follows_the_second_header_and_preserves_the_maxconn_sentinel() {
        let tcp = "Tcp: MaxConn InSegs OutSegs RetransSegs InErrs\nTcp: -1 1 2 3 4\n\
                   Tcp: InErrs OutSegs InSegs MaxConn RetransSegs\nTcp: 8 7 6 -1 5\n";
        assert!(reading("/proc/net/snmp", tcp, 3).is_none());
        assert_eq!(
            reading("/proc/net/snmp", tcp, 2).unwrap()[2],
            ("InSegs", "1")
        );
        let second = reading("/proc/net/snmp", tcp, 4).unwrap();
        assert_eq!(second[3], ("InSegs", "6"));
        assert_eq!(second[4], ("MaxConn", "-1"));
        assert!(reading("/proc/net/snmp", &tcp.replace("8 7", "8"), 2).is_none());
    }

    #[test]
    fn interface_names_can_touch_the_first_value_and_both_directions_have_labels() {
        let table = "Inter-| Receive | Transmit\n\
                     face |bytes packets errs drop fifo frame compressed multicast|bytes packets errs drop fifo colls carrier compressed\n\
                     eth0:100 1 0 0 0 0 0 0 200 2 0 0 0 0 0 0\n".repeat(2);
        let cols = reading("/proc/net/dev", &table, 6).unwrap();
        assert_eq!(cols[0], ("Interface", "eth0"));
        assert_eq!(cols[1], ("RX_bytes", "100"));
        assert_eq!(cols[9], ("TX_bytes", "200"));
        assert!(reading("/proc/net/dev", &table, 5).is_none());
        assert!(
            reading(
                "/proc/net/dev",
                &table.replace("bytes packets", "packets bytes"),
                6
            )
            .is_none()
        );
    }

    #[test]
    fn process_names_with_spaces_and_load_averages_keep_their_original_fields() {
        let text = "proc-cpu-v1\t100\t5.00\t7.00\t42\n42\t7\t80\t10\t300\t40\tjob worker\n";
        assert_eq!(
            reading("/proc/PID/stat", text, 1).unwrap()[1],
            ("Ticks/s", "100")
        );
        let fields = reading("/proc/PID/stat", text, 2).unwrap();
        assert_eq!(fields[4], ("User_2", "300"));
        assert_eq!(fields[6], ("Command", "job worker"));
        assert!(reading("/proc/PID/stat", &text.replace("300", "3"), 2).is_none());
        assert_eq!(
            reading("/proc/loadavg", "1.00 0.25 0.10 2/20 123\n", 1).unwrap()[3],
            ("Running/total", "2/20")
        );
    }
}
