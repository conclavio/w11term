//! Two consecutive Linux procfs snapshots. Report counts, since the actual
//! time between kernel reads is not captured by the scratchpad.
use super::counter;
use std::collections::BTreeMap;

fn headings(line: &str, expected: [&str; 3]) -> bool {
    let mut groups = line.split('|');
    expected.into_iter().all(|heading| {
        groups.next().is_some_and(|fields| {
            fields
                .split_ascii_whitespace()
                .eq(heading.split_ascii_whitespace())
        })
    }) && groups.next().is_none()
}

struct Device {
    line: usize,
    counts: [u64; 16],
}

fn devices<'a>(
    lines: &mut std::iter::Peekable<impl Iterator<Item = (usize, &'a str)>>,
) -> Option<BTreeMap<&'a str, Device>> {
    if !headings(lines.next()?.1, ["Inter-", "Receive", "Transmit"])
        || !headings(
            lines.next()?.1,
            [
                "face",
                "bytes packets errs drop fifo frame compressed multicast",
                "bytes packets errs drop fifo colls carrier compressed",
            ],
        )
    {
        return None;
    }
    let mut rows = BTreeMap::new();
    while let Some((index, row)) = lines.next_if(|(_, row)| row.contains(':')) {
        let (name, values) = row.split_once(':')?;
        let name = name.trim_ascii_start();
        if rows.len() >= 512
            || !(1..=15).contains(&name.len())
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        {
            return None;
        }
        let mut values = values.split_ascii_whitespace();
        let mut counts = [0; 16];
        for value in &mut counts {
            *value = counter(values.next()?)?;
        }
        let device = Device {
            line: index + 1,
            counts,
        };
        if values.next().is_some() || rows.insert(name, device).is_some() {
            return None;
        }
    }
    Some(rows)
}

pub(in crate::ssh::triage) struct InterfaceInterval {
    pub name: String,
    pub first: usize,
    pub last: usize,
    delta: [u64; 16],
}

impl InterfaceInterval {
    pub fn counts(&self) -> String {
        let d = &self.delta;
        format!(
            "RX {} B, drops {}, errors {} · TX {} B, drops {}, errors {}",
            d[0], d[3], d[2], d[8], d[11], d[10]
        )
    }

    pub fn description(&self) -> String {
        format!(
            "Largest RX + TX excluding lo · {} · {} · stdout lines {} and {}",
            self.name,
            self.counts(),
            self.first,
            self.last,
        )
    }

    pub fn has_traffic(&self) -> bool {
        self.delta[0] != 0 || self.delta[8] != 0
    }
}

pub(in crate::ssh::triage) fn interface(text: &str) -> Option<InterfaceInterval> {
    let mut lines = text.strip_suffix('\n')?.split('\n').enumerate().peekable();
    let before = devices(&mut lines)?;
    let after = devices(&mut lines)?;
    if lines.next().is_some() || before.len() != after.len() {
        return None;
    }
    let mut largest = None;
    let mut largest_bytes = 0;
    for (name, first) in before {
        let last = after.get(name)?;
        let mut delta = last.counts;
        for (value, start) in delta.iter_mut().zip(first.counts) {
            *value = value.checked_sub(start)?;
        }
        // procfs exposes names, not the loopback flag or interface index.
        let bytes = u128::from(delta[0]) + u128::from(delta[8]);
        if name != "lo" && (largest.is_none() || bytes > largest_bytes) {
            largest = Some((name, first.line, last.line, delta));
            largest_bytes = bytes;
        }
    }
    let (name, first, last, delta) = largest?;
    Some(InterfaceInterval {
        name: name.to_owned(),
        first,
        last,
        delta,
    })
}

fn tcp_fields<'a>(header: &'a str, values: &str) -> Option<BTreeMap<&'a str, u64>> {
    let mut values = values.strip_prefix("Tcp: ")?.split_ascii_whitespace();
    let mut fields = BTreeMap::new();
    for field in header.strip_prefix("Tcp: ")?.split_ascii_whitespace() {
        let value = values.next()?;
        if fields.len() >= 64
            || field.len() > 64
            || !field.bytes().all(|b| b.is_ascii_alphanumeric())
        {
            return None;
        }
        // The MaxConn sentinel -1 is legitimate and is never a delta.
        let value = if field == "MaxConn" && value == "-1" {
            0
        } else {
            counter(value)?
        };
        if fields.insert(field, value).is_some() {
            return None;
        }
    }
    values.next().is_none().then_some(fields)
}

