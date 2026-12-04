use super::*;
use w11term::sftp::deployment_settings_bundle::BaselinePathChange;

const MAX_QUERY_CHARS: usize = 4096;
const KINDS: [Kind; 8] = [
    Kind::All,
    Kind::Entry(FolderChange::CurrentOnly),
    Kind::Entry(FolderChange::ReferenceOnly),
    Kind::Entry(FolderChange::Type),
    Kind::Entry(FolderChange::Metadata),
    Kind::Entry(FolderChange::Unknown),
    Kind::Sha256Changed,
    Kind::Sha256Coverage,
];

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    All,
    Entry(FolderChange),
    Sha256Changed,
    Sha256Coverage,
}

impl Kind {
    fn label(self) -> &'static str {
        match self {
            Self::All => "All changes",
            Self::Entry(FolderChange::CurrentOnly) => "Added paths",
            Self::Entry(FolderChange::ReferenceOnly) => "Removed paths",
            Self::Entry(FolderChange::Type) => "Type changed",
            Self::Entry(FolderChange::Metadata) => "Metadata changed",
            Self::Entry(FolderChange::Unknown) => "Needs inspection",
            Self::Sha256Changed => "SHA-256 changed",
            Self::Sha256Coverage => "SHA-256 coverage",
        }
    }

    fn includes(self, row: &BaselinePathChange) -> bool {
        match self {
            Self::All => true,
            Self::Entry(change) => row.entry_change == Some(change),
            Self::Sha256Changed => row
                .sha256_change
                .as_ref()
                .is_some_and(|change| change.before.is_some() && change.after.is_some()),
            Self::Sha256Coverage => row
                .sha256_change
                .as_ref()
                .is_some_and(|change| change.before.is_none() || change.after.is_none()),
        }
    }
}

pub enum Action {
    Query(String),
    Kind(Kind),
    Inspect(usize),
    Back,
}

#[derive(Default)]
pub(in crate::app::diagnostics) struct Browser {
    pub(super) details: Details,
    query: String,
    kind: Kind,
    matches: Option<Vec<usize>>,
    inspected: Option<usize>,
}

impl Browser {
    pub(super) fn update(&mut self, changes: &BaselineChanges, action: Action) {
        match action {
            Action::Inspect(index) if index < changes.paths.len() => {
                self.inspected = Some(index);
                return;
            }
            Action::Back => {
                self.inspected = None;
                return;
            }
            Action::Query(query) if self.inspected.is_none() && query != self.query => {
                self.query = query;
            }
            Action::Kind(kind) if self.inspected.is_none() && kind != self.kind => self.kind = kind,
            _ => return,
        }
        self.details.page = 0;
        self.matches = self.filter(&changes.paths);
    }

    fn filter(&self, paths: &[BaselinePathChange]) -> Option<Vec<usize>> {
        if self.query.is_empty() && self.kind == Kind::All {
            return None;
        }
        // Baselines bound the relative path to 4096 UTF-8 bytes.
        if self.query.chars().nth(MAX_QUERY_CHARS).is_some() {
            return Some(Vec::new());
        }
        let pattern = if self.query.is_empty() {
            None
        } else {
            let Ok(pattern) = regex::RegexBuilder::new(&regex::escape(&self.query))
                .case_insensitive(true)
                .build()
            else {
                return Some(Vec::new());
            };
            Some(pattern)
        };
        Some(
            paths
                .iter()
                .enumerate()
                .filter_map(|(index, row)| {
                    (self.kind.includes(row)
                        && pattern
                            .as_ref()
                            .is_none_or(|pattern| pattern.is_match(&row.path)))
                    .then_some(index)
                })
                .collect(),
        )
    }

    pub(super) fn match_count(&self, total: usize) -> usize {
        self.matches.as_ref().map_or(total, Vec::len)
    }

