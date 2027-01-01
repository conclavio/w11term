use super::verify::{Checks, CompletedCheck};
use super::*;
use w11term::sftp::{FolderChange, FolderEntry};

const PAGE_SIZE: usize = 40;
const MAX_QUERY_CHARS: usize = 4096;
const FILTERS: [Filter; 10] = [
    Filter::Differences(None),
    Filter::Differences(Some(FolderChange::ReferenceOnly)),
    Filter::Differences(Some(FolderChange::CurrentOnly)),
    Filter::Differences(Some(FolderChange::Type)),
    Filter::Differences(Some(FolderChange::Metadata)),
    Filter::Differences(Some(FolderChange::Unknown)),
    Filter::MatchingFiles,
    Filter::Verification(VerificationFilter::Different),
    Filter::Verification(VerificationFilter::Matching),
    Filter::Verification(VerificationFilter::Unchecked),
];

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Filter {
    Differences(Option<FolderChange>),
    MatchingFiles,
    Verification(VerificationFilter),
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum VerificationFilter {
    Different,
    Matching,
    Unchecked,
}

impl VerificationFilter {
    fn includes(self, check: Option<&CompletedCheck>) -> bool {
        match (self, check) {
            (Self::Different, Some(check)) => !check.digests.contents_match(),
            (Self::Matching, Some(check)) => check.digests.contents_match(),
            (Self::Unchecked, None) => true,
            _ => false,
        }
    }
}

impl Default for Filter {
    fn default() -> Self {
        Self::Differences(None)
    }
}

impl Filter {
    fn label(self) -> &'static str {
        match self {
            Self::Differences(change) => change_label(change),
            Self::MatchingFiles => "Files with matching metadata",
            Self::Verification(VerificationFilter::Different) => "SHA-256: Contents differ",
            Self::Verification(VerificationFilter::Matching) => "SHA-256: Contents match",
            Self::Verification(VerificationFilter::Unchecked) => "SHA-256: Unchecked paired files",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Row {
    Difference(usize),
    MatchingFile(usize),
    RecordedCheck(usize),
}

impl Row {
    pub(super) fn get(self, report: &FolderComparison) -> Option<RowDetails<'_>> {
        match self {
            Self::Difference(index) => report.differences.get(index).map(|row| RowDetails {
                path: &row.path,
                change: Some(row.change),
                reference: row.reference,
                current: row.current,
            }),
            Self::MatchingFile(index) => report.matching_files.get(index).map(|row| RowDetails {
                path: &row.path,
                change: None,
                reference: Some(row.reference),
                current: Some(row.current),
            }),
            Self::RecordedCheck(_) => None,
        }
    }
}

pub(super) struct RowDetails<'a> {
    pub(super) path: &'a str,
    change: Option<FolderChange>,
    reference: Option<FolderEntry>,
    pub(super) current: Option<FolderEntry>,
}

impl RowDetails<'_> {
    pub(super) fn missing_source(&self, report: &FolderComparison) -> Option<FolderEntry> {
        self.reference.filter(|entry| {
            self.change == Some(FolderChange::ReferenceOnly)
                && self.current.is_none()
                && report.reference_origin == FolderOrigin::Remote
                && report.reference_saved_source.is_none()
                && entry.is_file()
                && entry
                    .size
                    .is_some_and(|n| n <= w11term::sftp::MISSING_FILE_MAX_BYTES)
                && w11term::sftp::valid_comparison_file_path(self.path)
        })
    }

    pub(super) fn can_verify(&self) -> bool {
        self.reference.is_some_and(FolderEntry::is_file)
            && self.current.is_some_and(FolderEntry::is_file)
    }

    pub(super) fn can_verify_in(&self, report: &FolderComparison) -> bool {
        self.can_verify()
            && (report.reference_saved_source.is_none()
                || report.reference_sha256.contains_key(self.path))
    }
}

#[derive(Clone)]
pub enum Action {
    Query(String),
    Filter(Filter),
    Previous,
    Next,
}

#[derive(Default)]
pub(super) struct Browser {
    query: String,
    filter: Filter,
    page: usize,
    matches: Vec<Row>,
    viewport_revision: u64,
    saved: Option<SavedRows>,
    offer: analysis::Offer,
}

struct SavedRows {
    has_matching_files: bool,
    check_paths: Vec<String>,
}

pub(super) enum Controls<'a> {
    Live {
        reveal_enabled: bool,
        window: Option<&'a window::WindowComparison>,
    },
    Saved {
        reference_label: &'a str,
        analyze: bool,
    },
}

