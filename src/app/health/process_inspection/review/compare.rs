use super::*;
use std::{borrow::Cow, collections::BTreeSet};
use w11term::ssh::health::process_memory::comparison::{Archive, Comparison, Row};

pub(super) const TITLE: &str = "SSH process memory comparison";
const SWAP: &str = "Swap Before and After memory reports";
const SAVE: &str = "Save reopenable process memory comparison…";
const CHANGES_ONLY: &str = "Changes only";

pub enum Action {
    Expand(&'static str, bool),
    ChangesOnly(bool),
    Swap,
}

pub(super) enum Source {
    Files([PathBuf; 2]),
    Archive(PathBuf),
    Samples(Box<recording_baseline::Recording>),
}

pub struct Pair {
    pub(super) source: Source,
    comparison: Comparison,
    expanded: BTreeSet<&'static str>,
    changes_only: bool,
    revision: Arc<()>,
}

impl Pair {
    pub(super) fn open(paths: [PathBuf; 2]) -> anyhow::Result<Self> {
        let comparison = Comparison::open(paths.each_ref().map(PathBuf::as_path))?;
        Ok(Self::new(Source::Files(paths), comparison))
    }

    pub(super) fn open_archive(path: PathBuf) -> anyhow::Result<Self> {
        let comparison = Comparison::open_archive(&path)?;
        Ok(Self::new(Source::Archive(path), comparison))
    }

    pub(super) fn samples(
        visit: &Arc<()>,
        review: &history::Review,
        positions: [usize; 2],
    ) -> Option<Self> {
        let comparison = Comparison::from_recording(&review.history, positions)?;
        let source = Source::Samples(Box::new(recording_baseline::Recording {
            visit: visit.clone(),
            review: review.clone(),
        }));
        Some(Self::new(source, comparison))
    }

    fn new(source: Source, comparison: Comparison) -> Self {
        let expanded = comparison
            .sections
            .first()
            .map(|section| section.title)
            .into_iter()
            .collect();
        Self {
            source,
            comparison,
            expanded,
            changes_only: false,
            revision: Arc::new(()),
        }
    }

    pub(super) fn sides(&self) -> Option<[Vec<PathBuf>; 2]> {
        match &self.source {
            Source::Files(paths) => Some(paths.each_ref().map(|path| vec![path.clone()])),
            Source::Archive(_) | Source::Samples(_) => None,
        }
    }

    pub(super) fn archive(&self) -> &Archive {
        self.comparison.archive()
    }

    pub(super) fn analysis(&self, revision: &Arc<()>) -> Option<String> {
        Arc::ptr_eq(&self.revision, revision).then(|| self.comparison.analysis(self.changes_only))
    }

    pub(super) fn update(&mut self, action: Action) -> bool {
        match action {
            Action::Expand(section, true) => {
                self.expanded.insert(section);
            }
            Action::Expand(section, false) => {
                self.expanded.remove(section);
            }
            Action::ChangesOnly(value) => {
                if value != self.changes_only {
                    self.revision = Arc::new(());
                    self.changes_only = value;
                }
            }
            Action::Swap => {
                if let Source::Files(paths) = &mut self.source {
                    paths.swap(0, 1);
                }
                self.comparison.swap();
                self.revision = Arc::new(());
                return true;
            }
        }
        false
    }

    pub(super) fn actions(
        &self,
        visit: &Arc<()>,
        export_idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let swap_visit = visit.clone();
        let save_visit = visit.clone();
        StackPanel::new()
            .orientation(Orientation::Horizontal)
            .children((
                saved::comparison_button(
                    SWAP,
                    "\u{e8ab}",
                    true,
                    ctx.callback(move |_| {
                        dispatch(super::Action::Compare(swap_visit.clone(), Action::Swap))
                    }),
                ),
                saved::comparison_button(
                    SAVE,
                    "\u{e74e}",
                    export_idle,
                    ctx.callback(move |_| {
                        dispatch(super::Action::SaveComparison(
                            save_visit.clone(),
                            ComparisonExport::Archive,
                        ))
                    }),
                ),
            ))
    }

