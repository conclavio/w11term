use super::*;
use std::io::{self, BufWriter, Write};
use w11term::ssh::health::log_snapshot::{
    Clock, Header, MAGIC, Scope, bookmarks::portable, context::MatchContext, invocation_source,
};

const SAVE_OOM_EVIDENCE: &str = "Save OOM evidence bundle…";

impl Browser {
    fn loaded_oom_evidence(&self) -> Option<&oom::Evidence> {
        let evidence = self.oom_evidence.as_ref()?;
        let document = self.log.as_ref()?;
        (!self.pending()
            && !self.history.editing()
            && self.action_review.is_none()
            && self.history.loaded == Some(evidence.range)
            && self.loaded_filter.boot.as_ref() == Some(&evidence.boot)
            && self.loaded_filter.severity == JournalSeverity::All
            && matches!(
                self.selected,
                Some((LogSource::Host(HostJournal::Kernel, _), _))
            )
            && document.can_search()
            && document.snapshot.first == 0
            && !document.snapshot.shortened)
            .then_some(evidence)
    }

    pub(in crate::app::health::inventory) fn oom_evidence_button(
        &self,
        enabled: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        if self.oom_evidence.is_none() {
            return View::empty();
        }
        let visit = self.visit.clone();
        title_tools::button(SAVE_OOM_EVIDENCE)
            .width(32.0)
            .height(32.0)
            .is_enabled(enabled && self.loaded_oom_evidence().is_some())
            .on_click(
                ctx.callback(move |_| {
                    message(super::super::Action::SaveOomEvidence(visit.clone()))
                }),
            )
            .content(
                FontIcon::new()
                    .glyph("\u{e7b8}")
                    .tooltip_with(title_tools::below(SAVE_OOM_EVIDENCE)),
            )
    }
}

impl SaveKind {
    fn subject(self) -> text_export::Subject {
        match self {
            Self::Snapshot => text_export::Subject::SshLogSnapshot,
            Self::BookmarkedSnapshot(line) => text_export::Subject::SshBookmarkedLogSnapshot(line),
            Self::Matches => text_export::Subject::SshLogMatches,
            Self::MatchContext => text_export::Subject::SshLogMatchContext,
        }
    }
}

struct Capture {
    endpoint: String,
    source: String,
    container_id: Option<String>,
    filter: JournalFilter,
    range: Option<LogRange>,
    saved_clock: Option<Clock>,
    content: Content,
}

struct Content {
    timestamps: TimestampFormat,
    snapshot: Snapshot,
    search: Option<Search>,
}

struct Search {
    query: Query,
    hits: SearchHits,
    with_context: bool,
}

impl Capture {
    fn write(&self, mut output: impl Write) -> io::Result<()> {
        let Content {
            timestamps,
            snapshot,
            search,
        } = &self.content;
        let title = match search {
            Some(search) if search.with_context => "w11term SSH log matches with context",
            Some(_) => "w11term SSH log matches",
            None => MAGIC,
        };
        self.write_header(&mut output, title)?;
        if let Some(search) = search {
            return search.write(output, snapshot, *timestamps);
        }
        writeln!(output)?;
        match &snapshot.lines {
            Lines::InMemory(lines) => {
                for line in lines.iter() {
                    writeln!(output, "{}", timestamps.for_line(line))?;
                }
            }
            Lines::Indexed(snapshot) => snapshot.write(&mut output, *timestamps)?,
        }
        output.flush()
    }

    fn write_header(&self, output: &mut impl Write, title: &str) -> io::Result<()> {
        let Content {
            timestamps,
            snapshot,
            ..
        } = &self.content;
        writeln!(output, "{title}")?;
        let header = Header {
            endpoint: self.endpoint.clone(),
            source: self.source.clone(),
            container_id: self.container_id.clone(),
            severity: self.filter.severity,
            boot: self.filter.boot.clone(),
            watch_round: None,
            docker_sample: None,
            scope: self.range.map_or(
                if snapshot.from_follow {
                    Scope::Retained
                } else {
                    Scope::Recent
                },
                Scope::Range,
            ),
            clock: if *timestamps == TimestampFormat::Windows {
                Clock::Windows
            } else {
                Clock::Original
            },
            dropped: snapshot.first,
            shortened: snapshot.shortened,
            body_offset: 0,
        };
        header.write_metadata(output, clock_label(*timestamps, self.saved_clock))
    }