impl Browser {
    pub(super) fn saved(
        report: &FolderComparison,
        checks: &Checks,
        has_matching_files: bool,
    ) -> Self {
        let mut browser = Self {
            saved: Some(SavedRows {
                has_matching_files,
                check_paths: checks.keys().cloned().collect(),
            }),
            ..Self::default()
        };
        browser.index(report, checks);
        browser
    }

    pub(super) fn page_rows(&self) -> &[Row] {
        let start = self.page * PAGE_SIZE;
        let end = (start + PAGE_SIZE).min(self.matches.len());
        &self.matches[start..end]
    }

    // Keep host identities, roots, path queries and raw digests in the report.
    // A page contains at most 40 rows. Never fill a short page from other matches.
    fn analysis_text(&self, report: &FolderComparison, checks: &Checks) -> Option<String> {
        let rows = self.page_rows();
        if rows.is_empty() {
            return None;
        }
        let start = self.page * PAGE_SIZE;
        let range = if rows.len() == 1 {
            format!("row {}", start + 1)
        } else {
            format!("rows {}–{}", start + 1, start + rows.len())
        };
        let mut text = format!(
            "Folder comparison · {} · {range} of {}{}\nRelative paths and captured metadata. Matching metadata alone does not establish equal file contents.",
            self.filter.label(),
            self.matches.len(),
            if self.query.is_empty() {
                ""
            } else {
                " · path filter applied"
            },
        );
        if report.inventory_scope.is_some() {
            text.push_str("\nThe capture covers only part of the folder.");
        }
        for &row in rows {
            text.push_str("\n\n");
            let path = match row {
                Row::RecordedCheck(index) => {
                    let path = self.saved.as_ref()?.check_paths.get(index)?;
                    text.push_str(&format!("Recorded check · {path:?}"));
                    path.as_str()
                }
                _ => {
                    let item = row.get(report)?;
                    text.push_str(&row_summary(&item, &format!("{:?}", item.path)));
                    item.path
                }
            };
            if let Some(check) = checks.get(path) {
                text.push('\n');
                text.push_str(check_outcome(check));
            }
        }
        Some(text)
    }

    pub(super) fn choose_analysis(
        &mut self,
        report: &FolderComparison,
        checks: &Checks,
        revision: &Arc<()>,
        choice: ReviewChoice,
        current: Option<openrouter_assistance::QuoteTarget>,
        available: bool,
    ) -> Option<(Option<openrouter_assistance::QuoteTarget>, String)> {
        let text = self.analysis_text(report, checks)?;
        self.offer
            .choose(revision, choice, current, available, || Some(text))
    }

    fn change_page(&mut self) {
        self.viewport_revision = self.viewport_revision.wrapping_add(1);
        self.offer.reset();
    }

    pub(super) fn verification_paths(
        &self,
        report: &FolderComparison,
        viewport_revision: u64,
    ) -> Vec<String> {
        if self.viewport_revision != viewport_revision {
            return Vec::new();
        }
        self.page_rows()
            .iter()
            .filter_map(|row| {
                row.get(report)
                    .filter(|row| row.can_verify_in(report))
                    .map(|row| row.path.to_owned())
            })
            .collect()
    }

    pub(super) fn update(&mut self, report: &FolderComparison, checks: &Checks, action: Action) {
        match action {
            Action::Query(query) if self.query != query => {
                self.query = query;
                self.index(report, checks);
            }
            Action::Filter(filter) if self.filter != filter => {
                self.filter = filter;
                self.index(report, checks);
            }
            Action::Previous if self.page > 0 => {
                self.page -= 1;
                self.change_page();
            }
            Action::Next if (self.page + 1) * PAGE_SIZE < self.matches.len() => {
                self.page += 1;
                self.change_page();
            }
            _ => {}
        }
    }

    pub(super) fn index(&mut self, report: &FolderComparison, checks: &Checks) {
        if self.saved.is_none()
            && !super::verify::supports_checks(report)
            && matches!(self.filter, Filter::Verification(_))
        {
            self.filter = Filter::default();
        }
        self.page = 0;
        self.rebuild(report, checks);
    }

    pub(super) fn refresh_verification_filter(
        &mut self,
        report: &FolderComparison,
        checks: &Checks,
    ) {
        self.offer.reset();
        if matches!(self.filter, Filter::Verification(_)) {
            self.rebuild(report, checks);
            self.page = self
                .page
                .min(self.matches.len().saturating_sub(1) / PAGE_SIZE);
        }
    }