    pub(super) fn view(
        &self,
        visit: &Arc<()>,
        export_idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let change_visit = visit.clone();
        let sources = match &self.source {
            Source::Files(paths) => paths.each_ref().map(|path| path.to_string_lossy()),
            Source::Archive(_) | Source::Samples(_) => self.comparison.names().map(Cow::Borrowed),
        };
        let mut rows: Vec<_> = ["Before", "After"]
            .into_iter()
            .zip(sources.into_iter().zip(self.comparison.sides()))
            .map(|(label, (source, report))| {
                KeyedView::new(
                    label,
                    StackPanel::new().spacing(3.0).keyed_children(
                        std::iter::once(KeyedView::new("side", caption(label)))
                            .chain(metadata(&source, report)),
                    ),
                )
            })
            .collect();
        if let Source::Archive(path) = &self.source {
            rows.insert(
                0,
                KeyedView::new(
                    "archive",
                    caption(&diagnostics::safe_text(&path.to_string_lossy())),
                ),
            );
        }
        if self.comparison.different_process() {
            rows.push(KeyedView::new(
                "different-process",
                caption("Different recorded SSH endpoints or process identities"),
            ));
        }
        let target = visit.clone();
        let revision = self.revision.clone();
        let review = saved::comparison_button(
            "Review memory comparison with OpenRouter…",
            "\u{e8f2}",
            export_idle,
            ctx.callback(move |_| {
                dispatch(super::Action::ReviewComparison(
                    target.clone(),
                    revision.clone(),
                ))
            }),
        );
        rows.push(KeyedView::new(
            "changes-only",
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto])
                .children((
                    CheckBox::new()
                        .automation_name(CHANGES_ONLY)
                        .is_checked(self.changes_only)
                        .on_is_checked_changed(ctx.callback(move |checked| {
                            dispatch(super::Action::Compare(
                                change_visit.clone(),
                                Action::ChangesOnly(checked),
                            ))
                        }))
                        .content(CHANGES_ONLY),
                    Border::new().grid_column(1).content(review),
                )),
        ));
        let first_section = rows.len();
        for section in &self.comparison.sections {
            let changed = section.rows.iter().filter(|row| row.changed).count();
            if self.changes_only && changed == 0 {
                continue;
            }
            let title = section.title;
            let expanded = self.expanded.contains(title);
            let content = if expanded {
                let visible = section
                    .rows
                    .iter()
                    .enumerate()
                    .filter(|(_, row)| !self.changes_only || row.changed)
                    .map(|(index, row)| KeyedView::new(index.to_string(), readings(row)));
                StackPanel::new().keyed_children(visible)
            } else {
                View::empty()
            };
            let visit = visit.clone();
            rows.push(KeyedView::new(
                title,
                Expander::new()
                    .automation_name(title)
                    .horizontal_alignment(HorizontalAlignment::Stretch)
                    .is_expanded(expanded)
                    .on_is_expanded_changed(ctx.callback(move |open| {
                        dispatch(super::Action::Compare(
                            visit.clone(),
                            Action::Expand(title, open),
                        ))
                    }))
                    .slots([
                        SlotView::new(
                            ExpanderSlot::Header,
                            detail(title, &format!("{changed} changed")),
                        ),
                        SlotView::new(ExpanderSlot::Content, content),
                    ]),
            ));
        }
        if rows.len() == first_section {
            let message = if self.comparison.sections.is_empty() {
                "No process memory counters available"
            } else {
                "No differences in the readings"
            };
            rows.push(KeyedView::new("empty", caption(message)));
        }
        StackPanel::new().spacing(7.0).keyed_children(rows)
    }
}

fn readings(row: &Row) -> View {
    let [before, after] = row.display_values();
    let mut summary = format!("Before {before} · After {after}");
    if let Some(delta) = row.display_delta() {
        summary.push_str(&format!(" · Change {delta}"));
    }
    detail(&row.label, &summary)
}