    fn write_filtered(
        &self,
        mut output: impl Write,
        query: &Query,
        hide: bool,
        rows: &[usize],
    ) -> io::Result<()> {
        self.write_header(&mut output, "w11term filtered SSH log lines")?;
        let mode = if hide { "Hide matches" } else { "Show matches" };
        writeln!(
            output,
            "Filter · {mode} · {} · {}",
            query.mode_label(),
            query.case_label()
        )?;
        // A query used to exclude text may itself contain the excluded data.
        if !hide {
            writeln!(output, "Query {}", diagnostics::safe_text(&query.text))?;
        }
        writeln!(output, "Filtered lines · {}\n\nLine\tText", rows.len())?;
        write_numbered(
            &mut output,
            &self.content.snapshot,
            self.content.timestamps,
            rows.iter().copied(),
        )?;
        output.flush()
    }

    fn live(browser: &Browser, endpoint: &str, visit: &Arc<()>, kind: SaveKind) -> Option<Self> {
        if browser.pending() || browser.history.editing() || browser.action_review.is_some() {
            return None;
        }
        let (target, name) = browser.selected.as_ref()?;
        let content = browser.log.as_ref()?.capture(visit, kind)?;
        let (mut source, container_id) = describe_source(target, name);
        if let LogSource::Compose(sources) = target
            && !content.snapshot.from_follow
        {
            source.push_str(&format!(
                " ({} of {} containers read)",
                sources.len() - browser.compose_log_failures.len(),
                sources.len(),
            ));
        }
        Some(Self {
            endpoint: diagnostics::safe_text(endpoint),
            source,
            container_id,
            filter: browser.loaded_filter.clone(),
            range: browser.history.loaded,
            saved_clock: None,
            content,
        })
    }

    fn saved(header: &Header, content: Content) -> Self {
        Self {
            endpoint: diagnostics::safe_text(&header.endpoint),
            source: diagnostics::safe_text(&header.source),
            container_id: header.container_id.clone(),
            filter: JournalFilter {
                severity: header.severity,
                boot: header.boot.clone(),
            },
            range: match header.scope {
                Scope::Range(range) => Some(range),
                _ => None,
            },
            saved_clock: Some(header.clock),
            content,
        }
    }
}

fn describe_source(target: &LogSource, name: &str) -> (String, Option<String>) {
    let name = diagnostics::safe_text(name);
    match target {
        LogSource::Host(scope, _) => (scope.label().into(), None),
        LogSource::Target(InventoryTarget::Service(_), _) | LogSource::Timer(..) => {
            (format!("Systemd journal for {name}"), None)
        }
        LogSource::Invocation(unit, id, _) => (invocation_source(unit, id), None),
        LogSource::Target(InventoryTarget::Container(id), _) => (
            format!("Docker logs for {name}"),
            Some(id.full().to_owned()),
        ),
        LogSource::Compose(_) => (format!("Docker Compose logs for {name}"), None),
    }
}

pub(super) fn clock_label(timestamps: TimestampFormat, saved_clock: Option<Clock>) -> &'static str {
    match (timestamps, saved_clock) {
        (TimestampFormat::Windows, _) => Clock::Windows.label(),
        (TimestampFormat::Server, Some(Clock::Windows)) => {
            "Saved log timestamps · Exporting machine’s Windows time"
        }
        (TimestampFormat::Server, _) => Clock::Original.label(),
    }
}

fn write_numbered(
    output: &mut impl Write,
    snapshot: &Snapshot,
    timestamps: TimestampFormat,
    rows: impl Iterator<Item = usize>,
) -> io::Result<()> {
    let Lines::InMemory(lines) = &snapshot.lines else {
        return Err(io::Error::other("The live log is unavailable"));
    };
    for line in rows {
        let text = lines
            .get(line)
            .ok_or_else(|| io::Error::other("A log entry is unavailable"))?;
        writeln!(
            output,
            "{}\t{}",
            snapshot.first + line + 1,
            timestamps.for_line(text)
        )?;
    }
    Ok(())
}

