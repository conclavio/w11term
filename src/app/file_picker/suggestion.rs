//! Generated Save As names. Never change the path returned by the dialog.
use super::{CoTaskMemFree, IFileDialog, PCWSTR, is_local_folder, shell_path, wincore};
use chrono::Local;
use std::{
    cell::{Cell, RefCell},
    ffi::{OsStr, OsString},
    io::ErrorKind,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
};

const MAX_NAMES: u32 = 1000;

pub(super) struct Suggestion {
    first: OsString,
    displayed: RefCell<OsString>,
    initial_folder: Cell<bool>,
}

fn append_suffix(name: &OsStr, suffix: &str) -> OsString {
    let path = Path::new(name);
    let mut result = path.file_stem().unwrap_or(name).to_os_string();
    result.push(suffix);
    if let Some(extension) = path.extension() {
        result.push(".");
        result.push(extension);
    }
    result
}

fn set_name(dialog: &IFileDialog, name: &OsStr) -> wincore::Result<()> {
    let wide: Vec<_> = name.encode_wide().chain([0]).collect();
    unsafe { dialog.SetFileName(PCWSTR(wide.as_ptr())) }
}

impl Suggestion {
    pub(super) fn now(name: OsString) -> Self {
        Self::new(&name, Local::now().naive_local())
    }

    fn new(name: &OsStr, time: chrono::NaiveDateTime) -> Self {
        Self::from_first(append_suffix(
            name,
            &time.format("-%y%m%d_%H%M").to_string(),
        ))
    }

    // Keep the capture's own name, including its timestamp and extension.
    pub(super) fn companion(capture: &Path) -> Self {
        let mut name = capture.file_name().unwrap_or_default().to_os_string();
        name.push(".json");
        Self::from_first(name)
    }

    fn from_first(first: OsString) -> Self {
        Self {
            displayed: RefCell::new(first.clone()),
            first,
            initial_folder: Cell::new(true),
        }
    }

    pub(super) fn set_initial(&self, dialog: &IFileDialog) -> wincore::Result<()> {
        set_name(dialog, &self.first)
    }

    // Shell chooses the actual starting directory, including remembered folders.
    // Keep the timestamp fixed while navigating and leave any user edits alone.
    pub(super) fn folder_changed(&self, dialog: &IFileDialog) -> wincore::Result<()> {
        let initial = self.initial_folder.replace(false);
        let folder = shell_path(&unsafe { dialog.GetFolder()? })?;
        if !is_local_folder(&folder) {
            return Ok(());
        }
        let current = unsafe {
            let wide = dialog.GetFileName()?;
            let name = OsString::from_wide(wide.as_wide());
            CoTaskMemFree(Some(wide.0.cast()));
            name
        };
        // Windows fires the first OnFolderChange before it populates the edit
        // box. An empty field on subsequent visits can be an intentional edit.
        let current = if initial && current.is_empty() {
            &self.first
        } else {
            &current
        };
        if let Some(next) = self.replacement(&folder, current) {
            set_name(dialog, &next)?;
            self.displayed.replace(next);
        }
        Ok(())
    }

    fn replacement(&self, folder: &Path, current: &OsStr) -> Option<OsString> {
        if *self.displayed.borrow() != current {
            return None;
        }
        // Bound the work on the dialog thread. Count directories and dangling
        // links as occupied. The actual writer still decides whether it may save.
        for candidate in self.candidates() {
            match folder.join(&candidate).symlink_metadata() {
                Ok(_) => continue,
                Err(e) if e.kind() == ErrorKind::NotFound => {
                    return (candidate != current).then_some(candidate);
                }
                Err(_) => return None,
            }
        }
        None
    }

    fn candidates(&self) -> impl Iterator<Item = OsString> + '_ {
        std::iter::once(self.first.clone())
            .chain((2..=MAX_NAMES).map(|n| append_suffix(&self.first, &format!("-{n}"))))
    }
}

