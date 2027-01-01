//! Read Explorer's Unicode DROPFILES within the locked HGLOBAL. Never ask
//! the shell to open, resolve or check the existence of clipboard paths.
use super::*;
use windows::Win32::UI::Shell::DROPFILES;

const HEADER: usize = size_of::<DROPFILES>();
const WIDE: usize = std::mem::offset_of!(DROPFILES, fWide) / 2;
const LIMIT: usize = 64;

pub(super) fn decode(data: &[u16]) -> Result<Vec<String>> {
    ensure!(data.len() >= HEADER / 2, "Incomplete clipboard file list");
    let offset = usize::from(data[0]) | (usize::from(data[1]) << 16);
    ensure!(
        data[WIDE] != 0 || data[WIDE + 1] != 0,
        "Expected Unicode clipboard paths"
    );
    ensure!(
        offset >= HEADER && offset.is_multiple_of(2) && offset / 2 < data.len(),
        "Invalid clipboard file list offset"
    );
    let mut rest = &data[offset / 2..];
    let mut paths = Vec::new();
    let mut bytes = 0;
    loop {
        let end = rest
            .iter()
            .position(|unit| *unit == 0)
            .context("Incomplete clipboard file list")?;
        if end == 0 {
            ensure!(!paths.is_empty(), "No files in the clipboard selection");
            return Ok(paths);
        }
        ensure!(paths.len() < LIMIT, "Paste up to {LIMIT} files at a time");
        ensure!(end <= 32767, "A clipboard path is too long");
        let path = String::from_utf16(&rest[..end]).context("Invalid Unicode clipboard path")?;
        bytes += path.len();
        ensure!(bytes <= MAX_TEXT, "Clipboard paths exceed 1 MiB");
        paths.push(path);
        rest = &rest[end + 1..];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn selection(items: &[&str]) -> Vec<u16> {
        // Padding between the DROPFILES header and the list is valid.
        let mut words = vec![0; HEADER / 2 + 3];
        words[0] = (words.len() * 2) as u16;
        words[WIDE] = 1;
        for item in items {
            words.extend(item.encode_utf16());
            words.push(0);
        }
        words.push(0);
        words
    }

    #[test]
    fn text_wins_and_only_local_path_paste_can_fall_back_to_files() {
        assert_eq!(paste_format(true, |_| true), Some(CF_UNICODETEXT.0));
        let files = |format| format == CF_HDROP.0;
        assert_eq!(paste_format(false, files), None);
        assert_eq!(paste_format(true, files), Some(CF_HDROP.0));
        assert_eq!(paste_format(true, |_| false), None);
    }

    #[test]
    fn explorer_paths_preserve_order_and_reject_partial_or_lossy_lists() {
        let names = [r"C:\A B\O'Brien", r"\\wsl.localhost\Debian\home\🌍"];
        let words = selection(&names);
        assert_eq!(decode(&words).unwrap(), names);
        for n in 0..words.len() {
            assert!(decode(&words[..n]).is_err());
        }
        for offset in [0, 1, HEADER as u16 - 2, HEADER as u16 + 1, u16::MAX - 1] {
            let mut invalid = words.clone();
            invalid[0] = offset;
            assert!(decode(&invalid).is_err());
        }
        let mut ansi = words.clone();
        ansi[WIDE] = 0;
        assert!(decode(&ansi).is_err());
        let mut invalid = words;
        let last = invalid.len() - 3;
        invalid[last] = 0xD800;
        assert!(decode(&invalid).is_err());
        assert!(decode(&selection(&[])).is_err());
        assert_eq!(decode(&selection(&["a"; LIMIT])).unwrap().len(), LIMIT);
        assert!(decode(&selection(&["a"; LIMIT + 1])).is_err());
        assert!(decode(&selection(&[&"a".repeat(32768)])).is_err());
    }
}
