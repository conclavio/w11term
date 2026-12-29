//! Jumps remember locations, never pages or per-line match indexes.
use super::*;

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Location {
    pub(super) entry: Option<entry::Marker>,
    position: usize,
    focus: Option<usize>,
    destination: Option<usize>,
    query: Query,
    first: usize,
    context: Option<MatchContext>,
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
        self.filtered(filter).run(lines, timestamps, cancel)
    }

    fn filtered(&self, filter: Arc<Filtered>) -> Read {
        match self.context {
            Some(context) => Read::Context {
                filter,
                rank: self.first,
                return_to: context.return_to,
                leading: context.leading,
            },
            None => Read::Matches(filter, self.first),
        }
    }
}

impl Reader {
    pub(super) fn location(&self) -> Location {
        Location {
            entry: self.detail.as_ref().map(|entry| entry.marker()),
            position: self.position,
            focus: self.focus,
            destination: self.page.destination,
            query: match &self.page.filter {
                Some(filter) => filter.query.clone(),
                None => Query {
                    text: String::new(),
                    regex: self.query.regex,
                    match_case: self.query.match_case,
                    whole_word: self.query.whole_word,
                },
            },
            first: self.page.first,
            context: self.page.context,
        }
    }

    pub(super) fn begin_restore(&mut self, travel: Travel) -> Option<(Arc<()>, Read)> {
        if self.pending.is_some() {
            return None;
        }
        let target = self.history.target(travel)?;
        // A match jump stays in the same immutable snapshot. Reuse the
        // active index when possible without pinning indexes in history.
        let read = match &self.page.filter {
            Some(filter) if filter.query == target.query => target.filtered(filter.clone()),
            _ => Read::Restore(target),
        };
        Some((self.begin(Some(travel)), read))
    }

    pub(super) fn arrive(&mut self, travel: Travel, page: Page) {
        let from = self.location();
        self.detail = None;
        if let Some(target) = self.history.target(travel) {
            self.query = target.query;
            self.position = target.position;
            self.focus = target.focus;
        } else if page.filter.is_none() {
            self.query.text.clear();
            self.position = page.first;
            self.focus = page.destination;
        } else if let Some(filter) = &page.filter {
            self.query = filter.query.clone();
        }
        self.jump.clear();
        self.page = page;
        self.history.commit(from, travel, self.location());
    }
}
