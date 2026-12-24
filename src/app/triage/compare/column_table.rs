use super::*;
use w11term::triage_comparison::ColumnComparison;

#[derive(Clone)]
pub struct ColumnTarget {
    page: Weak<[usize]>,
    index: usize,
    interval: Option<usize>,
}

impl ColumnTarget {
    fn matches(&self, view: &Comparison, index: usize, interval: Option<usize>) -> bool {
        self.page.ptr_eq(&Arc::downgrade(&view.page.rows))
            && self.index == index
            && self.interval == interval
    }
}

impl Panel {
    pub(in crate::app) fn column_measurements(&self, selection: Selection) -> Option<String> {
        if self.selected_change()? != selection {
            return None;
        }
        let view = self.comparison.as_ref()?;
        let table = view.current_table(selection.index)?;
        if table.interval != selection.interval {
            return None;
        }
        view.measurements(selection.index, table)
    }
}

type JournalPosition = (Weak<[usize]>, usize, Option<usize>);

impl Comparison {
    pub(in crate::app::triage) fn journal_position(&self) -> Option<JournalPosition> {
        if !self.columns_expanded || self.inspection.is_some() {
            return None;
        }
        Some((
            Arc::downgrade(&self.page.rows),
            self.selected?,
            self.selected_interval.filter(|_| self.intervals_expanded),
        ))
    }

    fn current_table(&self, index: usize) -> Option<ColumnComparison<'_>> {
        if !self.columns_expanded || self.inspection.is_some() || self.selected != Some(index) {
            return None;
        }
        self.model.compare_columns(
            index,
            self.selected_interval.filter(|_| self.intervals_expanded),
        )
    }

    // A retired button must not quote replacement rows after navigation,
    // filtering, swapping reports or changing the interval.
    fn target_table(&self, target: &ColumnTarget) -> Option<ColumnComparison<'_>> {
        let table = self.current_table(target.index)?;
        target
            .matches(self, target.index, table.interval)
            .then_some(table)
    }

    fn measurements(&self, index: usize, table: ColumnComparison<'_>) -> Option<String> {
        let table = table.into_measurements()?;
        let change = self.model.changes().get(index)?;
        let mut text = table.copy_text()?.replace("\r\n", "\n");
        text.push_str(
            "\n\nChange is After minus Before. Only paired numeric measurements are included.",
        );
        text.push_str(if table.interval.is_some() {
            " The same interval number can cover different clock times."
        } else {
            " Summary readings may come from different intervals."
        });
        for (side, label) in SIDES.into_iter().enumerate() {
            if let Some(line) = table.lines[side]
                && let Some(note) = reading::explanation(
                    &self.model.reports()[side],
                    change.probe,
                    line,
                    self.model.observation_metric(change, side),
                )
            {
                let _ = write!(text, "\n{label} fields · {note}");
            }
        }
        Some(text)
    }

    pub(in crate::app::triage) fn column_preview(
        &self,
        target: &ColumnTarget,
    ) -> Option<(String, Source)> {
        let text = self.measurements(target.index, self.target_table(target)?)?;
        Source::columns(
            &self.visit,
            self.swapped,
            self.model.scope(),
            target.index,
            target.interval,
            &text,
        )
    }

    pub(in crate::app::triage) fn copy_columns(&mut self, target: ColumnTarget) {
        let Some(text) = self
            .target_table(&target)
            .and_then(|table| table.copy_text())
        else {
            return;
        };
        let status = match w11term::clipboard::write(&text) {
            Ok(()) => "Copied column comparison",
            Err(_) => "Could not copy column comparison. Try again.",
        };
        self.column_feedback = Some((target, status));
    }
}

impl Comparison {
    pub(in crate::app::triage) fn expand_columns(&mut self, visit: &Arc<()>, expanded: bool) {
        if Arc::ptr_eq(&self.visit, visit) {
            self.columns_expanded = expanded;
            if !expanded {
                self.column_feedback = None;
            }
        }
    }

