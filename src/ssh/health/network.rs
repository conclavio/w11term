use super::{comparable_interval, units_per_second};
use std::{
    collections::{BTreeMap, HashMap},
    time::Duration,
};

pub const MAX_INTERFACES: usize = 512;

/// A literal device selected from a live Linux sample. The name alone
/// cannot distinguish an interface recreated after the review opened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NamedInterface {
    name: String,
    index: std::num::NonZeroU32,
}

impl NamedInterface {
    pub fn new(name: &str, index: std::num::NonZeroU32) -> Option<Self> {
        super::triage::packet_capture::PacketCaptureOptions::supports_named_interface(name).then(
            || Self {
                name: name.to_owned(),
                index,
            },
        )
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn scratchpad_checks(&self) -> [String; 2] {
        let name = &self.name;
        let index = self.index;
        // Keep all reads relative to the opened device. Recheck the current
        // mapping before publishing either result, including after sleep.
        let guard = format!(
            r#"set -ef
path=/sys/class/net/{name}
changed() {{ echo "Interface changed since inspection" >&2; exit 82; }}
cd "$path" || changed
verify() {{
    [ "$(cat ifindex)" = "{index}" ] && [ "$(cat "$path/ifindex")" = "{index}" ] || changed
}}
verify"#
        );
        [
            ("Link settings", r#"for key in operstate carrier mtu speed duplex tx_queue_len; do
    IFS= read -r value 2>/dev/null < "$key" || value=unavailable
    printf "%s=%s\n" "$key" "$value"
done"#),
            ("Traffic and packet counters", r#"sample() {
    read -r uptime rest < /proc/uptime || exit 1
    printf "uptime=%s\n" "$uptime"
    for key in rx_bytes rx_packets rx_errors rx_dropped tx_bytes tx_packets tx_errors tx_dropped; do
        IFS= read -r value < "statistics/$key" || exit 1
        printf "%s=%s\n" "$key" "$value"
    done
}
sample
sleep 1
sample"#),
        ].map(|(title, body)| {
            let script = format!("# Interface {name} index {index} - {title}\n{guard}\nresult=$(\n{body}\n)\nverify\nprintf \"%s\\n\" \"$result\"");
            format!("/bin/sh -c {}", super::triage::quote(&script))
        })
    }
}

#[derive(Debug)]
pub struct NetworkSample {
    uptime: Duration,
    interfaces: BTreeMap<Vec<u8>, Interface>,
    // A duplicate name or index invalidates the watch binding, not the
    // remaining devices in a partial sample.
    names_by_index: HashMap<u32, Option<Vec<u8>>>,
    pub partial: bool,
}

#[derive(Debug)]
pub(super) struct Interface {
    index: u32,
    received: u64,
    transmitted: u64,
    problems: Option<PacketProblems>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PacketProblems {
    pub receive_errors: u64,
    pub receive_drops: u64,
    pub transmit_errors: u64,
    pub transmit_drops: u64,
}

impl PacketProblems {
    fn since(self, previous: Self) -> Option<Self> {
        Some(Self {
            receive_errors: self.receive_errors.checked_sub(previous.receive_errors)?,
            receive_drops: self.receive_drops.checked_sub(previous.receive_drops)?,
            transmit_errors: self.transmit_errors.checked_sub(previous.transmit_errors)?,
            transmit_drops: self.transmit_drops.checked_sub(previous.transmit_drops)?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PacketProblemReading {
    Unavailable,
    Measuring,
    Counted(PacketProblems),
}

impl Interface {
    fn rates(&self, before: &Self, elapsed: Duration) -> Option<(u64, u64)> {
        let rate =
            |after: u64, before| units_per_second(u128::from(after.checked_sub(before)?), elapsed);
        Some((
            rate(self.received, before.received)?,
            rate(self.transmitted, before.transmitted)?,
        ))
    }

    pub(super) fn activity(
        &self,
        before: &Self,
        elapsed: Duration,
    ) -> Option<super::InterfaceActivity> {
        let (rx_bytes_per_second, tx_bytes_per_second) = self.rates(before, elapsed)?;
        Some(super::InterfaceActivity {
            elapsed,
            rx_bytes_per_second,
            tx_bytes_per_second,
            problems: self
                .problems
                .zip(before.problems)
                .and_then(|(now, old)| now.since(old)),
        })
    }
}

impl NetworkSample {
    pub(super) fn into_activity(
        self,
        key: &std::hash::RandomState,
    ) -> Option<super::interval::AnonymousSet<Interface>> {
        if self.partial {
            return None;
        }
        super::interval::AnonymousSet::new(
            key,
            self.uptime,
            self.interfaces
                .into_iter()
                .map(|(name, link)| ((name, link.index), link)),
        )
    }

    pub fn names(&self) -> impl ExactSizeIterator<Item = &[u8]> {
        self.interfaces.keys().map(Vec::as_slice)
    }

    /// Interface names and kernel indices, in name order.
    pub fn identities(&self) -> impl ExactSizeIterator<Item = (&[u8], u32)> {
        self.interfaces
            .iter()
            .map(|(name, link)| (name.as_slice(), link.index))
    }

    pub(super) fn unique_name(&self, index: u32) -> Option<&[u8]> {
        let name = self.names_by_index.get(&index)?.as_deref()?;
        (self.interfaces.get(name)?.index == index).then_some(name)
    }

    /// Receive and transmit byte rates, averaged over the comparable interval.
    pub fn rates(&self, previous: &Self, name: &[u8]) -> Option<(u64, u64)> {
        let (elapsed, current, before) = self.comparable(previous, name)?;
        current.rates(before, elapsed)
    }

    /// Kernel interface error and drop counter increases over the comparable interval.
    pub fn packet_problems(&self, previous: Option<&Self>, name: &[u8]) -> PacketProblemReading {
        let Some(problems) = self.interfaces.get(name).and_then(|link| link.problems) else {
            return PacketProblemReading::Unavailable;
        };
        previous
            .and_then(|before| self.comparable(before, name))
            .filter(|(_, current, before)| {
                current.received >= before.received && current.transmitted >= before.transmitted
            })
            .and_then(|(_, _, before)| problems.since(before.problems?))
            .map_or(
                PacketProblemReading::Measuring,
                PacketProblemReading::Counted,
            )
    }

    /// A spike watch must not attribute increments across a missed probe to
    /// the most recent interval, even when the chart can still show a rate.
    pub(super) fn packet_spike(&self, before: &Self, name: &[u8]) -> Option<PacketProblems> {
        if self.uptime.checked_sub(before.uptime)? >= super::HISTORY_INTERVAL * 2 {
            return None;
        }
        match self.packet_problems(Some(before), name) {
            PacketProblemReading::Counted(counts) if counts != PacketProblems::default() => {
                Some(counts)
            }
            _ => None,
        }
    }

    fn comparable<'a>(
        &'a self,
        previous: &'a Self,
        name: &[u8],
    ) -> Option<(Duration, &'a Interface, &'a Interface)> {
        let elapsed = comparable_interval(self.uptime, previous.uptime)?;
        let current = self.interfaces.get(name)?;
        let before = previous.interfaces.get(name)?;
        (current.index == before.index).then_some((elapsed, current, before))
    }
}

#[derive(Default)]
pub(super) struct Decoder {
    interfaces: BTreeMap<Vec<u8>, Interface>,
    names_by_index: HashMap<u32, Option<Vec<u8>>>,
    end: Option<(Duration, bool)>,
    partial: bool,
}

impl Decoder {
    pub(super) fn record(&mut self, line: &[u8]) {
        let mut fields = line.split(|&byte| byte == b'\t');
        match fields.next() {
            Some(b"network") if self.end.is_none() => {
                if self.interfaces.len() == MAX_INTERFACES || self.interface(fields).is_none() {
                    self.partial = true;
                }
            }
            Some(b"network-end") if self.end.is_none() => {
                let (Some(uptime), Some(status), None) =
                    (fields.next(), fields.next(), fields.next())
                else {
                    return;
                };
                let partial = match status {
                    b"complete" => false,
                    b"partial" => true,
                    _ => return,
                };
                let uptime = std::str::from_utf8(uptime)
                    .ok()
                    .and_then(|text| text.parse().ok())
                    .and_then(|seconds| Duration::try_from_secs_f64(seconds).ok());
                self.end = uptime.map(|time| (time, partial));
            }
            _ => self.partial = true,
        }
    }

    fn interface<'a>(&mut self, mut fields: impl Iterator<Item = &'a [u8]>) -> Option<()> {
        let name = fields.next()?;
        if !(1..=15).contains(&name.len()) {
            return None;
        }
        let duplicate = self.interfaces.get(name);
        if let Some(first) = duplicate
            && let Some(entry) = self.names_by_index.get_mut(&first.index)
        {
            *entry = None;
        }
        let index = std::str::from_utf8(fields.next()?).ok()?.parse().ok()?;
        // A missing sysfs index is reported as zero. Remember collisions
        // before parsing counters so a malformed row cannot mask one.
        if index != 0 {
            if let Some(entry) = self.names_by_index.get_mut(&index) {
                *entry = None;
            } else if self.names_by_index.len() < MAX_INTERFACES {
                self.names_by_index
                    .insert(index, duplicate.is_none().then(|| name.to_vec()));
            }
        }
        if duplicate.is_some() {
            return None;
        }
        let received = counter(fields.next()?)?;
        let transmitted = counter(fields.next()?)?;
        let problems = fields.next().and_then(|receive_errors| {
            let problems = (|| {
                let problems = PacketProblems {
                    receive_errors: counter(receive_errors)?,
                    receive_drops: counter(fields.next()?)?,
                    transmit_errors: counter(fields.next()?)?,
                    transmit_drops: counter(fields.next()?)?,
                };
                fields.next().is_none().then_some(problems)
            })();
            self.partial |= problems.is_none();
            problems
        });
        self.interfaces.insert(
            name.to_vec(),
            Interface {
                index,
                received,
                transmitted,
                problems,
            },
        );
        Some(())
    }

    pub(super) fn finish(self) -> Option<NetworkSample> {
        let (uptime, partial) = self.end?;
        Some(NetworkSample {
            uptime,
            interfaces: self.interfaces,
            names_by_index: self.names_by_index,
            partial: partial || self.partial,
        })
    }
}

fn counter(value: &[u8]) -> Option<u64> {
    std::str::from_utf8(value).ok()?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interface_checks_bind_a_literal_name_and_index_and_fit_the_review_editor() {
        let index = std::num::NonZeroU32::new(42).unwrap();
        for name in [
            "any",
            "7",
            "../lo",
            "eth0;id",
            "a'b",
            "foo\nbar",
            "-q",
            "x$(pwd)",
            "abcdefghijklmnop",
        ] {
            assert!(NamedInterface::new(name, index).is_none());
        }
        let link = NamedInterface::new("eth0.25", index).unwrap();
        let [settings, traffic] = link.scratchpad_checks();
        for command in [&settings, &traffic] {
            crate::ssh::ReviewedCheck::validate(command).unwrap();
            assert!(command.contains("path=/sys/class/net/eth0.25"));
            assert!(command.contains("index 42"));
            assert_eq!(command.matches("\nverify\n").count(), 2);
            assert!(command.rfind("\nverify\n").unwrap() > command.find("result=$(").unwrap());
            assert!(!command.contains("address"));
        }
        assert!(settings.contains("operstate carrier mtu"));
        assert!(traffic.contains("rx_errors rx_dropped"));
        assert!(traffic.contains("sleep 1"));
    }

    fn decode(records: &[u8]) -> Option<NetworkSample> {
        let mut decoder = Decoder::default();
        for row in records.split(|&byte| byte == b'\n') {
            decoder.record(row);
        }
        decoder.finish()
    }

    #[test]
    fn uses_fractional_uptime_and_preserves_zero_and_wide_counters() {
        let before =
            decode(b"network\teth0\t2\t18446744073709540863\t15\nnetwork-end\t100.10\tcomplete")
                .unwrap();
        let current =
            decode(b"network\teth0\t2\t18446744073709551615\t15\nnetwork-end\t105.35\tcomplete")
                .unwrap();
        assert_eq!(current.rates(&before, b"eth0"), Some((2048, 0)));
        assert_eq!(current.rates(&current, b"eth0"), None);
        assert_eq!(current.rates(&before, b"lo"), None);
        assert_eq!(before.rates(&current, b"eth0"), None);
    }

    #[test]
    fn partial_network_reports_keep_only_unambiguous_watch_identities() {
        let sample = decode(
            b"network\tgood\xff\t7\t10\t20\n\
              network\tno-index\t0\t10\t20\n\
              network\tone\t8\t10\t20\nnetwork\ttwo\t8\t10\t20\n\
              network\tdup\t9\t10\t20\nnetwork\tdup\t10\t10\t20\n\
              network\talias\t11\t10\t20\nnetwork\tbroken\t11\tbad\t20\n\
              network-end\t100.0\tpartial",
        )
        .unwrap();
        assert!(sample.partial);
        assert_eq!(sample.unique_name(7), Some(b"good\xff".as_slice()));
        for index in [0, 8, 9, 10, 11, 12] {
            assert_eq!(sample.unique_name(index), None);
        }
    }

    #[test]
    fn changed_interface_reset_counter_and_long_gap_need_a_new_baseline() {
        let before = decode(b"network\teth0\t2\t100\t200\nnetwork-end\t100.10\tcomplete").unwrap();
        for records in [
            b"network\teth0\t3\t200\t300\nnetwork-end\t105.10\tcomplete".as_slice(),
            b"network\teth0\t2\t200\t100\nnetwork-end\t105.10\tcomplete",
            b"network\teth0\t2\t200\t300\nnetwork-end\t130.11\tcomplete",
        ] {
            assert_eq!(decode(records).unwrap().rates(&before, b"eth0"), None);
        }
    }

    #[test]
    fn counts_receive_and_transmit_errors_and_drops_over_the_sample_interval() {
        let before =
            decode(b"network\teth0\t2\t100\t200\t80\t7\t20\t30\nnetwork-end\t100.25\tcomplete")
                .unwrap();
        let current =
            decode(b"network\teth0\t2\t200\t400\t82\t14\t20\t33\nnetwork-end\t105.50\tcomplete")
                .unwrap();
        assert_eq!(
            current.packet_problems(Some(&before), b"eth0"),
            PacketProblemReading::Counted(PacketProblems {
                receive_errors: 2,
                receive_drops: 7,
                transmit_errors: 0,
                transmit_drops: 3,
            })
        );
        let quiet =
            decode(b"network\teth0\t2\t300\t600\t82\t14\t20\t33\nnetwork-end\t110.25\tcomplete")
                .unwrap();
        assert_eq!(
            quiet.packet_problems(Some(&current), b"eth0"),
            PacketProblemReading::Counted(PacketProblems::default())
        );
    }

    #[test]
    fn distinguishes_unavailable_counters_from_an_incomparable_interval() {
        let before =
            decode(b"network\teth0\t2\t100\t200\t80\t7\t20\t30\nnetwork-end\t100.25\tcomplete")
                .unwrap();
        assert_eq!(
            before.packet_problems(None, b"eth0"),
            PacketProblemReading::Measuring
        );
        for records in [
            b"network\teth0\t3\t110\t250\t80\t9\t20\t31\nnetwork-end\t105.25\tcomplete".as_slice(),
            b"network\teth0\t2\t90\t250\t80\t9\t20\t31\nnetwork-end\t105.25\tcomplete",
            b"network\teth0\t2\t110\t250\t79\t9\t20\t31\nnetwork-end\t105.25\tcomplete",
            b"network\teth0\t2\t110\t250\t80\t9\t20\t31\nnetwork-end\t99.25\tcomplete",
            b"network\teth0\t2\t110\t250\t80\t9\t20\t31\nnetwork-end\t145.25\tcomplete",
        ] {
            let sample = decode(records).unwrap();
            assert_eq!(
                sample.packet_problems(Some(&before), b"eth0"),
                PacketProblemReading::Measuring
            );
        }
        let short = decode(b"network\teth0\t2\t110\t250\nnetwork-end\t105.25\tcomplete").unwrap();
        assert!(!short.partial);
        let malformed =
            decode(b"network\teth0\t2\t110\t250\t8\tbad\t9\t10\nnetwork-end\t105.25\tcomplete")
                .unwrap();
        assert!(malformed.partial);
        for sample in [&short, &malformed] {
            assert_eq!(
                sample.packet_problems(Some(&before), b"eth0"),
                PacketProblemReading::Unavailable
            );
            assert_eq!(sample.rates(&before, b"eth0"), Some((2, 10)));
        }
        let after_short =
            decode(b"network\teth0\t2\t130\t260\t80\t9\t20\t31\nnetwork-end\t110.25\tcomplete")
                .unwrap();
        assert_eq!(
            after_short.packet_problems(Some(&short), b"eth0"),
            PacketProblemReading::Measuring
        );
    }

    #[test]
    fn malformed_or_bounded_rows_preserve_valid_network_data() {
        assert!(decode(b"network\teth0\t2\t10\t20").is_none());
        assert!(decode(b"network-end\tNaN\tcomplete").is_none());
        let sample = decode(
            b"network\t\xff\t2\t10\t20\nnetwork\teth0\t3\tbad\t20\nnetwork-end\t1.0\tcomplete",
        )
        .unwrap();
        assert!(sample.partial);
        assert_eq!(sample.names().collect::<Vec<_>>(), [b"\xff".as_slice()]);

        let over_limit: String = (0..=MAX_INTERFACES)
            .map(|index| format!("network\tveth{index}\t{index}\t7\t8\n"))
            .collect();
        let sample = decode(format!("{over_limit}network-end\t1.0\tcomplete").as_bytes()).unwrap();
        assert!(sample.partial);
        assert_eq!(sample.names().len(), MAX_INTERFACES);
    }
}
