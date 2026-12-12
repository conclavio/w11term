//! Fit only the visible TabViewItem header. Names used for navigation,
//! accessibility, the window caption and tooltips stay intact.
use std::collections::BTreeMap;
use unicode_segmentation::UnicodeSegmentation;
use windows_canvas::{FontWeight, TextFormat, TextLayout, WordWrapping};

#[derive(Default)]
pub(super) struct Captions {
    font: Option<TextFormat>,
    size: f32,
    slots: Vec<Entry>,
}

#[derive(Default)]
struct Entry {
    header: String,
    title_len: usize,
    width: u32,
    visible: String,
    alternative: Option<(Shared, String)>,
}

impl Entry {
    fn title(&self) -> &str {
        &self.header[self.header.len() - self.title_len..]
    }
}

fn fits(font: &TextFormat, width: u32, text: &str) -> bool {
    TextLayout::new(text, font, 100_000.0, 100.0)
        .map(|layout| layout.metrics().width_including_trailing_whitespace <= width as f32)
        .unwrap_or(true)
}

impl Captions {
    pub(super) fn prepare(&mut self, count: usize, text_scale: f64) {
        let size = 12.0 * text_scale as f32;
        if self.size != size {
            self.size = size;
            self.slots.clear();
            self.font = TextFormat::with_weight("Segoe UI", size, FontWeight(600))
                .ok()
                .map(|font| font.with_word_wrapping(WordWrapping::NoWrap));
        }
        // Keep one cache entry per open tab even when a shell changes title often.
        self.slots.resize_with(count, Entry::default);
    }

    pub(super) fn measure(&mut self, index: usize, header: String, title: &str, width: u32) {
        let entry = &mut self.slots[index];
        if entry.width == width && entry.title_len == title.len() && entry.header == header {
            return;
        }
        let visible = match (&self.font, header.strip_suffix(title)) {
            (Some(font), Some(prefix)) => fit(prefix, title, |text| fits(font, width, text)),
            _ => header.clone(),
        };
        *entry = Entry {
            header,
            title_len: title.len(),
            width,
            visible,
            alternative: None,
        };
    }

    pub(super) fn labels(&mut self) -> Vec<String> {
        let mut labels: Vec<_> = self
            .slots
            .iter()
            .map(|entry| entry.visible.clone())
            .collect();
        let Some(font) = &self.font else {
            return labels;
        };
        let mut groups = BTreeMap::<&str, Vec<usize>>::new();
        for (index, entry) in self.slots.iter().enumerate() {
            if entry.visible != entry.header {
                groups.entry(&entry.visible).or_default().push(index);
            }
        }
        let collisions: Vec<_> = groups.into_values().filter(|ids| ids.len() > 1).collect();
        for ids in collisions {
            let mut titles = ids.iter().map(|&i| self.slots[i].title());
            let first = titles.next().unwrap();
            let Some(shared) = Shared::among(first, titles) else {
                continue;
            };
            for i in ids {
                let entry = &mut self.slots[i];
                if let Some((previous, label)) = &entry.alternative
                    && *previous == shared
                {
                    labels[i].clone_from(label);
                    continue;
                }
                let prefix = &entry.header[..entry.header.len() - entry.title_len];
                if let Some(label) =
                    shared.caption(prefix, entry.title(), |s| fits(font, entry.width, s))
                {
                    labels[i] = label;
                }
                entry.alternative = Some((shared, labels[i].clone()));
            }
        }
        labels
    }
}

/// Byte counts of the common ends, always on whole-grapheme boundaries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Shared {
    start: usize,
    end: usize,
}

impl Shared {
    fn among<'a>(first: &str, others: impl Iterator<Item = &'a str>) -> Option<Self> {
        let mut shared = Self {
            start: first.len(),
            end: first.len(),
        };
        let mut distinct = false;
        for title in others.filter(|&s| s != first) {
            distinct = true;
            let a = first.graphemes(true);
            let b = title.graphemes(true);
            let left = a
                .clone()
                .zip(b.clone())
                .take_while(|(x, y)| x == y)
                .map(|(s, _)| s.len())
                .sum();
            let right = a
                .rev()
                .zip(b.rev())
                .take_while(|(x, y)| x == y)
                .map(|(s, _)| s.len())
                .sum();
            shared.start = shared.start.min(left);
            shared.end = shared.end.min(right);
        }
        distinct.then_some(shared)
    }

    fn caption(self, prefix: &str, title: &str, fits: impl Fn(&str) -> bool) -> Option<String> {
        // Prefer the whole host label or path component, then a hyphenated
        // name part, then just the characters that distinguish this group.
        let before = &title[..self.start];
        let after = &title[title.len() - self.end..];
        for delimiters in ["@./\\: ", "@./\\: -_"] {
            let start = before
                .grapheme_indices(true)
                .rev()
                .find(|(_, s)| delimiters.contains(*s))
                .map_or(0, |(i, s)| i + s.len());
            let end = after
                .grapheme_indices(true)
                .find(|(_, s)| delimiters.contains(*s))
                .map_or(title.len(), |(i, _)| title.len() - self.end + i);
            if start < end {
                let left = if start > 0 { "…" } else { "" };
                let right = if end < title.len() { "…" } else { "" };
                let candidate = format!("{prefix}{left}{}{right}", &title[start..end]);
                if fits(&candidate) {
                    return Some(candidate);
                }
            }
        }
        // The common prefix and suffix can overlap on the shorter title.
        let middle = title.get(self.start..title.len() - self.end)?;
        if middle.is_empty() {
            return None;
        }
        // On a crowded strip even the two omission marks may not fit.
        // Keep the distinguishing text before spending space on punctuation.
        [("…", "…"), ("…", ""), ("", "")]
            .into_iter()
            .map(|(left, right)| format!("{prefix}{left}{middle}{right}"))
            .find(|candidate| fits(candidate))
    }
}

