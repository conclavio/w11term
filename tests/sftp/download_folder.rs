use super::*;
use std::path::Path;
use w11term::sftp::{CHUNK, Operation};

async fn fetch(pane: &Session, remote: &str, local: &Path) -> Result<Value, String> {
    guarded_job(
        pane,
        None,
        Operation::GetDir {
            remote: remote.into(),
            local: local.into(),
            preserve_mtime: false,
        },
    )
    .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn download_mtime_is_opt_in_and_preserves_files_empty_folders_and_the_root() {
    let (pane, _, remote, _, server) = fixture(false).await;
    let tree = remote.path().join("tree");
    let file = tree.join("data/hello");
    fs::create_dir_all(tree.join("data/empty")).unwrap();
    fs::write(&file, b"downloaded data").unwrap();
    let paths = ["data/hello", "data/empty", "data", ""];
    let times = [1_000_000_006, 1_000_000_004, 1_000_000_002, 1_000_000_000];
    let expected = std::array::from_fn::<_, 4, _>(|index| {
        set_fixture_modified(&tree.join(paths[index]), times[index])
    });
    let destination = tempfile::tempdir().unwrap();

    for (name, preserve_mtime) in [
        ("default", false),
        ("preserved", true),
        ("unreported", true),
    ] {
        if name == "unreported" {
            fs::write(remote.path().join("no-fstat"), []).unwrap();
        }
        let path = destination.path().join(name);
        guarded_job(
            &pane,
            None,
            Operation::Get {
                remote: "/tree/data/hello".into(),
                local: path.clone(),
                overwrite: false,
                max_bytes: None,
                expected_sha256: None,
                resume: false,
                preserve_mtime,
            },
        )
        .await
        .unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"downloaded data");
        assert_eq!(
            fs::metadata(&path).unwrap().modified().unwrap() == expected[0],
            name == "preserved"
        );
    }

    // A server without FSTAT still provides the tree entries' times via LSTAT.
    let path = destination.path().join("tree");
    guarded_job(
        &pane,
        None,
        Operation::GetDir {
            remote: "/tree".into(),
            local: path.clone(),
            preserve_mtime: true,
        },
    )
    .await
    .unwrap();
    for (entry, expected) in paths.into_iter().zip(expected) {
        assert_eq!(
            fs::metadata(path.join(entry)).unwrap().modified().unwrap(),
            expected,
            "{entry}"
        );
    }
    assert_eq!(
        fs::read_to_string(path.join("data/hello:Zone.Identifier")).unwrap(),
        "[ZoneTransfer]\r\nZoneId=3\r\n"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn download_folder_preserves_tree_and_skips_links_and_special_files() {
    let (pane, _, root, _, server) = fixture(false).await;
    let tree = root.path().join("tree");
    fs::create_dir_all(tree.join("遊び/empty")).unwrap();
    fs::write(tree.join("遊び/.hidden"), b"\0\xff\x7f").unwrap();
    fs::write(tree.join("socket"), b"never read").unwrap();
    fs::create_dir(root.path().join("outside")).unwrap();
    directory_junction(root.path(), r"tree\link", "outside");
    fs::write(root.path().join("tree-unknown-size"), []).unwrap();
    let local = tempfile::tempdir().unwrap();
    let dest = local.path().join("copy");
    let reply = fetch(&pane, "/tree/", &dest).await.unwrap();
    assert_eq!(
        (
            reply["files"].as_u64(),
            reply["directories"].as_u64(),
            reply["skipped"].as_u64()
        ),
        (Some(1), Some(3), Some(2))
    );
    assert_eq!(reply["bytes_transferred"], 3);
    assert_eq!(fs::read(dest.join("遊び/.hidden")).unwrap(), b"\0\xff\x7f");
    assert!(dest.join("遊び/empty").is_dir());
    assert!(!dest.join("link").exists());
    assert!(!dest.join("socket").exists());
    assert!(
        fetch(&pane, "/tree/link/.", &local.path().join("linked"))
            .await
            .is_err()
    );
    assert_eq!(fs::read_dir(local.path()).unwrap().count(), 1);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn get_dir_retries_a_locked_descendant_and_reports_the_completed_tree_if_it_stays_locked() {
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::Storage::FileSystem::{
        FILE_ADD_FILE, FILE_FLAG_BACKUP_SEMANTICS, FILE_SHARE_READ, FILE_SHARE_WRITE,
    };

    let (pane, _, remote, _, server) = fixture(false).await;
    let tree = remote.path().join("tree");
    fs::create_dir_all(tree.join("nested")).unwrap();
    fs::write(tree.join("nested/first"), b"verified before lock").unwrap();
    fs::write(tree.join("last"), b"verified after lock").unwrap();
    fs::write(remote.path().join("tree-test-names"), "nested\nlast").unwrap();
    let trace = remote.path().join("transfer-trace");
    let gate = remote.path().join("hold-transfer-close");

    for keep_locked in [false, true] {
        let local = tempfile::tempdir().unwrap();
        let destination = local.path().join("download");
        fs::write(&trace, []).unwrap();
        fs::write(&gate, []).unwrap();
        let mut download = std::pin::pin!(fetch(&pane, "/tree", &destination));
        tokio::select! {
            result = &mut download => panic!("download ended before first CLOSE: {result:?}"),
            () = cancellation::wait_for_packet(&trace, "CLOSE") => {}
        }
        // The client sends CLOSE after syncing and marking the local file.
        let mut entries = fs::read_dir(local.path()).unwrap();
        let stage = entries
            .next()
            .unwrap()
            .unwrap()
            .path()
            .canonicalize()
            .unwrap();
        assert!(entries.next().is_none());
        drop(entries);
        let blocker = fs::OpenOptions::new()
            .read(true)
            .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE).0)
            .open(stage.join("nested/first"))
            .unwrap();
        fs::remove_file(&gate).unwrap();

        let completed = if keep_locked {
            let error = download.await.unwrap_err();
            assert!(
                error.starts_with(&format!(
                    "SFTP: Completed download kept at {}: ",
                    stage.display()
                )),
                "{error}"
            );
            assert!(!destination.exists());
            drop(blocker);
            &stage
        } else {
            // The download holds its root read-only until the final directory CLOSE.
            // Obtaining write access to that directory marks the end of copying.
            tokio::time::timeout(Duration::from_secs(5), async {
                loop {
                    match fs::OpenOptions::new()
                        .access_mode(FILE_ADD_FILE.0)
                        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
                        .open(&stage)
                    {
                        Ok(_) => break,
                        Err(error) if error.raw_os_error() == Some(32) => {
                            tokio::time::sleep(Duration::from_millis(5)).await;
                        }
                        Err(error) => panic!("waiting for completed stage: {error}"),
                    }
                }
            })
            .await
            .expect("root remained pinned for copying");
            assert!(
                tokio::time::timeout(Duration::from_millis(150), &mut download)
                    .await
                    .is_err()
            );
            assert!(!destination.exists());
            drop(blocker);
            let reply = download.await.unwrap();
            assert_eq!(reply["files"], 2);
            assert!(!stage.exists());
            &destination
        };
        assert_eq!(fs::read_dir(local.path()).unwrap().count(), 1);
        assert_eq!(
            fs::read(completed.join("nested/first")).unwrap(),
            b"verified before lock"
        );
        assert_eq!(
            fs::read(completed.join("last")).unwrap(),
            b"verified after lock"
        );
    }
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn invalid_names_duplicates_short_files_and_redirects_never_publish_partial_trees() {
    let (pane, _, root, _, server) = fixture(false).await;
    let tree = root.path().join("tree");
    fs::create_dir(&tree).unwrap();
    fs::write(tree.join("data"), vec![0xab; CHUNK + 1]).unwrap();
    let local = tempfile::tempdir().unwrap();
    let dest = local.path().join("output");
    let list = root.path().join("tree-test-names");
    for (names, expected) in [
        ("data\n../escape", "Windows filename"),
        ("data\nCON.txt", "Windows filename"),
        ("data\nDATA", "colliding"),
        ("data\ndata", "colliding"),
    ] {
        fs::write(&list, names).unwrap();
        let err = fetch(&pane, "/tree", &dest).await.unwrap_err();
        assert!(err.contains(expected), "{err}");
        assert_eq!(fs::read_dir(local.path()).unwrap().count(), 0);
    }
    fs::remove_file(&list).unwrap();
    let deep = (0..33).fold(tree.clone(), |path, _| path.join("d"));
    fs::create_dir_all(&deep).unwrap();
    let err = fetch(&pane, "/tree", &dest).await.unwrap_err();
    assert!(err.contains("levels"), "{err}");
    assert_eq!(fs::read_dir(local.path()).unwrap().count(), 0);
    fs::remove_dir_all(tree.join("d")).unwrap();
    for (marker, expected) in [
        ("tree-early-eof", "ended after"),
        ("tree-redirect", "symlink"),
        ("empty-tree-page", "empty SFTP directory page"),
    ] {
        let marker = root.path().join(marker);
        fs::write(&marker, []).unwrap();
        let err = fetch(&pane, "/tree", &dest).await.unwrap_err();
        assert!(err.contains(expected), "{err}");
        assert_eq!(fs::read_dir(local.path()).unwrap().count(), 0);
        fs::remove_file(marker).unwrap();
    }
    fs::write(root.path().join("disconnect-tree-read"), []).unwrap();
    assert!(fetch(&pane, "/tree", &dest).await.is_err());
    assert_eq!(fs::read_dir(local.path()).unwrap().count(), 0);
    server.abort();
}
