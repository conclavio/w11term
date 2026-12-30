//! Move a paused SFTP preview into a local reader with no live SSH ownership.
use super::*;
use crate::app::file_drawer::log_document::ReaderCapture;

#[cfg(test)]
mod tests;

impl ReaderCapture {
    fn reader_input(self, endpoint: String) -> Option<Input> {
        let index = disk::Snapshot::from_sftp(&self.index, self.stats, &self.page, self.focus);
        let mut document = Document::new(Snapshot {
            lines: Lines::Indexed(Arc::new(index)),
            first: 0,
            shortened: self.page.selection_clipped,
            from_follow: false,
        });
        document.timestamps = self.timestamps;
        document.selected_line = self.focus;
        let title = format!(
            "SFTP · {endpoint} · {}",
            w11term::diagnostic_text::safe_text(&self.path)
        );
        Some(Input {
            opening: document.popout_source(title)?,
            feed: None,
            sftp_query: self.query,
        })
    }

    pub(in crate::app) fn open_reader(
        self,
        endpoint: String,
        ctx: &ComponentContext<TerminalApp>,
    ) -> bool {
        self.reader_input(endpoint)
            .is_some_and(|input| ctx.open_window(View::component::<Reader>(input)))
    }
}

impl Reader {
    pub(super) fn resume_sftp_search(
        &mut self,
        query: Query,
        line: usize,
        ctx: &ComponentContext<Self>,
    ) {
        let source = self.source.clone();
        let first = self.position;
        self.query = query;
        let query = self.query.clone();
        let ticket = self.prepare();
        let Some(job) = &self.pending else { return };
        let cancel = job.cancel.clone();
        let rejected = Edit::SftpSearch(ticket.clone(), Err("Search worker unavailable.".into()));
        ctx.spawn_background_with_rejection(
            move |_| {
                let page = source
                    .sftp_match(query, line, first, &cancel)
                    .map_err(|error| format!("{error:#}"));
                Edit::SftpSearch(ticket, page)
            },
            rejected,
        );
    }
}

impl Source {
    fn sftp_match(
        &self,
        query: Query,
        line: usize,
        first: usize,
        cancel: &TransferCancel,
    ) -> anyhow::Result<Page> {
        // A normal SFTP Find can stop at its first hit. The detached reader
        // needs the full match count. Build it on the worker from local bytes.
        let index = self.snapshot.index().context("Missing SFTP log index")?;
        let hits = index.find(&query, self.timestamps, cancel)?;
        let rank = hits
            .rank_of(line)
            .context("This entry no longer matches the filter.")?;
        let filter = Arc::new(Filtered::new(
            query,
            SearchHits::Indexed(Arc::new(hits)),
            self.timestamps,
        ));
        Read::Context {
            filter,
            rank,
            return_to: rank / PAGE * PAGE,
            leading: line.saturating_sub(first),
        }
        .run(&self.snapshot.lines, self.timestamps, cancel)
    }
}
