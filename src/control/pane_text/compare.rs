use super::*;
mod wait;
use crate::{
    diagnostic_text::approval_text_preview,
    sftp::{ComparisonArchive, PaneTextSide, TransferCancel, comparison_lines, local_preview_text},
    ssh::triage::diagnostic_destination,
};

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum PaneTextReference {
    Pane {
        pane: NonZeroU64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        connection_generation: Option<NonZeroU64>,
    },
    File {
        path: PathBuf,
    },
    Comparison {
        path: PathBuf,
        side: PaneTextSide,
    },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PaneTextComparison {
    pub pane: NonZeroU64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection_generation: Option<NonZeroU64>,
    pub against: PaneTextReference,
    #[serde(default)]
    pub view: TextView,
    #[serde(default)]
    pub ignore_line_endings: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait_seconds: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub save_comparison: Option<PathBuf>,
}

struct Side {
    label: String,
    text: String,
    details: Value,
}

impl Side {
    fn pane(pane: &Pane, frame: &Snapshot) -> Result<Self> {
        let name = pane.pane_name.as_deref().unwrap_or(&pane.label);
        let text = crate::terminal::comparison_viewport(frame).map_err(anyhow::Error::msg)?;
        Ok(Self {
            label: format!("Pane {} · {}", pane.id, approval_text_preview(name, 120)),
            text,
            details: json!({
                "kind": "pane", "pane": pane.id, "generation": frame.generation,
                "connection_generation": frame.connection_generation,
                "scroll_offset": frame.scroll_offset, "alternate_screen": frame.alternate,
                "cols": frame.size.cols, "rows": frame.size.rows,
            }),
        })
    }

    fn file(path: &Path) -> Result<Self> {
        ensure!(
            path.is_absolute(),
            "The reference file path must be absolute"
        );
        let text = local_preview_text(path, &TransferCancel::default())?;
        ensure!(
            !text.trim().is_empty(),
            "The reference file contains no visible text"
        );
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        Ok(Self {
            label: format!("File · {}", approval_text_preview(&name, 120)),
            text,
            details: json!({"kind": "file"}),
        })
    }

    fn details(&self) -> Value {
        let mut details = self.details.clone();
        details["bytes"] = json!(self.text.len());
        details["lines"] = json!(comparison_lines(&self.text).count());
        details
    }

    fn saved(path: &Path, side: PaneTextSide) -> Result<Self> {
        ensure!(path.is_absolute(), "The comparison path must be absolute");
        let archive = ComparisonArchive::open(path)?;
        let (label, text) = archive
            .pane_reference(side, true)
            .map_err(anyhow::Error::msg)?;
        Ok(Self {
            label,
            text: text.to_owned(),
            details: json!({"kind": "comparison", "side": side}),
        })
    }
}

// Report the first differing logical line without putting its contents on
// stdout. Exact comparison includes line endings and the final newline.
fn first_difference(before: &str, after: &str, ignore_endings: bool) -> Option<Value> {
    let mut first = comparison_lines(before);
    let mut second = comparison_lines(after);
    for line in 1usize.. {
        let reason = match (first.next(), second.next()) {
            (None, None) => return None,
            (Some(_), None) => "missing-line",
            (None, Some(_)) => "extra-line",
            (Some(left), Some(right)) if left == right => continue,
            (Some(left), Some(right)) => {
                if left.trim_end_matches(['\r', '\n']) != right.trim_end_matches(['\r', '\n']) {
                    "content"
                } else if ignore_endings {
                    continue;
                } else {
                    "line-ending"
                }
            }
        };
        return Some(json!({"line": line, "reason": reason}));
    }
    None
}

fn report(
    before: Side,
    after: Side,
    view: TextView,
    ignore_endings: bool,
    save: Option<PathBuf>,
) -> Result<Value> {
    ensure!(
        !after.text.is_empty(),
        "The target pane has no visible text"
    );
    let first = first_difference(&before.text, &after.text, ignore_endings);
    let mut report = json!({
        "view": view, "matches": first.is_none(), "first_difference": first,
        "ignore_line_endings": ignore_endings, "before": before.details(), "after": after.details(),
    });
    if let Some(path) = save {
        diagnostic_destination(&path, "pane comparison")?;
        let archive = ComparisonArchive::pane_text(
            (format!("Reference · {}", before.label), before.text),
            (format!("Current · {}", after.label), after.text),
        )?;
        crate::transcript::save_with(&path, false, |file| {
            archive.write(file).map_err(std::io::Error::other)
        })?;
        report["saved_comparison"] = json!(path);
    }
    Ok(report)
}

impl Registry {
    pub(in crate::control) async fn compare_pane_text(
        &self,
        comparison: PaneTextComparison,
    ) -> Result<Value> {
        let PaneTextComparison {
            pane,
            connection_generation,
            against,
            view,
            ignore_line_endings,
            wait_seconds,
            save_comparison,
        } = comparison;
        ensure!(
            wait_seconds.is_none_or(|s| (1..=3600).contains(&s)),
            "Wait must be 1 to 3600 seconds"
        );
        let target = self.pane(pane.get())?;
        let current = Self::text_frame(&target, view, connection_generation);
        // Ask both sessions for their committed frames concurrently. Their
        // generations are independent, even when they share one SSH transport.
        let (before, after) = match against {
            PaneTextReference::Pane {
                pane: id,
                connection_generation: login,
            } => {
                ensure!(id != pane, "Choose two different panes");
                let reference = self.pane(id.get())?;
                let (before, after) =
                    tokio::try_join!(Self::text_frame(&reference, view, login), current)?;
                (Reference::Pane(reference, before.frame), after)
            }
            PaneTextReference::File { path } => (Reference::File(path), current.await?),
            PaneTextReference::Comparison { path, side } => {
                (Reference::Comparison(path, side), current.await?)
            }
        };
        let Some(seconds) = wait_seconds else {
            return tokio::task::spawn_blocking(move || {
                report(
                    before.read()?,
                    Side::pane(&target, &after.frame)?,
                    view,
                    ignore_line_endings,
                    save_comparison,
                )
            })
            .await?;
        };
        let (reference, save_comparison) = tokio::task::spawn_blocking(move || {
            if let Some(path) = &save_comparison {
                diagnostic_destination(path, "pane comparison")?;
            }
            anyhow::Ok((before.read()?, save_comparison))
        })
        .await??;
        let (before, after, outcome) = wait::for_match(
            &target,
            after,
            reference,
            ignore_line_endings,
            Duration::from_secs(seconds),
        )
        .await?;
        tokio::task::spawn_blocking(move || {
            let mut result = report(before, after, view, ignore_line_endings, save_comparison)?;
            result["wait"] = outcome;
            Ok(result)
        })
        .await?
    }
}

enum Reference {
    Pane(Pane, Arc<Snapshot>),
    File(PathBuf),
    Comparison(PathBuf, PaneTextSide),
}

impl Reference {
    fn read(self) -> Result<Side> {
        let side = match self {
            Self::Pane(pane, frame) => Side::pane(&pane, &frame)?,
            Self::File(path) => Side::file(&path)?,
            Self::Comparison(path, side) => Side::saved(&path, side)?,
        };
        ensure!(!side.text.is_empty(), "The reference has no visible text");
        Ok(side)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_the_first_logical_line_including_endings_and_real_blank_rows() {
        let a = "a\r\nβ\rc\n";
        let b = "a\r\nβ\nc";
        assert_eq!(
            first_difference(a, b, false),
            Some(json!({"line":2, "reason":"line-ending"}))
        );
        assert_eq!(first_difference(a, b, true), None);
        for (other, line, reason) in [
            ("a\nβ\nc\n\n", 4, "extra-line"),
            ("a\nβ\n", 3, "missing-line"),
            ("a\nβ \nc", 2, "content"),
            ("\u{feff}a\nβ\nc", 1, "content"),
        ] {
            assert_eq!(
                first_difference(a, other, true),
                Some(json!({"line":line, "reason":reason}))
            );
        }
    }

    #[test]
    fn reports_have_no_terminal_contents_and_archives_keep_exact_bytes_without_overwriting() {
        let files = tempfile::tempdir().unwrap();
        let path = files.path().join("capture.w11diff");
        let side = |text: &str| Side {
            label: "test".into(),
            text: text.into(),
            details: json!({}),
        };
        let save = || {
            report(
                side("private\n"),
                side("private"),
                TextView::Screen,
                true,
                Some(path.clone()),
            )
        };
        let summary = save().unwrap();
        assert!(!summary.to_string().contains("private"));
        assert_eq!(summary["matches"], true);
        assert_eq!(summary["before"]["bytes"], 8);
        assert_eq!(summary["after"]["lines"], 1);
        assert!(save().is_err());
        let saved = ComparisonArchive::open(&path).unwrap();
        assert!(saved.is_pane_text());
        assert_eq!(saved.before().1, "private\n");
        assert_eq!(saved.after().1, "private");
    }

    #[test]
    fn saved_references_use_only_the_selected_pane_capture() -> Result<()> {
        use PaneTextSide::{After, Before};
        let files = tempfile::tempdir()?;
        let path = files.path().join("pair.w11diff");
        let write = |archive: ComparisonArchive| archive.write(std::fs::File::create(&path)?);
        let first = (
            "Reference · Saved · File · baseline".into(),
            "before\r\n".into(),
        );
        let second = ("Current · Pane 4".into(), "after\n".into());
        write(ComparisonArchive::pane_text(first.clone(), second.clone())?)?;
        let before = Side::saved(&path, Before)?;
        assert_eq!(before.label, "Saved · File · baseline");
        assert_eq!(before.text, "before\r\n");
        let after = Side::saved(&path, After)?;
        assert_eq!(after.label, "Saved · Pane 4");
        assert_eq!(after.text, "after\n");
        assert_eq!(after.details, json!({"kind":"comparison","side":"after"}));
        write(ComparisonArchive::new(first.clone(), second)?)?;
        assert!(Side::saved(&path, Before).is_err());
        write(ComparisonArchive::pane_text(
            first,
            ("Blank".into(), " \n".into()),
        )?)?;
        assert!(Side::saved(&path, After).is_err());
        assert!(Side::saved(&path, Before).is_ok());
        assert!(Side::saved(Path::new("pair.w11diff"), Before).is_err());
        std::fs::write(&path, b"{}")?;
        assert!(Side::saved(&path, After).is_err());
        Ok(())
    }

    #[test]
    fn reference_files_are_bounded_utf8_text_without_a_directory_in_the_label() {
        let files = tempfile::tempdir().unwrap();
        let path = files.path().join("expected.txt");
        std::fs::write(&path, "ok\r\n").unwrap();
        let reference = Side::file(&path).unwrap();
        assert_eq!(reference.label, "File · expected.txt");
        assert_eq!(reference.text, "ok\r\n");
        for bytes in [b"\r\n".as_slice(), b"no\0", &[0xff]] {
            std::fs::write(&path, bytes).unwrap();
            assert!(Side::file(&path).is_err());
        }
        std::fs::write(&path, vec![b'a'; crate::sftp::TEXT_PREVIEW_MAX_BYTES + 1]).unwrap();
        assert!(Side::file(&path).is_err());
    }
}
