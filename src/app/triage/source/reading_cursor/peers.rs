//! The selected interval shared by named resources in one capture.
use super::*;
use std::sync::OnceLock;
use w11term::triage_comparison::{MetricFormat, ResourceReading, ResourceTable};

mod navigation;
pub(in crate::app) use navigation::RankingPosition;

pub(super) struct Peers {
    timeline: Arc<FindingTimeline>,
    format: MetricFormat,
    kind: &'static str,
    title: &'static str,
    list: resources::ListState,
    readings: OnceLock<Vec<ResourceReading>>,
    missing_pin: Option<usize>,
}

impl Peers {
    pub(super) fn new(
        timeline: &Arc<FindingTimeline>,
        probe: &str,
        format: MetricFormat,
    ) -> Option<Self> {
        let (kind, title) = match probe {
            "mpstat" => ("CPU", "CPUs at this interval"),
            "iostat" => ("Device", "Devices at this interval"),
            "sar-dev" => ("Interface", "Interfaces at this interval"),
            _ => return None,
        };
        (timeline.resource_peaks().len() > 1).then(|| Self {
            timeline: timeline.clone(),
            format,
            kind,
            title,
            list: resources::ListState::default(),
            readings: OnceLock::new(),
            missing_pin: None,
        })
    }

    pub(super) fn reset(&mut self) {
        self.readings.take();
        self.list.reset_rows();
        self.missing_pin = None;
    }
}

impl Cursor {
    pub(super) fn resource_action(&mut self, action: ListAction, probe: &str) -> Option<Self> {
        let interval = self.interval();
        let pinned = self.pinned.map(|i| self.rows[i].interval);
        let peers = self.peers.as_mut()?;
        if let ListAction::Copy(target) = action {
            peers.list.copy(
                &target,
                &peers.timeline,
                ResourceTable::Interval {
                    number: interval,
                    pinned,
                    rows: peers.readings.get()?,
                },
            );
            return None;
        }
        let index = peers.list.update(action)?;
        let row = peers.readings.get()?.get(index)?;
        if self.rows[self.selected].line == row.stdout_line {
            return None;
        }
        let mut next = Self::from_timeline(
            self.finding?,
            &peers.timeline,
            interval,
            Some(row.stdout_line),
            probe,
        )?;
        // Only the ordinal travels between resources. Look up the
        // destination's own baseline or explicitly clear the pin.
        next.pinned = pinned.and_then(|n| next.rows.binary_search_by_key(&n, |r| r.interval).ok());
        let next_peers = next.peers.as_mut()?;
        next_peers.list = peers.list.clone();
        next_peers.list.clear_feedback();
        if next.pinned.is_none() && pinned.is_some() {
            // Without a baseline the table returns to current-value order.
            next_peers.list.update(ListAction::LargestChanges(false));
            next_peers.missing_pin = pinned;
        }
        Some(next)
    }
}

impl Selection {
    pub(in crate::app::triage::source) fn ranking_too_large(&mut self) {
        let list = if matches!(self.focus, Focus::Finding { .. }) {
            &mut self.peak_list
        } else if let Some(peers) = self.cursor.as_mut().and_then(|c| c.peers.as_mut()) {
            &mut peers.list
        } else {
            return;
        };
        list.feedback = Some("Ranking exceeds the 1 MiB analysis limit. Narrow the filter.".into());
    }

    pub(in crate::app::triage::source) fn resource_table(
        &self,
    ) -> Option<(&resources::ListState, &FindingTimeline, ResourceTable<'_>)> {
        if matches!(self.focus, Focus::Finding { .. }) {
            return self.peak_list.expanded().then_some((
                &self.peak_list,
                self.timeline.as_deref()?,
                ResourceTable::Peaks,
            ));
        }
        self.active_metric()?;
        let cursor = self.cursor.as_ref()?;
        let peers = cursor.peers.as_ref().filter(|p| p.list.expanded())?;
        let number = cursor.interval();
        let pinned = cursor.pinned.map(|i| cursor.rows[i].interval);
        let rows = peers
            .readings
            .get_or_init(|| peers.timeline.resources_at(number, pinned));
        Some((
            &peers.list,
            &peers.timeline,
            ResourceTable::Interval {
                number,
                pinned,
                rows,
            },
        ))
    }

    pub(in crate::app::triage::source) fn other_resources(
        &self,
        review: Option<View>,
        ctx: &ViewContext<TerminalApp>,
    ) -> Option<KeyedView> {
        self.active_metric()?;
        let cursor = self.cursor.as_ref()?;
        let peers = cursor.peers.as_ref()?;
        let interval = cursor.interval();
        let pinned = cursor.pinned.map(|i| cursor.rows[i].interval);
        let peaks = peers.timeline.resource_peaks();
        let mut heading = format!(
            "{} {interval}",
            peers.title.replace("this interval", "interval")
        );
        let readings = if peers.list.expanded() {
            let rows = peers
                .readings
                .get_or_init(|| peers.timeline.resources_at(interval, pinned));
            heading = format!("{} · {} of {} observed", heading, rows.len(), peaks.len());
            if let Some(n) = pinned {
                heading.push_str(&format!(" · Change from interval {n}"));
            } else if let Some(n) = peers.missing_pin {
                heading.push_str(&format!(" · Pin cleared, no reading at interval {n}"));
            }
            rows.as_slice()
        } else {
            &[]
        };
        let kind = peers.kind;
        let request = cursor.request(Command::Resources(ListAction::Expand(true)));
        let event = move |action| {
            message(Action::ReadingAction(ReadingAction {
                command: Command::Resources(action),
                ..request.clone()
            }))
        };
        Some(
            resources::Table {
                peaks: false,
                title: peers.title,
                review,
                heading,
                headers: [
                    kind,
                    "Current",
                    if pinned.is_some() { "Change" } else { "Peak" },
                ],
                state: &peers.list,
                format: peers.format,
                total: peaks.len(),
                comparison: pinned.map(|_| readings),
            }
            .view(
                ctx,
                event,
                readings.iter().map(|r| peaks[r.resource].name.as_str()),
                |index| {
                    let row = &readings[index];
                    let resource = &peaks[row.resource];
                    let name = display_output(&resource.name);
                    let value = peers.format.value_label(row.value);
                    let selected = cursor.line() == row.stdout_line;
                    let verb = if selected { "Selected" } else { "Inspect" };
                    let mut label = format!("{verb} {kind} {name} · Interval {interval} · {value}");
                    let detail = if let Some(n) = pinned {
                        if let Some(before) = row.baseline {
                            let delta = row.change.map_or_else(|| "0".into(), |d| d.to_string());
                            label.push_str(&format!(
                                " · Pinned {} · Change {delta}",
                                peers.format.value_label(before)
                            ));
                            delta
                        } else {
                            label.push_str(&format!(
                                " · No reading at interval {n} · Selecting clears the pin"
                            ));
                            "—".to_owned()
                        }
                    } else {
                        let peak = peers.format.value_label(resource.value);
                        label.push_str(&format!(" · Peak {peak}"));
                        peak
                    };
                    resources::Entry {
                        cells: [name, value, detail],
                        label,
                        selected,
                    }
                },
            ),
        )
    }
}
