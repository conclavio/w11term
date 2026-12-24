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
            Some(Box::new(cursor))
        } else {
            None
        };
        let focus = cursor
            .as_ref()
            .map_or(self.anchor, |c| Focus::Stdout(c.line()));
        panel.resource = resource;
        panel.select_sample(self.sample, Some(focus));
        let source = panel.source.as_mut()?;
        source.peak_list = self.peaks.restore();
        if cursor.is_some() {
            source.mark_reading(Some(metric));
            source.cursor = cursor;
        }
        Some(())
    }
}
