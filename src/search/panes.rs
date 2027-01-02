use super::{Cell, LIMIT, MAX_QUERY_BYTES, Match, Search, SearchOptions, literal, scan_regex};
use crate::interaction::Point;
use regex::Regex;
use std::ops::Range;
use std::sync::Arc;
use wezterm_term::{Line, Terminal};

#[derive(Clone, Debug, Default)]
pub struct PaneSearchPreview {
    pub total: usize,
    pub truncated: bool,
    pub incomplete: bool,
    pub updating: bool,
    pub first: Option<(String, PaneSearchAnchor)>,
    /// Additional occurrence requested by the control pipe or retained by F5.
    pub occurrence: Option<(String, PaneSearchAnchor)>,
    /// A bounded window of occurrences from this same count pass.
    pub matches: Vec<(String, PaneSearchAnchor)>,
    /// Requested logical lines collected in the same worker turn as the hits.
    pub context: Option<Result<Vec<super::ContextLine>, &'static str>>,
}

#[derive(Clone, Debug)]
pub struct PaneSearchQuery {
    text: String,
    options: SearchOptions,
    pattern: Option<Regex>,
    single: bool,
    // The list keeps its display order when a scan reaches the opposite end.
    newest_first: bool,
    find_page: Option<super::FindPage>,
    context: Option<usize>,
    page: Range<usize>,
}

impl PaneSearchQuery {
    pub fn new(text: String, sensitive: bool, regex: bool) -> Result<Self, String> {
        Self::with_options(
            text,
            SearchOptions {
                sensitive,
                regex,
                whole_word: false,
            },
        )
    }

    pub fn with_options(text: String, options: SearchOptions) -> Result<Self, String> {
        let pattern = options.compile(&text)?;
        Ok(Self {
            text,
            options,
            pattern,
            single: false,
            newest_first: false,
            find_page: None,
            context: None,
            page: 0..0,
        })
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub(super) fn watch_pattern(&self) -> (SearchOptions, Option<&Regex>) {
        (self.options, self.pattern.as_ref())
    }

    pub fn with_newest_first(mut self, enabled: bool) -> Self {
        self.newest_first = enabled;
        self
    }

    pub fn with_find_page(mut self, page: Option<super::FindPage>) -> Self {
        self.find_page = page;
        self
    }

    fn newest_window(&self) -> bool {
        self.find_page
            .map_or(self.newest_first, |p| p.newest_window)
    }

    fn find_window(&self, term: &Terminal, cancelled: &impl Fn() -> bool) -> Option<Search> {
        let mut search = Search {
            open: true,
            query: self.text.clone(),
            sensitive: self.options.sensitive,
            regex: self.options.regex,
            whole_word: self.options.whole_word,
            newest_window: self.newest_window(),
            list_newest_first: Some(self.newest_first),
            boundary: self.find_page.and_then(|page| page.boundary),
            alternate: term.is_alt_screen_active(),
            ..Search::default()
        };
        search.set_pattern(self.pattern.clone());
        search.collect_matches(term, cancelled);
        search.match_row_epoch = term.screen().row_epoch();
        if cancelled()
            || self
                .find_page
                .is_some_and(|page| !search.retains_selection(term, page.selected))
        {
            return None;
        }
        Some(search)
    }

    pub(crate) fn with_context(mut self, lines: Option<usize>) -> Self {
        self.context = lines;
        self
    }

    pub(crate) fn with_occurrence(mut self, number: usize) -> Result<Self, String> {
        super::validate_occurrence(number)?;
        self.single = true;
        self.page = number - 1..number;
        Ok(self)
    }

    pub fn with_page(mut self, offset: usize, limit: usize) -> Result<Self, String> {
        self.page = super::match_page(offset, limit)?;
        self.single = false;
        Ok(self)
    }
}

impl From<String> for PaneSearchQuery {
    fn from(text: String) -> Self {
        Self {
            text,
            options: SearchOptions::default(),
            pattern: None,
            single: false,
            newest_first: false,
            find_page: None,
            context: None,
            page: 0..0,
        }
    }
}

impl From<&str> for PaneSearchQuery {
    fn from(text: &str) -> Self {
        text.to_owned().into()
    }
}

#[derive(Clone, Copy, Debug)]
pub enum PaneSearchTarget {
    Index(usize),
    Beyond { previous: bool },
}

#[derive(Debug)]
pub struct PaneSearchBatch {
    pub index: usize,
    pub hits: Vec<(String, PaneSearchAnchor)>,
}

/// A hit in one connection's active buffer. The row revisions catch rewrites
/// even if the same text reappears at the same coordinates.
#[derive(Clone, Debug)]
pub struct PaneSearchAnchor {
    origin: Arc<()>,
    query: PaneSearchQuery,
    cols: usize,
    rows: usize,
    alternate: bool,
    index: usize,
    excerpt_match: Option<Range<usize>>,
    matched: Match,
    revisions: Vec<usize>,
}

impl PaneSearchAnchor {
    pub fn start(&self) -> Point {
        self.matched.start()
    }

    pub fn index(&self) -> usize {
        self.index
    }

    /// At a capped result set's edge, arrows stop at the real ends. F3 wraps.
    pub fn has_more(&self, previous: bool) -> bool {
        self.query.find_page.is_some_and(super::FindPage::is_middle)
            || previous == (self.query.newest_window() != self.query.newest_first)
    }

    /// Byte range of the complete matched terminal cells within the paired
    /// excerpt. A shortened match must never be copied as a complete value.
    pub fn excerpt_match(&self) -> Option<Range<usize>> {
        self.excerpt_match.clone()
    }

    fn current(&self, terminal: &Terminal, origin: &Arc<()>) -> bool {
        let screen = terminal.screen();
        Arc::ptr_eq(origin, &self.origin)
            && self.cols == screen.physical_cols
            && self.rows == screen.physical_rows
            && self.alternate == terminal.is_alt_screen_active()
            && !terminal.synchronized_output()
            && hit_rows(terminal, &self.matched).is_some_and(|rows| {
                rows.map(Line::current_seqno)
                    .eq(self.revisions.iter().copied())
            })
    }

