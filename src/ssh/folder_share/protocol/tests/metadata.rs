use super::*;
use std::{io::Write, os::windows::fs::OpenOptionsExt, path::Path, time::Duration};
use windows::Win32::Storage::FileSystem::{FILE_FLAG_BACKUP_SEMANTICS, FILE_WRITE_ATTRIBUTES};

// Keep the original writer open until the wire assertions are complete.
// Closing it before seeding the times allows a concurrent Windows reader
// of the newly written file to replace the seeded last-access timestamp.
fn create_file(path: &Path, text: &[u8]) -> fs::File {
    let mut file = fs::File::create_new(path).unwrap();
    file.write_all(text).unwrap();
    file
}

fn set_windows_times(file: &fs::File, accessed: u32, modified: u32) {
    let time = |seconds| std::time::UNIX_EPOCH + Duration::new(u64::from(seconds), 750_000_000);
    file.set_times(
        fs::FileTimes::new()
            .set_accessed(time(accessed))
            .set_modified(time(modified)),
    )
    .unwrap();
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
        .access_mode(FILE_WRITE_ATTRIBUTES.0)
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
        set_windows_times(file, accessed, modified);
        for request in [
            Packet::from(Stat {
                id: ID,
                path: name.into(),
            }),
            Lstat {
                id: ID,
                path: name.into(),
            }
            .into(),
        ] {
            check_attributes(
                &stat_reply(&mut export, request),
                accessed,
                modified,
                size,
                mode,
            );
        }
        let open_request = if name == "logs" {
            opendir(name)
        } else {
            open(name, OpenFlags::READ)
        };
        let handle = handle(wire_reply(&mut export, open_request));
        let attrs = stat_reply(&mut export, Fstat { id: ID, handle });
        check_attributes(&attrs, accessed, modified, size, mode);
    }

    // Enumerating logs above can advance its access time on NTFS. Seed the
    // child files again before opening a new independent directory snapshot.
    for (_, file, accessed, modified, ..) in entries {
        set_windows_times(file, accessed, modified);
    }
    let root = handle(wire_reply(&mut export, opendir("/")));
    let Packet::Name(page) = wire_reply(
        &mut export,
        ReadDir {
            id: ID,
            handle: root,
        },
    ) else {
        panic!("expected directory entries");
    };
    assert_eq!(page.files.len(), entries.len());
    for (file, (name, _, accessed, modified, size, mode)) in page.files.iter().zip(entries) {
        assert_eq!(file.filename, name);
        check_attributes(&file.attrs, accessed, modified, size, mode);
    }
}

#[test]
fn read_only_file_handle_observes_timestamp_changes_made_on_windows() {
    let (folder, mut export) = fixture();
    let notes = create_file(&folder.path().join("notes"), b"hello");
    set_windows_times(&notes, 2_200_000_011, 2_200_000_023);
    let handle = handle(wire_reply(&mut export, open("notes", OpenFlags::READ)));
    let stat = || Fstat {
        id: ID,
        handle: handle.clone(),
    };
    check_attributes(
        &stat_reply(&mut export, stat()),
        2_200_000_011,
        2_200_000_023,
        5,
        0o100444,
    );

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
