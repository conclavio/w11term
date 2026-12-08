//! Diagnostics for the Windows GUI, which may be running without a console.
use std::{io::Write, panic::PanicHookInfo, path::Path};
use windows::{
    Win32::{
        System::Console::{ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE},
        UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW},
    },
    core::{PCWSTR, w},
};

mod diagnostic_log;
#[cfg(test)]
mod panic_log_tests;

pub fn install_panic_log() {
    if let Ok(directory) = w11term::keys::data_dir() {
        install_panic_hook(&directory);
    }
}

fn install_panic_hook(directory: &Path) {
    let directory = directory.to_path_buf();
    let path = directory.join("panic.log");
    let version = w11term::windows_release::VERSION;
    let build = w11term::windows_release::build_commit().map_or_else(
        || version.to_owned(),
        |commit| format!("{version} ({commit})"),
    );
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        // The hook can run while a worker holds an application lock. Write
        // directly to the preselected sink, then let the previous hook run.
        if std::fs::create_dir_all(&directory).is_ok() {
            let _ = diagnostic_log::write(&path, &panic_message(panic, &build));
        }
        previous(panic);
    }));
}

fn panic_field(text: &str, max_bytes: usize) -> String {
    let end = text.floor_char_boundary(text.len().min(max_bytes));
    let mut field = format!("{:?}", &text[..end]);
    if end < text.len() {
        field.push('…');
    }
    field
}

fn panic_message(panic: &PanicHookInfo<'_>, build: &str) -> String {
    let thread = std::thread::current();
    let name = panic_field(thread.name().unwrap_or("unnamed"), 128);
    let location = panic.location().map_or_else(
        || "unknown location".into(),
        |location| {
            format!(
                "{}:{}:{}",
                panic_field(location.file(), 512),
                location.line(),
                location.column(),
            )
        },
    );
    let payload = panic.payload_as_str().map_or_else(
        || "non-string panic payload".into(),
        |message| panic_field(message, 4096),
    );
    format!(
        "w11term {build} · PID {} · thread {name} · {location} · {payload}",
        std::process::id()
    )
}

fn message(error: &anyhow::Error, executable: Option<&Path>) -> String {
    let mut text = format!("Unable to start w11term:\n\n{error:#}");
    if error.chain().any(|cause| {
        cause
            .to_string()
            .contains("self-contained Windows App Runtime files are missing")
    }) {
        text.push_str("\n\nThis build needs the Windows App Runtime DLLs and resource files beside the executable. Copying w11term.exe alone is not sufficient. Run target\\release\\w11term.exe from the build, or move the complete runtime folder with the executable. Changing profiles.json will not fix missing runtime files.");
    }
    if let Some(executable) = executable {
        text.push_str(&format!("\n\nExecutable: {}", executable.display()));
    }
    text
}

fn write_log(directory: &Path, text: &str) -> std::io::Result<std::path::PathBuf> {
    std::fs::create_dir_all(directory)?;
    let path = directory.join("startup.log");
    diagnostic_log::write(&path, text)?;
    Ok(path)
}

pub fn report(error: &anyhow::Error) {
    let executable = std::env::current_exe().ok();
    let text = message(error, executable.as_deref());
    let mut text: String = text.chars().take(32 * 1024).collect();
    if let Ok(directory) = w11term::keys::data_dir() {
        match write_log(&directory, &text) {
            Ok(path) => text.push_str(&format!("\nStartup log: {}", path.display())),
            Err(error) => text.push_str(&format!("\nCould not write startup log: {error}")),
        }
    }
    // Preserve redirected stderr (Cargo, scripts, tests). For an unredirected GUI
    // launch, try the parent's console before resorting to a native error dialog.
    let has_stderr =
        || unsafe { GetStdHandle(STD_ERROR_HANDLE).is_ok_and(|handle| !handle.is_invalid()) };
    let mut delivered = has_stderr() && writeln!(std::io::stderr(), "{text}").is_ok();
    if !delivered {
        let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
        delivered = has_stderr() && writeln!(std::io::stderr(), "{text}").is_ok();
    }
    if !delivered {
        let wide: Vec<_> = text
            .chars()
            .take(8192)
            .collect::<String>()
            .encode_utf16()
            .chain(Some(0))
            .collect();
        unsafe {
            MessageBoxW(
                None,
                PCWSTR(wide.as_ptr()),
                w!("w11term could not start"),
                MB_OK | MB_ICONERROR,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn runtime_failure_explains_complete_folder_without_misdiagnosing_profile_errors() {
        let runtime = message(
            &anyhow::anyhow!("self-contained Windows App Runtime files are missing (0x8007007E)"),
            Some(Path::new("C:/app/w11term.exe")),
        );
        assert!(runtime.contains("Copying w11term.exe alone is not sufficient"));
        assert!(runtime.contains("C:/app/w11term.exe"));
        let profile = message(
            &anyhow::anyhow!("parsing profiles.json: missing field auth"),
            None,
        );
        assert!(profile.contains("missing field auth"));
        assert!(!profile.contains("Copying w11term.exe"));
    }
    #[test]
    fn error_log_appends_and_bounds_old_diagnostics() {
        let directory = tempfile::tempdir().unwrap();
        let path = write_log(directory.path(), "first").unwrap();
        write_log(directory.path(), "second").unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("first") && text.contains("second"));
        std::fs::write(&path, vec![b'x'; 256 * 1024 + 1]).unwrap();
        write_log(directory.path(), "new failure").unwrap();
        assert!(std::fs::metadata(path).unwrap().len() < 1024);
    }
}
