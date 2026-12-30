use super::text_preview::{PreviewLimit, read_local_bytes};
use super::*;
use std::io::Write;

const FORMAT: &str = "w11term-file-comparison";
const PANE_FORMAT: &str = "w11term-pane-comparison";
const VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PaneTextSide {
    Before,
    After,
}

const MAX_LABEL_BYTES: usize = 128 * 1024;
// JSON can expand each byte by a factor of six when escaping a control character.
const LIMIT: PreviewLimit = PreviewLimit {
    bytes: 5 * 1024 * 1024,
    name: "File comparison",
    limit: "the 5 MiB file comparison limit",
};

/// Shared by the Windows viewer and control pipe. Keep CR, LF and CRLF
/// separators attached to their lines for exact matching and line numbering.
pub fn comparison_lines(text: &str) -> impl Iterator<Item = &str> {
    let mut start = 0;
    let mut endings = text.match_indices(['\r', '\n']).peekable();
    std::iter::from_fn(move || {
        if start == text.len() {
            return None;
        }
        let end = match endings.next() {
            Some((index, "\r"))
                if endings
                    .next_if(|(next, sep)| *next == index + 1 && *sep == "\n")
                    .is_some() =>
            {
                index + 2
            }
            Some((index, _)) => index + 1,
            None => text.len(),
        };
        let line = &text[start..end];
        start = end;
        Some(line)
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct TextDifference {
    pub line: usize,
    pub reason: &'static str,
}

/// Comparison keys borrow their original lines. Archives and change reports
/// can always use the unmodified sources, regardless of the chosen options.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextComparison {
    pub ignore_line_endings: bool,
    pub ignore_timestamps: bool,
}

impl TextComparison {
    pub fn line_key(self, line: &str) -> (&str, &str) {
        let body = line.trim_end_matches(['\r', '\n']);
        let ending = if self.ignore_line_endings {
            ""
        } else {
            &line[body.len()..]
        };
        let message = if self.ignore_timestamps {
            crate::ssh::health::log_snapshot::text::without_timestamp(body)
        } else {
            body
        };
        (message, ending)
    }

    pub fn first_difference(self, before: &str, after: &str) -> Option<TextDifference> {
        let mut first = comparison_lines(before);
        let mut second = comparison_lines(after);
        for line in 1usize.. {
            let reason = match (first.next(), second.next()) {
                (None, None) => return None,
                (Some(_), None) => "missing-line",
                (None, Some(_)) => "extra-line",
                (Some(left), Some(right)) if left == right => continue,
                (Some(left), Some(right)) => {
                    let (left, left_end) = self.line_key(left);
                    let (right, right_end) = self.line_key(right);
                    if left != right {
                        "content"
                    } else if left_end != right_end {
                        "line-ending"
                    } else {
                        continue;
                    }
                }
            };
            return Some(TextDifference { line, reason });
        }
        None
    }
}

/// Report the first differing logical line without putting its contents on
/// stdout. Exact comparison includes line endings and the final newline.
pub fn first_text_difference(
    before: &str,
    after: &str,
    ignore_endings: bool,
) -> Option<TextDifference> {
    TextComparison {
        ignore_line_endings: ignore_endings,
        ..Default::default()
    }
    .first_difference(before, after)
}

/// Two captured text previews and their display labels in a self-contained file.
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComparisonArchive {
    format: String,
    version: u32,
    before: Snapshot,
    after: Snapshot,
    // Missing in older archives. A null element is a recorded unknown status.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    command_exit_codes: Option<[Option<i32>; 2]>,
    // A missing marker leaves that side unknown. Zero is a measured duration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    command_durations_ms: Option<[Option<u64>; 2]>,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Snapshot {
    label: String,
    text: String,
}

impl ComparisonArchive {
    pub fn new(before: (String, String), after: (String, String)) -> Result<Self> {
        Self::from_snapshots(FORMAT, before, after, None, None)
    }

    fn from_snapshots(
        format: &str,
        before: (String, String),
        after: (String, String),
        command_exit_codes: Option<[Option<i32>; 2]>,
        command_durations_ms: Option<[Option<u64>; 2]>,
    ) -> Result<Self> {
        let archive = Self {
            format: format.into(),
            version: VERSION,
            command_exit_codes,
            command_durations_ms,
            before: Snapshot {
                label: before.0,
                text: before.1,
            },
            after: Snapshot {
                label: after.0,
                text: after.1,
            },
        };
        archive.validate()?;
        Ok(archive)
    }

    pub fn open(path: &Path) -> Result<Self> {
        let bytes = read_local_bytes(path, &LIMIT)?;
        let archive: Self =
            serde_json::from_slice(&bytes).context("Invalid saved file comparison")?;
        archive.validate()?;
        Ok(archive)
    }

    pub fn pane_text(before: (String, String), after: (String, String)) -> Result<Self> {
        Self::from_snapshots(PANE_FORMAT, before, after, None, None)
    }

    pub fn is_pane_text(&self) -> bool {
        self.format == PANE_FORMAT
    }

    /// Keep command lines, endpoint labels and directories out of the file.
    /// Each tuple carries the source pane, its generation and the frozen run.
    pub fn command_output(
        before: (u64, u64, &wezterm_term::CompletedCommand),
        after: (u64, u64, &wezterm_term::CompletedCommand),
    ) -> Result<Self> {
        Self::from_snapshots(
            PANE_FORMAT,
            Self::command_snapshot("Reference", before)?,
            Self::command_snapshot("Current", after)?,
            Some([before.2.exit_code, after.2.exit_code]),
            Some([before.2.timing.duration_ms, after.2.timing.duration_ms]),
        )
    }

    fn command_snapshot(
        name: &str,
        (pane, generation, entry): (u64, u64, &wezterm_term::CompletedCommand),
    ) -> Result<(String, String)> {
        let text = entry
            .output
            .as_deref()
            .map_err(|&reason| anyhow::Error::msg(reason))?;
        ensure!(
            text.len() <= TEXT_PREVIEW_MAX_BYTES,
            "Command {} exceeds 256 KiB. Save full differences or export the command separately.",
            entry.id
        );
        let status = entry
            .exit_code
            .map_or_else(|| "status unknown".into(), |code| format!("exit {code}"));
        let label = format!(
            "{name} · Pane {pane} · Connection {generation} · Capture {} · {status}",
            entry.id
        );
        Ok((label, text.to_owned()))
    }

    /// Unlike a screen capture, a command can legitimately produce no text.
    /// Never use a file's labels to infer command metadata or source identity.
    pub fn command_side(&self, side: PaneTextSide) -> Result<(&str, Option<i32>)> {
        ensure!(
            self.is_pane_text(),
            "Choose a saved command or pane comparison"
        );
        Ok(match side {
            PaneTextSide::Before => (
                self.before().1,
                self.command_exit_codes.and_then(|codes| codes[0]),
            ),
            PaneTextSide::After => (
                self.after().1,
                self.command_exit_codes.and_then(|codes| codes[1]),
            ),
        })
    }

    pub fn compare_with_command(
        &self,
        side: PaneTextSide,
        after: (u64, u64, &wezterm_term::CompletedCommand),
    ) -> Result<Self> {
        let (text, code) = self.command_side(side)?;
        let name = match side {
            PaneTextSide::Before => "First saved capture",
            PaneTextSide::After => "Second saved capture",
        };
        let status = match (self.command_exit_codes, code) {
            (None, _) => "text only".to_owned(),
            (_, Some(code)) => format!("exit {code}"),
            (_, None) => "status unknown".to_owned(),
        };
        Self::from_snapshots(
            PANE_FORMAT,
            (format!("Reference · {name} · {status}"), text.to_owned()),
            Self::command_snapshot("Current", after)?,
            self.command_exit_codes.map(|_| [code, after.2.exit_code]),
            Some([self.command_duration_ms(side), after.2.timing.duration_ms]),
        )
    }

    /// A text file has no shell status. Only record a pair of statuses if
    /// the caller supplied an explicit expectation for the reference.
    pub fn command_with_file(
        text: String,
        expected_exit_code: Option<i32>,
        after: (u64, u64, &wezterm_term::CompletedCommand),
    ) -> Result<Self> {
        let status = expected_exit_code.map_or_else(
            || "text only".to_owned(),
            |code| format!("expected exit {code}"),
        );
        Self::from_snapshots(
            PANE_FORMAT,
            (format!("Reference · Local text file · {status}"), text),
            Self::command_snapshot("Current", after)?,
            expected_exit_code.map(|code| [Some(code), after.2.exit_code]),
            Some([None, after.2.timing.duration_ms]),
        )
    }

    pub fn command_exit_codes(&self) -> Option<[Option<i32>; 2]> {
        self.command_exit_codes
    }

    pub fn command_durations_ms(&self) -> Option<[Option<u64>; 2]> {
        self.command_durations_ms
    }

    pub fn command_duration_ms(&self, side: PaneTextSide) -> Option<u64> {
        let [before, after] = self.command_durations_ms?;
        match side {
            PaneTextSide::Before => before,
            PaneTextSide::After => after,
        }
    }

    /// Reuse a capture as text only. An imported label is untrusted display
    /// text, never a pane ID or a file path to resolve.
    pub fn pane_reference(
        &self,
        side: PaneTextSide,
        saved: bool,
    ) -> Result<(String, &str), &'static str> {
        if !self.is_pane_text() {
            return Err("Only pane comparisons can supply a pane text reference.");
        }
        let ((label, text), prefix) = match side {
            PaneTextSide::Before => (self.before(), "Reference · "),
            PaneTextSide::After => (self.after(), "Current · "),
        };
        if text.trim().is_empty() {
            return Err("The capture contains no visible text.");
        }
        // Repeated use must not accumulate prefixes or double-escape labels.
        let label = label.strip_prefix(prefix).unwrap_or(label);
        let label = if saved {
            let source = label.strip_prefix("Saved · ").unwrap_or(label);
            format!(
                "Saved · {}",
                crate::diagnostic_text::path_preview(source, 160)
            )
        } else {
            label.to_owned()
        };
        Ok((label, text))
    }

    pub fn before(&self) -> (&str, &str) {
        (&self.before.label, &self.before.text)
    }

    pub fn after(&self) -> (&str, &str) {
        (&self.after.label, &self.after.text)
    }

    /// Publish a complete archive without replacing an existing file.
    pub fn save_new(&self, path: &Path) -> Result<()> {
        crate::transcript::save_with(path, false, |file| {
            self.write(file).map_err(std::io::Error::other)
        })
    }

    pub fn write(&self, output: impl Write) -> Result<()> {
        self.validate()?;
        serde_json::to_writer(output, self).context("Writing the saved file comparison")
    }

    fn validate(&self) -> Result<()> {
        ensure!(
            self.format == FORMAT || self.is_pane_text(),
            "This is not a w11term file comparison"
        );
        ensure!(
            self.version == VERSION,
            "Unsupported file comparison version {}",
            self.version
        );
        ensure!(
            self.command_exit_codes.is_none() || self.is_pane_text(),
            "File comparisons cannot contain command exit codes"
        );
        if let Some(durations) = self.command_durations_ms {
            ensure!(
                self.is_pane_text(),
                "File comparisons cannot contain command durations"
            );
            // Either direction of a signed millisecond delta must fit in i64.
            ensure!(
                durations
                    .into_iter()
                    .flatten()
                    .all(|ms| i64::try_from(ms).is_ok()),
                "Command duration exceeds the supported range"
            );
        }
        for snapshot in [&self.before, &self.after] {
            ensure!(
                !snapshot.label.is_empty()
                    && snapshot.label.len() <= MAX_LABEL_BYTES
                    && !snapshot.label.contains('\0'),
                "Invalid file comparison source label"
            );
            ensure!(
                snapshot.text.len() <= TEXT_PREVIEW_MAX_BYTES && !snapshot.text.contains('\0'),
                "File comparison snapshots must be text of at most 256 KiB without NUL bytes"
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamp_matching_keeps_body_spacing_line_numbers_and_endings() {
        let options = TextComparison {
            ignore_timestamps: true,
            ..Default::default()
        };
        let left = "[2026-11-01T01:30:00.125-07:00] ready\r\n2026-11-01 01:30:00-0800\t雪\n";
        assert_eq!(
            options.first_difference(left, "2026-11-01T09:30:00Z ready\r\n雪\n"),
            None
        );
        for (right, reason) in [
            ("ready\r\n雪\r", "line-ending"),
            ("ready\r\n 雪\n", "content"),
            ("ready\r\n", "missing-line"),
        ] {
            assert_eq!(
                options.first_difference(left, right),
                Some(TextDifference { line: 2, reason })
            );
        }
        assert_eq!(
            options.first_difference("2026-10-11T00:00:00Z\r\n", "\r\n"),
            None
        );
        for prefix in [
            "2026-02-30T00:00:00Z ",
            "2026-10-11 00:00:00 ",
            "id=2026-10-11T00:00:00Z ",
            "[2026-10-11T00:00:00Z ",
            "2026-10-11T00:00:00Z",
        ] {
            let text = format!("{prefix}ready");
            assert_eq!(options.line_key(&text).0, text);
        }
    }

    #[test]
    fn archive_round_trips_exact_snapshots_and_source_labels() -> Result<()> {
        let archive = ComparisonArchive::new(
            (
                "Reference  host-a /a\nfile".into(),
                "\u{feff}header\r\n旧\r".into(),
            ),
            ("Current preview  host-b /other".into(), "header\n新".into()),
        )?;
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("comparison.w11diff");
        archive.write(std::fs::File::create(&path)?)?;
        let loaded = ComparisonArchive::open(&path)?;
        assert_eq!(
            loaded.before(),
            ("Reference  host-a /a\nfile", "\u{feff}header\r\n旧\r")
        );
        assert_eq!(
            loaded.after(),
            ("Current preview  host-b /other", "header\n新")
        );
        assert_eq!(loaded, archive);
        Ok(())
    }

    fn command(duration_ms: Option<u64>) -> wezterm_term::CompletedCommand {
        wezterm_term::CompletedCommand {
            id: 5,
            start_token: None,
            finished_at: std::time::Instant::now(),
            timing: wezterm_term::CommandTiming {
                duration_ms,
                ..Default::default()
            },
            command: Some("not archived".into()),
            reported_directory: Some("file:///private".into()),
            output: Ok("a\r\n\r\n雪\n".into()),
            exit_code: None,
        }
    }

    #[test]
    fn command_archive_preserves_blank_lines_and_rejects_oversize_without_clipping() {
        let mut entry = command(None);
        let archive = ComparisonArchive::command_output((2, 3, &entry), (4, 0, &entry)).unwrap();
        assert_eq!(archive.command_durations_ms(), Some([None, None]));
        assert_eq!(
            archive.before(),
            (
                "Reference · Pane 2 · Connection 3 · Capture 5 · status unknown",
                "a\r\n\r\n雪\n"
            )
        );
        assert_eq!(archive.after().1, "a\r\n\r\n雪\n");
        entry.output = Ok("x".repeat(TEXT_PREVIEW_MAX_BYTES + 1));
        assert!(ComparisonArchive::command_output((2, 3, &entry), (4, 0, &entry)).is_err());
    }

    #[test]
    fn command_times_round_trip_and_follow_the_selected_reference() -> Result<()> {
        let pair = ComparisonArchive::command_output(
            (1, 1, &command(Some(0))),
            (2, 1, &command(Some(420))),
        )?;
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("captures.w11diff");
        pair.write(std::fs::File::create(&path)?)?;
        let reopened = ComparisonArchive::open(&path)?;
        assert_eq!(reopened.command_durations_ms(), Some([Some(0), Some(420)]));
        assert_eq!(reopened, pair);
        for (side, expected) in [(PaneTextSide::Before, 0), (PaneTextSide::After, 420)] {
            let chained = reopened.compare_with_command(side, (3, 1, &command(None)))?;
            assert_eq!(chained.command_durations_ms(), Some([Some(expected), None]));
        }
        let file = ComparisonArchive::command_with_file(
            "reference".into(),
            None,
            (4, 1, &command(Some(31))),
        )?;
        assert_eq!(file.command_exit_codes(), None);
        assert_eq!(file.command_durations_ms(), Some([None, Some(31)]));
        let reused = file.compare_with_command(PaneTextSide::After, (5, 1, &command(Some(0))))?;
        assert_eq!(reused.command_durations_ms(), Some([Some(31), Some(0)]));
        Ok(())
    }

    #[test]
    fn old_command_archives_never_infer_times_from_labels_or_exit_codes() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("legacy.w11diff");
        let legacy = json!({
            "format": PANE_FORMAT, "version": 1, "command_exit_codes": [0, 0],
            "before": {"label": "Reference · 42 ms", "text": "same"},
            "after": {"label": "Current · 54 ms", "text": "same"},
        });
        std::fs::write(&path, serde_json::to_vec(&legacy)?)?;
        let pair = ComparisonArchive::open(&path)?;
        assert_eq!(pair.command_durations_ms(), None);
        assert_eq!(serde_json::to_value(&pair)?, legacy);
        let comparison =
            pair.compare_with_command(PaneTextSide::Before, (1, 1, &command(Some(7))))?;
        assert_eq!(comparison.command_durations_ms(), Some([None, Some(7)]));
        Ok(())
    }

    #[test]
    fn command_times_reject_invalid_pairs_and_out_of_range_values() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("timing.w11diff");
        let max = i64::MAX as u64;
        let mut pair = ComparisonArchive::command_output(
            (1, 1, &command(Some(max))),
            (2, 1, &command(Some(0))),
        )?;
        pair.write(std::fs::File::create(&path)?)?;
        assert_eq!(ComparisonArchive::open(&path)?, pair);
        let mut invalid = serde_json::to_value(&pair)?;
        for value in [
            json!([max + 1, 0]),
            json!([1, -1]),
            json!([2]),
            json!([1, 1.5]),
        ] {
            invalid["command_durations_ms"] = value;
            std::fs::write(&path, serde_json::to_vec(&invalid)?)?;
            assert!(ComparisonArchive::open(&path).is_err());
        }
        pair.command_durations_ms = Some([None, Some(max + 1)]);
        let mut bytes = Vec::new();
        assert!(pair.write(&mut bytes).is_err());
        assert!(bytes.is_empty());
        Ok(())
    }

    #[test]
    fn terminal_text_stays_identifiable_when_reopened_and_uses_the_same_limits() -> Result<()> {
        let archive = ComparisonArchive::pane_text(
            ("Pane 1".into(), "one\r\ntwo".into()),
            ("Pane 2".into(), "one\r\nthree".into()),
        )?;
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("pane.w11diff");
        archive.write(std::fs::File::create(&path)?)?;
        let loaded = ComparisonArchive::open(&path)?;
        assert!(loaded.is_pane_text());
        assert_eq!(loaded, archive);
        assert!(
            ComparisonArchive::pane_text(
                ("Source".into(), "a".repeat(TEXT_PREVIEW_MAX_BYTES + 1)),
                ("After".into(), String::new()),
            )
            .is_err()
        );
        Ok(())
    }

    #[test]
    fn archive_rejects_invalid_or_oversized_input() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("invalid.w11diff");
        let valid = serde_json::to_value(ComparisonArchive::new(
            ("Before".into(), "a".into()),
            ("After".into(), "b".into()),
        )?)?;
        for (field, value) in [
            ("format", json!("unknown")),
            ("version", json!(2)),
            ("command_durations_ms", json!([1, null])),
            ("before", json!({"label": "Before", "text": "a\0b"})),
            ("after", json!({"label": "", "text": "b"})),
            (
                "after",
                json!({"label": "After", "text": "x".repeat(TEXT_PREVIEW_MAX_BYTES + 1)}),
            ),
        ] {
            let mut invalid = valid.clone();
            invalid[field] = value;
            std::fs::write(&path, serde_json::to_vec(&invalid)?)?;
            assert!(ComparisonArchive::open(&path).is_err(), "{field}");
        }
        std::fs::File::create(&path)?.set_len(LIMIT.bytes + 1)?;
        assert!(
            ComparisonArchive::open(&path)
                .unwrap_err()
                .to_string()
                .contains("5 MiB")
        );
        Ok(())
    }
}
