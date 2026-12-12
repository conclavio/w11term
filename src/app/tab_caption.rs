//! Fit only the visible TabViewItem header. Names used for navigation,
//! accessibility, the window caption and tooltips stay intact.
use unicode_segmentation::UnicodeSegmentation;
use windows_canvas::{FontWeight, TextFormat, TextLayout, WordWrapping};

#[derive(Default)]
pub(super) struct Captions {
    font: Option<TextFormat>,
    size: f32,
    slots: Vec<Option<Entry>>,
}

struct Entry {
    header: String,
    title_len: usize,
    width: u32,
    visible: String,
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
        // Reuse measurements across progress updates and focus changes, keeping
        // at most one result per open tab even when a shell changes title often.
        self.slots.resize_with(count, || None);
    }

    pub(super) fn visible(
        &mut self,
        index: usize,
        header: String,
        title: &str,
        width: u32,
    ) -> String {
        let slot = &mut self.slots[index];
        if let Some(entry) = slot
            && entry.width == width
            && entry.title_len == title.len()
            && entry.header == header
        {
            return entry.visible.clone();
        }
        let (Some(font), Some(prefix)) = (&self.font, header.strip_suffix(title)) else {
            return header;
        };
        let visible = fit(prefix, title, |text| {
            TextLayout::new(text, font, 100_000.0, 100.0)
                .map(|layout| layout.metrics().width_including_trailing_whitespace <= width as f32)
                .unwrap_or(true)
        });
        *slot = Some(Entry {
            header,
            title_len: title.len(),
            width,
            visible: visible.clone(),
        });
        visible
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
