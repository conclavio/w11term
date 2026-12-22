//! The selected interval shared by named resources in one capture.
use super::*;
use std::sync::OnceLock;
use w11term::triage_comparison::{MetricFormat, ResourceReading};

pub(super) struct Peers {
    timeline: Arc<FindingTimeline>,
    format: MetricFormat,
    kind: &'static str,
    title: &'static str,
    page: Option<usize>,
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
            page: None,
            readings: OnceLock::new(),
            missing_pin: None,
        })
    }

    pub(super) fn reset(&mut self) {
        self.readings.take();
        self.page = self.page.map(|_| 0);
        self.missing_pin = None;
    }
}

impl Cursor {
    pub(super) fn resource_action(&mut self, action: ListAction, probe: &str) -> Option<Self> {
        let interval = self.interval();
        let pinned = self.pinned.map(|i| self.rows[i].interval);
        let peers = self.peers.as_mut()?;
        match action {
            ListAction::Expand(expanded) => {
                peers.page = expanded.then_some(peers.page.unwrap_or(0));
                if !expanded {
                    peers.readings.take();
                }
            }
            ListAction::Page { from, to } => {
                if peers.page == Some(from)
                    && to < peers.readings.get()?.len().div_ceil(resources::PAGE)
                {
                    peers.page = Some(to);
                }
            }
            ListAction::Inspect(index) => {
                let row = peers.readings.get()?.get(index)?;
                if peers.page != Some(index / resources::PAGE)
                    || self.rows[self.selected].line == row.stdout_line
                {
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
                next.pinned =
                    pinned.and_then(|n| next.rows.binary_search_by_key(&n, |r| r.interval).ok());
                let list = next.peers.as_mut()?;
                list.page = peers.page;
                if next.pinned.is_none() {
                    list.missing_pin = pinned;
                }
                return Some(next);
            }
        }
        None
    }
}

impl Selection {
    pub(in crate::app::triage::source) fn other_resources(
        &self,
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
        let readings = if peers.page.is_some() {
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
                heading,
                headers: [
                    kind,
                    "Current",
                    if pinned.is_some() { "Change" } else { "Peak" },
                ],
                page: peers.page,
                count: readings.len(),
            }
            .view(ctx, event, |index| {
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
            }),
        )
    }
}
