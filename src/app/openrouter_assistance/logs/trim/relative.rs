//! Transform only numbered rows in the current preview. Missing timestamps,
//! edited messages and wholly withheld rows must never be refilled from SSH.
use super::*;
use chrono::{DateTime, Utc};
use w11term::ssh::health::log_snapshot::Clock;
use w11term::ssh::health::log_snapshot::text::{leading_timestamp, without_timestamp};

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct RelativeTime {
    tab: TabId,
    sequence: u64,
    turns: usize,
    view: u64,
}

fn signed_seconds(delta: chrono::TimeDelta) -> String {
    let absolute = delta.abs();
    let seconds = absolute.num_seconds();
    let nanos = absolute.subsec_nanos();
    let sign = if delta < chrono::TimeDelta::zero() {
        "-"
    } else {
        "+"
    };
    if nanos == 0 {
        format!("{sign}{seconds}s")
    } else {
        let digits = format!("{nanos:09}");
        format!("{sign}{seconds}.{}s", digits.trim_end_matches('0'))
    }
}

impl Draft<'_> {
    fn has_clock(&self) -> bool {
        self.header[2] == Clock::Original.label() || self.header[2] == Clock::Windows.label()
    }

    fn relative(&self, sample: DateTime<Utc>, age: u64) -> Option<String> {
        if !self.has_clock() {
            return None;
        }
        let mut seen = false;
        let mut rows = Vec::with_capacity(self.rows.len());
        for &row in &self.rows {
            let (number, body) = row.split_once(": ")?;
            let Some(time) = leading_timestamp(body.as_bytes()) else {
                rows.push(row.to_owned());
                continue;
            };
            let offset = signed_seconds(time.to_utc() - sample);
            let message = without_timestamp(body);
            rows.push(format!("{number}: [{offset}] {message}"));
            seen = true;
        }
        if !seen {
            return None;
        }
        let mut header = self.header.clone();
        let clock = format!(
            "Signed offsets from the last observation in {} · Negative means earlier, positive means later. Peak time is unknown.",
            health::review_offset(age)
        );
        header[2] = &clock;
        let text = format!("{}\r\r{}", header.join("\r"), rows.join("\r"));
        (text.len() <= openrouter::MAX_INPUT).then_some(text)
    }
}

impl PageState {
    pub(in crate::app::openrouter_assistance) fn relative_log_time(
        &self,
        tab: TabId,
        app: &TerminalApp,
    ) -> Option<RelativeTime> {
        let CapturedOutput::HealthLog(source) = self.staged_output.as_ref()? else {
            return None;
        };
        if !self.linked_interval_log(app)
            || !self.conversation_visible()
            || !self
                .redaction
                .as_ref()
                .is_some_and(redaction::Editor::targets_preview)
            || self.redaction_pending()
            || app.reviewed_log_range()?.0 != source.view
        {
            return None;
        }
        let draft = self.log_draft()?;
        if !draft.has_clock()
            || !draft.rows.iter().any(|row| {
                row.split_once(": ")
                    .and_then(|(_, text)| leading_timestamp(text.as_bytes()))
                    .is_some()
            })
        {
            return None;
        }
        Some(RelativeTime {
            tab,
            sequence: self.sequence,
            turns: self.turns.len(),
            view: source.view,
        })
    }
}

impl TerminalApp {
    pub(in crate::app::openrouter_assistance) fn use_relative_log_time(
        &mut self,
        target: RelativeTime,
    ) {
        let Some(Page::OpenRouter(page)) = self.tabs.active().map(|tab| &tab.page) else {
            return;
        };
        if self.tabs.active_id() != Some(target.tab)
            || page.relative_log_time(target.tab, self) != Some(target)
        {
            return;
        }
        let Some((sample, age)) = self.interval_log_anchor() else {
            return;
        };
        let edited = page
            .log_draft()
            .and_then(|draft| draft.relative(sample, age));
        if let Some(page) = self.openrouter_page(target.tab)
            && let Some(editor) = page.redaction.as_mut()
            && let Some(Attachment::HealthLog { health_log }) = page.attachment.as_mut()
        {
            if let Some(text) = edited {
                page.review = None;
                editor.replace_log(health_log, text);
                page.status = None;
            } else {
                page.status =
                    Some("Trim the log context before converting timestamps to offsets.".into());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_only_leading_timestamps_and_preserves_edited_rows_through_trimming() {
        let origin = DateTime::parse_from_rfc3339("2026-11-01T01:00:00-08:00")
            .unwrap()
            .to_utc();
        let text = concat!(
            "Health log 2 · System journal\r\nSelected log line 9\r\nOriginal log timestamps\r\nPage excerpt, lines 7–11.\r\n\r\n",
            "7: 2026-11-01T01:59:59.999999999-07:00 [redacted]\r\n",
            "8: [withheld here]\r\n",
            "9: [2026-11-01 09:00:00+0000] same instant\r\n",
            "10: 2026-11-01T09:00:10.050Z retry\r\n",
            "11: note 2026-11-01T09:01:00Z keep embedded date"
        );
        let converted = Draft::parse(text).unwrap().relative(origin, 15).unwrap();
        assert!(converted.contains("15 s before latest [interval:15]"));
        assert!(converted.contains("7: [-0.000000001s] [redacted]"));
        assert!(converted.contains("8: [withheld here]"));
        assert!(converted.contains("9: [+0s] same instant"));
        assert!(converted.contains("10: [+10.05s] retry"));
        assert!(converted.contains("11: note 2026-11-01T09:01:00Z keep embedded date"));
        let draft = Draft::parse(&converted).unwrap();
        assert!(draft.relative(origin, 15).is_none());
        let trimmed = draft.trim(0).unwrap();
        assert!(trimmed.ends_with("\r\r9: [+0s] same instant"));
        assert!(trimmed.contains("[interval:15]") && !trimmed.contains("2026"));
    }

    #[test]
    fn skips_unzoned_timestamps_custom_headers_and_oversized_conversions() {
        let sample = DateTime::from_timestamp(0, 0).unwrap();
        let text = "Health log 1 · Kernel journal\nSelected log line 4\nLog timestamps in Windows local time\nPage excerpt, line 4.\n\n4: 2026-01-01 12:30:00 no zone";
        let convert = |input: &str| Draft::parse(input)?.relative(sample, 0);
        assert!(convert(text).is_none());
        let with_zone = text.replace(" no zone", "+00:00 event");
        assert!(convert(&with_zone).is_some());
        assert!(convert(&with_zone.replace("Log timestamps", "Edited clock")).is_none());
        let padded = format!(
            "{with_zone}{}",
            "x".repeat(openrouter::MAX_INPUT - with_zone.len())
        );
        assert!(convert(&padded).is_none());
    }
}
