//! Resolve a position against the pane as it was when the picker opened.
use super::*;
use clipboard_paste::Origin;

impl TerminalApp {
    pub(in crate::app) fn position_view(&self, origin: Origin) -> Option<ScrollbackView> {
        let Page::Terminal(tab) = &self.tabs.active()?.page else {
            return None;
        };
        if self.paste_origin() != Some(origin) || !tab.find_available() || tab.find.open {
            return None;
        }
        let frame = tab.session.frames.load();
        if frame.connection_generation != origin.connection {
            return None;
        }
        frame.scrollback_view()
    }
}

pub(super) fn range_hint(view: ScrollbackView) -> String {
    format!(
        "Opened at {} rows above live · Range 0–{} · 0% oldest · 100% live",
        view.live.abs_diff(view.top),
        view.live.abs_diff(view.oldest)
    )
}

// The scrollbar runs from oldest to newest. Offsets count in the other direction.
fn percentage(depth: usize, percent: usize) -> usize {
    depth - ((depth as u128 * percent as u128 + 50) / 100) as usize
}

fn resolve(text: &str, depth: usize, current: usize) -> Option<usize> {
    let number = |s: &str| {
        if !s.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        s.parse::<usize>().ok()
    };
    let offset = if let Some(s) = text.strip_suffix('%') {
        let percent = number(s)?;
        if percent > 100 {
            return None;
        }
        percentage(depth, percent)
    } else if let Some(s) = text.strip_prefix('-') {
        current.checked_add(number(s)?)?
    } else if let Some(s) = text.strip_prefix('+') {
        current.checked_sub(number(s)?)?
    } else {
        number(text)?
    };
    (offset <= depth).then_some(offset)
}

pub(super) fn retained(
    offered: ScrollbackView,
    current: ScrollbackView,
    top: Option<isize>,
) -> bool {
    offered.same_screen(&current)
        && top.is_none_or(|row| (current.oldest..=current.live).contains(&row))
}

pub(in crate::app) fn rows(
    query: &str,
    origin: Origin,
    offered: ScrollbackView,
    current: Option<ScrollbackView>,
) -> Vec<Row> {
    let depth = offered.live.abs_diff(offered.oldest);
    let row = |offset: usize, chord: String| {
        // Only an explicit live destination follows new output. All other
        // choices stay on the same physical row as the buffer grows.
        let top = (offset != 0).then(|| offered.live.saturating_sub_unsigned(offset));
        let enabled = current.is_some_and(|view| retained(offered, view, top));
        Row {
            id: CommandId::GoToScrollbackPosition(origin, offered, top),
            label: match offset {
                0 => "Follow live output".into(),
                1 => "1 row above live".into(),
                _ => format!("{offset} rows above live"),
            },
            chord: if enabled {
                chord
            } else {
                "Position expired".into()
            },
            enabled,
        }
    };
    let query = query.trim();
    if !query.is_empty() {
        return resolve(query, depth, offered.live.abs_diff(offered.top))
            .into_iter()
            .map(|offset| row(offset, "Enter".into()))
            .collect();
    }
    let mut choices = Vec::new();
    for percent in [0, 25, 50, 75, 100] {
        let offset = percentage(depth, percent);
        if percent != 100 && offset == 0 {
            continue;
        }
        let choice = row(offset, format!("{percent}%"));
        if choices.last().is_none_or(|last: &Row| last.id != choice.id) {
            choices.push(choice);
        }
    }
    choices
}

#[cfg(test)]
mod tests {
    use super::*;
    use w11term::terminal::{Snapshot, create};
    use wezterm_term::TerminalSize;

    #[test]
    fn scrollback_position_distinguishes_offsets_percentages_and_relative_steps() {
        for (query, expected) in [
            ("0", 0),
            ("200", 200),
            ("27", 27),
            ("+5", 22),
            ("-5", 32),
            ("0%", 200),
            ("25%", 150),
            ("50%", 100),
            ("100%", 0),
        ] {
            assert_eq!(resolve(query, 200, 27), Some(expected), "{query}");
        }
        for invalid in [
            "",
            "201",
            "+28",
            "-174",
            "101%",
            "3.5%",
            "++1",
            "+3%",
            "-0%",
            "4 rows",
            "-",
            "4 2",
            "18446744073709551616",
        ] {
            assert_eq!(resolve(invalid, 200, 27), None, "{invalid}");
        }
        assert_eq!(resolve("50%", 5, 0), Some(2));
        assert_eq!(resolve("-1", usize::MAX, usize::MAX), None);
        assert_eq!(resolve("100%", usize::MAX, 0), Some(0));
    }

    #[test]
    fn scrollback_position_keeps_rows_stable_and_rejects_stale_previews() {
        let (tx, _) = tokio::sync::mpsc::unbounded_channel();
        let mut terminal = create(
            TerminalSize {
                cols: 20,
                rows: 4,
                ..Default::default()
            },
            tx,
        );
        terminal.advance_bytes(b"x\r\n".repeat(100));
        let mut frame = Snapshot::capture(&terminal, None, 1, 5, String::new(), 0);
        let origin = Origin {
            pane: 1,
            group: 1,
            connection: frame.connection_generation,
        };
        let initial = frame.scrollback_view().unwrap();
        let options = |query, current| rows(query, origin, initial, Some(current));
        let mut grown = initial;
        grown.live += 20;
        let selected = options(" 27 ", grown);
        assert!(selected[0].enabled);
        assert_eq!(
            selected[0].id,
            CommandId::GoToScrollbackPosition(origin, initial, Some(initial.live - 27))
        );
        assert_eq!(
            options("100%", grown)[0].id,
            CommandId::GoToScrollbackPosition(origin, initial, None)
        );
        assert_eq!(options("+2", grown)[0].label, "3 rows above live");
        assert!(options("999", grown).is_empty());
        grown.oldest = initial.live - 26;
        assert!(!options("27", grown)[0].enabled);
        assert!(options("26", grown)[0].enabled);
        frame.connection_generation += 1;
        assert!(!options("0", frame.scrollback_view().unwrap())[0].enabled);
        let mut tiny = initial;
        tiny.oldest = tiny.live - 1;
        tiny.top = tiny.live;
        let choices = rows("", origin, tiny, Some(tiny));
        assert_eq!(choices.len(), 2);
        assert_eq!(
            (choices[0].chord.as_str(), choices[1].chord.as_str()),
            ("0%", "100%")
        );
    }
}