impl Search {
    fn write(
        &self,
        mut output: impl Write,
        snapshot: &Snapshot,
        timestamps: TimestampFormat,
    ) -> io::Result<()> {
        writeln!(
            output,
            "Search · {} · {}",
            self.query.mode_label(),
            self.query.case_label()
        )?;
        writeln!(output, "Query {}", diagnostics::safe_text(&self.query.text))?;
        writeln!(output, "{} matching lines", self.hits.len())?;
        if let Some(index) = snapshot.index()
            && index.long_lines > 0
        {
            writeln!(
                output,
                "Search skipped {} lines over 64 KiB",
                index.long_lines
            )?;
        }
        if self.with_context {
            self.write_context(&mut output, snapshot, timestamps)?;
            return output.flush();
        }
        writeln!(output, "\nLine\tText")?;
        match (&snapshot.lines, &self.hits) {
            (Lines::InMemory(_), SearchHits::InMemory(hits)) => {
                write_numbered(
                    &mut output,
                    snapshot,
                    timestamps,
                    hits.rows.iter().map(|hit| hit.line),
                )?;
            }
            (Lines::Indexed(index), SearchHits::Indexed(hits)) => {
                index.write_matches(&mut output, hits, timestamps, snapshot.first)?;
            }
            _ => return Err(io::Error::other("The original log matches are unavailable")),
        }
        output.flush()
    }

    fn write_context(
        &self,
        output: &mut impl Write,
        snapshot: &Snapshot,
        timestamps: TimestampFormat,
    ) -> io::Result<()> {
        let mut report = MatchContext::new(output)?;
        match (&snapshot.lines, &self.hits) {
            (Lines::InMemory(lines), SearchHits::InMemory(hits)) => {
                let mut hits = hits.rows.iter().peekable();
                for (line, text) in lines.iter().enumerate() {
                    let matched = hits.next_if(|hit| hit.line == line).is_some();
                    report.push(
                        snapshot.first + line + 1,
                        &timestamps.for_line(text),
                        matched,
                        false,
                    )?;
                }
                Ok(())
            }
            (Lines::Indexed(index), SearchHits::Indexed(hits)) => {
                index.write_match_context(&mut report, hits, timestamps, snapshot.first)
            }
            _ => Err(io::Error::other("The original log matches are unavailable")),
        }
    }
}

impl Document {
    fn capture(&self, visit: &Arc<()>, kind: SaveKind) -> Option<Content> {
        if !Arc::ptr_eq(&self.visit, visit) || !self.can_search() {
            return None;
        }
        let search = match kind {
            SaveKind::Snapshot => None,
            SaveKind::BookmarkedSnapshot(line) => {
                if self.snapshot.first + self.copyable_line()? + 1 != line.get() {
                    return None;
                }
                None
            }
            SaveKind::Matches | SaveKind::MatchContext => {
                let matches = self
                    .matches
                    .as_ref()
                    .filter(|matches| matches.hits.len() != 0)?;
                Some(Search {
                    query: self.query.clone(),
                    hits: matches.hits.clone(),
                    with_context: kind == SaveKind::MatchContext,
                })
            }
        };
        Some(Content {
            timestamps: self.timestamps,
            snapshot: self.snapshot.clone(),
            search,
        })
    }

    pub(in crate::app::health::inventory) fn save_button(
        &self,
        kind: SaveKind,
        allowed: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let visit = self.visit.clone();
        let label = kind.label();
        title_tools::button(label)
            .grid_column(i32::from(kind == SaveKind::Matches))
            .width(32.0)
            .height(32.0)
            .is_enabled(allowed && self.can_search())
            .on_click(ctx.callback(move |_| {
                message(super::super::Action::Document(
                    visit.clone(),
                    Action::Save(kind),
                ))
            }))
            .content(
                FontIcon::new()
                    .glyph("\u{e74e}")
                    .tooltip_with(title_tools::below(label)),
            )
    }
}

impl TerminalApp {
    pub(in crate::app::health::inventory) fn save_health_oom_evidence(
        &mut self,
        visit: &Arc<()>,
        ctx: &ComponentContext<Self>,
    ) {
        if self.export.pending.is_some()
            || self.health.saved.is_some()
            || self.health.connection.is_none()
        {
            return;
        }
        let Some((browser, endpoint)) = self
            .health
            .inventory
            .as_ref()
            .zip(self.health.endpoint.as_deref())
        else {
            return;
        };
        if !Arc::ptr_eq(&browser.visit, visit) {
            return;
        }
        let Some(evidence) = browser.loaded_oom_evidence().cloned() else {
            return;
        };
        let Some(capture) = browser
            .log
            .as_ref()
            .and_then(|log| Capture::live(browser, endpoint, &log.visit(), SaveKind::Snapshot))
        else {
            return;
        };
        self.begin_text_export(
            text_export::Subject::SshOomEvidence,
            move |file| {
                let mut journal = tempfile::tempfile()?;
                capture.write(BufWriter::new(&mut journal))?;
                evidence.write(file, &mut journal)
            },
            ctx,
        );
    }