    pub(super) fn inspected<'a>(
        &self,
        paths: &'a [BaselinePathChange],
    ) -> Option<&'a BaselinePathChange> {
        self.inspected.and_then(|index| paths.get(index))
    }

    pub(super) fn page_rows<'a>(
        &'a self,
        paths: &'a [BaselinePathChange],
        start: usize,
        limit: usize,
    ) -> impl Iterator<Item = (usize, &'a BaselinePathChange)> {
        let end = (start + limit).min(self.match_count(paths.len()));
        (start..end).map(move |index| {
            let index = self.matches.as_ref().map_or(index, |rows| rows[index]);
            (index, &paths[index])
        })
    }

    pub(super) fn filters(&self, total: usize, ctx: &ViewContext<TerminalApp>) -> View {
        let matched = self.match_count(total);
        StackPanel::new().spacing(4.0).children((
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto])
                .column_spacing(6.0)
                .children((
                    TextBox::new()
                        .min_width(0.0)
                        .automation_name("Filter baseline paths")
                        .placeholder_text("Filter paths")
                        .text(&self.query)
                        .on_text_changed(ctx.callback(|query| {
                            message(super::Action::BrowseBaseline(Action::Query(query)))
                        })),
                    ComboBox::new()
                        .grid_column(1)
                        .automation_name("Baseline change filter")
                        .items_source(KINDS.map(Kind::label).to_vec())
                        .selected_index(KINDS.iter().position(|&kind| kind == self.kind))
                        .on_selection_changed(ctx.callback(|index: Option<usize>| {
                            index
                                .and_then(|index| KINDS.get(index))
                                .map_or(Message::ControlIdle, |&kind| {
                                    message(super::Action::BrowseBaseline(Action::Kind(kind)))
                                })
                        })),
                )),
            text(format!("{matched} of {total} path changes")),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use w11term::sftp::deployment_settings_bundle::BaselineSha256Change;

    #[test]
    fn filters_the_complete_inventory_and_resets_paging_on_filter_changes() {
        let row = |path, entry_change, sha256_change| BaselinePathChange {
            path,
            entry_change,
            before: None,
            after: None,
            before_sha256: None,
            after_sha256: None,
            sha256_change,
        };
        let mut paths = (0..PATHS_PER_PAGE)
            .map(|index| {
                row(
                    format!("asset-{index:02}"),
                    Some(FolderChange::CurrentOnly),
                    None,
                )
            })
            .collect::<Vec<_>>();
        paths.extend([
            row(
                "release/État[v2].txt".into(),
                None,
                Some(BaselineSha256Change {
                    before: Some("1".repeat(64)),
                    after: Some("2".repeat(64)),
                }),
            ),
            row(
                "release/État[v3].txt".into(),
                None,
                Some(BaselineSha256Change {
                    before: None,
                    after: Some("3".repeat(64)),
                }),
            ),
        ]);
        let changes = BaselineChanges {
            before_entries: 2,
            after_entries: paths.len(),
            before_hashed_files: 1,
            after_hashed_files: 2,
            counts: Default::default(),
            paths,
        };
        let mut browser = Browser::default();
        browser.details.page = 1;
        browser.update(&changes, Action::Query("état[V2]".into()));
        assert_eq!(browser.details.page, 0);
        assert_eq!(browser.match_count(changes.paths.len()), 1);
        assert_eq!(
            browser
                .page_rows(&changes.paths, 0, PATHS_PER_PAGE)
                .next()
                .unwrap()
                .1
                .path,
            "release/État[v2].txt"
        );
        browser.update(&changes, Action::Kind(Kind::Sha256Coverage));
        assert_eq!(browser.match_count(changes.paths.len()), 0);
        assert_eq!(
            browser.page_rows(&changes.paths, 0, PATHS_PER_PAGE).count(),
            0
        );
        browser.update(&changes, Action::Query("release/".into()));
        assert_eq!(
            browser
                .page_rows(&changes.paths, 0, PATHS_PER_PAGE)
                .next()
                .unwrap()
                .1
                .path,
            "release/État[v3].txt"
        );
        browser.update(&changes, Action::Kind(Kind::Sha256Changed));
        assert_eq!(
            browser
                .page_rows(&changes.paths, 0, PATHS_PER_PAGE)
                .next()
                .unwrap()
                .1
                .path,
            "release/État[v2].txt"
        );
        let (index, _) = browser
            .page_rows(&changes.paths, 0, PATHS_PER_PAGE)
            .next()
            .unwrap();
        browser.update(&changes, Action::Inspect(index));
        assert_eq!(
            browser.inspected(&changes.paths).unwrap().path,
            "release/État[v2].txt"
        );
        browser.update(&changes, Action::Back);
        assert!(browser.inspected(&changes.paths).is_none());
        assert_eq!(
            browser
                .page_rows(&changes.paths, 0, PATHS_PER_PAGE)
                .next()
                .unwrap()
                .0,
            index
        );
        browser.update(&changes, Action::Query("x".repeat(MAX_QUERY_CHARS + 1)));
        assert_eq!(browser.match_count(changes.paths.len()), 0);
    }
}
