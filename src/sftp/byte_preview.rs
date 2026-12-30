use super::{text_preview::check_preview_cancel, *};
use std::ops::Range;

const NAME: &str = "Byte preview";
const SEARCH: &str = "Byte search";
const SEARCH_WINDOW: u64 = 1024 * 1024;
pub const BYTE_PAGE: u64 = 256;
pub const BYTE_PATTERN_LIMIT: usize = 64;

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct BytePreview {
    pub offset: u64,
    pub file_size: u64,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct ByteSearch {
    pub page: Option<BytePreview>,
    pub next: Option<u64>,
}

fn page_range(file_size: u64, requested: Option<u64>) -> Result<Range<u64>> {
    // Resolve Last against the freshly opened file, even if the listing is stale.
    let start = requested.unwrap_or_else(|| file_size.saturating_sub(1) / BYTE_PAGE * BYTE_PAGE);
    ensure!(
        start == 0 || start < file_size,
        "Offset {start} is outside this {file_size}-byte file."
    );
    Ok(start..start.saturating_add(BYTE_PAGE).min(file_size))
}

// Budget candidate starting offsets, including a trailing match that
// needs a few bytes beyond this window. The next scan skips no starts.
fn search_span(file_size: u64, start: u64, forward: bool, tail: u64) -> (Range<u64>, Option<u64>) {
    let limit = file_size.saturating_sub(tail);
    let (starts, next) = if forward {
        let end = start.saturating_add(SEARCH_WINDOW).min(limit);
        (start.min(limit)..end, (end < limit).then_some(end))
    } else {
        let end = start.saturating_add(1).min(limit);
        let first = end.saturating_sub(SEARCH_WINDOW);
        (first..end, first.checked_sub(1))
    };
    if starts.is_empty() {
        return (0..0, None);
    }
    (starts.start..starts.end + tail, next)
}

impl Engine {
    pub(super) async fn read_byte_page(
        &self,
        path: &str,
        requested: Option<u64>,
        cancel: Option<&TransferCancel>,
    ) -> Result<BytePreview> {
        let (handle, size) = self.open_preview_file(path, NAME, None, cancel).await?;
        let read = async {
            let file_size = size.context("The SFTP server did not report the file size")?;
            self.byte_page(&handle, file_size, requested, cancel).await
        }
        .await;
        self.raw.close(handle).await?;
        check_preview_cancel(cancel, NAME)?;
        read
    }

    async fn byte_page(
        &self,
        handle: &str,
        file_size: u64,
        requested: Option<u64>,
        cancel: Option<&TransferCancel>,
    ) -> Result<BytePreview> {
        let range = page_range(file_size, requested)?;
        Ok(BytePreview {
            offset: range.start,
            file_size,
            bytes: self.read_byte_range(handle, range, cancel).await?,
        })
    }

    async fn read_byte_range(
        &self,
        handle: &str,
        range: Range<u64>,
        cancel: Option<&TransferCancel>,
    ) -> Result<Vec<u8>> {
        let mut bytes = Vec::with_capacity((range.end - range.start) as usize);
        let mut offset = range.start;
        while offset < range.end {
            check_preview_cancel(cancel, NAME)?;
            let len = (range.end - offset).min(self.read_size as u64) as u32;
            let data = match self.raw.read(handle, offset, len).await {
                Ok(reply) => reply.data,
                Err(error) if eof(&error) => {
                    bail!(
                        "The file became shorter while reading. Refresh the preview to try again."
                    )
                }
                Err(error) => return Err(error.into()),
            };
            ensure!(
                !data.is_empty() && data.len() <= len as usize,
                "The SFTP server returned an invalid byte preview response"
            );
            offset += data.len() as u64;
            bytes.extend_from_slice(&data);
        }
        Ok(bytes)
    }

    pub(super) async fn search_bytes(
        &self,
        path: &str,
        start: u64,
        forward: bool,
        needle: &[u8],
        expected_size: u64,
        cancel: Option<&TransferCancel>,
    ) -> Result<ByteSearch> {
        ensure!(
            (1..=BYTE_PATTERN_LIMIT).contains(&needle.len()),
            "Search for 1 to {BYTE_PATTERN_LIMIT} bytes."
        );
        let (handle, size) = self.open_preview_file(path, SEARCH, None, cancel).await?;
        let read = async {
            let size = size.context("The SFTP server did not report the file size")?;
            ensure!(
                size == expected_size,
                "The file changed size. Refresh the preview to try again."
            );
            let tail = needle.len() - 1;
            let (mut remaining, next) = search_span(size, start, forward, tail as u64);
            let mut window = Vec::new();
            while !remaining.is_empty() {
                let chunk = if forward {
                    let end = remaining
                        .start
                        .saturating_add(self.read_size as u64)
                        .min(remaining.end);
                    let first = remaining.start;
                    remaining.start = end;
                    first..end
                } else {
                    let first = remaining
                        .end
                        .saturating_sub(self.read_size as u64)
                        .max(remaining.start);
                    let end = remaining.end;
                    remaining.end = first;
                    first..end
                };
                let mut data = self.read_byte_range(&handle, chunk.clone(), cancel).await?;
                check_preview_cancel(cancel, SEARCH)?;
                // Keep just the adjacent bytes from the previous chunk. Read
                // each source range once, even for reverse or overlapping hits.
                let (base, hit) = if forward {
                    let base = chunk.start - window.len() as u64;
                    window.extend_from_slice(&data);
                    let hit = window.windows(needle.len()).position(|s| s == needle);
                    window.drain(..window.len().saturating_sub(tail));
                    (base, hit)
                } else {
                    data.extend_from_slice(&window);
                    let hit = data.windows(needle.len()).rposition(|s| s == needle);
                    data.truncate(tail);
                    window = data;
                    (chunk.start, hit)
                };
                if let Some(hit) = hit {
                    let offset = base + hit as u64;
                    let page = self.byte_page(&handle, size, Some(offset), cancel).await?;
                    ensure!(
                        page.bytes.starts_with(needle),
                        "The matched bytes changed. Refresh the preview to try again."
                    );
                    return Ok(ByteSearch {
                        page: Some(page),
                        next: None,
                    });
                }
            }
            Ok(ByteSearch { page: None, next })
        }
        .await;
        self.raw.close(handle).await?;
        check_preview_cancel(cancel, SEARCH)?;
        read
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn byte_search_resumes_at_the_first_untested_position_in_each_direction() {
        let n = SEARCH_WINDOW;
        assert_eq!(search_span(n + 3, 0, true, 3), (0..n + 3, None));
        assert_eq!(search_span(n + 4, 0, true, 3), (0..n + 3, Some(n)));
        assert_eq!(search_span(n + 4, n, true, 3), (n..n + 4, None));
        assert_eq!(search_span(n + 4, n + 3, false, 3), (1..n + 4, Some(0)));
        assert_eq!(search_span(n + 4, 0, false, 3), (0..4, None));
        for forward in [false, true] {
            assert_eq!(search_span(3, 0, forward, 3), (0..0, None));
        }
        let last = u64::MAX;
        assert_eq!(search_span(last, last, true, 0), (0..0, None));
        assert_eq!(search_span(last, last - 4, true, 3), (last - 4..last, None));
        assert_eq!(
            search_span(last, last, false, 3),
            (last - n - 3..last, Some(last - n - 4))
        );
    }

    #[test]
    fn byte_preview_bounds_last_pages_and_explicit_offsets() -> Result<()> {
        assert_eq!(page_range(0, None)?, 0..0);
        assert_eq!(page_range(256, None)?, 0..256);
        assert_eq!(page_range(257, None)?, 256..257);
        assert_eq!(page_range(800, Some(17))?, 17..273);
        assert_eq!(page_range(u64::MAX, None)?, u64::MAX - 255..u64::MAX);
        assert_eq!(
            page_range(u64::MAX, Some(u64::MAX - 1))?,
            u64::MAX - 1..u64::MAX
        );
        assert!(page_range(u64::MAX, Some(u64::MAX)).is_err());
        Ok(())
    }
}
