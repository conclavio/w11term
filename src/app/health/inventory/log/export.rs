use super::*;
use std::io::{self, BufWriter, Write};
use w11term::ssh::health::log_snapshot::{
    Clock, JOURNAL_BOOT_PREFIX, JOURNAL_SEVERITY_PREFIX, MAGIC,
};

const SAVE: &str = "Save log snapshot…";

struct Capture {
    endpoint: String,
    source: String,
    container_id: Option<String>,
    filter: JournalFilter,
    range: Option<LogRange>,
    timestamps: TimestampFormat,
    snapshot: Snapshot,
}

impl Capture {
    fn write(&self, mut output: impl Write) -> io::Result<()> {
        writeln!(output, "{MAGIC}")?;
        writeln!(output, "SSH {}", self.endpoint)?;
        writeln!(output, "{}", self.source)?;
        if let Some(id) = &self.container_id {
            writeln!(output, "Container ID {id}")?;
        }
        if self.filter.severity != JournalSeverity::All {
            writeln!(
                output,
                "{JOURNAL_SEVERITY_PREFIX}{}",
                self.filter.severity.label()
            )?;
        }
        if let Some(boot) = &self.filter.boot {
            writeln!(output, "{JOURNAL_BOOT_PREFIX}{}", boot.as_str())?;
        }
        if let Some(range) = self.range {
            let format = |time: chrono::DateTime<chrono::Utc>| {
                time.with_timezone(&chrono::Local).to_rfc3339()
            };
            let (start, end) = range.bounds();
            writeln!(output, "From {} · Before {}", format(start), format(end))?;
        } else if self.snapshot.from_follow {
            writeln!(output, "Retained live output")?;
        } else {
            writeln!(output, "Recent entries")?;
        }
        writeln!(
            output,
            "{}",
            match self.timestamps {
                TimestampFormat::Windows => Clock::Windows,
                TimestampFormat::Server => Clock::Original,
            }
            .label()
        )?;
        if self.snapshot.first != 0 {
            writeln!(output, "{} earlier live lines dropped", self.snapshot.first)?;
        }
        if self.snapshot.shortened {
            writeln!(output, "Some live lines were shortened")?;
        }
        writeln!(output)?;
        match &self.snapshot.lines {
            Lines::InMemory(lines) => {
                for line in lines.iter() {
                    writeln!(output, "{}", self.timestamps.for_line(line))?;
                }
            }
            Lines::Indexed(snapshot) => snapshot.write(&mut output, self.timestamps)?,
        }
        output.flush()
    }
}

impl Document {
    pub(in crate::app::health::inventory) fn save_button(
        &self,
        allowed: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let visit = self.visit.clone();
        title_tools::button(SAVE)
            .width(32.0)
            .height(32.0)
            .is_enabled(allowed && self.can_search())
            .on_click(ctx.callback(move |_| {
                message(super::super::Action::Document(visit.clone(), Action::Save))
            }))
            .content(
                FontIcon::new()
                    .glyph("\u{e74e}")
                    .tooltip_with(title_tools::below(SAVE)),
            )
    }
}

impl TerminalApp {
    pub(in crate::app::health::inventory) fn save_health_log(
        &mut self,
        visit: &Arc<()>,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(browser) = &self.health.inventory else {
            return;
        };
        if self.export.pending.is_some()
            || !self.health.open
            || self.health.connection.is_none()
            || browser.pending()
            || browser.history.editing()
            || browser.action_review.is_some()
        {
            return;
        }
        let Some((endpoint, (target, name), document)) = self
            .health
            .endpoint
            .as_ref()
            .zip(browser.selected.as_ref())
            .zip(browser.log.as_ref())
            .map(|((endpoint, source), document)| (endpoint, source, document))
        else {
            return;
        };
        if !Arc::ptr_eq(&document.visit, visit) || !document.can_search() {
            return;
        }
        let name = diagnostics::safe_text(name);
        let (source, container_id) = match target {
            LogSource::SystemJournal(_) => (SYSTEM_JOURNAL.into(), None),
            LogSource::Target(InventoryTarget::Service(_)) => {
                (format!("Systemd journal for {name}"), None)
            }
            LogSource::Target(InventoryTarget::Container(id)) => (
                format!("Docker logs for {name}"),
                Some(id.full().to_owned()),
            ),
        };
        let capture = Capture {
            endpoint: diagnostics::safe_text(endpoint),
            source,
            container_id,
            filter: browser.loaded_filter.clone(),
            range: browser.history.loaded,
            timestamps: document.timestamps,
            snapshot: document.snapshot.clone(),
        };
        self.begin_text_export(
            text_export::Subject::SshLogSnapshot,
            move |file| capture.write(BufWriter::new(file)),
            ctx,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_all_retained_lines_with_source_details_and_truncation() {
        let snapshot =
            Snapshot::new("2026-01-01T00:05:00.001020300Z  first incident 雪\n\nthird record\n");
        let capture = Capture {
            endpoint: "user@server:2222".into(),
            source: "Systemd journal for worker.service".into(),
            container_id: None,
            filter: JournalFilter::default(),
            range: None,
            timestamps: TimestampFormat::Server,
            snapshot: Snapshot {
                first: 217,
                shortened: true,
                from_follow: true,
                ..snapshot
            },
        };
        let mut output = Vec::new();
        capture.write(&mut output).unwrap();
        assert_eq!(
            String::from_utf8(output).unwrap(),
            concat!(
                "w11term SSH log snapshot\nSSH user@server:2222\nSystemd journal for worker.service\n",
                "Retained live output\nOriginal log timestamps\n217 earlier live lines dropped\n",
                "Some live lines were shortened\n\n",
                "2026-01-01T00:05:00.001020300Z  first incident 雪\n\nthird record\n",
            )
        );
    }
}
