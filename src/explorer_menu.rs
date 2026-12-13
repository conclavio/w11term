//! Optional static Explorer verbs for the current Windows user.
mod registry;
#[cfg(test)]
mod tests;

use anyhow::{Context, Result, ensure};
use registry::Key;
use serde::Serialize;
use std::path::{Path, PathBuf};
use windows::Win32::{
    System::Registry::{HKEY, HKEY_CURRENT_USER, REG_OPEN_CREATE_OPTIONS, REG_OPTION_NON_VOLATILE},
    UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_FLUSHNOWAIT, SHCNF_IDLIST, SHChangeNotify},
};

const LABEL: &str = "Open w11term here";
const PATHS: [&str; 3] = [
    r"Software\Classes\Directory\shell\w11term.OpenHere",
    r"Software\Classes\Directory\Background\shell\w11term.OpenHere",
    r"Software\Classes\Drive\shell\w11term.OpenHere",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Status,
    Install,
    Remove,
}

#[derive(Debug, Serialize)]
pub struct Status {
    pub executable: PathBuf,
    pub installed: bool,
    pub changed: bool,
    pub folder: Option<PathBuf>,
    pub background: Option<PathBuf>,
    pub drive: Option<PathBuf>,
}

pub fn run(action: Action) -> Result<Status> {
    let exe = std::env::current_exe()?.with_file_name("w11term.exe");
    if action == Action::Install {
        ensure!(
            exe.is_file(),
            "Keep w11term.exe beside w11term-cli.exe before installing the menu"
        );
    }
    let menus = Menus {
        root: HKEY_CURRENT_USER,
        options: REG_OPTION_NON_VOLATILE,
        paths: PATHS,
    };
    let status = menus.apply(action, &exe)?;
    if status.changed {
        unsafe {
            SHChangeNotify(
                SHCNE_ASSOCCHANGED,
                SHCNF_IDLIST | SHCNF_FLUSHNOWAIT,
                None,
                None,
            );
        }
    }
    Ok(status)
}

// Explorer substitutes %V. A final dot keeps the closing quote unambiguous
// for a drive root ending in a backslash. No command interpreter is involved.
fn command(executable: &str) -> String {
    format!(r#""{executable}" --directory "%V\.""#)
}

fn executable(path: &Path) -> Result<&str> {
    let text = path
        .to_str()
        .context("Invalid Unicode in the w11term path")?;
    ensure!(
        path.is_absolute()
            && path
                .file_name()
                .is_some_and(|name| name.eq_ignore_ascii_case("w11term.exe"))
            && !text.contains(['"', '%'])
            && !text.chars().any(char::is_control),
        "Explorer needs an absolute path to w11term.exe without percent signs, quotes or control characters"
    );
    ensure!(
        command(text).encode_utf16().count() < 32768,
        "The Explorer command is too long"
    );
    Ok(text)
}

struct Menus {
    root: HKEY,
    options: REG_OPEN_CREATE_OPTIONS,
    paths: [&'static str; 3],
}

impl Menus {
    fn inspect(&self, path: &str) -> Result<Option<PathBuf>> {
        let Some(key) = Key::open(self.root, path)? else {
            return Ok(None);
        };
        key.check_size(1, 3)?;
        let child = Key::open(key.0, "command")?.context("Missing menu command")?;
        child.check_size(0, 1)?;
        let icon = key.read("Icon")?;
        let exe = icon
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .context("Unexpected menu icon")?;
        executable(Path::new(exe))?;
        ensure!(
            key.read("MUIVerb")? == LABEL
                && key.read("MultiSelectModel")? == "Single"
                && child.read("")? == command(exe),
            "Modified Explorer command"
        );
        Ok(Some(exe.into()))
    }

    fn create(&self, path: &str, target: &Path) -> Result<()> {
        let exe = executable(target)?;
        let key = Key::create(self.root, path, self.options)?;
        let result = (|| {
            key.write("MUIVerb", LABEL)?;
            key.write("MultiSelectModel", "Single")?;
            key.write("Icon", &format!("\"{exe}\""))?;
            let child = Key::create(key.0, "command", self.options)?;
            if let Err(error) = child.write("", &command(exe)) {
                drop(child);
                let _ = Key::delete(key.0, "command");
                return Err(error);
            }
            Ok(())
        })();
        if result.is_err() {
            drop(key);
            let _ = Key::delete(self.root, path);
        }
        result
    }

    fn replace(&self, path: &str, old: Option<&Path>, new: Option<&Path>) -> Result<()> {
        ensure!(
            self.inspect(path)?.as_deref() == old,
            "Explorer registration changed"
        );
        if let Some(previous) = old {
            let child = format!(r"{path}\command");
            Key::delete(self.root, &child)?;
            if let Err(error) = Key::delete(self.root, path) {
                // A new child or a permissions change can prevent deleting
                // the parent. Leave the original verb functional if possible.
                Key::create(self.root, &child, self.options)
                    .and_then(|key| key.write("", &command(executable(previous)?)))
                    .context("Could not restore the previous Explorer command")?;
                return Err(error);
            }
            if let Some(target) = new
                && let Err(error) = self.create(path, target)
            {
                self.create(path, previous)
                    .context("Could not restore the previous Explorer menu")?;
                return Err(error);
            }
        } else if let Some(target) = new {
            self.create(path, target)?;
        }
        Ok(())
    }

    fn apply(&self, action: Action, exe: &Path) -> Result<Status> {
        if action == Action::Install {
            executable(exe)?;
        }
        // Preflight all three verbs before changing any of them. An unrelated
        // or customized entry must survive both install and removal.
        let mut entries = [None, None, None];
        for (entry, path) in entries.iter_mut().zip(self.paths) {
            *entry = self
                .inspect(path)
                .with_context(|| format!("Cannot manage HKCU\\{path}"))?;
        }
        let mut changed = false;
        if action != Action::Status {
            let desired = (action == Action::Install).then_some(exe);
            let mut updated: Vec<(usize, &str)> = Vec::new();
            for (i, path) in self.paths.into_iter().enumerate() {
                if entries[i].as_deref() == desired {
                    continue;
                }
                if let Err(error) = self.replace(path, entries[i].as_deref(), desired) {
                    for (index, previous) in updated.into_iter().rev() {
                        self.replace(previous, desired, entries[index].as_deref())
                            .context("Could not roll back the Explorer menu change")?;
                    }
                    return Err(error.context(format!("Updating HKCU\\{path}")));
                }
                updated.push((i, path));
            }
            changed = !updated.is_empty();
            entries.fill(desired.map(Path::to_owned));
        }
        let installed = entries.iter().all(|entry| entry.as_deref() == Some(exe));
        let [folder, background, drive] = entries;
        Ok(Status {
            executable: exe.to_owned(),
            installed,
            changed,
            folder,
            background,
            drive,
        })
    }
}
