use super::*;
use std::{io::Write, os::windows::fs::OpenOptionsExt, path::Path, time::Duration};
use windows::Win32::Storage::FileSystem::{
    FILE_FLAG_BACKUP_SEMANTICS, FILE_READ_ATTRIBUTES, FILE_WRITE_ATTRIBUTES,
};

// Keep the original handle for an independent Windows metadata check.
fn create_file(path: &Path, text: &[u8]) -> fs::File {
    let mut file = fs::File::create_new(path).unwrap();
    file.write_all(text).unwrap();
    file
}

fn seeded_time(seconds: u32) -> std::time::SystemTime {
    std::time::UNIX_EPOCH + Duration::new(u64::from(seconds), 750_000_000)
}

fn set_windows_times(file: &fs::File, accessed: u32, modified: u32) {
    file.set_times(
        fs::FileTimes::new()
            .set_accessed(seeded_time(accessed))
            .set_modified(seeded_time(modified)),
    )
    .unwrap();
}

// Another Windows reader can update atime between STAT, OPEN and FSTAT,
// or while OPENDIR captures children. Only the original Windows handles can
// invalidate a snapshot. Never retry based on the SFTP reply.
fn stable_snapshot<T>(files: &[(&fs::File, u32, u32)], mut snapshot: impl FnMut() -> T) -> T {
    for _ in 0..4 {
        for &(file, accessed, modified) in files {
            set_windows_times(file, accessed, modified);
        }
        let captured = snapshot();
        if files.iter().all(|&(file, accessed, _)| {
            file.metadata().unwrap().accessed().unwrap() == seeded_time(accessed)
        }) {
            return captured;
        }
    }
    panic!("Windows access times changed during four consecutive metadata snapshots");
}

fn wire_reply(export: &mut Export, request: impl Into<Packet>) -> Packet {
    let frame = Bytes::try_from(export.reply(request.into())).unwrap();
    assert_eq!(&frame[5..9], &ID.to_be_bytes());
    let mut body = frame.slice(4..);
    let packet = Packet::try_from(&mut body).unwrap();
    assert!(body.is_empty());
    packet
}

fn stat_reply(export: &mut Export, request: impl Into<Packet>) -> FileAttributes {
    match wire_reply(export, request) {
        Packet::Attrs(reply) => reply.attrs,
        reply => panic!("expected SFTP ATTRS, received {reply:?}"),
    }
}

#[track_caller]
fn check_attributes(attrs: &FileAttributes, accessed: u32, modified: u32, size: u64, mode: u32) {
    assert_eq!((attrs.atime, attrs.mtime), (Some(accessed), Some(modified)));
    assert_eq!((attrs.size, attrs.permissions), (Some(size), Some(mode)));
    assert_eq!((attrs.uid, attrs.gid), (None, None));
}