    fn rebuild(&mut self, report: &FolderComparison, checks: &Checks) {
        self.change_page();
        self.matches.clear();
        // The walker bounds full paths to 4096 bytes. A longer query in Unicode
        // scalars cannot match any path, even with case folding.
        if self.query.chars().nth(MAX_QUERY_CHARS).is_some() {
            return;
        }
        let pattern = if self.query.is_empty() {
            None
        } else {
            let Ok(pattern) = regex::RegexBuilder::new(&regex::escape(&self.query))
                .case_insensitive(true)
                .build()
            else {
                return;
            };
            Some(pattern)
        };
        let matches_path = |path: &str| {
            pattern
                .as_ref()
                .is_none_or(|pattern| pattern.is_match(path))
        };
        match self.filter {
            Filter::Differences(kind) => {
                self.matches
                    .extend(
                        report
                            .differences
                            .iter()
                            .enumerate()
                            .filter_map(|(index, row)| {
                                (kind.is_none_or(|kind| row.change == kind)
                                    && matches_path(&row.path))
                                .then_some(Row::Difference(index))
                            }),
                    )
            }
            Filter::MatchingFiles => {
                self.matches
                    .extend(
                        report
                            .matching_files
                            .iter()
                            .enumerate()
                            .filter_map(|(index, row)| {
                                matches_path(&row.path).then_some(Row::MatchingFile(index))
                            }),
                    )
            }
            Filter::Verification(status) => {
                if let Some(saved) = &self.saved
                    && status != VerificationFilter::Unchecked
                {
                    // Schema-1 exports can include a digest for a file without a metadata row.
                    self.matches.extend(
                        saved
                            .check_paths
                            .iter()
                            .enumerate()
                            .filter(|(_, path)| {
                                matches_path(path) && status.includes(checks.get(path.as_str()))
                            })
                            .map(|(index, path)| saved_check_row(report, path, index)),
                    );
                    return;
                }
                let mut files: Vec<_> = (0..report.differences.len())
                    .map(Row::Difference)
                    .chain((0..report.matching_files.len()).map(Row::MatchingFile))
                    .filter_map(|row| {
                        let item = row.get(report)?;
                        let eligible = if self.saved.is_some() {
                            item.can_verify()
                        } else {
                            item.can_verify_in(report)
                        };
                        (eligible
                            && matches_path(item.path)
                            && status.includes(checks.get(item.path)))
                        .then_some((item.path, row))
                    })
                    .collect();
                files.sort_unstable_by_key(|&(path, _)| path);
                self.matches.extend(files.into_iter().map(|(_, row)| row));
            }
        }
    }

