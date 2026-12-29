use super::*;
use std::io::{self, BufWriter, Write};
use w11term::{diagnostic_text::markdown_literal, ssh::health::JournalSeverity};

const MENU: &str = "Export log comparison";
const ALL: &str = "Export all changes…";
const CURRENT: &str = "Export current results…";
const ARCHIVE: &str = "Save reopenable log comparison…";
const WITH_SOURCES: &str = "Save with source watches…";

#[derive(Clone, Copy)]
pub enum Export {
    All,
    Current,
}

pub(super) fn button(
    visit: &Arc<()>,
    enabled: bool,
    source_watches: bool,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    View::component::<ExportMenu>(MenuInput {
        visit: visit.clone(),
        enabled,
        source_watches,
        sender: ctx.sender(),
    })
}

#[derive(Clone)]
struct MenuInput {
    visit: Arc<()>,
    enabled: bool,
    source_watches: bool,
    sender: LocalSender<Message>,
}

impl PartialEq for MenuInput {
    fn eq(&self, other: &Self) -> bool {
        self.enabled == other.enabled
            && self.source_watches == other.source_watches
            && Arc::ptr_eq(&self.visit, &other.visit)
    }
}

struct ExportMenu;

impl Component for ExportMenu {
    type Input = MenuInput;
    type Message = ();

    fn create(_: &MenuInput, _: &ComponentContext<Self>) -> Self {
        Self
    }

    fn view(&self, input: &MenuInput, _: &mut ViewContext<Self>) -> View {
        let visit = input.visit.clone();
        let mut items = vec![
            MenuItem::item("all", ALL),
            MenuItem::item("current", CURRENT),
            MenuItem::separator("reopenable"),
            MenuItem::item("archive", ARCHIVE),
        ];
        if input.source_watches {
            items.push(MenuItem::item("archive-with-sources", WITH_SOURCES));
        }
        title_tools::button(MENU)
            .width(32.0)
            .height(32.0)
            .is_enabled(input.enabled)
            .content(
                FontIcon::new()
                    .glyph("\u{e72d}")
                    .tooltip_with(title_tools::below(MENU)),
            )
            .menu(Menu::new(
                items,
                input.sender.callback(move |label: String| {
                    let scope = match label.as_str() {
                        ALL => Export::All,
                        CURRENT => Export::Current,
                        ARCHIVE | WITH_SOURCES => {
                            return message(Action::SaveArchive {
                                visit: visit.clone(),
                                include_sources: label == WITH_SOURCES,
                            });
                        }
                        _ => return Message::ControlIdle,
                    };
                    message(Action::Export(visit.clone(), scope))
                }),
            ))
    }
}

struct Report {
    model: Arc<Comparison>,
    sides: [usize; 2],
    ranges: [String; 2],
    rows: ReportRows,
}

enum ReportRows {
    All,
    Current {
        group: Group,
        filter: Query,
        sort: Sort,
        table: Arc<Table>,
    },
}

impl Report {
    fn freeze(browser: &Browser, scope: Export) -> Self {
        let page = &browser.page;
        let sides = page.selection.sides();
        let ranges = sides.map(|side| match browser.model.captures[side].header.scope {
            Scope::Recent => "Recent entries".into(),
            Scope::Retained => "Retained live output".into(),
            Scope::SftpFile => w11term::ssh::health::log_snapshot::SFTP_FILE_SCOPE.into(),
            Scope::Range(range) => inventory::range_label(range),
        });
        let rows = match scope {
            Export::All => ReportRows::All,
            Export::Current => ReportRows::Current {
                group: page.selection.group,
                filter: page.selection.filter.clone(),
                sort: page.selection.sort,
                table: page.table.clone(),
            },
        };
        Self {
            model: browser.model.clone(),
            sides,
            ranges,
            rows,
        }
    }

    fn table(&self, category: Category) -> &Table {
        self.model.table(if self.sides[0] == 1 {
            category.swapped()
        } else {
            category
        })
    }

    fn counts(&self) -> [usize; 3] {
        Category::ALL.map(|category| self.table(category).len)
    }

