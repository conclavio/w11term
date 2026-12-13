use super::*;
use windows::{
    Win32::{
        Foundation::{HLOCAL, LocalFree},
        System::Registry::REG_OPTION_VOLATILE,
        UI::Shell::CommandLineToArgvW,
    },
    core::HSTRING,
};

const APP: &str = r"C:\Program Files\Team's 雪\w11term.exe";
const UPDATE: &str = r"C:\Tools\w11term.exe";

// Keep test verbs outside Software\Classes. Only clean up a root that we
// exclusively created. None of these keys survive a Windows restart.
fn isolated(test: impl FnOnce(&Menus) + std::panic::UnwindSafe) {
    let path = format!(r"Software\w11term-menu-test-{:016x}", rand::random::<u64>());
    let root = Key::create(HKEY_CURRENT_USER, &path, REG_OPTION_VOLATILE).unwrap();
    let menus = Menus {
        root: root.0,
        options: REG_OPTION_VOLATILE,
        paths: ["folder", "background", "drive"],
    };
    let result = std::panic::catch_unwind(|| test(&menus));
    for verb in menus.paths {
        let _ = Key::delete(root.0, &format!(r"{verb}\command"));
        let _ = Key::delete(root.0, verb);
    }
    drop(root);
    Key::delete(HKEY_CURRENT_USER, &path).unwrap();
    if let Err(error) = result {
        std::panic::resume_unwind(error);
    }
}

#[test]
fn a_portable_install_can_be_checked_repaired_moved_and_removed() {
    isolated(|menus| {
        let run = |action, path: &str| menus.apply(action, Path::new(path)).unwrap();
        let initial = run(Action::Status, APP);
        assert!(!initial.installed && !initial.changed && initial.folder.is_none());
        let installed = run(Action::Install, APP);
        assert!(installed.installed && installed.changed);
        assert!(!run(Action::Install, APP).changed);
        for verb in menus.paths {
            assert_eq!(
                menus.inspect(verb).unwrap().as_deref(),
                Some(Path::new(APP))
            );
        }
        menus
            .replace("background", Some(Path::new(APP)), None)
            .unwrap();
        let partial = run(Action::Status, APP);
        assert!(!partial.installed && partial.background.is_none() && partial.folder.is_some());
        assert!(run(Action::Install, APP).changed);
        let moved = run(Action::Status, UPDATE);
        assert!(!moved.installed && moved.drive.as_deref() == Some(Path::new(APP)));
        assert!(run(Action::Install, UPDATE).changed);
        assert!(run(Action::Status, UPDATE).installed);
        assert!(run(Action::Remove, UPDATE).changed);
        assert!(!run(Action::Remove, UPDATE).changed);
        for path in menus.paths {
            assert!(menus.inspect(path).unwrap().is_none());
        }
    });
}

#[test]
fn changes_after_preflight_roll_back_the_earlier_menu() {
    isolated(|menus| {
        // Give two slots the same key so that the first write invalidates
        // the second slot's snapshot, without racing a separate process.
        let collision = Menus {
            root: menus.root,
            options: menus.options,
            paths: ["folder", "folder", "drive"],
        };
        assert!(collision.apply(Action::Install, Path::new(APP)).is_err());
        assert!(menus.inspect("folder").unwrap().is_none());
        menus.apply(Action::Install, Path::new(APP)).unwrap();
        assert!(collision.apply(Action::Install, Path::new(UPDATE)).is_err());
        assert!(
            menus
                .apply(Action::Status, Path::new(APP))
                .unwrap()
                .installed
        );
    });
}

#[test]
fn a_foreign_or_customized_verb_blocks_the_entire_change() {
    isolated(|menus| {
        let key = Key::create(menus.root, "drive", menus.options).unwrap();
        key.write("MUIVerb", "Custom").unwrap();
        assert!(menus.apply(Action::Install, Path::new(APP)).is_err());
        assert!(menus.inspect("folder").unwrap().is_none());
        assert_eq!(key.read("MUIVerb").unwrap(), "Custom");
        drop(key);
        Key::delete(menus.root, "drive").unwrap();
        menus.apply(Action::Install, Path::new(APP)).unwrap();
        Key::create(menus.root, r"drive\extra", menus.options).unwrap();
        assert!(menus.apply(Action::Remove, Path::new(APP)).is_err());
        assert!(menus.apply(Action::Install, Path::new(UPDATE)).is_err());
        Key::delete(menus.root, r"drive\extra").unwrap();
        assert!(
            menus
                .apply(Action::Status, Path::new(APP))
                .unwrap()
                .installed
        );
    });
}

#[test]
fn explorer_quoting_keeps_one_literal_path_including_at_the_drive_root() {
    for path in [
        r"C:\",
        r"C:\Team's notes & tools (100%)\雪",
        r"C:\hash # [root]",
    ] {
        let line = command(APP).replace("%V", path);
        let mut count = 0;
        let args = unsafe { CommandLineToArgvW(&HSTRING::from(line), &mut count) };
        assert!(!args.is_null());
        let parsed = unsafe {
            let parsed = std::slice::from_raw_parts(args, count as usize)
                .iter()
                .map(|s| s.to_string())
                .collect::<Result<Vec<_>, _>>();
            LocalFree(Some(HLOCAL(args.cast())));
            parsed.unwrap()
        };
        assert_eq!(parsed.len(), 3);
        assert_eq!(parsed[0], APP);
        assert_eq!(parsed[1], "--directory");
        assert_eq!(std::path::absolute(&parsed[2]).unwrap(), Path::new(path));
    }
    for bad in [
        "w11term.exe",
        r"C:\Other.exe",
        r"C:\%V\w11term.exe",
        "C:\\bad\"\u{0000}\\w11term.exe",
    ] {
        assert!(executable(Path::new(bad)).is_err());
    }
}
