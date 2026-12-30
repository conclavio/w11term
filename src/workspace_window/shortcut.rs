use anyhow::{Context, Result, ensure};
use std::{ffi::OsStr, fs::File, io, os::windows::ffi::OsStrExt, path::Path};
use w11term::{
    options::{DropDownHeight, WindowFlags},
    profiles::ProfileStore,
    shortcuts::Chord,
    tabs::TabTitle,
    transcript, windows_args,
    workspace::{WorkspaceIdentity, WorkspaceStore},
};
use windows::{
    Win32::{
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
            CoUninitialize, IPersistFile,
        },
        UI::Shell::{IShellLinkW, ShellLink},
    },
    core::{Interface, PCWSTR},
};

pub fn filename(name: &str) -> String {
    let stem: String = name
        .chars()
        .take(60)
        .map(|ch| {
            if ch.is_control() || r#"<>:"/\|?*"#.contains(ch) {
                '_'
            } else {
                ch
            }
        })
        .collect();
    format!("w11term - {}.lnk", stem.trim_end_matches([' ', '.']))
}

#[derive(Default)]
pub struct WindowOptions {
    pub flags: WindowFlags,
    pub name: Option<TabTitle>,
    pub summon: Option<Chord>,
    pub drop_down: Option<(DropDownHeight, bool)>,
}

pub fn save(
    destination: &Path,
    profiles: &Path,
    identity: &WorkspaceIdentity,
    window: &WindowOptions,
) -> Result<()> {
    WorkspaceStore::open()?.name_for_identity(identity)?;
    write_link(
        destination,
        &std::env::current_exe()?,
        &arguments(profiles, identity, window),
    )
}

pub fn save_profile(
    destination: &Path,
    profiles: &Path,
    name: &str,
    directory: Option<&str>,
    key: &str,
    window: &WindowOptions,
) -> Result<()> {
    let store = ProfileStore::new(profiles.to_owned())?;
    let source = store
        .catalog()?
        .source(name)
        .context("The selected profile is no longer available")?;
    source.check_profile_shortcut(name, directory, key)?;
    let mut args = vec![
        OsStr::new("--expected-profile-key"),
        OsStr::new(key),
        OsStr::new("--profiles"),
        store.path().as_os_str(),
        OsStr::new("--profile"),
        OsStr::new(name),
    ];
    if let Some(path) = directory {
        source.with_launch_directory(path.into())?;
        args.extend([OsStr::new("--directory"), OsStr::new(path)]);
    }
    write_link(
        destination,
        &std::env::current_exe()?,
        &quoted(&args, window),
    )
}

fn write_link(destination: &Path, exe: &Path, arguments: &[u16]) -> Result<()> {
    // The picker returns on a shared thread-pool worker. ShellLink and all
    // its COM interfaces must live and be released in our own STA.
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name("w11term shortcut".into())
            .spawn_scoped(scope, || write_link_sta(destination, exe, arguments))
            .context("Starting the shortcut writer")?
            .join()
            .map_err(|_| anyhow::anyhow!("The shortcut writer stopped"))?
    })
}

fn write_link_sta(destination: &Path, exe: &Path, arguments: &[u16]) -> Result<()> {
    ensure!(
        destination
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("lnk")),
        "Use a .lnk file name for the Windows shortcut"
    );
    let parent = destination
        .parent()
        .context("Choose a folder for the Windows shortcut")?;
    let staging = tempfile::tempdir_in(parent).context("Creating a temporary shortcut folder")?;
    let staged = staging.path().join("shortcut.lnk");
    let _apartment = Apartment::new()?;
    let link: IShellLinkW = unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }?;
    let directory = exe
        .parent()
        .context("The w11term executable has no parent folder")?;
    ensure!(
        !arguments[..arguments.len() - 1].contains(&0),
        "Invalid character in shortcut arguments"
    );
    ensure!(
        arguments.len() + exe.as_os_str().encode_wide().count() + 3 <= 32_767,
        "The Windows shortcut command line is too long"
    );
    unsafe {
        link.SetPath(PCWSTR(terminated(exe.as_os_str()).as_ptr()))?;
        link.SetWorkingDirectory(PCWSTR(terminated(directory.as_os_str()).as_ptr()))?;
        link.SetArguments(PCWSTR(arguments.as_ptr()))?;
        let persist = link.cast::<IPersistFile>()?;
        persist.Save(PCWSTR(terminated(staged.as_os_str()).as_ptr()), false)?;
    }
    let mut contents = File::open(staged)?;
    transcript::save_with(destination, false, |output| {
        io::copy(&mut contents, output).map(|_| ())
    })
}