    pub(crate) fn context_lines(
        &self,
        terminal: &Terminal,
        origin: &Arc<()>,
        radius: u8,
        cancelled: impl Fn() -> bool,
    ) -> Result<Vec<super::ContextLine>, &'static str> {
        if radius > 5 {
            return Err("Pane preview supports up to five lines per side.");
        }
        if cancelled() || !self.current(terminal, origin) {
            return Err("The match changed. Refresh to search again.");
        }
        super::context::collect(terminal, [self], radius.into(), cancelled)
            .map_err(|_| "Surrounding lines are unavailable or too long to preview.")
    }

    pub(crate) fn preview_at(
        self,
        terminal: &Terminal,
        origin: &Arc<()>,
        index: usize,
        cancelled: impl Fn() -> bool,
    ) -> Option<(String, Self)> {
        if index == self.index {
            return None;
        }
        self.preview_page(terminal, origin, index, 1, cancelled)?
            .pop()
    }

    pub(crate) fn preview_page(
        self,
        terminal: &Terminal,
        origin: &Arc<()>,
        offset: usize,
        limit: usize,
        cancelled: impl Fn() -> bool,
    ) -> Option<Vec<(String, Self)>> {
        let page = super::match_page(offset, limit).ok()?;
        if cancelled() || !self.current(terminal, origin) {
            return None;
        }
        // If earlier history rolled off, the same ordinal may now mean a
        // different line. Verify the starting hit as well as the requested hit.
        let mut hits = PreviewHits {
            wanted: offset,
            extra_range: offset + 1..page.end,
            verify: Some((self.index, self.matched)),
            ..Default::default()
        };
        hits.collect(terminal, &self.query, &cancelled);
        if cancelled() || hits.verify.is_some() || hits.total < page.end {
            return None;
        }
        let extra = std::mem::take(&mut hits.extra);
        let mut entries = Vec::with_capacity(page.len());
        entries.push(hits.excerpt(terminal, origin, self.query.clone())?);
        for (index, hit) in extra {
            if cancelled() {
                return None;
            }
            entries.push(PreviewHits::render(
                terminal,
                origin,
                self.query.clone(),
                index,
                hit,
            )?);
        }
        (entries.len() == page.len()).then_some(entries)
    }

    pub(crate) fn browse_page(
        self,
        terminal: &Terminal,
        origin: &Arc<()>,
        target: PaneSearchTarget,
        total: usize,
        size: usize,
        cancelled: impl Fn() -> bool,
    ) -> Option<PaneSearchBatch> {
        if !(1..=super::PAGE_LIMIT).contains(&size) || total > LIMIT {
            return None;
        }
        let previous = match target {
            PaneSearchTarget::Beyond { previous } => previous,
            PaneSearchTarget::Index(index) => {
                if index >= total {
                    return None;
                }
                let offset = index / size * size;
                let limit = size.min(total - offset);
                return Some(PaneSearchBatch {
                    index,
                    hits: self.preview_page(terminal, origin, offset, limit, cancelled)?,
                });
            }
        };
        if total != LIMIT || cancelled() || !self.current(terminal, origin) {
            return None;
        }
        // Recheck the offered occurrence before moving the window. This also
        // rejects an ordinal shifted by lost history or a changed earlier line.
        let mut query = self.query;
        let mut search = query.find_window(terminal, &cancelled)?;
        let displayed = |i: usize| if query.newest_first { LIMIT - 1 - i } else { i };
        if !search.truncated
            || self.index >= LIMIT
            || search.matches.get(displayed(self.index)) != Some(&self.matched)
        {
            return None;
        }
        let forward = previous == query.newest_first;
        search.open = false;
        let selected =
            search.load_page(terminal, forward, search.next_boundary(forward), &cancelled)?;
        if !search.truncated || search.matches.len() != LIMIT {
            return None;
        }
        search.selected = Some(selected);
        query.find_page = search.find_page();
        let index = displayed(selected);
        let offset = index / size * size;
        let mut hits = Vec::with_capacity(size);
        for i in offset..(offset + size).min(LIMIT) {
            if cancelled() {
                return None;
            }
            hits.push(PreviewHits::render(
                terminal,
                origin,
                query.clone(),
                i,
                search.matches[displayed(i)].clone(),
            )?);
        }
        Some(PaneSearchBatch { index, hits })
    }

    pub(crate) fn prepare_reveal(
        self,
        terminal: &Terminal,
        origin: &Arc<()>,
        query: String,
        offset: usize,
        cancelled: impl Fn() -> bool,
    ) -> Option<(Search, usize)> {
        let screen = terminal.screen();
        if query != self.query.text || cancelled() || !self.current(terminal, origin) {
            return None;
        }
        // Build ordinary Find off to the side. Only the worker that delivers
        // the success acknowledgement will install it and change the viewport.
        let mut search = self.query.find_window(terminal, &cancelled)?;
        search.selected = Some(search.matches.iter().position(|hit| *hit == self.matched)?);
        search.capture_match_text(terminal);
        search.update_match_rows(screen.row_epoch());
        let offset = search.reveal(terminal, offset);
        Some((search, offset))
    }

    /// A refresh may change an occurrence's number. Only keep it if the
    /// original cells, their revisions and the match itself still agree.
    pub(crate) fn refresh(
        &self,
        terminal: &Terminal,
        origin: &Arc<()>,
        cancelled: impl Fn() -> bool,
    ) -> PaneSearchPreview {
        let mut fresh = self.query.clone().with_find_page(None);
        if !cancelled()
            && self.current(terminal, origin)
            && let Some((mut search, index)) = self.refind(terminal, &fresh, &cancelled)
            && !cancelled()
        {
            search.selected = Some(index);
            fresh.find_page = search.find_page();
            let total = search.matches.len();
            let display = if fresh.newest_first {
                total - 1 - index
            } else {
                index
            };
            return PaneSearchPreview {
                total,
                truncated: search.truncated,
                incomplete: search.incomplete,
                occurrence: PreviewHits::render(
                    terminal,
                    origin,
                    fresh,
                    display,
                    self.matched.clone(),
                ),
                ..Default::default()
            };
        }
        // Never use the old ordinal as a substitute for a retired match.
        PaneSearchPreview::scan(terminal, origin, fresh, cancelled)
    }

