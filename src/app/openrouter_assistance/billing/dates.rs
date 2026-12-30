//! Fixed local dates stay fixed through refresh, including across midnight.
use super::*;
use chrono::{Days, Local};

#[derive(Clone, Copy)]
pub(super) enum Bound {
    From,
    Through,
}

pub(super) struct Range {
    from: String,
    through: String,
}

impl Default for Range {
    fn default() -> Self {
        let today = Local::now().date_naive();
        Self {
            from: (today - Days::new(6)).to_string(),
            through: today.to_string(),
        }
    }
}

impl Range {
    pub(super) fn set(&mut self, bound: Bound, text: String) -> bool {
        let field = match bound {
            Bound::From => &mut self.from,
            Bound::Through => &mut self.through,
        };
        if *field == text {
            return false;
        }
        *field = text;
        true
    }

    pub(super) fn reports(
        &self,
        snapshot: &Ledger,
    ) -> Result<(ledger::Report, Option<ledger::Report>), String> {
        let (Some(from), Some(through)) = (
            ledger::parse_local_date(&self.from),
            ledger::parse_local_date(&self.through),
        ) else {
            return Err("Enter both dates as YYYY-MM-DD.".into());
        };
        snapshot
            .report_between(from, through)
            .map_err(|error| error.to_string())
    }

    pub(super) fn fields(
        &self,
        id: TabId,
        ticket: Arc<()>,
        ctx: &ViewContext<TerminalApp>,
        enabled: bool,
    ) -> KeyedView {
        let field = |bound, column, title: &'static str, value: &str| {
            let changes = ticket.clone();
            TextBox::new()
                .grid_column(column)
                .automation_name(title)
                .placeholder_text("YYYY-MM-DD")
                .text(value)
                .is_enabled(enabled)
                .on_text_changed(ctx.callback(move |text| {
                    message(super::super::Action::Billing(
                        id,
                        Action(changes.clone(), Edit::Date(bound, text)),
                    ))
                }))
        };
        let label = |column, text: &'static str| {
            TextBlock::new()
                .grid_column(column)
                .text(text)
                .vertical_alignment(VerticalAlignment::Center)
        };
        KeyedView::new(
            "usage-dates",
            Grid::new()
                .columns([
                    GridLength::Auto,
                    GridLength::STAR,
                    GridLength::Auto,
                    GridLength::STAR,
                ])
                .column_spacing(8.0)
                .children((
                    label(0, "From"),
                    field(Bound::From, 1, "Usage from", &self.from),
                    label(2, "Through"),
                    field(Bound::Through, 3, "Usage through", &self.through),
                )),
        )
    }
}

impl Panel {
    pub(super) fn period_index(&self) -> Option<usize> {
        if self.custom.is_some() {
            Some(Period::ALL.len())
        } else {
            Period::ALL.iter().position(|&p| p == self.period)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_keep_typing_and_refresh_local_and_ignore_retired_editors() {
        let mut panel = Panel::default();
        panel.loaded(Ledger::default(), Some(Setting::default()));
        let index = Some(Period::ALL.len());
        panel.apply(Action(panel.ticket.clone(), Edit::Period(index)));
        let ticket = panel.ticket.clone();
        let day = (Local::now().date_naive() - Days::new(5)).to_string();
        for text in ["2025-02-29", "", "2025-1-01", "2025-01-011"] {
            panel.apply(Action(ticket.clone(), Edit::Date(Bound::From, text.into())));
            assert!(
                panel
                    .custom
                    .as_ref()
                    .unwrap()
                    .reports(&Ledger::default())
                    .is_err()
            );
        }
        for bound in [Bound::From, Bound::Through] {
            panel.apply(Action(ticket.clone(), Edit::Date(bound, day.clone())));
        }
        panel.apply(Action(ticket.clone(), Edit::Compare(true)));
        assert!(panel.comparing);
        panel.loaded(Ledger::default(), Some(Setting::default()));
        panel.apply(Action(ticket, Edit::Date(Bound::From, "stale".into())));
        assert_eq!(panel.period_index(), index);
        let (report, _) = panel
            .custom
            .as_ref()
            .unwrap()
            .reports(&Ledger::default())
            .unwrap();
        assert_eq!(report.daily.len(), 1);
        assert_eq!(report.from.unwrap().to_string(), day);
        let editor = panel.ticket.clone();
        panel.apply(Action(editor.clone(), Edit::Period(Some(0))));
        panel.apply(Action(editor, Edit::Date(Bound::From, day)));
        assert!(panel.custom.is_none());
        assert!(!panel.comparing);
    }
}
