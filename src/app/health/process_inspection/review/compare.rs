use super::*;
use std::collections::BTreeSet;
use w11term::ssh::health::process_memory::comparison::{Comparison, Row};

pub(super) const TITLE: &str = "SSH process memory comparison";
const SWAP: &str = "Swap Before and After memory reports";
const CHANGES_ONLY: &str = "Changes only";

pub enum Action {
    Expand(&'static str, bool),
    ChangesOnly(bool),
    Swap,
}

pub struct Pair {
    pub(super) paths: [PathBuf; 2],
    comparison: Comparison,
    expanded: BTreeSet<&'static str>,
    changes_only: bool,
}

impl Pair {
    pub(super) fn open(paths: [PathBuf; 2]) -> anyhow::Result<Self> {
        let comparison = Comparison::open(paths.each_ref().map(PathBuf::as_path))?;
        let expanded = comparison
            .sections
            .first()
            .map(|section| section.title)
            .into_iter()
            .collect();
        Ok(Self {
            paths,
            comparison,
            expanded,
            changes_only: false,
        })
    }

    pub(super) fn sides(&self) -> [Vec<PathBuf>; 2] {
        self.paths.each_ref().map(|path| vec![path.clone()])
    }

    pub(super) fn update(&mut self, action: Action) -> bool {
        match action {
            Action::Expand(section, true) => {
                self.expanded.insert(section);
            }
            Action::Expand(section, false) => {
                self.expanded.remove(section);
            }
            Action::ChangesOnly(value) => self.changes_only = value,
            Action::Swap => {
                self.paths.swap(0, 1);
                self.comparison.swap();
                return true;
            }
        }
        false
    }

    pub(super) fn swap_button(&self, visit: &Arc<()>, ctx: &ViewContext<TerminalApp>) -> View {
        let visit = visit.clone();
        saved::comparison_button(
            SWAP,
            "\u{e8ab}",
            true,
            ctx.callback(move |_| dispatch(super::Action::Compare(visit.clone(), Action::Swap))),
        )
    }

    pub(super) fn view(&self, visit: &Arc<()>, ctx: &ViewContext<TerminalApp>) -> View {
        let change_visit = visit.clone();
        let mut rows: Vec<_> = ["Before", "After"]
            .into_iter()
            .zip(self.paths.iter().zip(&self.comparison.sides))
            .map(|(label, (path, report))| {
                KeyedView::new(
                    label,
                    StackPanel::new().spacing(3.0).keyed_children(
                        std::iter::once(KeyedView::new("side", caption(label)))
                            .chain(metadata(path, report)),
                    ),
                )
            })
            .collect();
        if self.comparison.different_process() {
            rows.push(KeyedView::new(
                "different-process",
                caption("Different recorded SSH endpoints or process identities"),
            ));
        }
        rows.push(KeyedView::new(
            "changes-only",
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
