//! Fit only the visible TabViewItem header. Names used for navigation,
//! accessibility, the window caption and tooltips stay intact.
use super::taskbar::{Activity, ActivityKind};
use std::collections::BTreeMap;
use unicode_segmentation::UnicodeSegmentation;
use w11term::interaction::TabNumbers;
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
    compact_prefix: Option<String>,
    width: u32,
    visible: String,
    alternative: Option<(Shared, String)>,
    numbered: Option<(String, String)>,
}

impl Entry {
    fn title(&self) -> &str {
        &self.header[self.header.len() - self.title_len..]
    }

    fn fitted_prefix(&self) -> &str {
        self.compact_prefix
            .as_deref()
            .unwrap_or_else(|| &self.header[..self.header.len() - self.title_len])
    }

    // Each slot has a fixed strip position. Header, available width and
    // font changes replace the entry. Sibling changes can alter its caption.
    fn numbered(
        &mut self,
        position: usize,
        visible: String,
        fits: impl Fn(&str) -> bool,
    ) -> String {
        if let Some((previous, caption)) = &self.numbered
            && *previous == visible
        {
            return caption.clone();
        }
        let natural = format!("{position} · {visible}");
        let caption = if fits(&natural) {
            natural
        } else {
            let prefix = format!("{position} · {}", self.fitted_prefix());
            self.alternative
                .as_ref()
                .filter(|(_, label)| *label == visible && visible != self.visible)
                .and_then(|(shared, _)| shared.caption(&prefix, self.title(), &fits))
                .unwrap_or_else(|| fit(&prefix, self.title(), fits))
        };
        self.numbered = Some((visible, caption.clone()));
        caption
    }
}

// Only replace the status supplied by the terminal. A user can name a tab
// "Done · host", and pin, color and unread markers must survive the change.
fn compact_prefix(header: &str, title: &str, activity: &Activity) -> Option<String> {
    let markers = header
        .strip_suffix(title)?
        .strip_suffix(" · ")?
        .strip_suffix(&activity.label)?;
    Some(format!("{markers}{} ", activity_badge(activity)))
}

pub(super) fn activity_badge(activity: &Activity) -> &str {
    match activity.kind {
        ActivityKind::Working if activity.label.ends_with('%') => activity.label.as_str(),
        ActivityKind::Working => "▶",
        ActivityKind::Waiting => "?",
        ActivityKind::Paused => "Ⅱ",
        ActivityKind::Error => "!",
        ActivityKind::Done => "✓",
    }
}

fn text_width(font: &TextFormat, text: &str) -> Option<f32> {
    TextLayout::new(text, font, 100_000.0, 100.0)
        .ok()
        .map(|layout| layout.metrics().width_including_trailing_whitespace)
}

