use super::{text_draft::TextDraft, *};
use crate::app::text_diff::Difference;
use std::{io::Write, process::Stdio};

pub struct Review {
    pub(super) draft: TextDraft,
    pub(super) changed: bool,
    difference: Difference,
}

impl Review {
    pub(super) fn read(path: &Path, mut base: TextDraft, original: &str) -> Result<Self> {
        let saved = w11term::sftp::local_preview_text(path, &TransferCancel::default())?;
        // VS Code may normalize the displayed EOLs or drop the BOM when it
        // saves. Apply text changes through the editor's existing format rules.
        base.edit(saved.strip_prefix('\u{feff}').unwrap_or(&saved));
        let text = base.contents();
        ensure!(
            text.len() <= w11term::sftp::TEXT_PREVIEW_MAX_BYTES,
            "The reviewed text exceeds 256 KiB after preserving its original line endings"
        );
        Ok(Self {
            draft: base,
            changed: original != text,
            difference: Difference::compare_files(original, &text),
        })
    }

    pub(super) fn view(&self) -> View {
        if !self.changed {
            return TextBlock::new()
                .text("The working copy matches the captured remote file.")
                .into();
        }
        let mut text = self
            .difference
            .changes
            .iter()
            .map(|change| {
                format!(
                    "{} line {} · {}",
                    change.edit.verb(),
                    change.line,
                    change.text
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        if self.difference.unaligned {
            text.push_str(
                "\nThe changed sections are too large to align. Lines are shown by file.",
            );
        }
        if self.difference.limited {
            text.push_str(
                "\nAdditional changed lines are omitted. Use the editor to inspect the full draft.",
            );
        }
        ScrollViewer::new()
            .max_height(300.0)
            .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto)
            .horizontal_scroll_bar_visibility(ScrollBarVisibility::Auto)
            .content(
                TextBlock::new()
                    .automation_name("VS Code text differences")
                    .is_text_selection_enabled(true)
                    .text(text),
            )
    }
}

#[derive(Clone)]
pub enum Update {
    Opened(PathBuf),
    Reviewed(Arc<Review>),
}

fn working_name(name: &str) -> String {
    if validate_download_name(name).is_ok() {
        return name.into();
    }
    let extension = name
        .rsplit_once('.')
        .map(|(_, extension)| extension)
        .filter(|extension| {
            !extension.is_empty()
                && extension.len() <= 16
                && extension.bytes().all(|byte| byte.is_ascii_alphanumeric())
        });
    extension.map_or_else(
        || "remote-file.txt".into(),
        |extension| format!("remote-file.{extension}"),
    )
}

pub(super) fn open(previous: Option<PathBuf>, name: &str, text: &str) -> Result<PathBuf> {
    if let Some(path) = previous {
        // Confirm the working file is still a regular, bounded local text
        // file before opening it again. This rejects reparse points as well.
        w11term::sftp::local_preview_text(&path, &TransferCancel::default())?;
        launch(&path)?;
        return Ok(path);
    }
    ensure!(
        text.len() <= w11term::sftp::TEXT_PREVIEW_MAX_BYTES && !text.contains('\0'),
        "Open in VS Code supports UTF-8 text up to 256 KiB without NUL bytes"
    );
    let base = w11term::keys::data_dir()?.join("editor-work");
    std::fs::create_dir_all(&base).context("Creating the local editor working directory")?;
    let folder = tempfile::Builder::new()
        .prefix("draft-")
        .tempdir_in(&base)?;
    let name = working_name(name);
    let path = folder.path().join(&name);
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    drop(file);
    launch(&path)?;
    // VS Code may still be editing this file when w11term closes or uploads.
    Ok(folder.keep().join(name))
}

fn launch(path: &Path) -> Result<()> {
    #[cfg(feature = "ui-smoke")]
    if let Some(trace) = std::env::var_os("W11TERM_TEST_CODE_TRACE") {
        std::fs::write(trace, path.to_str().context("Invalid working-copy path")?)?;
        return Ok(());
    }

    ensure!(
        !w11term::control::is_elevated()?,
        "Open in VS Code is unavailable while w11term is running as administrator"
    );
    let code = code_executable().context("Could not find an installed VS Code Code.exe")?;
    std::process::Command::new(code)
        .arg("--reuse-window")
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("Opening the working copy in VS Code")?;
    Ok(())
}

fn code_executable() -> Option<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA")
        .map(|path| PathBuf::from(path).join("Programs/Microsoft VS Code/Code.exe"));
    let machines = ["ProgramFiles", "ProgramFiles(x86)"]
        .into_iter()
        .filter_map(std::env::var_os)
        .map(|path| PathBuf::from(path).join("Microsoft VS Code/Code.exe"));
    let path = std::env::var_os("PATH");
    let portable = path
        .as_ref()
        .into_iter()
        .flat_map(std::env::split_paths)
        .flat_map(|dir| {
            [
                Some(dir.join("Code.exe")),
                dir.parent()
                    .filter(|_| dir.ends_with("bin") && dir.join("code.cmd").is_file())
                    .map(|parent| parent.join("Code.exe")),
            ]
            .into_iter()
            .flatten()
        });
    local
        .into_iter()
        .chain(machines)
        .chain(portable)
        .find(|path| path.is_absolute() && path.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_saved_copy_and_preserves_the_remote_bom_and_mixed_endings() -> Result<()> {
        let original = "\u{feff}keep\r\nold\nlast\r\n";
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("readme.txt");
        std::fs::write(&path, "keep\nnew\nlast\n")?;
        let review = Review::read(&path, TextDraft::new(original), original)?;
        assert!(review.changed);
        assert_eq!(review.draft.contents(), "\u{feff}keep\r\nnew\nlast\r\n");
        assert_eq!(working_name("bad:name.rs"), "remote-file.rs");
        assert_eq!(working_name("quoted name [雪].md"), "quoted name [雪].md");
        std::fs::write(&path, b"not\0text")?;
        assert!(Review::read(&path, TextDraft::new(original), original).is_err());
        Ok(())
    }
}