    fn refind(
        &self,
        term: &Terminal,
        fresh: &PaneSearchQuery,
        cancelled: &impl Fn() -> bool,
    ) -> Option<(Search, usize)> {
        let position = self.matched.position();
        let locate = |s: &Search| {
            s.matches
                .binary_search_by_key(&position, Match::position)
                .ok()
                .filter(|&i| s.matches[i] == self.matched)
        };
        // Keep the current slice if its anchor still verifies. A shifted
        // newest-first search instead needs a fresh count from the end.
        if self.query.find_page.is_some()
            && let Some(s) = self.query.find_window(term, cancelled)
            && let Some(i) = locate(&s)
        {
            return Some((s, i));
        }
        if cancelled() {
            return None;
        }
        let mut search = fresh.find_window(term, cancelled)?;
        if let Some(i) = locate(&search) {
            return Some((search, i));
        }
        if !search.truncated {
            return None;
        }
        // The hit may have fallen outside the newest or oldest 10k. Seek
        // directly to its predecessor in display order, then scan from there.
        search.open = false;
        let prev = search.load_page(term, fresh.newest_first, Some(position), cancelled)?;
        let cut = search.matches[prev].position();
        search.load_page(term, !fresh.newest_first, Some(cut), cancelled)?;
        let i = locate(&search)?;
        Some((search, i))
    }
}

pub(super) fn hit_rows<'a>(
    terminal: &'a Terminal,
    hit: &Match,
) -> Option<impl Iterator<Item = &'a Line>> {
    let screen = terminal.screen();
    let first = screen.stable_row_to_phys(hit.start().row)?;
    let last = screen.stable_row_to_phys(hit.spans.last()?.0.row)?;
    Some(screen.physical_lines().skip(first).take(last - first + 1))
}

impl PaneSearchPreview {
    pub(crate) fn scan(
        terminal: &Terminal,
        origin: &Arc<()>,
        query: PaneSearchQuery,
        cancelled: impl Fn() -> bool,
    ) -> Self {
        let context = query.context;
        let single = query.single;
        let summary = query.page.is_empty();
        let mut result = Self::scan_hits(terminal, origin, query, &cancelled);
        if let Some(radius) = context
            && !cancelled()
            && !result.updating
        {
            let entries = if single {
                result.occurrence.as_slice()
            } else if summary {
                result.first.as_slice()
            } else {
                result.matches.as_slice()
            };
            result.context = Some(super::context::collect(
                terminal,
                entries.iter().map(|(_, hit)| hit),
                radius,
                cancelled,
            ));
        }
        result
    }

    fn scan_hits(
        terminal: &Terminal,
        origin: &Arc<()>,
        query: PaneSearchQuery,
        cancelled: impl Fn() -> bool,
    ) -> Self {
        let mut preview = Self::default();
        if query.text.is_empty() || query.text.len() > MAX_QUERY_BYTES || cancelled() {
            return preview;
        }
        if terminal.synchronized_output() {
            preview.updating = true;
            return preview;
        }
        // Collect just the requested coordinates during the count pass.
        // Output cannot change the numbering between count and lookup.
        let mut hits = PreviewHits {
            extra_range: query.page.clone(),
            ..Default::default()
        };
        (preview.truncated, preview.incomplete) = hits.collect(terminal, &query, &cancelled);
        preview.updating = hits.stale;
        preview.total = hits.total;
        if !cancelled() {
            if query.page.is_empty() {
                preview.first = hits.excerpt(terminal, origin, query);
                return preview;
            }
            let extra = std::mem::take(&mut hits.extra);
            preview.first = hits.excerpt(terminal, origin, query.clone());
            if query.page.contains(&0)
                && let Some(first) = &preview.first
            {
                preview.matches.push(first.clone());
            }
            for (index, hit) in extra {
                if cancelled() {
                    return Self::default();
                }
                if let Some(entry) =
                    PreviewHits::render(terminal, origin, query.clone(), index, hit)
                {
                    preview.matches.push(entry);
                }
            }
            if query.single {
                preview.occurrence = preview.matches.pop();
            }
        }
        preview
    }
}

#[derive(Default)]
struct PreviewHits {
    total: usize,
    stale: bool,
    previous: Option<super::Position>,
    wanted: usize,
    matched: Option<Match>,
    extra_range: Range<usize>,
    extra: Vec<(usize, Match)>,
    verify: Option<(usize, Match)>,
}

impl PreviewHits {
    fn collect(
        &mut self,
        terminal: &Terminal,
        query: &PaneSearchQuery,
        cancelled: impl Fn() -> bool,
    ) -> (bool, bool) {
        // The initial search counts every hit. A step can stop as soon as
        // both the starting and requested occurrences have been seen.
        let stop_after = self
            .verify
            .as_ref()
            .map(|(index, _)| (self.wanted.max(*index) + 1).max(self.extra_range.end));
        if query.find_page.is_some() {
            // A local index may be relative to a middle window or ordered
            // from the opposite end. Rebuild that bounded window and verify
            // the Find selection before opening a list, preview or context.
            let Some(mut search) = query.find_window(terminal, &cancelled) else {
                self.stale = true;
                return (false, false);
            };
            if query.newest_first {
                search.matches.reverse();
            }
            self.total = search.matches.len();
            self.collect_window(search.matches);
            return (search.truncated, search.incomplete);
        }
        if query.newest_first {
            let take = stop_after.unwrap_or_else(|| (self.wanted + 1).max(self.extra_range.end));
            let recent = super::newest::scan(
                terminal,
                &query.text,
                query.options,
                query.pattern.as_ref(),
                take,
                None,
                cancelled,
            );
            self.total = recent.total;
            self.collect_window(recent.hits);
            return (recent.truncated, recent.incomplete);
        }
        if let Some(pattern) = &query.pattern {
            scan_regex(
                terminal,
                0..terminal.screen().scrollback_rows(),
                pattern,
                &cancelled,
                |cells| self.add(cells.iter(), stop_after),
            )
        } else {
            (
                literal::scan(
                    terminal,
                    0..terminal.screen().scrollback_rows(),
                    &query.text,
                    query.options.sensitive,
                    query.options.whole_word,
                    &cancelled,
                    |cells| self.add(cells, stop_after),
                ),
                false,
            )
        }
    }

    fn collect_window(&mut self, matches: Vec<Match>) {
        for (index, hit) in matches.into_iter().enumerate() {
            if self
                .verify
                .as_ref()
                .is_some_and(|(at, expected)| index == *at && hit == *expected)
            {
                self.verify = None;
            }
            if index == self.wanted {
                self.matched = Some(hit);
            } else if self.extra_range.contains(&index) {
                self.extra.push((index, hit));
            }
        }
    }