    pub(super) fn rows(
        &self,
        report: &FolderComparison,
        context: &ViewContext<TerminalApp>,
        message: impl Fn(super::Action) -> Message + Copy + 'static,
        revision: u64,
        controls: Controls<'_>,
        checks: &Checks,
    ) -> Vec<KeyedView> {
        let offline = self.saved.is_some();
        let can_filter_by_digest = offline || super::verify::supports_checks(report);
        let saved_reference = report.reference_saved_source.is_some();
        let (reveal_enabled, window, reference_label, analyze) = match controls {
            Controls::Saved {
                reference_label,
                analyze,
            } => (false, None, reference_label.to_owned(), analyze),
            Controls::Live {
                reveal_enabled,
                window,
            } => {
                let label = window.map_or_else(
                    || {
                        archive::label(
                            report.reference_origin,
                            report.reference_saved_source.as_ref(),
                            &report.reference_root,
                            true,
                        )
                    },
                    |window| window.reference.label(),
                );
                (reveal_enabled, window, label, reveal_enabled)
            }
        };
        let can_verify = !offline
            && can_filter_by_digest
            && window.is_none_or(window::WindowComparison::reference_is_live);
        let show_saved_digests = offline && matches!(self.filter, Filter::Verification(_));
        let mut rows = vec![
            KeyedView::new(
                "reference",
                TextBlock::new()
                    .automation_id("sftp-folder-comparison-reference")
                    .text(reference_label)
                    .text_wrapping(TextWrapping::Wrap),
            ),
            KeyedView::new(
                "scope",
                TextBlock::new()
                    .text(if offline && report.inventory_scope.is_some() {
                        "This report includes only the captured path scope."
                    } else if offline {
                        "Captured paths, metadata and SHA-256 results."
                    } else if saved_reference && can_filter_by_digest {
                        "Verify paired files that have a saved SHA-256 digest."
                    } else if saved_reference {
                        "Compares live folder metadata with the saved reference."
                    } else if window.is_some() && !can_verify {
                        "The reference connection ended. The captured folder metadata is still available."
                    } else {
                        "Compares paths, entry types, and regular-file sizes and modification times. Open a paired file to compare its live contents."
                    })
                    .text_wrapping(TextWrapping::Wrap),
            ),
            KeyedView::new("totals", totals(report)),
        ];
        if let Some(source) = &report.reference_saved_source {
            rows.insert(
                1,
                KeyedView::new(
                    "reference-source",
                    TextBlock::new()
                        .automation_id("sftp-folder-reference-source")
                        .text(archive::provenance(report.reference_origin, source))
                        .text_wrapping(TextWrapping::Wrap)
                        .max_lines(3)
                        .text_trimming(TextTrimming::CharacterEllipsis),
                ),
            );
        }
        if report.differences.is_empty()
            && report.matching_files.is_empty()
            && (!offline || checks.is_empty())
        {
            rows.push(KeyedView::new(
                "empty",
                TextBlock::new().text("No differences in the reported metadata."),
            ));
            return rows;
        }
        let dispatch = move |action| message(super::Action::Browse(action));
        let filters: Vec<_> = FILTERS
            .into_iter()
            .filter(|filter| can_filter_by_digest || !matches!(filter, Filter::Verification(_)))
            .filter(|filter| {
                self.saved
                    .as_ref()
                    .is_none_or(|saved| saved.has_matching_files)
                    || !matches!(
                        filter,
                        Filter::MatchingFiles | Filter::Verification(VerificationFilter::Unchecked)
                    )
            })
            .collect();
        rows.push(KeyedView::new(
            "filters",
            Grid::new()
                .columns([GridLength::Star(1.0), GridLength::Auto])
                .column_spacing(8.0)
                .children((
                    TextBox::new()
                        .min_width(0.0)
                        .automation_name("Filter relative paths")
                        .placeholder_text("Filter relative paths")
                        .text(&self.query)
                        .on_text_changed(
                            context.callback(move |text| dispatch(Action::Query(text))),
                        ),
                    ComboBox::new()
                        .grid_column(1)
                        .automation_name("Folder comparison filter")
                        .items_source(
                            filters
                                .iter()
                                .copied()
                                .map(Filter::label)
                                .collect::<Vec<_>>(),
                        )
                        .selected_index(filters.iter().position(|&filter| filter == self.filter))
                        .on_selection_changed(context.callback(move |index: Option<usize>| {
                            index
                                .and_then(|i| filters.get(i))
                                .map_or(Message::ControlIdle, |&filter| {
                                    dispatch(Action::Filter(filter))
                                })
                        })),
                )),
        ));
        if self.matches.is_empty() {
            rows.push(KeyedView::new(
                "empty",
                TextBlock::new().text(match self.filter {
                    Filter::MatchingFiles => "No files with matching metadata fit the path filter.",
                    Filter::Verification(_) => "No paired files match this verification filter.",
                    Filter::Differences(_) if report.differences.is_empty() => {
                        "No differences in the reported metadata."
                    }
                    Filter::Differences(_) => "No differences match these filters.",
                }),
            ));
            return rows;
        }
        let start = self.page * PAGE_SIZE;
        let total = self.matches.len();
        let end = (start + PAGE_SIZE).min(total);
        let (singular, plural, previous, next, list_name) = match self.filter {
            Filter::MatchingFiles => (
                "file with matching metadata",
                "files with matching metadata",
                "Previous matching files",
                "Next matching files",
                "Files with matching metadata",
            ),
            Filter::Verification(_) => (
                "paired file",
                "paired files",
                "Previous paired files",
                "Next paired files",
                "Paired files by SHA-256 result",
            ),
            Filter::Differences(_) => (
                "difference",
                "differences",
                "Previous differences",
                "Next differences",
                "Folder differences",
            ),
        };
        let status = match total {
            1 => format!("1 {singular}"),
            _ if end == start + 1 => format!("Showing {end} of {total} {plural}"),
            _ => format!("Showing {}–{end} of {total} {plural}", start + 1),
        };
        let viewport_revision = self.viewport_revision;
        let can_verify_page = can_verify
            && self
                .page_rows()
                .iter()
                .any(|row| row.get(report).is_some_and(|row| row.can_verify_in(report)));
        rows.push(KeyedView::new(
            "range",
            Grid::new()
                .columns([GridLength::Star(1.0), GridLength::Auto])
                .column_spacing(8.0)
                .children((
                    TextBlock::new()
                        .automation_id("sftp-comparison-page")
                        .text(status)
                        .text_wrapping(TextWrapping::Wrap),
                    if can_verify_page {
                        Button::new()
                            .grid_column(1)
                            .is_enabled(reveal_enabled)
                            .on_click(context.callback(move |_| {
                                message(super::Action::Verify(super::verify::Action::Page {
                                    revision,
                                    viewport_revision,
                                }))
                            }))
                            .content("Verify files on this page…")
                    } else {
                        View::empty()
                    },
                )),
        ));
        rows.push(KeyedView::new(
            format!("differences-{}", self.viewport_revision),
            ScrollViewer::new()
                .automation_name(list_name)
                .max_height(154.0)
                .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto)
                .content(StackPanel::new().spacing(6.0).keyed_children(
                    self.page_rows().iter().filter_map(|&row| {
                        if let Row::RecordedCheck(index) = row {
                            let path = self.saved.as_ref()?.check_paths.get(index)?;
                            return Some(KeyedView::new(
                                path.as_str(),
                                StackPanel::new().spacing(4.0).children((
                                    TextBlock::new()
                                        .text(path)
                                        .text_wrapping(TextWrapping::Wrap),
                                    check_details(checks.get(path)?, true),
                                )),
                            ));
                        }
                        let item = row.get(report)?;
                        let reveal = item.current.filter(|_| !offline).map(|_| {
                            Button::new()
                                .automation_name(format!("Show remote entry {}", item.path))
                                .is_enabled(reveal_enabled)
                                .on_click(context.callback(move |_| {
                                    message(super::Action::Reveal {
                                        revision,
                                        row: RevealRow::Comparison(row),
                                    })
                                }))
                                .content("Show in drawer")
                        });
                        let verify = (can_verify && item.can_verify_in(report)).then(|| {
                            let action = if saved_reference {
                                "Verify saved SHA-256 of"
                            } else {
                                "Compare contents of"
                            };
                            Button::new()
                                .automation_name(format!("{action} {}", item.path))
                                .is_enabled(reveal_enabled)
                                .on_click(context.callback(move |_| {
                                    message(super::Action::Verify(super::verify::Action::Row {
                                        revision,
                                        row,
                                    }))
                                }))
                                .content(if saved_reference {
                                    "Verify SHA-256…"
                                } else {
                                    "Compare contents…"
                                })
                        });
                        let secondary = verify.or_else(|| {
                            if offline || !window.is_none_or(window::WindowComparison::reference_is_live) {
                                return None;
                            }
                            item.missing_source(report)?;
                            Some(Button::new()
                                .automation_help_text(format!("Copy {} from the reference without replacing an existing file", item.path))
                                .is_enabled(reveal_enabled)
                                .on_click(context.callback(move |_| {
                                    message(super::Action::Missing(super::missing::Action::Review(revision, row)))
                                }))
                                .content("Copy missing file…"))
                        });
                        let check = checks.get(item.path);
                        Some(result_row(item, reveal, secondary, check, show_saved_digests))
                    }),
                )),
        ));
        if analyze {
            rows.push(KeyedView::new(
                "review-page",
                self.offer.actions(
                    "Analyze page…",
                    move |revision, choice| message(super::Action::Analyze(revision, choice)),
                    context,
                ),
            ));
        }
        if total > PAGE_SIZE {
            rows.push(KeyedView::new(
                "pagination",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(6.0)
                    .children((
                        Button::new()
                            .is_enabled(start > 0)
                            .on_click(context.callback(move |_| dispatch(Action::Previous)))
                            .content(previous),
                        Button::new()
                            .is_enabled(end < total)
                            .on_click(context.callback(move |_| dispatch(Action::Next)))
                            .content(next),
                    )),
            ));
        }
        rows
    }
}

