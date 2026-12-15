//! Jumps remember locations, never pages or per-line match indexes.
use super::*;

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Location {
    position: usize,
    focus: Option<usize>,
    destination: Option<usize>,
    query: Query,
    first: usize,
    return_to: Option<usize>,
}

impl Location {
    pub(super) fn read(
        self,
        lines: &Lines,
        timestamps: TimestampFormat,
        cancel: &TransferCancel,
    ) -> anyhow::Result<Page> {
        if self.query.text.is_empty() {
            let mut page = Read::Lines(self.position).run(lines, timestamps, cancel)?;
            page.destination = self.destination;
            return Ok(page);
        }
        let filter = Arc::new(Filtered::search(lines, &self.query, timestamps, cancel)?);
        let read = match self.return_to {
            Some(return_to) => Read::Context {
                filter,
                rank: self.first,
                return_to,
            },
            None => Read::Matches(filter, self.first),
        };
        read.run(lines, timestamps, cancel)
    }
}

impl Reader {
    pub(super) fn location(&self) -> Location {
        Location {
            position: self.position,
            focus: self.focus,
            destination: self.page.destination,
            query: match &self.page.filter {
                Some(filter) => filter.query.clone(),
                None => Query {
                    text: String::new(),
                    regex: self.query.regex,
                    match_case: self.query.match_case,
                },
            },
            first: self.page.first,
            return_to: self.page.context.as_ref().map(|c| c.return_to),
        }
    }

    pub(super) fn begin_restore(&mut self, travel: Travel) -> Option<(Arc<()>, Read)> {
        if self.pending.is_some() {
            return None;
        }
        let target = self.history.target(travel)?;
        Some((self.begin(Some(travel)), Read::Restore(target)))
    }

    pub(super) fn arrive(&mut self, travel: Travel, page: Page) {
        let from = self.location();
        if let Some(target) = self.history.target(travel) {
            self.query = target.query;
            self.position = target.position;
            self.focus = target.focus;
        } else {
            self.query.text.clear();
            self.position = page.first;
            self.focus = page.destination;
        }
        self.jump.clear();
        self.page = page;
        self.history.commit(from, travel, self.location());
    }
}
