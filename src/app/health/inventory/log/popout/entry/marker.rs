//! Store coordinates in reader history. Rebuild the entry on the same
//! cancellable worker that restores the parent page, including disk reads.
use super::*;
use anyhow::{Result, ensure};

#[derive(Clone, PartialEq, Eq)]
pub(in super::super) struct Marker {
    line: usize,
    pretty: bool,
    original: usize,
    formatted: usize,
    query: String,
    occurrence: Option<(usize, usize)>,
}

impl Entry {
    pub(in super::super) fn marker(&self) -> Marker {
        let find = &self.content().find;
        Marker {
            line: self.line,
            pretty: self.pretty,
            original: self.original.original.current,
            formatted: self
                .formatted
                .as_ref()
                .map_or(0, |view| view.original.current),
            query: find.query.clone(),
            occurrence: find
                .result
                .as_ref()
                .and_then(|layout| Some((layout.hit.as_ref()?.start, layout.current))),
        }
    }
}

impl Marker {
    pub(in super::super) fn restore(
        self,
        source: &Source,
        page: &Page,
        cancel: &TransferCancel,
    ) -> Result<Box<Entry>> {
        let error = "The original log entry is no longer available";
        let line = self
            .line
            .checked_sub(source.snapshot.first)
            .context(error)?;
        ensure!(page.rows.iter().any(|row| row.line == line), error);
        let mut entry = source.read_entry(line, page.filter.as_deref(), true, cancel)?;
        ensure!(self.original < entry.original.original.parts.len(), error);
        entry.original.original.current = self.original;
        if let Some(view) = &mut entry.formatted {
            ensure!(self.formatted < view.original.parts.len(), error);
            view.original.current = self.formatted;
        } else {
            ensure!(!self.pretty, error);
        }
        entry.pretty = self.pretty;
        let view = entry.content_mut();
        view.find.start(&view.text, self.query);
        if let Some((offset, part)) = self.occurrence {
            ensure!(
                view.find.result.is_some()
                    && view
                        .text
                        .get(offset..)
                        .is_some_and(|s| s.starts_with(&view.find.query)),
                error
            );
            view.find.select(&view.text, offset);
            let layout = view.find.result.as_mut().context(error)?;
            ensure!(part < layout.parts.len(), error);
            layout.current = part;
        }
        Ok(entry)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn visit(reader: &mut Reader, way: Travel, cancel: &TransferCancel) {
        let marker = reader.history.target(way).unwrap().entry;
        let (ticket, read) = reader.begin_restore(way).unwrap();
        let arrival = reader.source.read_location(read, marker, cancel).unwrap();
        reader.arrival(ticket, Ok(arrival));
    }

    #[test]
    fn related_search_restores_original_filter_json_occurrence_and_forward_results() {
        use std::io::Write as _;
        let line = format!(
            r#"event {{"request":"R.[8]","data":"{}","trace":"R.[8]"}}"#,
            "a".repeat(PART * 2)
        );
        let log = format!("unrelated Rz8\n{line}\nfinished R.[8]\nignored r.[8]");
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(log.as_bytes()).unwrap();
        let (_tx, mut rx) = tokio::sync::oneshot::channel();
        for snapshot in [
            Snapshot::new(&log),
            Snapshot::from_file(file, &mut rx).unwrap(),
        ] {
            let mut reader = Reader::new(
                Document::new(snapshot)
                    .popout_source("Trace".into())
                    .unwrap(),
            );
            let cancel = TransferCancel::default();
            let query = Query {
                text: "^event".into(),
                regex: true,
                match_case: false,
                whole_word: false,
            };
            reader.query = query.clone();
            reader.page = Read::Search(query.clone())
                .run(
                    &reader.source.snapshot.lines,
                    reader.source.timestamps,
                    &cancel,
                )
                .unwrap();
            reader.detail = Some(
                reader
                    .source
                    .read_entry(1, reader.page.filter.as_deref(), true, &cancel)
                    .unwrap(),
            );
            reader.update_detail(Edit::Detail(Action::Format(true)));
            reader.update_detail(Edit::Detail(Action::Find("R.[8]".into())));
            reader.update_detail(Edit::Shortcut(keys::Action::Next));
            let entry = reader.detail.as_ref().unwrap();
            let before = entry.marker();
            let search = entry.find_in_log().unwrap();
            assert!(!search.regex && search.match_case);
            let ticket = reader.begin(Some(Travel::Visit));
            let arrival = reader
                .source
                .read_location(Read::Search(search.clone()), None, &cancel)
                .unwrap();
            reader.arrival(ticket, Ok(arrival));
            assert!(reader.detail.is_none());
            assert!(reader.query == search);
            assert_eq!(
                reader
                    .page
                    .rows
                    .iter()
                    .map(|row| row.line)
                    .collect::<Vec<_>>(),
                [1, 2]
            );
            visit(&mut reader, Travel::Back, &cancel);
            assert!(reader.query == query);
            assert!(reader.detail.as_ref().unwrap().marker() == before);
            visit(&mut reader, Travel::Forward, &cancel);
            assert!(reader.query == search);
            assert!(reader.detail.is_none());
        }
    }

    #[test]
    fn a_miss_failed_read_or_cancellation_keeps_the_full_entry() {
        let mut reader = Reader::new(
            Document::new(Snapshot::new("retained"))
                .popout_source("Trace".into())
                .unwrap(),
        );
        let cancel = TransferCancel::default();
        reader.detail = Some(reader.source.read_entry(0, None, true, &cancel).unwrap());
        reader.update_detail(Edit::Detail(Action::Find("missing".into())));
        let request = reader.detail.as_ref().unwrap().find_in_log().unwrap();
        let missing = reader
            .source
            .read_location(Read::Search(request), None, &cancel)
            .unwrap();
        let ticket = reader.begin(Some(Travel::Visit));
        reader.arrival(ticket, Ok(missing));
        assert!(
            reader
                .detail
                .as_ref()
                .unwrap()
                .notice
                .as_deref()
                .unwrap()
                .contains("No matching")
        );
        let ticket = reader.begin(Some(Travel::Visit));
        reader.arrival(ticket, Err("unavailable".into()));
        assert_eq!(
            reader.detail.as_ref().unwrap().notice.as_deref(),
            Some("unavailable")
        );
        let ticket = reader.begin(Some(Travel::Visit));
        reader.update_detail(Edit::Shortcut(keys::Action::Escape));
        reader.arrival(ticket, Ok((reader.page.clone(), None)));
        assert_eq!(
            reader.detail.as_ref().unwrap().content().find.query,
            "missing"
        );
        assert!(reader.ready() && !reader.history.can_back());
    }
}
