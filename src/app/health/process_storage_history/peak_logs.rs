use super::*;

impl State {
    pub(in crate::app::health) fn journal_peaks(
        &self,
        session: &Session,
    ) -> Option<(&Arc<()>, Vec<saved_logs::Peak>)> {
        let (visit, reports) = match self {
            State::Watch { visit, report, .. } => (visit, [Some(report.as_ref()), None]),
            State::Ready(visit, loaded) => (
                &visit.token,
                [
                    Some(loaded.before.report.as_ref()),
                    loaded.after.as_ref().map(|after| after.report.as_ref()),
                ],
            ),
            State::Recording(recording) if recording.picker.is_none() => (
                &recording.log_visit,
                [Some(recording.report.as_ref()), None],
            ),
            State::Compared {
                visit,
                baseline,
                recording,
            } => (
                &visit.token,
                [
                    Some(baseline.report.as_ref()),
                    Some(recording.report.as_ref()),
                ],
            ),
            _ => return None,
        };
        let labels = if reports[1].is_some() {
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