fn totals(report: &FolderComparison) -> View {
    use FolderChange::*;
    let overview = [
        (
            "reference-only",
            change_label(Some(ReferenceOnly)),
            report.reference_only,
        ),
        (
            "current-only",
            change_label(Some(CurrentOnly)),
            report.current_only,
        ),
        ("type", change_label(Some(Type)), report.types_changed),
        (
            "metadata",
            change_label(Some(Metadata)),
            report.metadata_changed,
        ),
        ("unknown", change_label(Some(Unknown)), report.unknown),
        ("matching", "Matching entries", report.matching),
    ];
    StackPanel::new()
        .spacing(3.0)
        .keyed_children(overview.chunks(2).map(|pair| {
            KeyedView::new(
                pair[0].0,
                Grid::new()
                    .columns([GridLength::Star(1.0), GridLength::Star(1.0)])
                    .column_spacing(8.0)
                    .keyed_children(pair.iter().enumerate().map(
                        |(column, &(key, label, count))| {
                            KeyedView::new(
                                key,
                                TextBlock::new()
                                    .grid_column(column as i32)
                                    .automation_id(format!("sftp-comparison-{key}"))
                                    .text(format!("{label}  {count}"))
                                    .text_wrapping(TextWrapping::Wrap),
                            )
                        },
                    )),
            )
        }))
}

