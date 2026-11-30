use super::*;
use w11term::diagnostic_text::signed_delta;

#[derive(Clone, Copy)]
pub(super) enum Unit {
    Percent,
    Pressure,
    Throughput,
}

impl Unit {
    fn format(self, value: u64, delta: bool) -> String {
        let suffix = if delta { " pp" } else { "%" };
        match self {
            Self::Percent => format!("{value}{suffix}"),
            Self::Pressure => format!("{}{suffix}", pressure_decimal(value)),
            Self::Throughput => format!("{}/s", bytes(value)),
        }
    }

    pub(super) fn reading(self, values: [Option<impl Into<u64>>; 2], compare: bool) -> String {
        let [before, after] = values.map(|value| value.map(Into::into));
        let display = |value: Option<u64>| {
            value.map_or_else(|| "Unavailable".into(), |value| self.format(value, false))
        };
        if !compare {
            return display(after);
        }
        let mut text = format!("Before {} · After {}", display(before), display(after));
        if let Some((before, after)) = before.zip(after) {
            let change = signed_delta(before, after, |value| self.format(value, true));
            text.push_str(&format!(" · Change {change}"));
        }
        text
    }
}

pub(super) fn visible<T: PartialEq>(pair: &[Option<T>; 2], changes_only: bool) -> bool {
    !changes_only || pair[0] != pair[1]
}

pub(super) fn paired<K: Clone + Ord, V: Copy + PartialEq>(
    before: Option<&BTreeMap<K, V>>,
    after: Option<&BTreeMap<K, V>>,
    changes_only: bool,
) -> Arc<[(K, [Option<V>; 2])]> {
    let mut pairs = BTreeMap::<&K, [Option<V>; 2]>::new();
    for (side, readings) in [before, after].into_iter().enumerate() {
        for (id, &reading) in readings.into_iter().flatten() {
            pairs.entry(id).or_default()[side] = Some(reading);
        }
    }
    pairs
        .into_iter()
        .filter(|(_, pair)| visible(pair, changes_only))
        .map(|(id, pair)| (id.clone(), pair))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comparisons_distinguish_zero_from_missing_and_use_percentage_points() {
        assert_eq!(
            Unit::Percent.reading([Some(74u8), Some(25)], true),
            "Before 74% · After 25% · Change −49 pp"
        );
        assert_eq!(
            Unit::Pressure.reading([Some(975u16), Some(250)], true),
            "Before 9.75% · After 2.50% · Change −7.25 pp"
        );
        assert_eq!(
            Unit::Throughput.reading([Some(0u64), Some(2048)], true),
            "Before 0 B/s · After 2.0 KiB/s · Change +2.0 KiB/s"
        );
        assert_eq!(
            Unit::Throughput.reading([Some(u64::MAX), None], true),
            format!("Before {}/s · After Unavailable", bytes(u64::MAX))
        );
    }

    #[test]
    fn pairs_matching_interfaces_and_keeps_replacements_separate() {
        let interface = |index| network::InterfaceId {
            name: (&b"eth0"[..]).into(),
            index,
        };
        let before = BTreeMap::from([
            (interface(2), (4096, 0)),
            (interface(3), (10, 1)),
            (interface(5), (0, 0)),
        ]);
        let after = BTreeMap::from([
            (interface(3), (20, 0)),
            (interface(4), (0, 0)),
            (interface(5), (0, 0)),
        ]);
        let comparison = paired(Some(&before), Some(&after), true);
        assert_eq!(
            &*comparison,
            &[
                (interface(2), [Some((4096, 0)), None]),
                (interface(3), [Some((10, 1)), Some((20, 0))]),
                (interface(4), [None, Some((0, 0))]),
            ]
        );
        assert_eq!(paired(Some(&before), Some(&after), false).len(), 4);
        assert!(!visible(&[None::<u64>, None], true));
        assert!(visible(&[Some(4096), Some(4097)], true));
    }
}