    pub(super) fn column_expander(
        &self,
        app: &TerminalApp,
        index: usize,
        idle: bool,
        width: f64,
        ctx: &ViewContext<TerminalApp>,
    ) -> Option<KeyedView> {
        if !self.model.has_columns(index) {
            return None;
        }
        let visit = self.visit.clone();
        let content = if let Some(table) = self.current_table(index) {
            self.column_table(app, index, table, idle, width, ctx)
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

    fn column_table(
        &self,
        app: &TerminalApp,
        index: usize,
        table: ColumnComparison<'_>,
        idle: bool,
        width: f64,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let change = &self.model.changes()[index];
        let target = ColumnTarget {
            page: Arc::downgrade(&self.page.rows),
            index,
            interval: table.interval,
        };
        let feedback = self.column_feedback.as_ref().and_then(|(copied, status)| {
            copied
                .matches(self, index, table.interval)
                .then_some(*status)
        });
        let review = if !idle || !table.has_measurements() {
            None
        } else if app.can_review_triage_columns() {
            let request = target.clone();
            Some(
                title_tools::button("Review compared columns")
                    .grid_column(1)
                    .on_click(ctx.callback(move |_| {
                        message(Action::ReviewComparisonColumns(request.clone()))
                    }))
                    .content(FontIcon::new().glyph("\u{e8bd}"))
                    .tooltip_with(title_tools::below(
                        "Start an analysis with only these paired numeric measurements and changes",
                    )),
            )
        } else {
            app.triage_column_attachment(ctx)
        };
        table_view(
            &table,
            [0, 1].map(|side| self.model.observation_metric(change, side)),
            width,
            feedback,
            review,
            copy_button(
                idle,
                move || Action::CopyComparisonColumns(target.clone()),
                ctx,
            ),
            app.triage_journal_pair(&table, ctx),
        )
    }
}

pub(in crate::app::triage) fn copy_button(
    idle: bool,
    copy: impl Fn() -> Action + 'static,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    title_tools::button("Copy column comparison")
        .grid_column(2)
        .is_enabled(idle)
        .on_click(ctx.callback(move |_| message(copy())))
        .content(FontIcon::new().glyph("\u{e8c8}"))
        .tooltip_with(title_tools::below(
            "Copy this table and its source line numbers as plain text",
        ))
}

pub(in crate::app::triage) fn table_view(
    table: &ColumnComparison<'_>,
    metrics: [Option<TriageMetric>; 2],
    width: f64,
    feedback: Option<&'static str>,
    review: Option<View>,
    copy: View,
    journals: Option<View>,
) -> View {
    let labels = table.labels();
    let mut rows = Vec::new();
    if table.fields.is_empty() {
        rows.push(detail("source", table.caption()));
    } else {
        rows.push(KeyedView::new(
            "source-and-copy",
            Grid::new()
                .columns([
                    GridLength::STAR,
                    GridLength::Auto,
                    GridLength::Auto,
                    GridLength::Auto,
                ])
                .children((
                    TextBlock::new()
                        .text(table.caption())
                        .text_wrapping(TextWrapping::Wrap)
                        .vertical_alignment(VerticalAlignment::Center),
                    review.unwrap_or_else(View::empty),
                    copy,
                    Border::new()
                        .grid_column(3)
                        .content(journals.unwrap_or_else(View::empty)),
                )),
        ));
        if let Some(status) = feedback {
            rows.push(detail("copy-feedback", status));
        }
    }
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
            reading::inputs(metrics[side], &fields)
        });
        // On narrow panels give the explanation a second line, preserving
        // the horizontal space for the values and the signed difference.
        let wide = width >= 570.0;
        let mut cells = vec![KeyedView::new(
            "heading",
            row(
                ["Field", labels[0], labels[1], "Change"],
                labels,
                wide.then_some("Meaning"),
                wide,
                true,
                false,
            ),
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
                    labels,
                    field.meaning.as_deref(),
                    wide,
                    false,
                    highlighted,
                ),
            ));
        }
        rows.push(KeyedView::new(
            "table",
            StackPanel::new().spacing(1.0).keyed_children(cells),
        ));
        if let Some(units) = table.units() {
            rows.push(detail("units", units));
        }
    }
    // A WinUI expander centers its content at its desired width. Reserve
    // room for the panel insets, scrollbar and expander padding.
    StackPanel::new()
        .min_width((width - 96.0).clamp(0.0, 960.0))
        .spacing(6.0)
        .keyed_children(rows)
}

fn row(
    [name, before, after, delta]: [&str; 4],
    [left, right]: [&str; 2],
    meaning: Option<&str>,
    wide: bool,
    heading: bool,
    highlighted: bool,
) -> View {
    let cell = |column, text: &str| {
        let mut cell = TextBlock::new()
            .grid_column(column)
            .text(text)
            .font_size(13.0)
            .text_wrapping(TextWrapping::Wrap);
        if heading || highlighted {
            cell = cell.font_weight(FontWeight::SEMI_BOLD);
        }
        cell
    };
    // In compact mode the explanation also starts in column zero. Only
    // the field name should announce the pair of values and their delta.
    let mut field = cell(0, name);
    if !heading {
        field = field.automation_name(format!(
            "{name} · {left} {before} · {right} {after} · Change {delta}"
        ));
    }
    let mut columns = vec![GridLength::Star(3.0); 4];
    let mut cells = vec![
        KeyedView::new("field", field),
        KeyedView::new("before", cell(1, before)),
        KeyedView::new("after", cell(2, after)),
        KeyedView::new("change", cell(3, delta)),
    ];
    if wide {
        columns.push(GridLength::Star(6.4));
    }
    if let Some(meaning) = meaning {
        let mut label = cell(if wide { 4 } else { 0 }, meaning);
        if !wide {
            label = label.grid_row(1).grid_column_span(4);
        }
        if !heading {
            label = label.foreground(Color::rgb(186, 204, 220));
        }
        cells.push(KeyedView::new("meaning", label));
    }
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
                .columns(columns)
                .rows([GridLength::Auto, GridLength::Auto])
                .column_spacing(if wide { 8.0 } else { 4.0 })
                .keyed_children(cells),
        )
}