#[test]
fn read_only_share_reports_file_and_directory_times_in_sftp_v3_replies() {
    let (folder, mut export) = fixture();
    let notes = create_file(&folder.path().join("notes"), b"abc");
    fs::create_dir(folder.path().join("logs")).unwrap();
    let logs = fs::OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES.0 | FILE_WRITE_ATTRIBUTES.0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(folder.path().join("logs"))
        .unwrap();
    // The SFTP v3 timestamp fields remain unsigned past 2038. Fractional
    // Windows times must round down to whole seconds on the wire.
    let entries = [
        ("logs", &logs, 2_200_000_301, 2_200_000_403, 0, 0o040555),
        ("notes", &notes, 2_200_000_101, 2_200_000_209, 3, 0o100444),
    ];
    for (name, file, accessed, modified, size, mode) in entries {
        let seed = [(file, accessed, modified)];
        let replies = stable_snapshot(&seed, || {
            let stat = stat_reply(
                &mut export,
                Stat {
                    id: ID,
                    path: name.into(),
                },
            );
            let lstat = stat_reply(
                &mut export,
                Lstat {
                    id: ID,
                    path: name.into(),
                },
            );
            [stat, lstat]
        });
        for attrs in replies {
            check_attributes(&attrs, accessed, modified, size, mode);
        }

        let attrs = if name == "logs" {
            // OPENDIR snapshots the directory timestamp before listing it.
            // The listing itself can update the Windows access time.
            set_windows_times(file, accessed, modified);
            let handle = handle(wire_reply(&mut export, opendir(name)));
            stat_reply(&mut export, Fstat { id: ID, handle })
        } else {
            // File FSTAT reads live metadata. Seed after OPEN and verify
            // through the original Windows handle while both are still open.
            let handle = handle(wire_reply(&mut export, open(name, OpenFlags::READ)));
            stable_snapshot(&seed, || {
                stat_reply(
                    &mut export,
                    Fstat {
                        id: ID,
                        handle: handle.clone(),
                    },
                )
            })
        };
        check_attributes(&attrs, accessed, modified, size, mode);
    }

    let seeds = entries.map(|(_, file, accessed, modified, ..)| (file, accessed, modified));
    let page = stable_snapshot(&seeds, || {
        let root = handle(wire_reply(&mut export, opendir("/")));
        let Packet::Name(page) = wire_reply(
            &mut export,
            ReadDir {
                id: ID,
                handle: root.clone(),
            },
        ) else {
            panic!("expected directory entries");
        };
        status(
            wire_reply(
                &mut export,
                Close {
                    id: ID,
                    handle: root,
                },
            ),
            StatusCode::Ok,
        );
        page
    });
    assert_eq!(page.files.len(), entries.len());
    for (file, (name, _, accessed, modified, size, mode)) in page.files.iter().zip(entries) {
        assert_eq!(file.filename, name);
        check_attributes(&file.attrs, accessed, modified, size, mode);
    }
}

#[test]
fn directory_snapshot_reseeds_only_when_windows_access_times_change() {
    let file = tempfile::tempfile().unwrap();
    let mut attempts = 0;
    let observed = stable_snapshot(&[(&file, 2_200_000_101, 2_200_000_209)], || {
        attempts += 1;
        if attempts == 1 {
            file.set_times(fs::FileTimes::new().set_accessed(seeded_time(1_700_000_000)))
                .unwrap();
        }
        file.metadata().unwrap().accessed().unwrap()
    });
    assert_eq!(attempts, 2);
    assert_eq!(observed, seeded_time(2_200_000_101));
}

#[test]
fn fstat_discards_a_snapshot_if_windows_changed_the_access_time_after_open() {
    let (folder, mut export) = fixture();
    let notes = create_file(&folder.path().join("notes"), b"abc");
    let handle = handle(wire_reply(&mut export, open("notes", OpenFlags::READ)));
    let mut attempts = 0;
    let attrs = stable_snapshot(&[(&notes, 2_200_000_101, 2_200_000_209)], || {
        attempts += 1;
        if attempts == 1 {
            notes
                .set_times(fs::FileTimes::new().set_accessed(seeded_time(1_700_000_000)))
                .unwrap();
        }
        stat_reply(
            &mut export,
            Fstat {
                id: ID,
                handle: handle.clone(),
            },
        )
    });
    assert!(attempts > 1);
    check_attributes(&attrs, 2_200_000_101, 2_200_000_209, 3, 0o100444);
}

#[test]
fn read_only_file_handle_observes_timestamp_changes_made_on_windows() {
    let (folder, mut export) = fixture();
    let notes = create_file(&folder.path().join("notes"), b"hello");
    let handle = handle(wire_reply(&mut export, open("notes", OpenFlags::READ)));
    let stat = || Fstat {
        id: ID,
        handle: handle.clone(),
    };
    let attrs = stable_snapshot(&[(&notes, 2_200_000_011, 2_200_000_023)], || {
        stat_reply(&mut export, stat())
    });
    check_attributes(&attrs, 2_200_000_011, 2_200_000_023, 5, 0o100444);

    set_windows_times(&notes, 2_200_000_071, 2_200_000_089);
    status(
        wire_reply(
            &mut export,
            FSetStat {
                id: ID,
                handle: handle.clone(),
                attrs: FileAttributes {
                    atime: Some(100),
                    mtime: Some(200),
                    ..FileAttributes::empty()
                },
            },
        ),
        StatusCode::PermissionDenied,
    );
    check_attributes(
        &stat_reply(&mut export, stat()),
        2_200_000_071,
        2_200_000_089,
        5,
        0o100444,
    );
}