    fn add<'a>(
        &mut self,
        cells: impl Iterator<Item = &'a Cell>,
        stop_after: Option<usize>,
    ) -> bool {
        if self.total == LIMIT {
            return false;
        }
        let mut cells = cells.peekable();
        let Some(first) = cells.peek() else {
            return true;
        };
        let here = super::Position::next(first.point, &mut self.previous);
        let verify = self
            .verify
            .as_ref()
            .is_some_and(|(index, _)| *index == self.total);
        if verify || self.total == self.wanted || self.extra_range.contains(&self.total) {
            let hit = Match::from_cells(cells, here.ordinal);
            // The anchor itself may be anywhere inside the requested page.
            if verify {
                if self.verify.as_ref().map(|(_, expected)| expected) != hit.as_ref() {
                    return false;
                }
                self.verify = None;
            }
            if self.total == self.wanted {
                self.matched = hit;
            } else if self.extra_range.contains(&self.total)
                && let Some(hit) = hit
            {
                self.extra.push((self.total, hit));
            }
        }
        self.total += 1;
        Some(self.total) != stop_after
    }

    fn excerpt(
        self,
        terminal: &Terminal,
        origin: &Arc<()>,
        query: PaneSearchQuery,
    ) -> Option<(String, PaneSearchAnchor)> {
        Self::render(terminal, origin, query, self.wanted, self.matched?)
    }

    fn render(
        terminal: &Terminal,
        origin: &Arc<()>,
        query: PaneSearchQuery,
        index: usize,
        matched: Match,
    ) -> Option<(String, PaneSearchAnchor)> {
        let mut revisions = Vec::with_capacity(matched.spans.len());
        let rows = hit_rows(terminal, &matched)?.inspect(|line| {
            revisions.push(line.current_seqno());
        });
        let (text, excerpt_match) = snippet(rows, &matched);
        let screen = terminal.screen();
        Some((
            text,
            PaneSearchAnchor {
                origin: Arc::clone(origin),
                query,
                cols: screen.physical_cols,
                rows: screen.physical_rows,
                alternate: terminal.is_alt_screen_active(),
                index,
                excerpt_match,
                matched,
                revisions,
            },
        ))
    }
}