fn fits(font: &TextFormat, width: u32, text: &str) -> bool {
    text_width(font, text).is_none_or(|measured| measured <= width as f32)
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

    pub(super) fn measure(
        &mut self,
        index: usize,
        header: String,
        title: &str,
        width: u32,
        activity: Option<&Activity>,
    ) {
        let entry = &mut self.slots[index];
        if entry.width == width && entry.title_len == title.len() && entry.header == header {
            return;
        }
        let compact_prefix = activity.and_then(|a| compact_prefix(&header, title, a));
        let visible = match (&self.font, header.strip_suffix(title)) {
            (Some(font), Some(prefix)) => {
                let fits = |text: &str| fits(font, width, text);
                match &compact_prefix {
                    Some(_) if fits(&header) => header.clone(),
                    Some(short) => fit(short, title, fits),
                    None => fit(prefix, title, fits),
                }
            }
            _ => header.clone(),
        };
        *entry = Entry {
            header,
            title_len: title.len(),
            compact_prefix,
            width,
            visible,
            alternative: None,
            numbered: None,
        };
    }

    /// Measure only on request, using the same font and text scale as the
    /// visible captions. Each row already knows its budget after controls.
    pub(super) fn sidebar_width(
        &self,
        current: u16,
        panes: impl Iterator<Item = String>,
        pane_inset: u16,
    ) -> Option<u16> {
        let font = self.font.as_ref()?;
        let needed = |text: &str, inset: u16| {
            let measured = text_width(font, text)?.ceil() as u16;
            Some(inset.saturating_add(measured))
        };
        let mut widest = 0;
        for entry in &self.slots {
            let inset = current.saturating_sub(entry.width as u16);
            widest = widest.max(needed(&entry.header, inset)?);
        }
        for name in panes {
            widest = widest.max(needed(&name, pane_inset)?);
        }
        (widest > 0).then_some(widest)
    }

    pub(super) fn labels(&mut self, mode: TabNumbers) -> Vec<(String, Option<usize>)> {
        let labels = self.fitted_labels();
        let mut numbered = vec![mode == TabNumbers::Always; labels.len()];
        if mode == TabNumbers::Duplicates && labels.len() > 1 {
            // Keep twins numbered through changes to pins, progress or alerts.
            // Also catch distinct names that still collide after shortening.
            let mut titles = BTreeMap::new();
            let mut visible = BTreeMap::new();
            for (index, (entry, label)) in self.slots.iter().zip(&labels).enumerate() {
                for other in [
                    titles.insert(entry.title(), index),
                    visible.insert(label, index),
                ]
                .into_iter()
                .flatten()
                {
                    numbered[other] = true;
                    numbered[index] = true;
                }
            }
        }
        labels
            .into_iter()
            .enumerate()
            .map(|(i, label)| {
                if !numbered[i] {
                    return (label, None);
                }
                let entry = &mut self.slots[i];
                let width = entry.width;
                let header = entry.numbered(i + 1, label, |s| {
                    self.font.as_ref().is_none_or(|font| fits(font, width, s))
                });
                (header, Some(i + 1))
            })
            .collect()
    }

    fn fitted_labels(&mut self) -> Vec<String> {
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
                let prefix = entry.fitted_prefix();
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
    fn numbers_use_strip_positions_and_disappear_when_a_twin_is_renamed() {
        let mut captions = Captions::default();
        captions.slots.resize_with(4, Entry::default);
        for (i, (header, title)) in [
            ("dev", "dev"),
            ("📌 shell", "shell"),
            ("build", "build"),
            ("12% · shell", "shell"),
        ]
        .into_iter()
        .enumerate()
        {
            captions.measure(i, header.into(), title, 140, None);
        }
        let shown = captions.labels(TabNumbers::Duplicates);
        assert_eq!(shown[0], ("dev".into(), None));
        assert_eq!(shown[1], ("2 · 📌 shell".into(), Some(2)));
        assert_eq!(shown[2], ("build".into(), None));
        assert_eq!(shown[3], ("4 · 12% · shell".into(), Some(4)));
        assert_eq!(
            captions.labels(TabNumbers::Always)[2],
            ("3 · build".into(), Some(3))
        );
        assert_eq!(
            captions.labels(TabNumbers::Never)[1],
            ("📌 shell".into(), None)
        );
        captions.measure(3, "prod".into(), "prod", 140, None);
        assert!(
            captions
                .labels(TabNumbers::Duplicates)
                .iter()
                .all(|(_, n)| n.is_none())
        );
        // Simulate a remaining collision between different shortened titles.
        captions.slots[3].visible = "dev".into();
        assert_eq!(
            captions.labels(TabNumbers::Duplicates)[3],
            ("4 · dev".into(), Some(4))
        );
        assert_eq!(captions.slots[3].title(), "prod");
    }

    #[test]
    fn numbered_titles_reserve_space_for_the_position_and_reuse_layout() {
        let title = "admin@west.conclav.dev";
        let mut entry = Entry {
            header: title.into(),
            title_len: title.len(),
            ..Entry::default()
        };
        let label = entry.numbered(12, title.into(), |s| s.graphemes(true).count() <= 13);
        assert!(label.starts_with("12 · a") && label.ends_with(".dev"));
        assert_eq!(label.graphemes(true).count(), 13);
        assert_eq!(
            entry.numbered(12, title.into(), |_| panic!("measured again")),
            label
        );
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
    fn fit_measures_the_original_text_with_each_rows_actual_controls_and_scale() {
        let mut captions = Captions::default();
        let title = "admin@western-database-server.conclav.dev";
        let measure = |captions: &mut Captions, scale, budget| {
            captions.prepare(1, scale);
            captions.measure(0, title.into(), title, budget, None);
            assert_ne!(captions.slots[0].visible, title);
            captions.sidebar_width(240, std::iter::empty(), 84).unwrap()
        };
        let regular = measure(&mut captions, 1.0, 174);
        let split = measure(&mut captions, 1.0, 144);
        assert!(regular > 240);
        assert_eq!(split, regular + 30);
        let long_pane = format!("{title} — long pane name");
        assert!(
            captions
                .sidebar_width(240, std::iter::once(long_pane), 84)
                .unwrap()
                > split
        );
        assert!(measure(&mut captions, 1.5, 144) > split);
    }

    #[test]
    fn compact_activity_keeps_host_endings_and_existing_decorations() {
        use ActivityKind::*;
        for (kind, label, short) in [
            (Waiting, "Needs approval", "?"),
            (Error, "Error 42%", "!"),
            (Paused, "Paused 37%", "Ⅱ"),
            (Working, "In progress", "▶"),
            (Working, "32%", "32%"),
            (Done, "Done", "✓"),
        ] {
            let activity = Activity {
                kind,
                label: label.into(),
            };
            let title = "admin@west.conclav.dev";
            let header = format!("• 2  📌 🔴 {label} · {title}");
            let compact = compact_prefix(&header, title, &activity).unwrap();
            assert_eq!(compact, format!("• 2  📌 🔴 {short} "));
            let mut entry = Entry {
                compact_prefix: Some(compact),
                header: header.clone(),
                title_len: title.len(),
                ..Entry::default()
            };
            let caption = entry.numbered(2, header, |s| s.graphemes(true).count() <= 23);
            assert!(
                caption.starts_with(&format!("2 · • 2  📌 🔴 {short} ")),
                "{caption}"
            );
            assert!(caption.ends_with(".dev"), "{caption}");
            assert_eq!(entry.title(), title);
            assert_eq!(
                compact_prefix("Done · host", "Done · host", &activity),
                None
            );
        }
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
