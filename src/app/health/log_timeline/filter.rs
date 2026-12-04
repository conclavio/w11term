use super::*;
use crate::app::command_palette::query::Query;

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
        let pattern = Query::names_and_details(&self.query);
        let matches = (!pattern.is_empty()).then(|| matching_entries(&pattern, report));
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

fn matching_entries(pattern: &Query, report: &Report) -> Arc<[usize]> {
    let names: Vec<_> = report
        .files
        .iter()
        .map(|file| {
            file.path
                .file_name()
                .unwrap_or(file.path.as_os_str())
                .to_string_lossy()
        })
        .collect();
    report
        .timeline
        .iter()
        .enumerate()
        .filter_map(|(index, hit)| {
            let source = &report.files[hit.file_index];
            let fields = [
                (hit.bookmark_label.as_deref().unwrap_or_default(), true),
                (&hit.text, false),
                (names[hit.file_index].as_ref(), true),
                (source.endpoint.as_deref().unwrap_or_default(), false),
                (source.source.as_deref().unwrap_or_default(), true),
            ];
            pattern.rank_text_fields(fields.into_iter()).map(|_| index)
        })
        .collect()
}