    fn write_json(&self, output: impl Write) -> io::Result<()> {
        let rows = match &self.rows {
            ReportRows::All => JsonRows::All,
            ReportRows::Current {
                group,
                filter,
                sort,
                table,
            } => JsonRows::Current {
                group: *group,
                filter,
                sort: *sort,
                table,
            },
        };
        self.model.write_json(output, self.sides[0] == 1, rows)
    }

    fn sections(&self, mut visit: impl FnMut(Group, &Table) -> io::Result<()>) -> io::Result<()> {
        match &self.rows {
            ReportRows::All => {
                for category in Category::ALL {
                    visit(Group::Category(category), self.table(category))?;
                }
                if let Some(table) = self.model.timing_table() {
                    visit(Group::Timing, table)?;
                }
                Ok(())
            }
            ReportRows::Current { group, table, .. } => visit(*group, table),
        }
    }

    fn write(&self, mut output: impl Write) -> io::Result<()> {
        if is_docker_event_comparison(&self.model) {
            writeln!(output, "# {DOCKER_EVENT_TITLE}\n")?;
            writeln!(output, "{DOCKER_EVENT_RETENTION}\n")?;
        } else {
            writeln!(output, "# {TITLE}\n")?;
        }
        writeln!(
            output,
            "Counts refer to captured entries after removing recognized leading timestamps. Time ranges use the Windows time zone.\n"
        )?;
        let verdict = self.model.docker_peak_verdict();
        if let Some(verdict) = &verdict {
            writeln!(output, "- {}", docker_verdict_caption(verdict))?;
        }
        if let Some(pattern) = self.model.grouping.as_deref() {
            writeln!(output, "- Grouping regex {}", literal(pattern))?;
            writeln!(output, "- Matching text replaced with `*` before counting")?;
        }
        match &self.rows {
            ReportRows::All => writeln!(output, "- Export scope · All changed messages")?,
            ReportRows::Current {
                group,
                filter,
                sort,
                ..
            } => {
                writeln!(
                    output,
                    "- Export scope · Current results · {}",
                    group.label()
                )?;
                writeln!(output, "- Sort · {}", sort.label_for(*group))?;
                if !filter.text.is_empty() {
                    writeln!(output, "- Applied filter {}", literal(&filter.text))?;
                    writeln!(
                        output,
                        "- Filter options · {} · {}",
                        filter.mode_label(),
                        filter.case_label()
                    )?;
                }
            }
        }
        let [new, missing, frequency] = self.counts();
        writeln!(
            output,
            "- Captured changes · {new} new · {missing} missing · {frequency} frequency changes · {} unchanged",
            self.model.unchanged
        )?;
        if let Some(table) = self.model.timing_table() {
            writeln!(
                output,
                "- First-entry timing changes from the capture starts · {}",
                table.len
            )?;
        }
        let [before, after] = self.sides;
        let [before_role, after_role] = reversed_verdict_roles(verdict.as_ref(), before);
        write_capture(
            &mut output,
            "Before",
            &self.model.captures[before],
            &self.ranges[0],
            before_role,
        )?;
        write_capture(
            &mut output,
            "After",
            &self.model.captures[after],
            &self.ranges[1],
            after_role,
        )?;
        self.sections(|group, table| self.write_section(&mut output, group, table))?;
        output.flush()
    }