    pub(in crate::app::health::inventory) fn copy_health_log_entry(&mut self, visit: &Arc<()>) {
        if let Some(source) = &mut self.health.sftp_review {
            source.copy_entry(visit);
            return;
        }
        if let Some(saved::ViewState::Log(state)) = &mut self.health.saved {
            state.copy_entry(visit);
            return;
        }
        if self.health.saved.is_none()
            && self.health.connection.is_some()
            && let Some((browser, endpoint)) = self
                .health
                .inventory
                .as_mut()
                .zip(self.health.endpoint.as_deref())
            && let Some((target, name)) = &browser.selected
            && let Some(document) = &mut browser.log
        {
            let (source, _) = describe_source(target, name);
            document.copy_entry(visit, endpoint, &source, None);
        }
    }

    pub(in crate::app::health::inventory) fn save_filtered_log(
        &mut self,
        visit: &Arc<()>,
        ticket: &Arc<()>,
        ctx: &ComponentContext<Self>,
    ) {
        if self.export.pending.is_some()
            || !self.health.open
            || self.health.saved.is_some()
            || self.health.connection.is_none()
        {
            return;
        }
        let prepare = || {
            let browser = self.health.inventory.as_ref()?;
            let document = browser.log.as_ref()?;
            let follow = document.follow.as_ref()?;
            let filter = follow.filter.as_ref()?;
            if !Arc::ptr_eq(ticket, &follow.query_ticket) || filter.visible_count() == 0 {
                return None;
            }
            let endpoint = self.health.endpoint.as_deref()?;
            let capture = Capture::live(browser, endpoint, visit, SaveKind::Snapshot)?;
            Some((
                capture,
                document.query.clone(),
                filter.hide_matches,
                filter.export_lines(),
            ))
        };
        let Some((capture, query, hide, rows)) = prepare() else {
            return;
        };
        self.begin_text_export(
            text_export::Subject::SshFilteredLog,
            move |file| capture.write_filtered(BufWriter::new(file), &query, hide, &rows),
            ctx,
        );
    }

    pub(in crate::app::health::inventory) fn save_health_log(
        &mut self,
        visit: &Arc<()>,
        kind: SaveKind,
        ctx: &ComponentContext<Self>,
    ) {
        if self.export.pending.is_some() || !self.health.open {
            return;
        }
        let capture = match &self.health.saved {
            Some(saved::ViewState::Log(state)) if !kind.is_snapshot() => {
                state.export_source().and_then(|(header, document)| {
                    document
                        .capture(visit, kind)
                        .map(|content| Capture::saved(header, content))
                })
            }
            None if self.health.connection.is_some() => self
                .health
                .inventory
                .as_ref()
                .zip(self.health.endpoint.as_deref())
                .and_then(|(browser, endpoint)| Capture::live(browser, endpoint, visit, kind)),
            _ => None,
        };
        if let Some(capture) = capture {
            self.begin_text_export(
                kind.subject(),
                move |file| capture.write(BufWriter::new(file)),
                ctx,
            );
        }
    }

