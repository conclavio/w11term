use super::*;
use w11term::ssh::health::{log_snapshot::comparison::SequenceSide, saved::display};

const TITLE: &str = "First difference in log order";

pub(super) enum Check {
    Loading,
    Ready(Arc<()>, Box<FirstDifference>),
    Failed(String),
}

impl Browser {
    pub(super) fn toggle_order(&mut self, open: bool, ctx: &ComponentContext<TerminalApp>) {
        if !open {
            if matches!(self.order.take(), Some(Check::Loading)) {
                self.pending = None;
            }
            return;
        }
        if self.pending.is_some() || self.order.is_some() {
            return;
        }
        let pending = Pending::new();
        let ticket = pending.ticket.clone();
        let cancel = pending.cancel.clone();
        let visit = self.visit.clone();
        let model = self.model.clone();
        let filter = self.page.selection.filter.clone();
        let swapped = self.page.selection.swapped;
        self.order = Some(Check::Loading);
        self.pending = Some(pending);
        let rejected = message(Action::OrderReady(
            visit.clone(),
            ticket.clone(),
            Err("Log comparison worker unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |_| {
                let result = FirstDifference::from_comparison(&model, &filter, swapped, &cancel)
                    .map(Box::new)
                    .map_err(|error| format!("{error:#}"));
                message(Action::OrderReady(visit, ticket, result))
            },
            rejected,
        );
    }

    pub(super) fn finish_order(
        &mut self,
        ticket: Arc<()>,
        result: Result<Box<FirstDifference>, String>,
    ) {
        if matches!(self.order, Some(Check::Loading))
            && self
                .pending
                .as_ref()
                .is_some_and(|pending| Arc::ptr_eq(&pending.ticket, &ticket))
        {
            self.pending = None;
            self.order = Some(match result {
                Ok(report) => Check::Ready(ticket, report),
                Err(error) => Check::Failed(error),
            });
        }
    }

    pub(super) fn order_line(&self, ticket: &Arc<()>, index: usize) -> Option<usize> {
        let Check::Ready(current, report) = self.order.as_ref()? else {
            return None;
        };
        if !Arc::ptr_eq(ticket, current) || report.equal {
            return None;
        }
        let [before, after] = self.page.selection.sides();
        let side = if index == before {
            &report.before
        } else if index == after {
            &report.after
        } else {
            return None;
        };
        side.entry
            .as_ref()
            .map(|entry| entry.line)
            .or(side.previous_line)
    }

    pub(super) fn order_view(&self, ctx: &ViewContext<TerminalApp>) -> View {
        let visit = self.visit.clone();
        let content: View = match &self.order {
            None => View::empty(),
            Some(Check::Loading) => caption("Comparing messages in file order…").into(),
            Some(Check::Failed(error)) => caption(&safe_text(error)).into(),
            Some(Check::Ready(_, report)) if report.equal => {
                let summary = match report.matched_pairs {
                    0 => "No matching entries in either log".to_owned(),
                    1 => "Same message order · 1 matched pair".to_owned(),
                    pairs => format!("Same message order · {pairs} matched pairs"),
                };
                caption(&summary).into()
            }
            Some(Check::Ready(ticket, report)) => {
                let [before, after] = self.page.selection.sides();
                let row = |name: &str, index, side: &SequenceSide| -> View {
                    let (label, detail) = if let Some(entry) = &side.entry {
                        let text = if entry.message.is_empty() {
                            "(empty message)".to_owned()
                        } else {
                            display(&entry.message)
                        };
                        (
                            format!("Open {name} difference"),
                            format!("{name} line {} · {text}", entry.line),
                        )
                    } else if let Some(line) = side.previous_line {
                        (
                            format!("Open last matching {name} entry"),
                            format!("{name} ended after line {line}"),
                        )
                    } else {
                        return caption(&format!("{name} · No matching entries")).into();
                    };
                    let ticket = ticket.clone();
                    let visit = self.visit.clone();
                    Grid::new()
                        .columns([GridLength::Star(1.0), GridLength::Auto])
                        .column_spacing(4.0)
                        .children((
                            caption(&detail).is_text_selection_enabled(true),
                            title_tools::button(&label)
                                .grid_column(1)
                                .is_enabled(self.pending.is_none())
                                .on_click(ctx.callback(move |_| {
                                    message(Action::InspectSource(
                                        visit.clone(),
                                        EntryTarget::Difference(ticket.clone()),
                                        index,
                                    ))
                                }))
                                .content(
                                    FontIcon::new()
                                        .glyph("\u{e8a5}")
                                        .tooltip_with(title_tools::below(&label)),
                                ),
                        ))
                };
                StackPanel::new().spacing(4.0).children((
                    caption(&format!(
                        "Matched pairs before the difference · {}",
                        report.matched_pairs
                    )),
                    row("Before", before, &report.before),
                    row("After", after, &report.after),
                ))
            }
        };
        Expander::new()
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .automation_name(TITLE)
            .is_expanded(self.order.is_some())
            .on_is_expanded_changed(ctx.callback(move |open| {
                message(Action::Navigate(visit.clone(), Change::OrderExpanded(open)))
            }))
            .slots([
                SlotView::new(ExpanderSlot::Header, caption(TITLE)),
                SlotView::new(ExpanderSlot::Content, content),
            ])
    }
}
