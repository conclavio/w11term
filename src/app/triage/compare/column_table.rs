use super::*;
use w11term::triage_comparison::ColumnComparison;

impl Comparison {
    pub(in crate::app::triage) fn expand_columns(&mut self, visit: &Arc<()>, expanded: bool) {
        if Arc::ptr_eq(&self.visit, visit) {
            self.columns_expanded = expanded;
        }
    }

    pub(super) fn column_expander(
        &self,
        index: usize,
        ctx: &ViewContext<TerminalApp>,
    ) -> Option<KeyedView> {
        if !self.model.has_columns(index) {
            return None;
        }
        let visit = self.visit.clone();
        let content = if self.columns_expanded
            && let Some(table) = self.model.compare_columns(
                index,
                self.selected_interval.filter(|_| self.intervals_expanded),
            ) {
            self.column_table(index, table)
        } else {
            View::empty()
        };
        Some(KeyedView::new(
            "compare-columns",
            Expander::new()
                .automation_name("Compare columns")
                .horizontal_alignment(HorizontalAlignment::Stretch)
                .is_expanded(self.columns_expanded)
                .on_is_expanded_changed(ctx.callback(move |expanded| {
                    message(Action::ComparisonColumnsExpanded(visit.clone(), expanded))
                }))
                .slots([
                    SlotView::new(
                        ExpanderSlot::Header,
                        TextBlock::new().text("Compare columns"),
                    ),
                    SlotView::new(ExpanderSlot::Content, content),
                ]),
        ))
    }

    fn column_table(&self, index: usize, table: ColumnComparison<'_>) -> View {
        let change = &self.model.changes()[index];
        let id = &self.model.reports()[0].target.probes[change.probe].id;
        let source = table
            .interval
            .map_or_else(|| "Summary rows".into(), |n| format!("Interval {n}"));
        let [a, b] = table
            .lines
            .map(|n| n.map_or_else(|| "missing".into(), |n| format!("line {n}")));
        let mut rows = vec![detail(
            "source",
            format!("{source} · {id} · Before {a} · After {b}"),
        )];
        if let Some(issue) = table.issue {
            rows.push(detail("issue", format!("{issue} · Changes unavailable")));
        }
        if !table.fields.is_empty() {
            let inputs = [0, 1].map(|side| {
                let fields = table
                    .fields
                    .iter()
                    .filter_map(|f| Some((f.name, f.values[side]?)))
                    .collect::<Vec<_>>();
                reading::inputs(self.model.observation_metric(change, side), &fields)
            });
            let mut cells = vec![KeyedView::new(
                "heading",
                row(["Field", "Before", "After", "Change"], true, false),
            )];
            for (i, field) in table.fields.iter().enumerate() {
                let highlighted = inputs.iter().any(|names| names.contains(&field.name));
                let name = display_output(field.name);
                let [before, after] = field
                    .values
                    .map(|value| display_output(value.unwrap_or("—")));
                cells.push(KeyedView::new(
                    format!("column-{i}"),
                    row(
                        [
                            &name,
                            &before,
                            &after,
                            field.delta.as_deref().unwrap_or("—"),
                        ],
                        false,
                        highlighted,
                    ),
                ));
            }
            rows.push(KeyedView::new(
                "table",
                StackPanel::new().spacing(1.0).keyed_children(cells),
            ));
            if table
                .fields
                .iter()
                .any(|f| f.delta.as_deref().is_some_and(|s| s.ends_with(" pp")))
            {
                rows.push(detail("units", "pp = percentage points"));
            }
        }
        StackPanel::new().spacing(6.0).keyed_children(rows)
    }
}

fn row([name, before, after, delta]: [&str; 4], heading: bool, highlighted: bool) -> View {
    let cell = |column, text: &str| {
        let mut cell = TextBlock::new()
            .grid_column(column)
            .text(text)
            .font_size(13.0)
            .text_wrapping(TextWrapping::Wrap);
        if heading || highlighted {
            cell = cell.font_weight(FontWeight::SEMI_BOLD);
        }
        if column == 0 && !heading {
            cell = cell.automation_name(format!(
                "{name} · Before {before} · After {after} · Change {delta}"
            ));
        }
        cell
    };
    Border::new()
        .background(if heading {
            Color::rgb(42, 47, 54)
        } else if highlighted {
            Color::rgb(36, 66, 89)
        } else {
            Color::rgb(35, 37, 41)
        })
        .padding(Thickness::xy(8.0, 4.0))
        .content(
            Grid::new()
                .columns([
                    GridLength::Star(4.0),
                    GridLength::Star(3.0),
                    GridLength::Star(3.0),
                    GridLength::Star(3.0),
                ])
                .column_spacing(8.0)
                .children((
                    cell(0, name),
                    cell(1, before),
                    cell(2, after),
                    cell(3, delta),
                )),
        )
}