fn snippet<'a>(
    rows: impl Iterator<Item = &'a Line>,
    hit: &Match,
) -> (String, Option<Range<usize>>) {
    // Keep the original spelling of the match and a little context on either
    // side. A single terminal cell can contain arbitrarily many combining
    // marks, so bound bytes as well as columns before copying to the UI.
    const CONTEXT: usize = 24;
    const MAX_CONTEXT_BYTES: usize = CONTEXT * 4;
    const MAX_MATCH_BYTES: usize = MAX_QUERY_BYTES * 4;
    let mut before = String::new();
    let mut body = String::new();
    let mut after = String::new();
    let mut oversize = false;
    for (line, (point, right)) in rows.zip(&hit.spans) {
        for cell in line.visible_cells() {
            let col = cell.cell_index();
            if col >= right.saturating_add(CONTEXT) {
                break;
            }
            let text = super::visible_text(&cell);
            if col < point.col {
                if point.col - col <= CONTEXT {
                    if text.len() > MAX_CONTEXT_BYTES {
                        before.clear();
                    } else {
                        before.push_str(text);
                        if before.len() > MAX_CONTEXT_BYTES {
                            let keep = before.ceil_char_boundary(before.len() - MAX_CONTEXT_BYTES);
                            before.drain(..keep);
                        }
                    }
                }
            } else if col < *right {
                if !oversize {
                    let end = text.floor_char_boundary(MAX_MATCH_BYTES - body.len());
                    body.push_str(&text[..end]);
                    oversize = end < text.len();
                }
            } else if after.len() < MAX_CONTEXT_BYTES {
                let end = text.floor_char_boundary(MAX_CONTEXT_BYTES - after.len());
                after.push_str(&text[..end]);
            }
        }
    }
    let mut text = before.trim_start().to_owned();
    let start = text.len();
    text.push_str(&body);
    let range = (!oversize && !body.is_empty()).then_some(start..text.len());
    if oversize {
        text.push('…');
    }
    text.push_str(after.trim_end());
    (text, range)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal;
    use tokio::sync::mpsc;
    use wezterm_term::TerminalSize;

    fn screen(cols: usize, rows: usize, text: &str) -> Terminal {
        let (tx, _rx) = mpsc::unbounded_channel();
        let mut terminal = terminal::create(
            TerminalSize {
                cols,
                rows,
                ..Default::default()
            },
            tx,
        );
        terminal.advance_bytes(text);
        terminal
    }

    fn scan(t: &Terminal, id: &Arc<()>, query: &str) -> PaneSearchPreview {
        PaneSearchPreview::scan(t, id, query.into(), || false)
    }

    #[test]
    fn refresh_tracks_the_exact_selected_occurrence_as_newer_hits_arrive() {
        let id = Arc::new(());
        for newest in [false, true] {
            let mut term = screen(28, 5, "rx1 old\r\nrx2 and rx3\r\n");
            let query = PaneSearchQuery::new("rx[0-9]".into(), false, true)
                .unwrap()
                .with_newest_first(newest);
            let (_, first) = PaneSearchPreview::scan(&term, &id, query, || false)
                .first
                .unwrap();
            let (_, selected) = first.preview_at(&term, &id, 1, || false).unwrap();
            term.advance_bytes("rx4 new\r\n");
            let result = selected.refresh(&term, &id, || false);
            assert_eq!(result.total, 4);
            let (text, hit) = result.occurrence.unwrap();
            assert_eq!(hit.index(), if newest { 2 } else { 1 });
            assert_eq!(hit.matched, selected.matched);
            assert_eq!(&text[hit.excerpt_match().unwrap()], "rx2");
            let (find, _) = hit
                .prepare_reveal(&term, &id, "rx[0-9]".into(), 0, || false)
                .unwrap();
            assert_eq!(find.matches[find.selected.unwrap()], selected.matched);
        }
    }

    #[test]
    fn refresh_follows_a_hit_pushed_beyond_both_end_windows() {
        let id = Arc::new(());
        let block = ("x ".repeat(40) + "\r\n").repeat(LIMIT / 40 + 1);
        let mut term = screen(87, 5, &format!("{block}X middle\r\n"));
        let query = PaneSearchQuery::from("x").with_newest_first(true);
        let (_, original) = PaneSearchPreview::scan(&term, &id, query, || false)
            .first
            .unwrap();
        term.advance_bytes(block);
        let result = original.refresh(&term, &id, || false);
        assert!(result.truncated && result.total == LIMIT);
        let (excerpt, retained) = result.occurrence.unwrap();
        assert_eq!(excerpt, "X middle");
        assert_eq!(retained.matched, original.matched);
        assert!(retained.has_more(false) && retained.has_more(true));
        let again = retained.refresh(&term, &id, || false).occurrence.unwrap().1;
        assert_eq!(again.index(), retained.index());
        let (find, _) = again
            .prepare_reveal(&term, &id, "x".into(), 0, || false)
            .unwrap();
        assert_eq!(find.matches[find.selected.unwrap()], original.matched);
    }

    #[test]
    fn refresh_drops_a_retired_page_boundary_but_keeps_its_first_match() {
        let id = Arc::new(());
        let (tx, _rx) = mpsc::unbounded_channel();
        let mut term = terminal::create_with_profile(
            TerminalSize {
                rows: 5,
                cols: 87,
                ..Default::default()
            },
            tx,
            crate::options::ScrollbackLines::try_from(500).unwrap(),
            crate::options::ColorScheme::Default,
        );
        let block = ("x ".repeat(40) + "\r\n").repeat(LIMIT / 40);
        term.advance_bytes(format!("{block}X middle\r\n{block}"));
        let (_, start) = scan(&term, &id, "x").first.unwrap();
        let middle = browse(
            start,
            &term,
            &id,
            PaneSearchTarget::Beyond { previous: false },
        );
        assert!(middle.has_more(true));
        term.advance_bytes("\r\n".repeat(253));
        assert_eq!(
            term.screen().stable_row_to_phys(middle.start().row),
            Some(0)
        );
        let refreshed = middle.refresh(&term, &id, || false).occurrence.unwrap().1;
        assert_eq!(middle.matched, refreshed.matched);
        assert!(!refreshed.has_more(true));
        assert!(refreshed.has_more(false));
    }

    #[test]
    fn refresh_falls_back_to_new_results_after_rewrite_and_does_not_cross_connections() {
        let id = Arc::new(());
        let mut term = screen(40, 4, "hit one\r\nhit two\r\n");
        let (_, first) = scan(&term, &id, "hit").first.unwrap();
        let (_, hit) = first.preview_at(&term, &id, 1, || false).unwrap();
        assert!(
            hit.refresh(&term, &Arc::new(()), || false)
                .occurrence
                .is_none()
        );
        let cancelled = hit.refresh(&term, &id, || true);
        assert!(cancelled.first.is_none() && cancelled.occurrence.is_none());
        term.advance_bytes("\x1b[2;1Hhit two");
        let changed = hit.refresh(&term, &id, || false);
        assert!(changed.occurrence.is_none());
        assert_eq!(changed.first.unwrap().0, "hit one");
    }

    fn browse(
        anchor: PaneSearchAnchor,
        term: &Terminal,
        id: &Arc<()>,
        target: PaneSearchTarget,
    ) -> PaneSearchAnchor {
        let page = anchor
            .browse_page(term, id, target, LIMIT, 7, || false)
            .unwrap();
        assert!((1..=7).contains(&page.hits.len()));
        assert!(
            page.hits
                .windows(2)
                .all(|pair| pair[0].1.index() + 1 == pair[1].1.index())
        );
        page.hits
            .into_iter()
            .find(|(_, a)| a.index() == page.index)
            .unwrap()
            .1
    }

    #[test]
    fn list_and_preview_cross_windows_without_reversing_sort_or_revealing_the_wrong_hit() {
        use PaneSearchTarget::{Beyond, Index};
        let id = Arc::new(());
        let block = ("x ".repeat(40) + "\r\n").repeat(LIMIT / 40);
        let term = screen(87, 5, &format!("{block}X middle\r\n{block}"));
        for newest in [false, true] {
            let query = PaneSearchQuery::new("x".into(), false, newest)
                .unwrap()
                .with_newest_first(newest);
            let (_, start) = PaneSearchPreview::scan(&term, &id, query, || false)
                .first
                .unwrap();
            assert!(start.has_more(false) && !start.has_more(true));
            let edge = browse(start.clone(), &term, &id, Index(LIMIT - 1));
            let next = Beyond { previous: false };
            let prev = Beyond { previous: true };
            let middle = browse(edge.clone(), &term, &id, next);
            assert_eq!(middle.index(), 0);
            assert!(middle.has_more(true) && middle.has_more(false));
            assert_eq!(
                middle.context_lines(&term, &id, 0, || false).unwrap()[0].text,
                "X middle"
            );
            let (find, _) = middle
                .clone()
                .prepare_reveal(&term, &id, "x".into(), 0, || false)
                .unwrap();
            assert_eq!(find.matches[find.selected.unwrap()], middle.matched);
            let back = browse(middle.clone(), &term, &id, prev);
            assert_eq!(back.matched, edge.matched);
            assert_eq!(back.index(), LIMIT - 1);
            let later = browse(middle, &term, &id, Index(13));
            assert_eq!(later.start() < edge.start(), newest);
            let last = browse(later, &term, &id, next);
            assert_eq!(last.index(), LIMIT - 1);
            assert!(!last.has_more(false) && last.has_more(true));
            // The final window is anchored at the opposite end. Subsequent
            // fetches and reveal must still use the original display order.
            let earlier = browse(last.clone(), &term, &id, Index(5));
            assert_eq!(earlier.start() > last.start(), newest);
            let (find, _) = earlier
                .clone()
                .prepare_reveal(&term, &id, "x".into(), 0, || false)
                .unwrap();
            assert_eq!(find.matches[find.selected.unwrap()], earlier.matched);
            let page = find.find_page().unwrap();
            assert!(!page.is_middle());
            assert_eq!(page.newest_first, newest);
            let reopened = PaneSearchQuery::new("x".into(), false, newest)
                .unwrap()
                .with_newest_first(page.newest_first)
                .with_find_page(Some(page));
            let (_, first) = PaneSearchPreview::scan(&term, &id, reopened, || false)
                .first
                .unwrap();
            assert_eq!(browse(first, &term, &id, Index(5)).matched, earlier.matched);
            assert_eq!(
                browse(last.clone(), &term, &id, next).matched,
                start.matched
            );
            assert_eq!(browse(start, &term, &id, prev).matched, last.matched);
        }
    }

    #[test]
    fn crossing_a_window_rejects_changed_anchors_and_invalid_or_cancelled_requests() {
        let id = Arc::new(());
        let mut term = screen(86, 3, &"x".repeat(LIMIT + 1));
        let (_, start) = scan(&term, &id, "x").first.unwrap();
        let edge = browse(start, &term, &id, PaneSearchTarget::Index(LIMIT - 1));
        let next = PaneSearchTarget::Beyond { previous: false };
        for (origin, size, cancelled) in [
            (&Arc::new(()), 2, false),
            (&id, 0, false),
            (&id, 65, false),
            (&id, 8, true),
        ] {
            assert!(
                edge.clone()
                    .browse_page(&term, origin, next, LIMIT, size, || cancelled)
                    .is_none()
            );
        }
        term.advance_bytes("\x1b[3J");
        assert!(
            edge.browse_page(&term, &id, next, LIMIT, 2, || false)
                .is_none()
        );
    }

    #[test]
    fn preview_steps_reveal_the_exact_occurrence_for_literals_and_regex() {
        let id = Arc::new(());
        let term = screen(8, 7, "first RX-a\r\nsecond RX-b\r\nthird RX-c");
        for (text, regex) in [("rx-", false), ("rx-[abc]", true)] {
            let query = PaneSearchQuery::new(text.into(), false, regex).unwrap();
            let preview = PaneSearchPreview::scan(&term, &id, query, || false);
            assert_eq!(preview.total, 3);
            let (_, mut anchor) = preview.first.unwrap();
            for index in [2, 0, 1] {
                let (excerpt, next) = anchor.preview_at(&term, &id, index, || false).unwrap();
                assert_eq!(next.index(), index);
                assert!(excerpt.contains(["RX-a", "RX-b", "RX-c"][index]));
                let (find, _) = next
                    .clone()
                    .prepare_reveal(&term, &id, text.into(), 0, || false)
                    .unwrap();
                assert_eq!(find.selected, Some(index));
                anchor = next;
            }
        }
    }

    #[test]
    fn preview_steps_reject_replaced_shifted_and_cancelled_hits() {
        let id = Arc::new(());
        let mut term = screen(30, 6, "earlier hit\r\ncurrent hit\r\nlater hit");
        let (_, first) = scan(&term, &id, "hit").first.unwrap();
        let (_, middle) = first.clone().preview_at(&term, &id, 1, || false).unwrap();
        for anchor in [first.clone(), middle.clone()] {
            let page = anchor
                .clone()
                .preview_page(&term, &id, 0, 3, || false)
                .unwrap();
            assert_eq!(
                page.iter().map(|(_, hit)| hit.index()).collect::<Vec<_>>(),
                [0, 1, 2]
            );
            assert!(
                anchor
                    .clone()
                    .preview_page(&term, &id, 1, 3, || false)
                    .is_none()
            );
            assert!(
                anchor
                    .clone()
                    .preview_page(&term, &id, 0, 2, || true)
                    .is_none()
            );
            assert!(
                anchor
                    .preview_page(&term, &Arc::new(()), 0, 2, || false)
                    .is_none()
            );
        }
        assert!(first.clone().preview_at(&term, &id, 3, || false).is_none());
        assert!(first.clone().preview_at(&term, &id, 1, || true).is_none());
        assert!(
            first
                .clone()
                .preview_at(&term, &Arc::new(()), 1, || false)
                .is_none()
        );
        term.advance_bytes("\x1b[1;1H\x1b[2K");
        // The second row itself is untouched, but no longer the second hit.
        assert!(middle.current(&term, &id));
        assert!(
            middle
                .clone()
                .preview_page(&term, &id, 0, 2, || false)
                .is_none()
        );
        assert!(middle.preview_at(&term, &id, 0, || false).is_none());
        assert!(first.preview_at(&term, &id, 1, || false).is_none());
    }

    #[test]
    fn preview_pages_count_once_and_keep_each_occurrence_revealable() {
        let term = screen(8, 6, "id=1 id=2 id=3\r\nID=4\r\nid=5");
        let origin = Arc::new(());
        for regex in [false, true] {
            let query = PaneSearchQuery::new("id=".into(), false, regex).unwrap();
            for (offset, count) in [(0, 3), (1, 3), (4, 1), (5, 0)] {
                let request = query.clone().with_page(offset, 3).unwrap();
                let preview = PaneSearchPreview::scan(&term, &origin, request, || false);
                assert_eq!(preview.total, 5);
                assert_eq!(preview.matches.len(), count);
                assert_eq!(preview.first.unwrap().1.index(), 0);
                assert!(preview.occurrence.is_none());
                for (i, (text, anchor)) in preview.matches.into_iter().enumerate() {
                    assert_eq!(anchor.index(), offset + i);
                    let spelling = if offset + i == 3 { "ID=" } else { "id=" };
                    assert_eq!(&text[anchor.excerpt_match().unwrap()], spelling);
                    let (find, _) = anchor
                        .prepare_reveal(&term, &origin, "id=".into(), 0, || false)
                        .unwrap();
                    assert_eq!(find.selected, Some(offset + i));
                }
            }
        }
    }

    #[test]
    fn concealed_cells_are_blank_in_queries_context_copied_matches_and_reveals() {
        let term = screen(64, 4, "left\x1b[8mhidden雪\x1b[28mright");
        let id = Arc::new(());
        for regex in [false, true] {
            for pattern in ["hidden", "leftright", "雪"] {
                let query = PaneSearchQuery::new(pattern.into(), false, regex).unwrap();
                let preview = PaneSearchPreview::scan(&term, &id, query, || false);
                assert_eq!(preview.total, 0);
                assert!(preview.first.is_none());
            }
        }
        let (context, anchor) = scan(&term, &id, "right").first.unwrap();
        assert_eq!(context, "left       right");
        assert_eq!(anchor.start().col, 12); // The wide character still occupies two columns.
        let query = PaneSearchQuery::new("left.*right".into(), false, true).unwrap();
        let (excerpt, anchor) = PaneSearchPreview::scan(&term, &id, query, || false)
            .first
            .unwrap();
        assert_eq!(&excerpt[anchor.excerpt_match().unwrap()], context);
        let (find, _) = anchor
            .prepare_reveal(&term, &id, "left.*right".into(), 0, || false)
            .unwrap();
        assert_eq!(find.matches.len(), 1);
        assert_eq!(find.matches[0].spans[0].1, 17);
    }

    #[test]
    fn pane_preview_and_reveal_share_whole_word_options_and_occurrences() {
        let term = screen(8, 6, "log_file LOG\r\nxlog log");
        let id = Arc::new(());
        for regex in [false, true] {
            let query = PaneSearchQuery::with_options(
                "log".into(),
                SearchOptions {
                    regex,
                    sensitive: false,
                    whole_word: true,
                },
            )
            .unwrap()
            .with_occurrence(2)
            .unwrap();
            let preview = PaneSearchPreview::scan(&term, &id, query, || false);
            assert_eq!(preview.total, 2);
            assert_eq!(preview.first.unwrap().1.index(), 0);
            let (_, anchor) = preview.occurrence.unwrap();
            assert_eq!(anchor.index(), 1);
            let (find, _) = anchor
                .prepare_reveal(&term, &id, "log".into(), 0, || false)
                .unwrap();
            assert!(find.whole_word);
            assert_eq!(find.matches.len(), 2);
            assert_eq!(find.selected, Some(1));
        }
    }

    #[test]
    fn regex_preview_and_reveal_share_case_wrapping_and_hard_newline_rules() {
        let id = Arc::new(());
        let term = screen(8, 6, "prefix RX-12\r\nrx-34\r\nRX-\r\n56");
        let query = r"RX-(?<id>\d+)";
        let sensitive = PaneSearchQuery::new(query.into(), true, true).unwrap();
        let preview = PaneSearchPreview::scan(&term, &id, sensitive, || false);
        assert_eq!(preview.total, 1);
        let (excerpt, anchor) = preview.first.unwrap();
        assert!(excerpt.contains("RX-12"));
        assert_eq!(anchor.matched.spans.len(), 2);
        let (find, _) = anchor
            .prepare_reveal(&term, &id, query.into(), 0, || false)
            .unwrap();
        assert!(find.regex && find.sensitive);
        assert_eq!(
            &*find.snapshot(0, 6, false).unwrap().capture_names,
            &[Some("id".into())]
        );
        let values = find.matching_lines(
            &term,
            find.line_target(&term).unwrap(),
            crate::search::LineRequest::CopyValues(crate::search::ValueSet::All(1)),
            false,
            || false,
        );
        assert_eq!(values, Ok("12".to_owned()));
        assert_eq!(find.matches.len(), 1);
        assert_eq!(find.selected, Some(0));

        let insensitive = PaneSearchQuery::new(query.into(), false, true).unwrap();
        assert_eq!(
            PaneSearchPreview::scan(&term, &id, insensitive, || false).total,
            2
        );
        let whole_word = PaneSearchQuery::new("rx".into(), true, false).unwrap();
        assert_eq!(
            PaneSearchPreview::scan(&term, &id, whole_word, || false).total,
            1
        );
        assert!(PaneSearchQuery::new("[".into(), false, true).is_err());
    }

    #[test]
    fn regex_preview_reports_skipped_lines_and_keeps_a_bounded_excerpt() {
        let id = Arc::new(());
        let skipped = "b".repeat(super::super::MAX_REGEX_LINE_BYTES + 1);
        let shown = "a".repeat(MAX_QUERY_BYTES * 4 + 1);
        let term = screen(512, 4, &format!("{skipped}\r\n{shown}"));
        let query = PaneSearchQuery::new("[ab]+".into(), false, true).unwrap();
        let preview = PaneSearchPreview::scan(&term, &id, query, || false);
        assert!(preview.incomplete);
        assert_eq!(preview.total, 1);
        let (excerpt, anchor) = preview.first.unwrap();
        assert_eq!(excerpt, format!("{}…", "a".repeat(MAX_QUERY_BYTES * 4)));
        assert_eq!(anchor.excerpt_match(), None);
    }

    #[test]
    fn newest_matches_start_after_the_old_cap_and_preserve_same_line_order() {
        let id = Arc::new(());
        let mut text = "a ".repeat(LIMIT + 3);
        text.push_str("\r\nbottom a a");
        let term = screen(160, 8, &text);
        for regex in [true, false] {
            let query = PaneSearchQuery::with_options(
                "a".into(),
                SearchOptions {
                    regex,
                    whole_word: true,
                    sensitive: true,
                },
            )
            .unwrap()
            .with_newest_first(true)
            .with_page(0, 3)
            .unwrap();
            let hits = PaneSearchPreview::scan(&term, &id, query, || false);
            assert_eq!(hits.total, LIMIT);
            assert!(hits.truncated);
            assert_eq!(hits.matches.len(), 3);
            let last = hits.first.unwrap().1;
            assert_eq!(last.start().col, 9);
            assert_eq!(hits.matches[1].1.start().col, 7);
            assert!(hits.matches[2].1.start().row < last.start().row);
            let (mut found, offset) = last
                .clone()
                .prepare_reveal(&term, &id, "a".into(), 0, || false)
                .unwrap();
            assert!(found.truncated && found.newest_window);
            assert_eq!(found.selected, Some(LIMIT - 1));
            assert!(found.match_rows.windows(2).all(|rows| rows[0] < rows[1]));
            found.refresh(&term, offset);
            assert_eq!(found.matches[found.selected.unwrap()].start(), last.start());
            let page = last
                .preview_page(&term, &id, LIMIT - 1, 1, || false)
                .unwrap();
            assert_eq!(page[0].1.start(), Point { row: 0, col: 10 });
        }
    }

    #[test]
    fn reverse_blocks_preserve_soft_wraps_and_forward_match_boundaries() {
        let id = Arc::new(());
        let text = format!(
            "aaaaa\r\n{}XFleet.Target\r\n{}",
            "z".repeat(6),
            "filler\r\n".repeat(254)
        );
        let term = screen(8, 5, &text);
        for (pattern, regex, word, expected) in [
            ("aa", false, false, vec![(0, 2), (0, 0)]),
            ("aa", true, false, vec![(0, 2), (0, 0)]),
            ("Fleet.Target", false, true, vec![]),
            ("Fleet.Target", false, false, vec![(1, 7)]),
            ("XFleet[.]Target$", true, false, vec![(1, 6)]),
            ("^leet", true, false, vec![]),
        ] {
            let query = PaneSearchQuery::with_options(
                pattern.into(),
                SearchOptions {
                    regex,
                    whole_word: word,
                    sensitive: true,
                },
            )
            .unwrap()
            .with_newest_first(true)
            .with_page(0, 8)
            .unwrap();
            let result = PaneSearchPreview::scan(&term, &id, query, || false);
            let hits: Vec<_> = result
                .matches
                .into_iter()
                .map(|(_, anchor)| (anchor.start().row, anchor.start().col))
                .collect();
            assert_eq!(hits, expected, "{pattern}");
        }
    }

    #[test]
    fn preview_ranges_point_at_the_requested_occurrence_even_in_identical_context() {
        let id = Arc::new(());
        let term = screen(80, 4, "   界 token-42 / token-42   ");
        let query = PaneSearchQuery::new(r"token-\d+".into(), false, true).unwrap();
        let (first, anchor) = PaneSearchPreview::scan(&term, &id, query, || false)
            .first
            .unwrap();
        let a = anchor.excerpt_match().unwrap();
        let (next, other) = anchor.preview_at(&term, &id, 1, || false).unwrap();
        let b = other.excerpt_match().unwrap();
        assert_eq!(first, next);
        assert_eq!(&first[a.clone()], "token-42");
        assert_eq!(&next[b.clone()], "token-42");
        assert!(a.end < b.start);
    }

    #[test]
    fn pane_preview_and_reveal_join_wrapped_unicode_at_stable_cells() {
        let id = Arc::new(());
        let mut term = screen(8, 3, "prefix界e\u{301}AbC x\r\nthird\r\nlast\r\n");
        let query = "界E\u{301}abc";
        let before = term.current_seqno();
        let preview = scan(&term, &id, query);
        assert_eq!(term.current_seqno(), before);
        assert_eq!(preview.total, 1);
        let (snippet, anchor) = preview.first.unwrap();
        assert_eq!(snippet, "prefix界e\u{301}AbC x");
        assert_eq!(&snippet[anchor.excerpt_match().unwrap()], "界e\u{301}AbC");
        assert_eq!(anchor.start(), Point { row: 0, col: 6 });
        assert_eq!(anchor.matched.spans.len(), 2);
        assert!(scan(&term, &id, "xthird").first.is_none());
        term.advance_bytes("later output\r\n");
        let (find, offset) = anchor
            .prepare_reveal(&term, &id, query.into(), 0, || false)
            .unwrap();
        assert!(offset > 0);
        assert_eq!(find.selected, Some(0));
        assert_eq!(find.matches.len(), 1);
        assert_eq!(find.matches[0].start(), Point { row: 0, col: 6 });
        let frame = terminal::Snapshot::capture(&term, None, 1, offset, String::new(), 0);
        let result = find.snapshot_for_frame(&frame, &term).unwrap();
        assert_eq!(&*result.match_rows, &[0]);
        assert_eq!(result.selected_row, Some(0));
    }

    #[test]
    fn pane_reveal_rejects_changed_origin_buffer_geometry_query_and_row_revision() {
        let id = Arc::new(());
        let mut term = screen(15, 3, "test needle");
        let anchor = scan(&term, &id, "needle").first.unwrap().1;
        let fails = |t: &Terminal, id: &Arc<()>, query: &str| {
            anchor
                .clone()
                .prepare_reveal(t, id, query.into(), 0, || false)
                .is_none()
        };
        assert!(fails(&term, &Arc::new(()), "needle"));
        assert!(fails(&term, &id, "test"));
        assert!(
            anchor
                .clone()
                .prepare_reveal(&term, &id, "needle".into(), 0, || true)
                .is_none()
        );
        term.advance_bytes("\x1b[?1049h\x1b[Htest needle");
        assert!(fails(&term, &id, "needle"));
        let alt = scan(&term, &id, "needle").first.unwrap().1;
        term.advance_bytes("\x1b[?1049l");
        assert!(
            alt.prepare_reveal(&term, &id, "needle".into(), 0, || false)
                .is_none()
        );
        let size = term.get_size();
        term.resize(TerminalSize { cols: 14, ..size });
        assert!(fails(&term, &id, "needle"));
        let anchor = scan(&term, &id, "needle").first.unwrap().1;
        term.advance_bytes("\rtest needle");
        assert!(
            anchor
                .prepare_reveal(&term, &id, "needle".into(), 0, || false)
                .is_none()
        );
    }

    #[test]
    fn pane_reveal_rejects_evicted_history_and_preview_conceals_in_progress_updates() {
        let id = Arc::new(());
        let mut term = screen(12, 2, "needle");
        let anchor = scan(&term, &id, "needle").first.unwrap().1;
        term.advance_bytes("\r\n".repeat(10_010));
        assert!(
            anchor
                .prepare_reveal(&term, &id, "needle".into(), 0, || false)
                .is_none()
        );
        term.advance_bytes("\x1b[?2026hprivate");
        let held = scan(&term, &id, "private");
        assert!(held.updating && !held.truncated && held.first.is_none());
        term.advance_bytes("\x1b[?2026l");
        let committed = scan(&term, &id, "private");
        assert!(!committed.updating && committed.total == 1);
    }

    #[test]
    fn pane_preview_caps_real_hits_preserves_long_needles_and_stops_cancelled_work() {
        let id = Arc::new(());
        let mut term = screen(80, 3, &"z".repeat(LIMIT));
        let exact = scan(&term, &id, "z");
        assert_eq!(exact.total, LIMIT);
        assert!(!exact.truncated);
        term.advance_bytes("z");
        let query = PaneSearchQuery::from("z").with_occurrence(LIMIT).unwrap();
        let capped = PaneSearchPreview::scan(&term, &id, query, || false);
        assert_eq!(capped.total, LIMIT);
        assert!(capped.truncated && !capped.updating);
        let (first, start) = capped.first.unwrap();
        assert!(first.len() < 100);
        let (excerpt, last) = capped.occurrence.unwrap();
        assert_eq!(last.index(), LIMIT - 1);
        assert!(last.start().row > start.start().row);
        assert_eq!(&excerpt[last.excerpt_match().unwrap()], "z");
        let long = "z".repeat(MAX_QUERY_BYTES);
        assert!(scan(&term, &id, &long).first.unwrap().0.contains(&long));
        assert!(scan(&term, &id, &(long + "z")).first.is_none());
        assert!(scan(&term, &id, "").first.is_none());
        let checks = std::cell::Cell::new(0);
        let cancelled = PaneSearchPreview::scan(&term, &id, "z".into(), || {
            checks.set(checks.get() + 1);
            checks.get() > 3
        });
        assert!(cancelled.total < LIMIT && cancelled.first.is_none());
    }
}