fn fit(prefix: &str, title: &str, fits: impl Fn(&str) -> bool) -> String {
    let full = format!("{prefix}{title}");
    if fits(&full) {
        return full;
    }
    // Cut only between graphemes. Prefer a whole short extension or port
    // where possible, then divide the rest between the two ends.
    let boundaries: Vec<_> = title.grapheme_indices(true).map(|(i, _)| i).collect();
    let count = boundaries.len();
    let ending = boundaries
        .iter()
        .rev()
        .take(5)
        .position(|&i| title[i..].starts_with(['.', ':']))
        .map_or(0, |offset| offset + 1);
    let mut best = None;
    let mut low = 2;
    let mut high = count;
    while low < high {
        let keep = (low + high) / 2;
        let tail = (keep / 2).max(ending).min(keep - 1);
        let start = title[..boundaries[keep - tail]].trim_end();
        let end = title[boundaries[count - tail]..].trim_start();
        let candidate = format!("{prefix}{start}…{end}");
        if fits(&candidate) {
            best = Some(candidate);
            low = keep + 1;
        } else {
            high = keep;
        }
    }
    // If even one character on each side cannot fit, preserve the status
    // markers and leave the native control to clip as a last resort.
    best.unwrap_or(full)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limited(prefix: &str, title: &str, limit: usize) -> String {
        fit(prefix, title, |s| s.graphemes(true).count() <= limit)
    }

    #[test]
    fn shared_title_ends_reveal_the_host_label_or_the_unique_part() {
        let first = "root@prod-db-01.conclav.dev";
        let shared = Shared::among(
            first,
            [
                first,
                "root@prod-api-02.conclav.dev",
                "root@prod-db-02.conclav.dev",
            ]
            .into_iter(),
        )
        .unwrap();
        assert_eq!(
            shared.caption("📌 ", first, |_| true).as_deref(),
            Some("📌 …prod-db-01…")
        );
        assert_eq!(
            shared
                .caption("", first, |s| s.chars().count() <= 7)
                .as_deref(),
            Some("…db-01…")
        );
        assert!(shared.caption("", first, |_| false).is_none());
        assert_eq!(
            shared
                .caption("", first, |s| s.chars().count() <= 5)
                .as_deref(),
            Some("db-01")
        );
        assert!(Shared::among(first, [first, first].into_iter()).is_none());
    }

    #[test]
    fn shared_titles_handle_overlapping_ends_and_combining_graphemes() {
        let prefix = "run-abcabc";
        let shared = Shared::among(prefix, ["run-abcabcabc"].into_iter()).unwrap();
        assert!(shared.caption("", prefix, |_| false).is_none());
        let a = "run/👩‍💻/cafe\u{301}";
        let b = "run/👩‍🎨/cafe\u{301}";
        let shared = Shared::among(a, [b].into_iter()).unwrap();
        assert_eq!(shared.caption("", a, |_| true).as_deref(), Some("…👩‍💻…"));
        assert_eq!(shared.caption("", b, |_| true).as_deref(), Some("…👩‍🎨…"));
    }

    #[test]
    fn tab_endings_disambiguate_hosts_and_ports() {
        assert_eq!(limited("", "conclav.dev", 11), "conclav.dev");
        for ending in [".io", ".dev", ":6789", ":6792"] {
            let title = format!("admin@west.conclav{ending}");
            let visible = limited("", &title, 9);
            assert!(visible.starts_with("adm") && visible.contains('…'));
            assert!(visible.ends_with(ending), "{visible}");
            assert_eq!(visible.chars().count(), 9);
        }
    }

    #[test]
    fn tab_fitting_keeps_decorations_and_complex_graphemes_whole() {
        assert_eq!(
            limited("📌 ", "👩‍💻 shell in cafe\u{301}", 5),
            "📌 👩‍💻…e\u{301}"
        );
        assert_eq!(limited("42% · ", "abcdefghij", 11), "42% · ab…ij");
        assert_eq!(limited("", "a", 0), "a");
        assert_eq!(limited("", "", 0), "");
        assert_eq!(limited("Waiting · ", "host", 3), "Waiting · host");
    }

    #[test]
    fn tab_fit_uses_measured_width_and_bounds_layout_work() {
        let calls = std::cell::Cell::new(0);
        let title = format!("WW{}io", "i".repeat(120));
        let caption = fit("", &title, |s| {
            calls.set(calls.get() + 1);
            s.chars()
                .map(|ch| if ch == 'W' { 4 } else { 1 })
                .sum::<usize>()
                <= 11
        });
        assert_eq!(caption, "WW…io");
        assert!(calls.get() <= 9);
    }
}
