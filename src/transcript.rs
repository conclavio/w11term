use anyhow::{Context, Result, ensure};
use std::{
    fs::File,
    io::{self, BufWriter, Write},
    path::Path,
};

/// Buffered output that rejects writes beyond a byte limit. Flush before publishing.
pub struct BoundedWriter<W: Write> {
    output: BufWriter<W>,
    remaining: u64,
    too_large: &'static str,
}

impl<W: Write> BoundedWriter<W> {
    pub fn new(output: W, remaining: u64, too_large: &'static str) -> Self {
        Self {
            output: BufWriter::new(output),
            remaining,
            too_large,
        }
    }
}

impl<W: Write> Write for BoundedWriter<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() as u64 > self.remaining {
            return Err(io::Error::other(self.too_large));
        }
        let written = self.output.write(bytes)?;
        self.remaining -= written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.output.flush()
    }
}

/// Publish complete UTF-8 text with a single rename in the destination directory.
pub fn save(path: &Path, text: &str, overwrite: bool) -> Result<()> {
    save_with(path, overwrite, |file| file.write_all(text.as_bytes()))
}

/// Write the export before publishing it at the selected destination.
pub fn save_with(
    path: &Path,
    overwrite: bool,
    write: impl FnOnce(&mut File) -> io::Result<()>,
) -> Result<()> {
    save_with_before_publish(path, overwrite, write, || Ok(()))
}

/// As with [`save_with`], with a final cancellation or validity check after syncing.
pub fn save_with_before_publish(
    path: &Path,
    overwrite: bool,
    write: impl FnOnce(&mut File) -> io::Result<()>,
    before_publish: impl FnOnce() -> Result<()>,
) -> Result<()> {
    ensure!(path.file_name().is_some(), "Choose a file name");
    let directory = path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut file = tempfile::NamedTempFile::new_in(directory)
        .with_context(|| format!("Creating a temporary file in {}", directory.display()))?;
    write(file.as_file_mut()).context("Writing export")?;
    file.as_file().sync_all()?;
    before_publish()?;
    let result = if overwrite {
        file.persist(path)
    } else {
        file.persist_noclobber(path)
    };
    result
        .map(|_| ())
        .map_err(|error| error.error)
        .with_context(|| format!("Saving {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn bounded_writer_shares_one_budget_across_writes() -> Result<()> {
        let mut output = Vec::new();
        {
            let mut writer = BoundedWriter::new(&mut output, 4, "Output exceeds its limit");
            writer.write_all(b"abc")?;
            let error = writer.write_all(b"de").unwrap_err();
            assert_eq!(error.to_string(), "Output exceeds its limit");
            writer.write_all(b"d")?;
            writer.flush()?;
        }
        assert_eq!(output, b"abcd");
        Ok(())
    }

    #[test]
    fn cancellation_after_staging_keeps_the_previous_export() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("evidence.zip");
        fs::write(&path, "previous archive").unwrap();
        let result = save_with_before_publish(
            &path,
            true,
            |file| file.write_all(b"complete replacement"),
            || anyhow::bail!("Cancelled before publication"),
        );
        assert!(result.is_err());
        assert_eq!(fs::read(&path).unwrap(), b"previous archive");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn preserves_exact_bytes_and_requires_permission_to_replace() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("transcript.txt");
        save(&path, "first\r\n", false).unwrap();
        assert!(save(&path, "second", false).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"first\r\n");
        let unicode = "日本語 🐈\r\n\r\nlast";
        save(&path, unicode, true).unwrap();
        assert_eq!(fs::read(&path).unwrap(), unicode.as_bytes());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn failed_publish_cleans_the_temporary_file() {
        let dir = tempfile::tempdir().unwrap();
        let destination = dir.path().join("directory");
        fs::create_dir(&destination).unwrap();
        assert!(save(&destination, "transcript", true).is_err());
        assert!(destination.is_dir());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn interrupted_write_keeps_the_previous_export() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("previous.txt");
        fs::write(&path, "previous").unwrap();
        let error = save_with(&path, true, |file| {
            file.write_all(b"partial replacement")?;
            Err(io::Error::other("interrupted"))
        })
        .unwrap_err();
        assert!(format!("{error:#}").contains("interrupted"));
        assert_eq!(fs::read(&path).unwrap(), b"previous");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[cfg(windows)]
    #[test]
    fn failed_replacement_preserves_the_existing_file() {
        use std::os::windows::fs::OpenOptionsExt;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("in-use.txt");
        fs::write(&path, "original").unwrap();
        let locked = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&path)
            .unwrap();
        assert!(save(&path, "replacement", true).is_err());
        drop(locked);
        assert_eq!(fs::read(&path).unwrap(), b"original");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
