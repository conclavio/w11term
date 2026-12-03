use super::*;
use std::io::{BufWriter, Write};

pub(super) fn save(
    owner: usize,
    write: impl FnOnce(&mut dyn Write) -> Result<()>,
) -> Result<Option<PathBuf>> {
    let Some(file) = file_picker::pick(owner, file_picker::Purpose::SaveEditorComparison)? else {
        return Ok(None);
    };
    w11term::sftp::export_editor_file(&file.path, |output| {
        let mut output = BufWriter::new(output);
        write(&mut output)?;
        output.flush().context("Flushing the comparison report")
    })?;
    Ok(Some(file.path))
}
