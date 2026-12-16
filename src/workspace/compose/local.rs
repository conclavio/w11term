use super::*;

impl SavedSource {
    /// Parse a saved pane's Windows working directory without opening it.
    /// A workspace can be edited before its project folder exists.
    pub fn local_working_directory(directory: &str) -> Result<Option<&Path>> {
        if directory.trim_matches(' ').is_empty() {
            return Ok(None);
        }
        let path = Path::new(directory);
        crate::local_files::validate_drive_path(path, true)
            .context(r"Enter an absolute Windows folder such as C:\Projects or leave it blank")?;
        Ok(Some(path))
    }
}