/// Use the same names as Save As. The writer must publish without replacing
/// an existing file, including one created after the directory check.
pub(in crate::app) fn save_companion(
    capture: &Path,
    write_new: impl Fn(&Path) -> anyhow::Result<()>,
) -> anyhow::Result<PathBuf> {
    for name in Suggestion::companion(capture).candidates() {
        let path = capture.with_file_name(name);
        match path.symlink_metadata() {
            Ok(_) => continue,
            Err(error) if error.kind() == ErrorKind::NotFound => (),
            Err(error) => return Err(error.into()),
        }
        match write_new(&path) {
            Ok(()) => return Ok(path),
            Err(error)
                if error
                    .downcast_ref::<std::io::Error>()
                    .is_some_and(|io| io.kind() == ErrorKind::AlreadyExists) =>
            {
                continue;
            }
            Err(error) => return Err(error),
        }
    }
    anyhow::bail!("No unused report name beside the capture")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn suggestion(name: &str) -> Suggestion {
        let time = chrono::NaiveDate::from_ymd_opt(2026, 1, 3)
            .unwrap()
            .and_hms_opt(4, 5, 59)
            .unwrap();
        Suggestion::new(name.as_ref(), time)
    }

    #[test]
    fn generated_names_use_local_calendar_minutes_before_the_extension() {
        for (name, expected) in [
            ("syscall-trace.strace", "syscall-trace-260103_0405.strace"),
            ("packet-capture.pcap", "packet-capture-260103_0405.pcap"),
            ("linux-triage.json", "linux-triage-260103_0405.json"),
            ("Δ.eu.w11diff", "Δ.eu-260103_0405.w11diff"),
            ("session", "session-260103_0405"),
        ] {
            assert_eq!(suggestion(name).first, expected);
        }
    }

    #[test]
    fn companion_reports_keep_capture_names_and_skip_collisions_even_at_publish_time() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path();
        for capture in ["packet-capture-260103_0405.pcap", "Δ.strace", "cpu.folded"] {
            let path = folder.join(capture);
            let report = Suggestion::companion(&path);
            let original = format!("{capture}.json");
            assert_eq!(report.first, original.as_str());
            std::fs::write(folder.join(&original), b"first").unwrap();
            let second = report.replacement(folder, original.as_ref()).unwrap();
            assert_eq!(second, format!("{capture}-2.json").as_str());
            let saved = save_companion(&path, |candidate| {
                if candidate.ends_with(&second) {
                    std::fs::write(candidate, b"racing writer")?;
                }
                std::fs::File::create_new(candidate)?;
                Ok(())
            })
            .unwrap();
            assert_eq!(saved, folder.join(format!("{capture}-3.json")));
            assert_eq!(std::fs::read(folder.join(&original)).unwrap(), b"first");
            assert_eq!(
                std::fs::read(folder.join(&second)).unwrap(),
                b"racing writer"
            );
        }
    }

    #[test]
    fn repeated_saves_use_the_first_free_name_in_the_selected_folder() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path();
        let name = suggestion("linux-triage.json");
        assert_eq!(name.replacement(folder, &name.first), None);
        std::fs::write(folder.join(&name.first), b"original").unwrap();
        let second = name.replacement(folder, &name.first).unwrap();
        assert_eq!(second, "linux-triage-260103_0405-2.json");
        std::fs::create_dir(folder.join(&second)).unwrap();
        let third = name.replacement(folder, &name.first).unwrap();
        assert_eq!(third, "linux-triage-260103_0405-3.json");
        name.displayed.replace(third.clone());
        assert_eq!(name.replacement(folder, &third), None);
        let other = folder.join(&second);
        assert_eq!(name.replacement(&other, &third).unwrap(), name.first);
        assert_eq!(name.replacement(&other, "mine.json".as_ref()), None);
        assert_eq!(
            std::fs::read(folder.join(&name.first)).unwrap(),
            b"original"
        );
    }
}
