//! Local links back to an approved ranking. Rebuild the chart and rows
//! from the linked report, retaining no output, row cache or live handles.
use super::*;
use resources::ListPosition;

#[derive(PartialEq, Eq)]
pub(in crate::app) struct RankingPosition {
    sample: usize,
    anchor: Focus,
    peaks: ListPosition,
    reading: Option<Reading>,
}

#[derive(PartialEq, Eq)]
struct Reading {
    current: Position,
    baseline: Option<Position>,
    list: ListPosition,
    missing_pin: Option<usize>,
}

impl Selection {
    pub(in crate::app::triage::source) fn ranking_position(
        &self,
        sample: usize,
    ) -> Option<RankingPosition> {
        let (anchor, reading) = match self.focus {
            anchor @ Focus::Finding { .. } if self.peak_list.expanded() => (anchor, None),
            Focus::Stdout(_) => {
                self.active_metric()?;
                let cursor = self.cursor.as_ref()?;
                let peers = cursor.peers.as_ref().filter(|p| p.list.expanded())?;
                (
                    cursor.finding()?,
                    Some(Reading {
                        current: cursor.rows[cursor.selected],
                        baseline: cursor.pinned.map(|i| cursor.rows[i]),
                        list: peers.list.position(),
                        missing_pin: peers.missing_pin,
                    }),
                )
            }
            _ => return None,
        };
        Some(RankingPosition {
            sample,
            anchor,
            peaks: self.peak_list.position(),
            reading,
        })
    }
}

impl RankingPosition {
    pub(in crate::app) fn active(&self, panel: &Panel) -> bool {
        panel.search.is_none()
            && panel.report_selection().is_some_and(|(_, sample, _)| {
                panel
                    .source
                    .as_ref()
                    .and_then(|s| s.ranking_position(sample))
                    .as_ref()
                    == Some(self)
            })
    }

    pub(in crate::app) fn restore(&self, panel: &mut Panel) -> Option<()> {
        self.open(panel, None)
    }

    pub(in crate::app) fn inspect(
        &self,
        panel: &mut Panel,
        sample: usize,
        focus: Focus,
    ) -> Option<()> {
        let Focus::Stdout(line) = focus else {
            return None;
        };
        if sample != self.sample {
            return None;
        }
        self.open(panel, Some(line))
    }

    fn open(&self, panel: &mut Panel, cited: Option<usize>) -> Option<()> {
        let (report, ..) = panel.report_selection()?;
        let Focus::Finding { index, line } = self.anchor else {
            return None;
        };
        let finding = report.findings.get(index)?;
        let probe = &report.collection.samples.get(self.sample)?.id;
        if finding.sample_id != *probe || finding.evidence_anchor() != Some(line) {
            return None;
        }
        let resource = finding.resource;
        let metric = finding.metric()?;
        let mut peak_list = self.peaks.restore();
        // Resolve both positions before leaving the user's current view.
        let cursor = if let Some(reading) = &self.reading {
            let timeline = Arc::new(FindingTimeline::new(report, self.sample, index)?);
            let mut cursor = Cursor::from_timeline(
                self.anchor,
                &timeline,
                reading.current.interval,
                Some(reading.current.line),
                probe,
            )?;
            if cursor.rows[cursor.selected] != reading.current {
                return None;
            }
            if let Some(before) = reading.baseline {
                cursor.pinned = Some(cursor.rows.iter().position(|&p| p == before)?);
            }
            let peers = cursor.peers.as_mut()?;
            peers.list = reading.list.restore();
            peers.missing_pin = reading.missing_pin;
            if let Some(line) = cited {
                // Match a Current line only, never an earlier baseline or
                // a resource this review left out. Reuse the row action to
                // resolve the selected resource's own pin and sparse samples.
                let number = reading.current.interval;
                let pinned = reading.baseline.map(|p| p.interval);
                let rows = peers
                    .readings
                    .get_or_init(|| timeline.resources_at(number, pinned));
                let row = rows.iter().position(|r| r.stdout_line == line)?;
                let peaks = timeline.resource_peaks();
                peers.list.reveal(
                    row,
                    probe == "mpstat",
                    rows.iter().map(|r| peaks[r.resource].name.as_str()),
                    pinned.map(|_| rows.as_slice()),
                )?;
                if line != cursor.line() {
                    cursor = cursor.resource_action(ListAction::Inspect(row), probe)?;
                }
            }
            Some(Box::new(cursor))
        } else if let Some(line) = cited {
            let timeline = Arc::new(FindingTimeline::new(report, self.sample, index)?);
            let peaks = timeline.resource_peaks();
            let row = peaks.iter().position(|p| p.stdout_line == line)?;
            peak_list.reveal(
                row,
                probe == "mpstat",
                peaks.iter().map(|p| p.name.as_str()),
                None,
            )?;
            Some(Box::new(Cursor::from_timeline(
                self.anchor,
                &timeline,
                peaks[row].interval,
                Some(line),
                probe,
            )?))
        } else {
            None
        };
        let focus = cursor
            .as_ref()
            .map_or(self.anchor, |c| Focus::Stdout(c.line()));
        panel.resource = resource;
        panel.select_sample(self.sample, Some(focus));
        let source = panel.source.as_mut()?;
        source.peak_list = peak_list;
        if cursor.is_some() {
            source.mark_reading(Some(metric));
            source.cursor = cursor;
        }
        Some(())
    }
}
