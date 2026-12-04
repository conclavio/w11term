use super::Report;
use crate::search::query::Query;

impl Report {
    /// Return matching entry indices in report order. An empty query has no selection.
    pub fn matching_entries(&self, text: &str) -> Option<Vec<usize>> {
        let pattern = Query::names_and_details(text);
        if pattern.is_empty() {
            return None;
        }
        let names: Vec<_> = self
            .files
            .iter()
            .map(|file| {
                file.path
                    .file_name()
                    .unwrap_or(file.path.as_os_str())
                    .to_string_lossy()
            })
            .collect();
        Some(
            self.timeline
                .iter()
                .enumerate()
                .filter_map(|(index, hit)| {
                    let source = self.files.get(hit.file_index)?;
                    let fields = [
                        (hit.bookmark_label.as_deref().unwrap_or_default(), true),
                        (&hit.text, false),
                        (names[hit.file_index].as_ref(), true),
                        (source.endpoint.as_deref().unwrap_or_default(), false),
                        (source.source.as_deref().unwrap_or_default(), true),
                    ];
                    pattern.rank_text_fields(fields.into_iter()).map(|_| index)
                })
                .collect(),
        )
    }
}