pub(super) fn tcp(text: &str) -> Option<String> {
    let mut lines = text.strip_suffix('\n')?.split('\n');
    let before = tcp_fields(lines.next()?, lines.next()?)?;
    let mut after = tcp_fields(lines.next()?, lines.next()?)?;
    if lines.next().is_some() || before.len() != after.len() {
        return None;
    }
    for (name, start) in before {
        let value = after.get_mut(name)?;
        // Connection count and configuration fields are not monotonic.
        if !matches!(
            name,
            "CurrEstab" | "MaxConn" | "RtoAlgorithm" | "RtoMin" | "RtoMax"
        ) {
            *value = value.checked_sub(start)?;
        }
    }
    Some(format!(
        "TCP · Segments in {} · Segments out {} · Retransmitted {} · Input errors {} · stdout lines 2 and 4",
        after.get("InSegs")?,
        after.get("OutSegs")?,
        after.get("RetransSegs")?,
        after.get("InErrs")?
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEAD: &str = concat!(
        "Inter-|   Receive    |  Transmit\n",
        " face |bytes packets errs drop fifo frame compressed multicast|bytes packets errs drop fifo colls carrier compressed\n"
    );

    fn device(name: &str, rx: u64, tx: u64) -> String {
        format!(" {name}: {rx} 10 0 0 0 0 0 0 {tx} 20 0 0 0 0 0 0\n")
    }

    #[test]
    fn largest_interface_matches_names_across_reordering_and_ignores_loopback() {
        let before = device("eth0", 10, 20) + &device("lo", 0, 0) + &device("eth1", 910, 800);
        let after = device("lo", 999, 999)
            + &device("eth1", 920, 810)
            + " eth0: 11 11 2 3 0 0 0 0 50 21 4 5 0 0 0 0\n";
        let text = format!("{HEAD}{before}{HEAD}{after}");
        assert_eq!(
            interface(&text).unwrap().description(),
            "Largest RX + TX excluding lo · eth0 · RX 1 B, drops 3, errors 2 · TX 30 B, drops 5, errors 4 · stdout lines 3 and 10"
        );
        for line in [3, 10] {
            assert!(
                text.lines()
                    .nth(line - 1)
                    .unwrap()
                    .trim_start()
                    .starts_with("eth0:")
            );
        }
        assert!(interface(&text.replace("eth0", "bad/name")).is_none());
        assert!(interface(&text.replace("eth0", "eth1")).is_none());
        assert!(interface(&text.replace("errs drop", "drop errs")).is_none());
        assert!(interface(&text.replace("920", "1")).is_none());
        assert!(interface(&text.replace("920", "18446744073709551616")).is_none());
        assert!(interface(text.trim_end()).is_none());
    }

    #[test]
    fn interface_rejects_unmatched_or_extra_snapshots_and_ranks_without_overflow() {
        let before = format!("{HEAD}{}", device("enp0s3.5", 0, 0));
        let after = format!("{HEAD}{}", device("enp0s3.5", u64::MAX, u64::MAX));
        assert!(
            interface(&format!("{before}{after}"))
                .unwrap()
                .description()
                .len()
                < 350
        );
        assert!(interface(&format!("{before}{after}{before}")).is_none());
        assert!(interface(&format!("{before}{after}{}", device("extra", 0, 0))).is_none());
        assert!(interface(&format!("{before}{after}").replace("enp0s3.5", "lo")).is_none());
        assert!(interface(&format!("{before}{after}").replacen("enp0s3.5", "eth1", 1)).is_none());
    }

    #[test]
    fn tcp_uses_named_counters_and_allows_a_falling_established_gauge() {
        let first =
            "Tcp: MaxConn CurrEstab InSegs OutSegs RetransSegs InErrs\nTcp: -1 8 20 30 3 2\n";
        let last =
            "Tcp: CurrEstab MaxConn InErrs RetransSegs OutSegs InSegs\nTcp: 4 -1 3 5 40 31\n";
        let text = format!("{first}{last}");
        assert_eq!(
            super::super::observation("/proc/net/snmp", &text)
                .unwrap()
                .pairs,
            [[1, 3], [2, 4]]
        );
        assert_eq!(
            tcp(&text).unwrap(),
            "TCP · Segments in 11 · Segments out 10 · Retransmitted 2 · Input errors 1 · stdout lines 2 and 4"
        );
        for bad in [
            last.replace("3 5", "3 2"),
            last.replace("31", "-1"),
            last.replace("31", "31 5"),
            last.replace("InErrs", "Other"),
            last.replace("InErrs", "InSegs"),
            last.replace(" 31", ""),
            last.replace("31", "18446744073709551616"),
            format!("{last}{last}"),
            String::new(),
        ] {
            assert!(tcp(&format!("{first}{bad}")).is_none());
        }
    }
}
