//! A reference belongs to one paused reader and survives filter and history changes.
use super::*;
use chrono::FixedOffset;
use w11term::ssh::health::log_snapshot::text::leading_timestamp;

pub(super) type Stamp = DateTime<FixedOffset>;

pub(super) fn stamp(text: &str) -> Option<Stamp> {
    leading_timestamp(text.as_bytes())
}

#[derive(Clone, Copy)]
pub(super) struct Reference {
    // Absolute, zero-based, including earlier lines omitted from a live tail.
    pub(super) line: usize,
    pub(super) at: Stamp,
}

impl Reference {
    pub(super) fn difference(&self, time: Option<Stamp>) -> String {
        let Some(time) = time else {
            return "—".into();
        };
        let delta = time.signed_duration_since(self.at);
        if delta.is_zero() {
            return "0 s".into();
        }
        let sign = if time < self.at { "−" } else { "+" };
        let elapsed = delta.abs();
        let seconds = elapsed.num_seconds();
        let fraction = elapsed.subsec_nanos();
        if fraction == 0 {
            format!("{sign}{seconds} s")
        } else {
            let digits = format!("{fraction:09}");
            format!("{sign}{seconds}.{} s", digits.trim_end_matches('0'))
        }
    }

    pub(super) fn column(&self, rows: &[Row]) -> Vec<String> {
        let values: Vec<_> = rows.iter().map(|row| self.difference(row.time)).collect();
        let width = values.iter().map(|s| s.chars().count()).max().unwrap_or(0);
        values.iter().map(|s| format!("{s:>width$}  ")).collect()
    }

    pub(super) fn jump(&self, snapshot: &Snapshot) -> Option<Read> {
        let line = self.line.checked_sub(snapshot.first)?;
        (line < snapshot.len()).then_some(Read::Jump(Jump::Line(line)))
    }

    pub(super) fn controls(&self, reader: &Reader, ctx: &ViewContext<Reader>) -> View {
        let label = format!("Time from line {}", self.line + 1);
        StackPanel::new()
            .grid_row(2)
            .grid_column_span(3)
            .orientation(Orientation::Horizontal)
            .spacing(8.0)
            .children((
                Button::new()
                    .automation_name("Go to time reference")
                    .is_enabled(reader.pending.is_none())
                    .on_click(ctx.callback(|_| Edit::ReferenceLine))
                    .content(
                        TextBlock::new()
                            .text(label)
                            .tooltip_with(title_tools::below(
                                "Show the reference entry in context",
                            )),
                    ),
                caption(&self.at.to_rfc3339()).vertical_alignment(VerticalAlignment::Center),
                title_tools::button("Clear time reference")
                    .on_click(ctx.callback(|_| Edit::ClearReference))
                    .content(
                        FontIcon::new()
                            .glyph("\u{e711}")
                            .tooltip_with(title_tools::below("Hide elapsed times")),
                    ),
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elapsed_time_compares_instants_across_a_repeated_hour_and_keeps_fractions() {
        let at = stamp("[2026-11-01T01:59:59.999999999-0700] start").unwrap();
        let reference = Reference { line: 7, at };
        for (text, expected) in [
            ("2026-11-01T01:00:00-08:00 end", "+0.000000001 s"),
            ("2026-11-01T08:59:59.999999999Z", "0 s"),
            ("2026-11-01T08:59:59.874999999Z previous", "−0.125 s"),
            ("2026-11-02T08:59:59.999999999Z next", "+86400 s"),
            ("2026-11-01T01:59:59 no offset", "—"),
            ("message without a timestamp", "—"),
        ] {
            assert_eq!(reference.difference(stamp(text)), expected);
        }
    }

    #[test]
    fn timing_retains_the_original_clock_when_the_match_preview_loses_its_prefix() {
        let text = format!("2026-11-01T01:00:02Z {}needle", "x".repeat(6000));
        let row = Row::new(1, text.as_str().into(), Some(text.len() - 6..text.len()));
        assert!(row.text.starts_with('…'));
        let reference = Reference {
            line: 8,
            at: stamp("2026-11-01T01:00:00Z").unwrap(),
        };
        assert_eq!(reference.column(&[row]), ["+2 s  "]);
        let snapshot = Snapshot::from_recent(RecentLogSnapshot {
            text: "first\nsecond".into(),
            dropped: 7,
            shortened: false,
        });
        assert!(matches!(
            reference.jump(&snapshot),
            Some(Read::Jump(Jump::Line(1)))
        ));
        assert!(
            Reference {
                line: 6,
                ..reference
            }
            .jump(&snapshot)
            .is_none()
        );
    }
}
