use super::*;

// Resolve the SSH identity once for all rows. Repeat on activation before
// accepting either a peak or an individual interval from a queued menu.
pub(super) struct Journals<'a> {
    reports: Reports<'a>,
    sources: [Option<Connection>; 2],
}

impl State {
    pub(super) fn journals(&self, session: &Session) -> Option<Journals<'_>> {
        let reports = self.reports()?;
        let sources = [Some(reports.before), reports.after].map(|report| {
            let source = saved_logs::connection(session, report?.endpoint())?;
            if matches!(self, State::Watch { source: expected, .. } if *expected != source) {
                return None;
            }
            Some(source)
        });
        sources
            .iter()
            .any(Option::is_some)
            .then_some(Journals { reports, sources })
    }

    pub(in crate::app::health) fn journal_targets(
        &self,
        session: &Session,
        slot: Option<usize>,
    ) -> Option<(&Arc<()>, Vec<saved_logs::Peak>)> {
        let journals = self.journals(session)?;
        Some((journals.reports.visit, journals.targets(slot)))
    }
}

impl Journals<'_> {
    pub(super) fn peak_button(
        &self,
        enabled: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> Option<View> {
        saved_logs::journal_button(
            saved_logs::JournalMenu::Summary(PEAK_LOGS),
            self.reports.visit,
            self.targets(None),
            enabled,
            ctx,
        )
    }

    pub(super) fn interval_button(
        &self,
        slot: usize,
        enabled: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> Option<View> {
        saved_logs::journal_button(
            saved_logs::JournalMenu::StorageInterval(slot),
            self.reports.visit,
            self.targets(Some(slot)),
            enabled,
            ctx,
        )
    }

    fn targets(&self, slot: Option<usize>) -> Vec<saved_logs::Peak> {
        let labels = if self.reports.after.is_some() {
            [
                ["Before interval", "Before read peak", "Before write peak"],
                ["After interval", "After read peak", "After write peak"],
            ]
        } else {
            [["Interval", "Read peak", "Write peak"]; 2]
        };
        let mut targets = Vec::new();
        let reports = [Some(self.reports.before), self.reports.after];
        for ((report, source), [interval, read, write]) in
            reports.into_iter().zip(self.sources).zip(labels)
        {
            let (Some(report), Some(source)) = (report, source) else {
                continue;
            };
            let mut add = |label, observation: &Observation| {
                if let Some(range) = observation
                    .sample_time()
                    .ok()
                    .and_then(saved_logs::range_around)
                {
                    targets.push(saved_logs::Peak {
                        label,
                        source,
                        range,
                    });
                }
            };
            if let Some(index) = slot {
                // Use the recorded timestamp even if the probe ran late. The
                // displayed age is only a position on this side's chart.
                if let Some(Some(point)) = report.buckets.get(index)
                    && (point.read_bytes_per_second.is_some()
                        || point.write_bytes_per_second.is_some())
                {
                    add(interval, point);
                }
            } else {
                for (direction, label) in [
                    (StorageDirection::Read, read),
                    (StorageDirection::Write, write),
                ] {
                    if let Some(peak) = report.coverage(direction).peak {
                        add(label, peak.sample);
                    }
                }
            }
        }
        targets
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::num::NonZeroU32;
    use w11term::ssh::health::process_io::StorageInterval;

    #[test]
    fn interval_journals_match_each_side_by_timestamp_and_keep_measured_zero() {
        let before_time =
            chrono::DateTime::parse_from_rfc3339("2026-11-01T01:59:58-07:00").unwrap();
        let after_time = chrono::DateTime::parse_from_rfc3339("2026-11-01T01:00:10-08:00").unwrap();
        let report = |time| {
            let mut buckets = std::array::from_fn(|_| None);
            for (offset, read) in [(2, Some(81)), (1, Some(0)), (3, None)] {
                buckets[HISTORY_SLOTS - offset] = Some(Observation::new(
                    if offset == 2 {
                        time - chrono::Duration::seconds(11)
                    } else {
                        time
                    },
                    StorageInterval {
                        elapsed: POLL,
                        read,
                        write: None,
                    },
                ));
            }
            Report::new(
                ("host", "user", 22),
                (NonZeroU32::new(42).unwrap(), 9),
                time,
                Status::Stopped,
                buckets,
            )
        };
        let before = report(before_time);
        let after = report(after_time);
        let visit = Arc::new(());
        let source = Connection {
            pane: 1,
            generation: 2,
        };
        let mut journals = Journals {
            reports: Reports {
                visit: &visit,
                before: &before,
                after: Some(&after),
                watch_slots: None,
            },
            sources: [Some(source); 2],
        };
        for index in [0, HISTORY_SLOTS - 3, HISTORY_SLOTS] {
            assert!(journals.targets(Some(index)).is_empty());
        }
        let slot = Some(HISTORY_SLOTS - 1);
        let entries = journals.targets(slot);
        assert_eq!(entries.len(), 2);
        for (entry, time) in entries.iter().zip([before_time, after_time]) {
            assert!(Some(entry.range) == saved_logs::range_around(time));
        }
        assert_ne!(entries[0].label, entries[1].label);
        assert!(!journals.targets(None).contains(&entries[0]));
        journals.sources[0] = None;
        assert!(journals.targets(slot) == entries[1..]);
    }
}
