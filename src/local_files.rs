use std::path::Path;
use windows::{
    Win32::Storage::FileSystem::{MOVE_FILE_FLAGS, MoveFileExW},
    core::{HSTRING, Result},
};

/// Publish a staged directory on the same volume without replacing a destination.
pub(crate) fn publish_new_directory(source: &Path, destination: &Path) -> Result<()> {
    unsafe {
        MoveFileExW(
            &HSTRING::from(source.as_os_str()),
            &HSTRING::from(destination.as_os_str()),
            MOVE_FILE_FLAGS(0),
        )
    }
}
