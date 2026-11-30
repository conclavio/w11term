use super::{Change, Comparison, Kind};
use serde::{Deserialize, Serialize};

#[derive(Clone, Default, Deserialize, Serialize)]
pub struct Filter {
    pub query: String,
    pub changes_only: bool,
}

impl Filter {
    pub(super) fn is_active(&self) -> bool {
        self.changes_only || !self.query.trim().is_empty()
    }
}

impl Comparison {
    pub fn matching_rows(&self, filter: &Filter) -> Vec<usize> {
        let query = filter.query.to_lowercase();
        let words: Vec<_> = query.split_whitespace().collect();
        self.changes
            .iter()
            .enumerate()
            .filter_map(|(index, change)| {
                if filter.changes_only && !is_change(change) {
                    return None;
                }
                if words.is_empty() {
                    return Some(index);
                }
                let probe = &self.reports[0].target.probes[change.probe].id;
                let text = format!(
                    "{} {probe} {} {} {}",
                    self.title(change),
                    self.value(change, 0),
                    self.value(change, 1),
                    change
                        .delta
                        .map_or_else(String::new, |delta| delta.to_string())
                )
                .to_lowercase();
                words
                    .iter()
                    .all(|word| text.contains(word))
                    .then_some(index)
            })
            .collect()
    }

    pub fn empty_result_message(&self) -> &'static str {
        if self.changes.is_empty() {
            self.scope.empty_message()
        } else {
            "No matching triage comparisons."
        }
    }
}

fn is_change(change: &Change) -> bool {
    change.delta.is_some()
        || match &change.kind {
            Kind::Check | Kind::Finding(_) => true,
            Kind::Named(reading) => reading.line(0).is_some() != reading.line(1).is_some(),
            Kind::Process(reading) => reading.peaks[0].is_some() != reading.peaks[1].is_some(),
        }
}