fn change_label(kind: Option<FolderChange>) -> &'static str {
    match kind {
        None => "All differences",
        Some(FolderChange::ReferenceOnly) => "Only in reference",
        Some(FolderChange::CurrentOnly) => "Only in current folder",
        Some(FolderChange::Type) => "Type changed",
        Some(FolderChange::Metadata) => "File metadata changed",
        Some(FolderChange::Unknown) => "Needs inspection",
    }
}

fn row_summary(item: &RowDetails<'_>, path: &str) -> String {
    let label = item
        .change
        .map_or("Matching metadata", |change| change_label(Some(change)));
    let detail = match (item.reference, item.current) {
        (Some(entry), Some(_)) if item.change.is_none() => entry_summary(entry),
        (Some(reference), Some(current)) => format!(
            "Reference  {}\nCurrent  {}",
            entry_summary(reference),
            entry_summary(current),
        ),
        (Some(entry), None) | (None, Some(entry)) => entry_summary(entry),
        (None, None) => String::new(),
    };
    format!("{label} · {path}\n{detail}")
}

fn result_row(
    item: RowDetails<'_>,
    reveal: Option<View>,
    secondary: Option<View>,
    check: Option<&CompletedCheck>,
    show_saved_digests: bool,
) -> KeyedView {
    KeyedView::new(
        item.path,
        Grid::new()
            .columns([GridLength::Star(1.0), GridLength::Auto])
            .column_spacing(6.0)
            .children((
                StackPanel::new().spacing(4.0).children((
                    TextBlock::new()
                        .text(row_summary(&item, item.path))
                        .text_wrapping(TextWrapping::Wrap),
                    check.map_or_else(View::empty, |check| {
                        check_details(check, show_saved_digests)
                    }),
                )),
                StackPanel::new()
                    .grid_column(1)
                    .vertical_alignment(VerticalAlignment::Top)
                    .spacing(4.0)
                    .children((
                        reveal.unwrap_or_else(View::empty),
                        secondary.unwrap_or_else(View::empty),
                    )),
            )),
    )
}

fn saved_check_row(report: &FolderComparison, path: &str, index: usize) -> Row {
    if let Ok(row) = report
        .differences
        .binary_search_by(|row| row.path.as_str().cmp(path))
    {
        return Row::Difference(row);
    }
    match report
        .matching_files
        .binary_search_by(|row| row.path.as_str().cmp(path))
    {
        Ok(row) => Row::MatchingFile(row),
        Err(_) => Row::RecordedCheck(index),
    }
}

fn check_outcome(check: &CompletedCheck) -> &'static str {
    if check.digests.contents_match() {
        "Last SHA-256 check found matching contents"
    } else {
        "Last SHA-256 check found different contents"
    }
}

fn check_details(check: &CompletedCheck, show_saved_digests: bool) -> View {
    let outcome = check_outcome(check);
    if !show_saved_digests {
        return TextBlock::new()
            .text(outcome)
            .text_wrapping(TextWrapping::Wrap)
            .into();
    }
    let time = check
        .completed_at_unix_seconds
        .and_then(|seconds| i64::try_from(seconds).ok())
        .and_then(|seconds| chrono::DateTime::from_timestamp(seconds, 0))
        .map(|time| {
            time.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M:%S %:z")
                .to_string()
        });
    let summary = time.map_or_else(|| outcome.to_owned(), |time| format!("{outcome} · {time}"));
    StackPanel::new().spacing(3.0).children((
        TextBlock::new()
            .text(summary)
            .text_wrapping(TextWrapping::Wrap),
        TextBlock::new()
            .text(format!(
                "Reference SHA-256  {}\nCurrent SHA-256  {}",
                check.digests.reference_sha256, check.digests.current_sha256,
            ))
            .text_wrapping(TextWrapping::Wrap)
            .is_text_selection_enabled(true),
    ))
}