    fn write_section(
        &self,
        output: &mut impl Write,
        group: Group,
        table: &Table,
    ) -> io::Result<()> {
        writeln!(output, "\n## {}\n", group.label())?;
        if table.len == 0 {
            return writeln!(output, "No changed messages in scope.");
        }
        table
            .visit(&TransferCancel::default(), |row| {
                let [a, b] = self.sides;
                let [before, after] = [row.occurrences.count[a], row.occurrences.count[b]];
                let line = |number: usize| match number {
                    0 => "—".into(),
                    n => n.to_string(),
                };
                let message = if row.message.is_empty() {
                    "(Empty message)".into()
                } else {
                    literal(&row.message)
                };
                write!(output, "- {message} · ")?;
                if group == Group::All && let Some(change) = row.change_label(a == 1) {
                    write!(output, "{change} · ")?;
                }
                writeln!(
                    output,
                    "Before {before} · After {after} · Change {} · First entry · Before line {} · After line {}",
                    signed_delta(before as u64, after as u64, |n| n.to_string()),
                    line(row.occurrences.first[a]),
                    line(row.occurrences.first[b]),
                )?;
                if let Some(timing) = row.occurrences.first_timing(self.sides) {
                    writeln!(output, "  {}", timing_caption(timing))?;
                }
                if before > 1 || after > 1 {
                    writeln!(
                        output,
                        "  Last entry · Before line {} · After line {}",
                        line(row.occurrences.last[a]),
                        line(row.occurrences.last[b]),
                    )?;
                }
                Ok(())
            })
            .map_err(io::Error::other)
    }
}

fn write_capture(
    output: &mut impl Write,
    side: &str,
    capture: &Capture,
    range: &str,
    original_role: Option<&str>,
) -> io::Result<()> {
    let header = &capture.header;
    writeln!(output, "\n## {side}\n")?;
    if let Some(role) = original_role {
        writeln!(output, "- Original verdict side · {role}")?;
    }
    writeln!(output, "- File {}", literal(&capture.name()))?;
    writeln!(output, "- SSH endpoint {}", literal(&header.endpoint))?;
    writeln!(output, "- Source {}", literal(&header.source))?;
    if let Some(sample) = &header.docker_sample {
        writeln!(output, "- Recording {}", literal(&sample.recording_name))?;
        writeln!(output, "- {}", docker_sample_caption(sample))?;
    }
    if let Some(round) = &header.watch_round {
        writeln!(
            output,
            "- Watch {} · Round {}",
            literal(&round.watch_name),
            round.round
        )?;
        writeln!(output, "- Round completed {}", round.local_completion())?;
        writeln!(output, "- Watch SHA-256 {}", literal(&round.watch_sha256))?;
    }
    writeln!(output, "- Scope · {range}")?;
    writeln!(output, "- {}", header.clock.label())?;
    if let Some(id) = &header.container_id {
        writeln!(output, "- Container ID {}", literal(id))?;
    }
    if let Some(boot) = &header.boot {
        writeln!(output, "- Journal boot {}", literal(boot.as_str()))?;
    }
    if header.severity != JournalSeverity::All {
        writeln!(output, "- Journal severity · {}", header.severity.label())?;
    }
    writeln!(output, "- {} lines compared", capture.compared)?;
    if header.dropped > 0 {
        writeln!(output, "- {} earlier lines dropped", header.dropped)?;
    }
    if capture.skipped > 0 {
        writeln!(output, "- {} lines over 64 KiB skipped", capture.skipped)?;
    }
    if header.shortened {
        writeln!(output, "- {}", header.shortened_label())?;
    }
    Ok(())
}

fn literal(text: &str) -> String {
    markdown_literal(&safe_text(text))
}

impl TerminalApp {
    fn log_comparison_for_export(&self, visit: &Arc<()>) -> Option<&Browser> {
        let Some(saved::ViewState::LogComparison(State::Ready(browser))) = &self.health.saved
        else {
            return None;
        };
        (Arc::ptr_eq(visit, &browser.visit)
            && browser.pending.is_none()
            && self.export.pending.is_none())
        .then_some(browser.as_ref())
    }

    pub(super) fn export_log_comparison(
        &mut self,
        visit: &Arc<()>,
        scope: Export,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(browser) = self.log_comparison_for_export(visit) else {
            return;
        };
        let report = Report::freeze(browser, scope);
        self.begin_comparison_export(
            text_export::Subject::SshLogComparison,
            move |file, format| match format {
                file_picker::ComparisonFormat::Text => report.write(BufWriter::new(file)),
                file_picker::ComparisonFormat::Json => report.write_json(BufWriter::new(file)),
            },
            ctx,
        );
    }

