//! Local, case-insensitive literal search in an ordered set of UTF-8 fields.
use super::*;

#[derive(Default)]
pub(super) struct Find {
    pub(super) phrase: String,
    pub(super) hits: Vec<Hit>,
    pub(super) at: usize,
    pub(super) error: Option<&'static str>,
    pub(super) revision: Arc<()>,
}

// A downloaded branch has at most 512 messages and 512 KiB. The local
// conversation has fewer fields. Keep offsets compact for one-byte hits.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Hit {
    message: u16,
    start: u32,
    bytes: u16,
}

impl Hit {
    pub(super) fn index(self) -> usize {
        self.message as usize
    }

    pub(super) fn span(self) -> std::ops::Range<usize> {
        let start = self.start as usize;
        start..start + self.bytes as usize
    }
}

impl Find {
    pub(super) fn active(&self) -> bool {
        !self.phrase.trim().is_empty()
    }

    pub(super) fn current(&self) -> Option<Hit> {
        self.hits.get(self.at).copied()
    }

    pub(super) fn refresh(
        &mut self,
        phrase: String,
        messages: impl IntoIterator<Item = impl AsRef<str>>,
    ) {
        *self = Self {
            phrase,
            ..Default::default()
        };
        if !self.active() {
            return;
        }
        let pattern = match literal_search(self.phrase.trim()) {
            Ok(pattern) => pattern,
            Err(error) => {
                self.error = Some(error);
                return;
            }
        };
        for (i, text) in messages.into_iter().enumerate() {
            self.hits
                .extend(pattern.find_iter(text.as_ref()).map(|matched| Hit {
                    message: i as u16,
                    start: matched.start() as u32,
                    bytes: matched.len() as u16,
                }));
        }
        self.at = self.hits.len().saturating_sub(1);
    }
    pub(super) fn step(&mut self, revision: &Arc<()>, later: bool) -> bool {
        let n = self.hits.len();
        if n < 2 || !Arc::ptr_eq(revision, &self.revision) {
            return false;
        }
        self.at = (self.at + if later { 1 } else { n - 1 }) % n;
        true
    }
}

pub(super) fn snippet(text: &str, hit: Hit) -> [RichTextRun; 3] {
    let span = hit.span();
    let before = &text[..span.start];
    let after = &text[span.end..];
    let start = before.char_indices().rev().nth(47).map_or(0, |(i, _)| i);
    let end = after.char_indices().nth(80).map_or(after.len(), |(i, _)| i);
    let left = if start == 0 { "" } else { "…" };
    let right = if end == after.len() { "" } else { "…" };
    [
        RichTextRun::plain(format!("{left}{}", &before[start..])),
        RichTextRun {
            text: text[span].to_owned(),
            is_bold: true,
            foreground: Some(Color::rgb(121, 207, 255)),
            ..Default::default()
        },
        RichTextRun::plain(format!("{}{right}", &after[..end])),
    ]
}
