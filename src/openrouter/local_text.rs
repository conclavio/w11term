//! Read an explicitly selected diagnostic file on a worker. The analysis
//! receives display-safe text only. No path is retained for a later read.
use super::*;
use std::io::Read;
use windows::Win32::Storage::FileSystem::FILE_SHARE_READ;

const MAX_FILE: usize = 4 * 1024 * 1024;

pub fn read_diagnostic_text(path: &Path) -> Result<String> {
    let file = crate::local_files::open_read_only(path, FILE_SHARE_READ)
        .context("Choose an ordinary local file outside linked folders")?
        .context("The selected file no longer exists")?;
    let mut bytes = Vec::new();
    file.take(MAX_FILE as u64 + 1)
        .read_to_end(&mut bytes)
        .context("Could not read the diagnostic file")?;
    ensure!(
        bytes.len() <= MAX_FILE,
        "Choose a text file up to 4 MiB or save a shorter excerpt"
    );
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
    let text = std::str::from_utf8(bytes).context("Choose a UTF-8 text file")?;
    ensure!(
        !text.contains('\0'),
        "Choose UTF-8 text without binary data"
    );
    ensure!(
        !text.trim().is_empty(),
        "The selected file has no text to review"
    );
    let text = crate::diagnostic_text::approval_reply_text(text);
    ensure!(
        text.len() <= MAX_FILE,
        "The visible text exceeds 4 MiB after escaping hidden characters. Choose a shorter excerpt."
    );
    Ok(text.replace("\r\n", "\r").replace('\n', "\r"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_single_local_copy_without_filename_and_exposes_invisible_text() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("private-host.log");
        fs::write(&path, "\u{feff}雪\r\nwarning\u{202e}\nlast")?;
        let text = read_diagnostic_text(&path)?;
        fs::write(&path, "different")?;
        assert_eq!(text, "雪\rwarning\\u{202e}\rlast");
        assert_eq!(read_diagnostic_text(&path)?, "different");
        Ok(())
    }

    #[test]
    fn refuses_empty_binary_and_oversized_inputs_without_silent_clipping() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("input.txt");
        assert!(read_diagnostic_text(dir.path()).is_err());
        for bytes in [b" \r\n".as_slice(), b"x\0y", b"\xff"] {
            fs::write(&path, bytes)?;
            assert!(read_diagnostic_text(&path).is_err());
        }
        fs::write(&path, vec![b'x'; MAX_FILE])?;
        assert_eq!(read_diagnostic_text(&path)?.len(), MAX_FILE);
        fs::write(&path, vec![b'x'; MAX_FILE + 1])?;
        assert!(read_diagnostic_text(&path).is_err());
        fs::write(&path, "\u{202e}".repeat(MAX_FILE / 4))?;
        assert!(read_diagnostic_text(&path).is_err());
        Ok(())
    }
}
