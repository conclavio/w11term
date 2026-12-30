use super::*;
use std::io::{self, Write};
use w11term::diagnostic_text::markdown_literal;

pub(in crate::app::health) struct Report {
    endpoint: String,
    source: String,
    stale_notice: Option<&'static str>,
    changes_only: bool,
    range: Option<range::Summary>,
    before: Interval,
    after: Interval,
}

struct Interval {
    label: String,
    slot: Option<Arc<Slot>>,
}

impl Interval {
    fn new((age, slot): (u64, Option<&Arc<Slot>>)) -> Self {
        let age = if age == 0 {
            "Latest interval".into()
        } else {
            format!("{age} s before latest interval")
        };
        let time = slot
            .and_then(|slot| slot.last_sampled_at)
            .map_or_else(|| "No sample".into(), sample_stamp);
        Self {
            label: format!("{age} · {time}"),
            slot: slot.cloned(),
        }
    }
}

impl Report {
    pub(in crate::app::health) fn freeze(loaded: &Loaded, inspection: Inspection) -> Option<Self> {
        let before = loaded.doc.window.intervals().nth(inspection.baseline?)?;
        before.1?;
        let after = loaded.doc.window.intervals().nth(inspection.selected)?;
        let (source, stale_notice) = match &loaded.source {
            Source::File(path) | Source::Bundle(path) => (
                display(&path.file_name()?.to_string_lossy()),
                "Source history was stale when saved",
            ),
            Source::Recording(report) if report.is_recent() => (
                RECENT_HISTORY_NAME.into(),
                "Live readings were stale when inspected",
            ),
            Source::Recording(_) => (
                TIMED_RECORDING_NAME.into(),
                "Recording missed its final sample",
            ),
        };
        Some(Self {
            endpoint: loaded.doc.endpoint.label(),
            source,
            stale_notice: loaded.doc.stale.then_some(stale_notice),
            changes_only: inspection.changes_only,
            range: range::Summary::new(&loaded.doc.window, inspection, &loaded.charted()),
            before: Interval::new(before),
            after: Interval::new(after),
        })
    }

    pub(in crate::app::health) fn write(&self, mut output: impl Write) -> io::Result<()> {
        writeln!(output, "# SSH Health interval comparison\n")?;
        writeln!(
            output,
            "Each value is the highest reading in its five-second bucket. Timestamps use the viewing machine’s Windows time zone.\n"
        )?;
        writeln!(
            output,
            "- SSH endpoint {}",
            markdown_literal(&self.endpoint)
        )?;
        writeln!(output, "- History {}", markdown_literal(&self.source))?;
        if let Some(notice) = self.stale_notice {
            writeln!(output, "- {notice}")?;
        }
        let scope = if self.changes_only {
            "Changes only"
        } else {
            "All readings"
        };
        writeln!(output, "- Scope · {scope}")?;
        writeln!(output, "- Before · {}", self.before.label)?;
        writeln!(output, "- After · {}\n", self.after.label)?;

        if let Some(range) = &self.range {
            range.write(&mut output)?;
        }
        let data = Readings::new(
            [self.before.slot.as_deref(), self.after.slot.as_deref()],
            self.changes_only,
        );
        let mode = data.mode;
        let mut wrote = section(
            &mut output,
            "Summary",
            data.totals
                .into_iter()
                .map(|(name, pair)| (name.to_owned(), mode.percent(pair))),
        )?;
        let [before_oom, after_oom] = [&self.before, &self.after]
            .map(|interval| interval.slot.as_ref().and_then(|slot| slot.oom_increase));
        if self.range.is_none() && (!self.changes_only || before_oom != after_oom) {
            wrote |= section(
                &mut output,
                "Observed kernel OOM kills",
                [("Before", before_oom), ("After", after_oom)]
                    .into_iter()
                    .filter_map(|(side, increase)| {
                        let increase = increase?;
                        Some((
                            side.into(),
                            format!(
                                "{} · {}",
                                increase.kills,
                                inventory::range_label(increase.range()?)
                            ),
                        ))
                    }),
            )?;
        }
        wrote |= section(
            &mut output,
            "Memory activity",
            data.activity
                .into_iter()
                .map(|(metric, pair)| (metric.label().into(), mode.activity(metric, pair))),
        )?;
        wrote |= section(
            &mut output,
            "Pressure stalls",
            data.pressure
                .into_iter()
                .map(|(name, pair)| (name.to_owned(), mode.pressure(pair))),
        )?;
        wrote |= section(
            &mut output,
            "Network traffic",
            data.links.iter().map(|(id, pair)| {
                let name = display(&String::from_utf8_lossy(&id.name));
                (link_title(id, &name), mode.link(*pair))
            }),
        )?;
        if data.links.iter().any(|(_, link)| mode.show_peaks(*link)) {
            writeln!(output, "{PACKET_NOTE}\n")?;
        }
        wrote |= section(
            &mut output,
            "Block devices",
            data.devices.iter().map(|(id, pair)| {
                let name = display(&String::from_utf8_lossy(&id.name));
                (disk_title(id, &name), mode.device(*pair))
            }),
        )?;
        wrote |= section(
            &mut output,
            "Logical CPUs",
            data.cores
                .iter()
                .map(|(id, pair)| (format!("CPU {id}"), mode.percent(*pair))),
        )?;
        if !wrote && (self.range.is_none() || before_oom == after_oom) {
            if self.range.is_some() {
                writeln!(output, "No differences in the endpoint readings.")?;
            } else {
                writeln!(output, "No differences in the readings.")?;
            }
        }
        output.flush()
    }
}