fn entry_summary(entry: FolderEntry) -> String {
    if let Some(size) = entry.size {
        format!(
            "{} · {}",
            size_value(entry.kind_label(), u128::from(size)),
            properties::timestamp(entry.mtime)
        )
    } else if entry.is_file() {
        format!(
            "File · Size unavailable · {}",
            properties::timestamp(entry.mtime)
        )
    } else {
        entry.kind_label().into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use w11term::sftp::{FolderDifference, FolderMatchedFile};

    #[test]
    fn saved_digest_filters_include_checks_without_metadata_rows() {
        let report = FolderComparison::default();
        let checks = Checks::from([(
            "legacy.txt".into(),
            CompletedCheck {
                completed_at_unix_seconds: None,
                digests: w11term::sftp::VerifiedFolderFile {
                    reference_sha256: "a".repeat(64),
                    current_sha256: "b".repeat(64),
                },
            },
        )]);
        let mut browser = Browser::saved(&report, &checks, false);
        browser.update(
            &report,
            &checks,
            Action::Filter(Filter::Verification(VerificationFilter::Different)),
        );
        assert_eq!(browser.matches, [Row::RecordedCheck(0)]);
        let text = browser.analysis_text(&report, &checks).unwrap();
        assert!(text.contains("legacy.txt") && text.contains("different contents"));
        assert!(!text.contains(&"a".repeat(64)) && !text.contains(&"b".repeat(64)));
        browser.update(&report, &checks, Action::Query("other.txt".into()));
        assert!(browser.matches.is_empty());
        assert!(browser.analysis_text(&report, &checks).is_none());
    }

    #[test]
    fn paging_and_literal_path_filters_cover_the_complete_report() {
        let mut report = FolderComparison::default();
        for index in 0..(PAGE_SIZE * 6) {
            report.differences.push(FolderDifference {
                path: format!("logs/{index:03}.txt"),
                change: FolderChange::CurrentOnly,
                reference: None,
                current: None,
            });
        }
        let last = report.differences.len();
        report.differences.push(FolderDifference {
            path: "nested/Ä[summary].txt".into(),
            change: FolderChange::Metadata,
            reference: None,
            current: None,
        });
        let mut browser = Browser::default();
        let checks = Checks::new();
        browser.index(&report, &checks);
        assert_eq!(browser.matches.len(), last + 1);
        let first = browser.offer.revision();
        let text = browser.analysis_text(&report, &checks).unwrap();
        assert!(text.contains("rows 1–40 of 241"));
        assert!(text.contains("logs/039.txt") && !text.contains("logs/040.txt"));
        for _ in 0..10 {
            browser.update(&report, &checks, Action::Next);
        }
        assert_eq!(browser.page * PAGE_SIZE, last);
        assert!(
            browser
                .choose_analysis(&report, &checks, &first, ReviewChoice::Ask, None, true)
                .is_none()
        );
        let text = browser.analysis_text(&report, &checks).unwrap();
        assert!(text.contains("row 241 of 241") && text.contains("Ä[summary].txt"));
        assert!(!text.contains("logs/"));
        browser.update(&report, &checks, Action::Previous);
        assert_eq!(browser.page * PAGE_SIZE, last - PAGE_SIZE);
        browser.update(&report, &checks, Action::Query("ä[SUMMARY]".into()));
        assert_eq!(browser.matches, [Row::Difference(last)]);
        assert_eq!(browser.page, 0);
        let text = browser.analysis_text(&report, &checks).unwrap();
        assert!(text.contains("path filter applied") && !text.contains("ä[SUMMARY]"));
        browser.update(
            &report,
            &checks,
            Action::Filter(Filter::Differences(Some(FolderChange::CurrentOnly))),
        );
        assert!(browser.matches.is_empty());
        browser.update(
            &report,
            &checks,
            Action::Filter(Filter::Differences(Some(FolderChange::Metadata))),
        );
        browser.index(&report, &checks);
        assert_eq!(browser.matches, [Row::Difference(last)]);
        browser.update(
            &report,
            &checks,
            Action::Query("x".repeat(MAX_QUERY_CHARS + 1)),
        );
        assert!(browser.matches.is_empty());
    }

    #[test]
    fn matching_files_are_searchable_when_the_report_has_no_differences() {
        let file = serde_json::from_value(json!({
            "kind": 0o100000, "size": 10, "mtime": 5,
        }))
        .unwrap();
        let report = FolderComparison {
            matching_files: (0..45)
                .map(|index| FolderMatchedFile {
                    path: format!("docs/{index:02}.txt"),
                    reference: file,
                    current: file,
                })
                .collect(),
            ..Default::default()
        };
        let mut browser = Browser::default();
        let checks = Checks::new();
        browser.index(&report, &checks);
        assert!(browser.matches.is_empty());
        browser.update(&report, &checks, Action::Filter(Filter::MatchingFiles));
        browser.update(&report, &checks, Action::Next);
        assert_eq!(browser.matches.len(), 45);
        assert_eq!(browser.page, 1);
        let viewport = browser.viewport_revision;
        assert_eq!(
            browser.verification_paths(&report, viewport),
            [
                "docs/40.txt",
                "docs/41.txt",
                "docs/42.txt",
                "docs/43.txt",
                "docs/44.txt"
            ],
        );
        browser.update(&report, &checks, Action::Query("DOCS/44".into()));
        assert!(browser.verification_paths(&report, viewport).is_empty());
        assert_eq!(browser.matches, [Row::MatchingFile(44)]);
        assert_eq!(browser.page, 0);
        let row = browser.matches[0].get(&report).unwrap();
        assert_eq!(row.path, "docs/44.txt");
        assert!(row.can_verify());
    }

    #[test]
    fn verification_filters_cover_both_metadata_categories_and_update_paging() {
        let file = serde_json::from_value(json!({
            "kind": 0o100000, "size": 10, "mtime": 5,
        }))
        .unwrap();
        let mut report = FolderComparison {
            matching_files: (0..(PAGE_SIZE * 2))
                .map(|index| FolderMatchedFile {
                    path: format!("docs/{index:03}.txt"),
                    reference: file,
                    current: file,
                })
                .collect(),
            ..Default::default()
        };
        report.differences = vec![
            FolderDifference {
                path: "docs/-changed.txt".into(),
                change: FolderChange::Metadata,
                reference: Some(file),
                current: Some(file),
            },
            FolderDifference {
                path: "docs/only-here.txt".into(),
                change: FolderChange::CurrentOnly,
                reference: None,
                current: Some(file),
            },
        ];
        let check = |current: &str| CompletedCheck {
            completed_at_unix_seconds: None,
            digests: w11term::sftp::VerifiedFolderFile {
                reference_sha256: "reference".into(),
                current_sha256: current.into(),
            },
        };
        let mut checks = Checks::new();
        let mut browser = Browser::default();
        browser.update(
            &report,
            &checks,
            Action::Filter(Filter::Verification(VerificationFilter::Unchecked)),
        );
        assert_eq!(browser.matches.len(), PAGE_SIZE * 2 + 1);
        assert_eq!(browser.matches[0], Row::Difference(0));
        browser.update(&report, &checks, Action::Next);
        browser.update(&report, &checks, Action::Next);
        assert_eq!(browser.page, 2);
        assert_eq!(browser.page_rows(), &[Row::MatchingFile(PAGE_SIZE * 2 - 1)]);
        let old_viewport = browser.viewport_revision;
        checks.insert("docs/-changed.txt".into(), check("different"));
        checks.insert("docs/000.txt".into(), check("different"));
        checks.insert("docs/001.txt".into(), check("reference"));
        browser.refresh_verification_filter(&report, &checks);
        assert_eq!(browser.page, 1);
        assert_eq!(browser.matches.len(), PAGE_SIZE * 2 - 2);
        assert!(browser.verification_paths(&report, old_viewport).is_empty());

        browser.update(
            &report,
            &checks,
            Action::Filter(Filter::Verification(VerificationFilter::Different)),
        );
        assert_eq!(browser.matches, [Row::Difference(0), Row::MatchingFile(0)]);
        browser.update(&report, &checks, Action::Query("DOCS/000".into()));
        assert_eq!(browser.matches, [Row::MatchingFile(0)]);
        browser.update(
            &report,
            &checks,
            Action::Filter(Filter::Verification(VerificationFilter::Matching)),
        );
        assert!(browser.matches.is_empty());
        browser.update(&report, &checks, Action::Query(String::new()));
        assert_eq!(browser.matches, [Row::MatchingFile(1)]);
    }
}