fn arguments(profiles: &Path, identity: &WorkspaceIdentity, window: &WindowOptions) -> Vec<u16> {
    let id = identity.shortcut_argument();
    quoted(
        &[
            OsStr::new("--profiles"),
            profiles.as_os_str(),
            OsStr::new("--switch-workspace-id"),
            OsStr::new(id.as_ref()),
        ],
        window,
    )
}

fn quoted(args: &[&OsStr], window: &WindowOptions) -> Vec<u16> {
    let mut extra = Vec::new();
    if let Some(name) = &window.name {
        extra.push(format!("--window-name={}", name.as_str()));
    }
    if let Some(chord) = window.summon {
        extra.push("--summon-key".into());
        extra.push(chord.to_string());
    }
    for (selected, flag) in [
        (window.flags.focus_mode, "--focus-mode"),
        (window.flags.always_on_top, "--always-on-top"),
        (window.flags.fullscreen, "--fullscreen"),
    ] {
        if selected {
            extra.push(flag.into());
        }
    }
    if let Some((height, auto_hide)) = window.drop_down {
        extra.push(format!("--drop-down={}", height.percent()));
        if auto_hide {
            extra.push("--drop-down-auto-hide".into());
        }
    }
    let mut line = Vec::new();
    for (index, arg) in args
        .iter()
        .copied()
        .chain(extra.iter().map(OsStr::new))
        .enumerate()
    {
        if index != 0 {
            line.push(u16::from(b' '));
        }
        windows_args::push_quoted(&mut line, arg);
    }
    line.push(0);
    line
}

fn terminated(value: &OsStr) -> Vec<u16> {
    value.encode_wide().chain([0]).collect()
}

struct Apartment;

impl Apartment {
    fn new() -> Result<Self> {
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
        Ok(Self)
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use windows::Win32::{
        Foundation::{HLOCAL, LocalFree},
        System::Com::{COINIT_MULTITHREADED, STGM_READ},
        UI::Shell::CommandLineToArgvW,
    };

    #[test]
    fn an_mta_caller_can_save_a_shortcut_without_changing_apartments() {
        let dir = tempfile::tempdir().unwrap();
        let destination = dir.path().join("Worker.lnk");
        let exe = std::env::current_exe().unwrap();
        let args = quoted(&[OsStr::new("--demo")], &WindowOptions::default());
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap() };
        let _mta = Apartment;
        write_link(&destination, &exe, &args).unwrap();
        assert!(destination.is_file());
    }

    #[test]
    fn shell_link_preserves_the_executable_and_workspace_arguments() {
        let dir = tempfile::tempdir().unwrap();
        let destination = dir.path().join("Ops workspace.lnk");
        let exe = std::env::current_exe().unwrap();
        let profiles = dir.path().join("Ops configs").join("夜間 profiles.json");
        let identity = WorkspaceIdentity::Legacy(r#"Night shift "Ops"\"#.into());
        let args = arguments(&profiles, &identity, &WindowOptions::default());
        write_link(&destination, &exe, &args).unwrap();
        let bytes = std::fs::read(&destination).unwrap();
        assert!(write_link(&destination, &exe, &args).is_err());
        assert_eq!(std::fs::read(&destination).unwrap(), bytes);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);

        let options = read_link(&destination, &exe);
        assert!(options.switch_workspace);
        assert_eq!(options.workspace_shortcut, Some(identity));
        assert_eq!(options.profiles_path, profiles);
        assert!(
            options.window_name.is_none()
                && options.summon_key.is_none()
                && options.drop_down.is_none()
        );
    }

