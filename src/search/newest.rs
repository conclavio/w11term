//! Newest-first search. Visit groups of hard lines from the bottom, but
//! always run the ordinary matchers forwards within each group. Reversing
//! the text itself would change greedy regexes and non-overlapping hits.
use super::{LIMIT, Match, Regex, SearchOptions, Terminal, literal, scan_regex};
use std::collections::VecDeque;

const BLOCK_ROWS: usize = 256;

#[derive(Default)]
pub(super) struct Recent {
    pub hits: Vec<Match>,
    pub total: usize,
    pub truncated: bool,
    pub incomplete: bool,
}

pub(super) fn scan(
    term: &Terminal,
    query: &str,
    options: SearchOptions,
    pattern: Option<&Regex>,
    take: usize,
    before: Option<super::Position>,
    cancelled: impl Fn() -> bool,
) -> Recent {
    let screen = term.screen();
    let mut end = before
        .and_then(|cut| cut.logical_line(term))
        .map_or(screen.scrollback_rows(), |r| r.end);
    let mut recent = Recent::default();
    let mut block = VecDeque::new();
    while end > 0 && !recent.truncated {
        if cancelled() {
            return Recent::default();
        }
        let mut first = end.saturating_sub(BLOCK_ROWS);
        // The preceding physical line decides whether this group starts
        // on a wrap. Never synthesize a word boundary or a regex anchor.
        for line in screen.physical_lines().take(first).rev() {
            if !line.last_cell_was_wrapped() {
                break;
            }
            if cancelled() {
                return Recent::default();
            }
            first -= 1;
        }
        let remaining = take.min(LIMIT) - recent.hits.len();
        let mut previous = None;
        let mut add = |hit: Option<Match>| {
            if remaining != 0 && hit.is_none() {
                return true;
            }
            if recent.total < LIMIT {
                recent.total += 1;
            } else {
                recent.truncated = true;
                // Complete the block when it may contain a more recent
                // requested hit. Older count-only blocks can stop now.
                if remaining == 0 {
                    return false;
                }
            }
            if let Some(hit) = hit {
                if block.len() == remaining {
                    block.pop_front();
                }
                block.push_back(hit);
            }
            true
        };
        if let Some(pattern) = pattern {
            let (_, incomplete) = scan_regex(term, first..end, pattern, &cancelled, |cells| {
                add(if remaining == 0 {
                    None
                } else {
                    Match::in_page(cells.iter(), &mut previous, before, true)
                })
            });
            recent.incomplete |= incomplete;
        } else {
            literal::scan(
                term,
                first..end,
                query,
                options.sensitive,
                options.whole_word,
                &cancelled,
                |cells| {
                    add(if remaining == 0 {
                        None
                    } else {
                        Match::in_page(cells, &mut previous, before, true)
                    })
                },
            );
        }
        recent.hits.extend(block.drain(..).rev());
        end = first;
    }
    if cancelled() {
        Recent::default()
    } else {
        recent
    }
}
