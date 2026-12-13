use super::*;
use w11term::ssh::health::{
    log_snapshot::comparison::{SequenceSide, StepChange, StepSpan},
    saved::display,
};

const TITLE: &str = "Log order and step timing";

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

    pub(super) fn order_line(
        &self,
        ticket: &Arc<()>,
        point: OrderPoint,
        index: usize,
    ) -> Option<usize> {
        let Check::Ready(current, report) = self.order.as_ref()? else {
            return None;
        };
        if !Arc::ptr_eq(ticket, current) {
            return None;
        }
        let [before, after] = self.page.selection.sides();
        if index != before && index != after {
            return None;
        }
        match point {
            OrderPoint::Difference => {
                if report.equal {
                    return None;
                }
                let side = if index == before {
                    &report.before
                } else {
                    &report.after
                };
                side.entry
                    .as_ref()
                    .map(|entry| entry.line)
                    .or(side.previous_line)
            }
            OrderPoint::Start(step) | OrderPoint::End(step) => {
                let timing = &report.step_timing;
                let change = [
                    timing.largest_delay.as_ref(),
                    timing.largest_speedup.as_ref(),
                ]
                .into_iter()
                .flatten()
                .find(|change| change.step == step)?;
                let side = if index == before {
                    &change.before
                } else {
                    &change.after
                };
                Some(if matches!(point, OrderPoint::Start(_)) {
                    side.from_line
                } else {
                    side.to_line
                })
            }
        }
    }

    fn step_view(
        &self,
        ticket: &Arc<()>,
        change: &StepChange,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let [before, after] = self.page.selection.sides();
        let step = change.step;
        let row = |name: &str, index: usize, span: &StepSpan| {
            let link = |point, edge: &str, line| {
                let ticket = ticket.clone();
                let visit = self.visit.clone();
                HyperlinkButton::new()
                    .automation_name(format!("Open {name} {edge} of step {step} at line {line}"))
                    .is_enabled(self.pending.is_none())
                    .on_click(ctx.callback(move |_| {
                        message(Action::InspectSource(
                            visit.clone(),
                            EntryTarget::Order(ticket.clone(), point),
                            index,
                        ))
                    }))
                    .content(format!("L{line}").as_str())
            };
            Grid::new()
                .columns([GridLength::Star(1.0), GridLength::Auto])
                .children((
                    caption(&format!("{name} · {} ms", span.elapsed_ms))
                        .vertical_alignment(VerticalAlignment::Center),
                    StackPanel::new()
                        .grid_column(1)
                        .orientation(Orientation::Horizontal)
                        .children((
                            link(OrderPoint::Start(step), "start", span.from_line),
                            caption("→").vertical_alignment(VerticalAlignment::Center),
                            link(OrderPoint::End(step), "end", span.to_line),
                        )),
                ))
        };
        let label = if change.delta_ms > 0 {
            "Largest delay"
        } else {
            "Largest speedup"
        };
        let delta = signed_delta(
            change.before.elapsed_ms as u64,
            change.after.elapsed_ms as u64,
            |ms| format!("{ms} ms"),
        );
        StackPanel::new().spacing(2.0).children((
            TextBlock::new()
                .text(format!("{label} · {delta} · Step {step}"))
                .text_wrapping(TextWrapping::Wrap),
            caption(&format!(
                "{} → {}",
                message_label(&change.from_message),
                message_label(&change.to_message)
            ))
            .is_text_selection_enabled(true),
            row("Before", before, &change.before),
            row("After", after, &change.after),
        ))
    }

    fn timing_view(
        &self,
        ticket: &Arc<()>,
        report: &FirstDifference,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        if report.matched_pairs < 2 {
            return View::empty();
        }
        let timing = &report.step_timing;
        let mut coverage = format!(
            "Timed steps · {} of {}",
            timing.comparable_steps,
            report.matched_pairs - 1
        );
        if timing.missing_timestamps != 0 {
            coverage.push_str(&format!(" · Missing time in {}", timing.missing_timestamps));
        }
        if timing.reversed_timestamps != 0 {
            coverage.push_str(&format!(
                " · Clock moved back in {}",
                timing.reversed_timestamps
            ));
        }
        if timing.comparable_steps > 0
            && timing.largest_delay.is_none()
            && timing.largest_speedup.is_none()
        {
            coverage.push_str(" · No change in whole milliseconds");
        }
        let change = |item: &Option<StepChange>| {
            item.as_ref()
                .map_or_else(View::empty, |item| self.step_view(ticket, item, ctx))
        };
        StackPanel::new().spacing(4.0).children((
            caption(&coverage),
            change(&timing.largest_delay),
            change(&timing.largest_speedup),
        ))
    }

    pub(super) fn order_view(&self, ctx: &ViewContext<TerminalApp>) -> View {
        let visit = self.visit.clone();
        let content: View = match &self.order {
            None => View::empty(),
            Some(Check::Loading) => caption("Comparing messages in file order…").into(),
            Some(Check::Failed(error)) => caption(&safe_text(error)).into(),
            Some(Check::Ready(ticket, report)) if report.equal => {
                let summary = match report.matched_pairs {
                    0 => "No matching entries in either log".to_owned(),
                    1 => "Same message order · 1 matched pair".to_owned(),
                    pairs => format!("Same message order · {pairs} matched pairs"),
                };
                StackPanel::new()
                    .spacing(4.0)
                    .children((caption(&summary), self.timing_view(ticket, report, ctx)))
            }
            Some(Check::Ready(ticket, report)) => {
                let [before, after] = self.page.selection.sides();
                let row = |name: &str, index, side: &SequenceSide| -> View {
                    let (label, detail) = if let Some(entry) = &side.entry {
                        let text = message_label(&entry.message);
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
                                        EntryTarget::Order(ticket.clone(), OrderPoint::Difference),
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
                    self.timing_view(ticket, report, ctx),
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

fn message_label(message: &str) -> String {
    if message.is_empty() {
        "(empty message)".to_owned()
    } else {
        display(message)
    }
}
