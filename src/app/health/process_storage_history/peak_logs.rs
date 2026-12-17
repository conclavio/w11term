use super::*;

impl State {
    pub(in crate::app::health) fn journal_peaks(
        &self,
        session: &Session,
    ) -> Option<(&Arc<()>, Vec<saved_logs::Peak>)> {
        let Reports {
            visit,
            before,
            after,
            ..
        } = self.reports()?;
        let reports = [Some(before), after];
        let labels = if after.is_some() {
            [
                ["Before read peak", "Before write peak"],
                ["After read peak", "After write peak"],
            ]
        } else {
            [
                ["Read peak", "Write peak"],
                ["After read peak", "After write peak"],
            ]
        };
        let mut peaks = Vec::new();
        for (report, labels) in reports.into_iter().zip(labels) {
            let Some(report) = report else { continue };
            let Some(source) = saved_logs::connection(session, report.endpoint()) else {
                continue;
            };
            if matches!(self, State::Watch { source: expected, .. } if *expected != source) {
                return None;
            }
            peaks.extend(
                [StorageDirection::Read, StorageDirection::Write]
                    .into_iter()
                    .zip(labels)
                    .filter_map(|(direction, label)| {
                        let timestamp =
                            report.coverage(direction).peak?.sample.sample_time().ok()?;
                        Some(saved_logs::Peak {
                            label,
                            source,
                            range: saved_logs::range_around(timestamp)?,
                        })
                    }),
            );
        }
        Some((visit, peaks))
    }
}