    pub(in crate::app::health::inventory) fn save_health_log_bookmarks(
        &mut self,
        visit: &Arc<()>,
        kind: BookmarkSaveKind,
        ctx: &ComponentContext<Self>,
    ) {
        if self.export.pending.is_some() || !self.health.open {
            return;
        }
        if let Some(saved::ViewState::Log(state)) = &self.health.saved
            && let Some(report) = state.bookmark_report(visit)
        {
            let subject = match kind {
                BookmarkSaveKind::Excerpts => text_export::Subject::SshLogBookmarkExcerpts,
                BookmarkSaveKind::File => text_export::Subject::SshLogBookmarkFile,
            };
            self.begin_text_export(
                subject,
                move |file| match kind {
                    BookmarkSaveKind::Excerpts => report.write(BufWriter::new(file)),
                    BookmarkSaveKind::File => {
                        portable::write(BufWriter::new(file), &report.digest, &report.entries)
                    }
                },
                ctx,
            );
        }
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
            saved_clock: None,
            content: Content {
                timestamps: TimestampFormat::Server,
                snapshot: Snapshot {
                    first: 217,
                    shortened: true,
                    from_follow: true,
                    ..snapshot
                },
                search: None,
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

    #[test]
    fn filtered_reports_keep_original_numbers_and_omit_the_excluded_query() {
        let capture = Capture {
            endpoint: "user@server:22".into(),
            source: SYSTEM_JOURNAL.into(),
            container_id: None,
            filter: JournalFilter::default(),
            range: None,
            saved_clock: None,
            content: Content {
                timestamps: TimestampFormat::Server,
                snapshot: Snapshot {
                    first: 217,
                    from_follow: true,
                    ..Snapshot::new("first 雪\nroutine check\nlast")
                },
                search: None,
            },
        };
        let query = Query {
            text: "routine check".into(),
            ..Default::default()
        };
        let mut output = Vec::new();
        capture
            .write_filtered(&mut output, &query, true, &[0, 2])
            .unwrap();
        let text = String::from_utf8(output).unwrap();
        assert!(text.contains("Filter · Hide matches · Literal · Ignore case\nFiltered lines · 2"));
        assert!(!text.contains("routine check"));
        assert!(text.ends_with("\n\nLine\tText\n218\tfirst 雪\n220\tlast\n"));
        let mut output = Vec::new();
        capture
            .write_filtered(&mut output, &query, false, &[1])
            .unwrap();
        let text = String::from_utf8(output).unwrap();
        assert!(text.contains("Query routine check\n"));
        assert!(text.ends_with("\n\nLine\tText\n219\troutine check\n"));
        assert!(
            capture
                .write_filtered(io::sink(), &query, false, &[3])
                .is_err()
        );
    }

    #[test]
    fn match_export_keeps_frozen_hits_and_continues_retained_line_numbers() {
        let mut document = Document::new(Snapshot {
            first: 217,
            from_follow: true,
            ..Snapshot::new("2026-07-01T00:05:00Z failed to open 雪\nnoise\nfailed again\nFAILED\n")
        });
        document.timestamps = TimestampFormat::Server;
        document.query = Query {
            text: "failed (to open|again)".into(),
            regex: true,
            match_case: true,
            whole_word: false,
        };
        let hits = document
            .snapshot
            .lines
            .find(
                &document.query,
                document.timestamps,
                &TransferCancel::default(),
            )
            .unwrap();
        document.matches = Some(Matches::new(hits));
        let visit = document.visit();
        let content = document.capture(&visit, SaveKind::Matches).unwrap();
        let with_context = document.capture(&visit, SaveKind::MatchContext).unwrap();
        document.invalidate_search();
        assert!(document.capture(&visit, SaveKind::Matches).is_none());
        document.replace(Snapshot::new("a newer log"));
        assert!(document.capture(&visit, SaveKind::Snapshot).is_none());

        let capture = Capture {
            endpoint: "user@server:22".into(),
            source: SYSTEM_JOURNAL.into(),
            container_id: None,
            filter: JournalFilter::default(),
            range: None,
            saved_clock: None,
            content,
        };
        let mut output = Vec::new();
        capture.write(&mut output).unwrap();
        let output = String::from_utf8(output).unwrap();
        let (header, body) = output.split_once("\n\n").unwrap();
        assert!(header.starts_with("w11term SSH log matches\n"));
        assert!(header.contains("217 earlier live lines dropped\nSearch · Regex · Match case"));
        assert!(header.contains("Query failed (to open|again)\n2 matching lines"));
        assert_eq!(
            body,
            "Line\tText\n218\t2026-07-01T00:05:00Z failed to open 雪\n220\tfailed again\n"
        );
        let capture = Capture {
            content: with_context,
            ..capture
        };
        let mut output = Vec::new();
        capture.write(&mut output).unwrap();
        let output = String::from_utf8(output).unwrap();
        let (header, body) = output.split_once("\n\n").unwrap();
        assert!(header.starts_with("w11term SSH log matches with context\n"));
        assert!(header.contains("Context · 3 lines before and after"));
        assert_eq!(
            body,
            concat!(
                "Line\tKind\tShortened\tText\n218\tmatch\tno\t2026-07-01T00:05:00Z failed to open 雪\n",
                "219\tcontext\tno\tnoise\n220\tmatch\tno\tfailed again\n221\tcontext\tno\tFAILED\n",
            )
        );
    }

    #[test]
    fn distinguishes_saved_local_timestamps_from_server_timestamps() {
        assert_eq!(
            clock_label(TimestampFormat::Server, Some(Clock::Windows)),
            "Saved log timestamps · Exporting machine’s Windows time"
        );
        assert_eq!(
            clock_label(TimestampFormat::Server, Some(Clock::Original)),
            Clock::Original.label()
        );
    }
}