fn section(
    output: &mut impl Write,
    title: &str,
    rows: impl Iterator<Item = (String, String)>,
) -> io::Result<bool> {
    let mut rows = rows.peekable();
    if rows.peek().is_none() {
        return Ok(false);
    }
    writeln!(output, "## {title}\n")?;
    for (name, value) in rows {
        writeln!(output, "- {} · {value}", markdown_literal(&name))?;
    }
    writeln!(output)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pulldown_cmark::{Event, Parser, Tag};

    #[test]
    fn report_uses_literal_labels_and_preserves_filtered_readings_and_gaps() {
        let mut history = History::default();
        let start = Instant::now();
        history.advance(start, 100);
        history.add(
            Some(0),
            std::iter::empty(),
            MemoryUsage {
                ram: Some(74),
                swap: None,
            },
        );
        let time = DateTime::parse_from_rfc3339("2026-07-01T00:00:02-07:00").unwrap();
        let slot = history.current_slot().unwrap();
        slot.last_sampled_at = Some(time);
        let id = network::InterfaceId {
            name: (&b"eth0"[..]).into(),
            index: 2,
        };
        slot.network.insert(id.clone(), (0, 0));
        slot.packet_problem_peaks.insert(
            id,
            PacketProblems {
                transmit_errors: 4,
                ..Default::default()
            },
        );
        let window = history.window();
        let before = Interval::new(window.intervals().last().unwrap());
        let filename = "health `` ![x](https://example.invalid) <b>.json";
        let mut report = Report {
            endpoint: "ops@example.test:22".into(),
            source: filename.into(),
            stale_notice: Some("Source history was stale when saved"),
            changes_only: true,
            range: None,
            before,
            after: Interval::new((5, None)),
        };
        let mut text = Vec::new();
        report.write(&mut text).unwrap();
        let text = String::from_utf8(text).unwrap();
        assert!(text.contains("Source history was stale when saved"));
        assert!(text.contains("After · 5 s before latest interval · No sample"));
        assert!(text.contains("Before 0% · After Unavailable"));
        assert!(text.contains("Before 74% · After Unavailable"));
        assert!(text.contains("TX errors Before 4 · After Unavailable"));
        assert!(text.contains(PACKET_NOTE));
        assert!(!text.contains("Swap used"));
        assert!(!text.contains(" · Change "));
        let events: Vec<_> = Parser::new(&text).collect();
        assert!(
            events
                .iter()
                .any(|event| matches!(event, Event::Code(value) if value.as_ref() == filename))
        );
        assert!(!events.iter().any(|event| matches!(
            event,
            Event::Html(_)
                | Event::InlineHtml(_)
                | Event::Start(Tag::Link { .. } | Tag::Image { .. })
        )));

        report.after = Interval::new(window.intervals().last().unwrap());
        let mut text = Vec::new();
        report.write(&mut text).unwrap();
        let text = String::from_utf8(text).unwrap();
        assert!(text.contains("No differences in the readings."));
        assert!(!text.contains(PACKET_NOTE));
        assert!(!text.contains("## Summary"));
    }
}
