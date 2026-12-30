use super::{text_preview::check_preview_cancel, *};

const NAME: &str = "Byte preview";
pub const BYTE_PAGE: u64 = 256;

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct BytePreview {
    pub offset: u64,
    pub file_size: u64,
    pub bytes: Vec<u8>,
}

fn page_range(file_size: u64, requested: Option<u64>) -> Result<std::ops::Range<u64>> {
    // Resolve Last against the freshly opened file, even if the listing is stale.
    let start = requested.unwrap_or_else(|| file_size.saturating_sub(1) / BYTE_PAGE * BYTE_PAGE);
    ensure!(
        start == 0 || start < file_size,
        "Offset {start} is outside this {file_size}-byte file."
    );
    Ok(start..start.saturating_add(BYTE_PAGE).min(file_size))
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
            let range = page_range(file_size, requested)?;
            let mut bytes = Vec::with_capacity((range.end - range.start) as usize);
            let mut offset = range.start;
            while offset < range.end {
                check_preview_cancel(cancel, NAME)?;
                let len = (range.end - offset).min(self.read_size as u64) as u32;
                let data = match self.raw.read(&handle, offset, len).await {
                    Ok(reply) => reply.data,
                    Err(error) if eof(&error) => {
                        bail!("The file became shorter while reading. Refresh the preview to try again.")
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
            Ok(BytePreview {
                offset: range.start,
                file_size,
                bytes,
            })
        }
        .await;
        self.raw.close(handle).await?;
        check_preview_cancel(cancel, NAME)?;
        read
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
