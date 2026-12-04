use super::*;

#[derive(Clone, Default)]
pub(super) struct Filter {
    query: String,
    matches: Option<Arc<[usize]>>,
}

impl Filter {
    pub(super) fn set_query(&mut self, query: String) -> bool {
        if self.query == query {
            return false;
        }
        self.query = query;
        true
    }

    pub(super) fn matches(&self) -> Option<&[usize]> {
        self.matches.as_deref()
    }

    pub(super) fn export_selection(&self) -> Option<(&str, &Arc<[usize]>)> {
        let matches = self
            .matches
            .as_ref()
            .filter(|entries| !entries.is_empty())?;
        Some((&self.query, matches))
    }

    pub(super) fn refresh(&mut self, report: &Report) -> bool {
        let matches = report.matching_entries(&self.query).map(Arc::from);
        if self.matches == matches {
            return false;
        }
        self.matches = matches;
        true
    }

    pub(super) fn view(&self, visit: &Arc<()>, ctx: &ViewContext<TerminalApp>) -> View {
        let visit = visit.clone();
        TextBox::new()
            .automation_name("Filter timeline entries")
            .automation_id(crate::input::HEALTH_INVENTORY_FILTER_TAG)
            .placeholder_text("Filter by label, message, or source")
            .text(&self.query)
            .on_text_changed(
                ctx.callback(move |query| message(Action::Filter(visit.clone(), query))),
            )
            .into()
    }
}