    pub(super) fn save_log_comparison_archive(
        &mut self,
        visit: &Arc<()>,
        include_sources: bool,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(browser) = self.log_comparison_for_export(visit) else {
            return;
        };
        let model = browser.model.clone();
        if include_sources && !model.can_save_with_source_watches() {
            return;
        }
        let order = browser.page.selection.sides();
        self.begin_text_export(
            text_export::Subject::SshLogComparisonArchive,
            move |file| {
                let mut output = BufWriter::new(file);
                if include_sources {
                    model.write_archive_with_source_watches(&mut output, order)
                } else {
                    model.write_archive(&mut output, order)
                }
                .map_err(io::Error::other)
            },
            ctx,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pulldown_cmark::{Event, Parser};

    #[test]
    fn current_export_keeps_the_applied_view_and_encodes_messages_as_code() {
        let dir = tempfile::tempdir().unwrap();
        let paths = ["before.txt", "after.txt"].map(|name| dir.path().join(name));
        let header = "w11term SSH log snapshot\nSSH dev@example:22\nSystem journal\nRecent entries\nOriginal log timestamps\n\n";
        std::fs::write(&paths[0], format!("{header}extra message\n")).unwrap();
        let warning = "warning ` |` ![unexpected](url) <b>\u{202e}";
        let range_header = header.replace(
            "Recent entries",
            "From 2026-11-01T00:05:00Z · Before 2026-11-01T09:30:00Z",
        );
        std::fs::write(&paths[1], format!("{range_header}{warning}\nnew message\n")).unwrap();
        let cancel = TransferCancel::default();
        let mut browser = Browser::open(Arc::new(()), Source::Snapshots(paths), &cancel).unwrap();
        let selection = Selection {
            group: Group::Category(Category::Missing),
            filter: Query {
                text: "^warning".into(),
                regex: true,
                match_case: true,
                whole_word: false,
            },
            sort: Sort::Largest,
            swapped: true,
        };
        browser.page = Page::load(selection, &browser.model, None, 0, &cancel).unwrap();
        browser.draft.text = "new message".into();
        let report = Report::freeze(&browser, Export::Current);
        drop(browser);
        let mut output = Vec::new();
        report.write(&mut output).unwrap();
        let output = String::from_utf8(output).unwrap();
        assert!(output.contains("## Before\n\n- File ` after.txt `"));
        assert!(output.contains("## After\n\n- File ` before.txt `"));
        assert!(output.contains("Applied filter ` ^warning `"));
        assert!(output.contains("Filter options · Regex · Match case"));
        assert!(output.contains("Sort · Largest change first"));
        assert!(output.contains("## Missing messages"));
        assert!(output.contains(
            "Before 1 · After 0 · Change −1 · First entry · Before line 1 · After line —"
        ));
        assert!(!output.contains("new message"));
        assert!(!output.contains("extra message"));
        let expected = safe_text(warning);
        assert!(
            Parser::new(&output)
                .any(|event| matches!(event, Event::Code(code) if code.as_ref() == expected))
        );
        let mut json = Vec::new();
        report.write_json(&mut json).unwrap();
        let document: serde_json::Value = serde_json::from_slice(&json).unwrap();
        assert_eq!(document["metadata"]["view"]["filter"]["text"], "^warning");
        let scope = &document["metadata"]["before"]["scope"];
        assert_eq!(scope["kind"], "time_range");
        for (bound, instant) in [
            ("from", "2026-11-01T00:05:00Z"),
            ("before", "2026-11-01T09:30:00Z"),
        ] {
            let expected = chrono::DateTime::parse_from_rfc3339(instant)
                .unwrap()
                .with_timezone(&chrono::Local)
                .to_rfc3339();
            assert_eq!(scope[bound], expected);
        }
        let rows = document["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["message"], warning);
        assert_eq!(rows[0]["category"], "missing");
        assert_eq!(rows[0]["delta"], -1);
        assert_eq!(rows[0]["before_line"], 1);
        assert!(rows[0]["after_line"].is_null());
    }
}