    #[test]
    fn a_window_name_is_literal_even_when_it_looks_like_more_launch_options() {
        let dir = tempfile::tempdir().unwrap();
        let destination = dir.path().join("Named workspace.lnk");
        let exe = std::env::current_exe().unwrap();
        let identity = WorkspaceIdentity::Legacy("Night shift".into());
        let window = WindowOptions {
            flags: WindowFlags {
                focus_mode: true,
                always_on_top: true,
                fullscreen: false,
            },
            name: Some(TabTitle::try_from(r#"--tab "雪" --profile other \"#.to_string()).unwrap()),
            summon: Some("Ctrl+Alt+F8".parse().unwrap()),
            drop_down: Some(("37".parse().unwrap(), true)),
        };
        let args = arguments(&dir.path().join("catalog.json"), &identity, &window);
        write_link(&destination, &exe, &args).unwrap();
        let options = read_link(&destination, &exe);
        assert_eq!(options.workspace_shortcut, Some(identity));
        assert_eq!(options.window_name, window.name);
        assert_eq!(options.window_flags, window.flags);
        assert_eq!(options.summon_key, window.summon);
        assert_eq!(options.drop_down.unwrap().percent(), 37);
        assert!(options.drop_down_auto_hide);
    }

    #[test]
    fn profile_links_recheck_the_saved_target_before_writing_and_preserve_name_and_catalog() {
        let dir = tempfile::tempdir().unwrap();
        let profiles = dir.path().join("Lab 雪.json");
        let name = r#"An "Ops" profile"#;
        let destination = dir.path().join(filename(name));
        let write = |host: &str| {
            let data =
                serde_json::json!({"profiles":{(name):{"user":"dev","host":host,"auth":"none"}}});
            std::fs::write(&profiles, data.to_string()).unwrap();
        };
        write("one.example");
        let source = ProfileStore::new(profiles.clone())
            .unwrap()
            .catalog()
            .unwrap()
            .source(name)
            .unwrap();
        let key = source.profile_shortcut_key(name, None).unwrap();
        write("two.example");
        let window = WindowOptions {
            drop_down: Some((DropDownHeight::default(), false)),
            ..Default::default()
        };
        assert!(save_profile(&destination, &profiles, name, None, &key, &window).is_err());
        assert!(!destination.exists());
        write("one.example");
        save_profile(&destination, &profiles, name, None, &key, &window).unwrap();
        let options = read_link(&destination, &std::env::current_exe().unwrap());
        assert_eq!(options.initial_profile.as_deref(), Some(name));
        assert_eq!(options.profiles_path, profiles);
        assert_eq!(options.drop_down.unwrap().percent(), 50);
        assert!(!options.drop_down_auto_hide);
    }

    #[test]
    fn folder_link_preserves_the_named_wsl_distribution_and_literal_path() {
        let dir = tempfile::tempdir().unwrap();
        let profiles = dir.path().join("profiles.json");
        std::fs::write(&profiles, r#"{"profiles":{"Linux":{"backend":"local","executable":"wsl.exe","args":["-d","Ubuntu","--cd","/old"]}}}"#).unwrap();
        let source = ProfileStore::new(profiles.clone())
            .unwrap()
            .catalog()
            .unwrap()
            .source("Linux")
            .unwrap();
        let path = r#"/srv/Pilot's "Ops" %USERPROFILE%;雪\"#;
        let key = source.profile_shortcut_key("Linux", Some(path)).unwrap();
        let dest = dir.path().join("Folder.lnk");
        let window = WindowOptions::default();
        assert!(save_profile(&dest, &profiles, "Linux", Some("/srv"), &key, &window).is_err());
        assert!(!dest.exists());
        save_profile(&dest, &profiles, "Linux", Some(path), &key, &window).unwrap();
        let options = read_link(&dest, &std::env::current_exe().unwrap());
        let w11term::options::Source::Local(local) = options.source else {
            panic!("Expected WSL")
        };
        assert_eq!(local.args, ["-d", "Ubuntu", "--cd", path]);
    }

    fn read_link(destination: &Path, exe: &Path) -> w11term::options::Options {
        let _apartment = Apartment::new().unwrap();
        let link: IShellLinkW =
            unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }.unwrap();
        let mut target = [0; 1024];
        // Begin with argv[0], then ask the Windows parser to decode the arguments
        // read back from the real shortcut.
        let prefix: Vec<_> = "w11term.exe ".encode_utf16().collect();
        let mut command = [0; 4096];
        command[..prefix.len()].copy_from_slice(&prefix);
        unsafe {
            link.cast::<IPersistFile>()
                .unwrap()
                .Load(
                    PCWSTR(terminated(destination.as_os_str()).as_ptr()),
                    STGM_READ,
                )
                .unwrap();
            link.GetPath(&mut target, std::ptr::null_mut(), 0).unwrap();
            link.GetArguments(&mut command[prefix.len()..]).unwrap();
        }
        let target = unsafe { PCWSTR(target.as_ptr()).to_string() }.unwrap();
        assert_eq!(
            PathBuf::from(target).canonicalize().unwrap(),
            exe.canonicalize().unwrap()
        );
        let mut count = 0;
        let argv = unsafe { CommandLineToArgvW(PCWSTR(command.as_ptr()), &mut count) };
        assert!(!argv.is_null());
        let args = unsafe {
            let parsed = std::slice::from_raw_parts(argv, count as usize)
                .iter()
                .skip(1)
                .map(|arg| arg.to_string())
                .collect::<Result<Vec<_>, _>>();
            LocalFree(Some(HLOCAL(argv.cast())));
            parsed.unwrap()
        };
        w11term::options::Options::parse_from(args)
            .unwrap()
            .unwrap()
    }
}
