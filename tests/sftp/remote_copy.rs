use super::guarded_job as run;
use super::*;
use w11term::sftp::{CopyDestination, Operation};

fn copy() -> Operation {
    Operation::CopyEntry {
        from: "/original.bin".into(),
        destination: CopyDestination::Folder {
            directory: "/archive".into(),
            is_canonical: false,
        },
    }
}

fn archive_names(root: &std::path::Path) -> Vec<String> {
    fs::read_dir(root.join("archive"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn duplicate_accepts_a_literal_sibling_name_and_keeps_existing_files() {
    let (pane, _, remote, _, server) = fixture(false).await;
    let root = remote.path();
    let generation = Some(pane.frames.load().connection_generation);
    fs::write(root.join("original.bin"), b"source\0bytes").unwrap();
    fs::write(root.join("existing.bin"), b"keep").unwrap();
    fs::write(root.join("rename-trace.jsonl"), []).unwrap();

    let duplicate = |name: &str| Operation::CopyEntry {
        from: "/original.bin".into(),
        destination: CopyDestination::Sibling { name: name.into() },
    };
    for name in [
        "",
        " ",
        ".",
        "..",
        "/outside",
        "../outside",
        "sub\\file.bin",
        "line\nfeed",
        "nul\0byte",
        "original.bin",
        "existing.bin",
    ] {
        let error = run(&pane, generation, duplicate(name)).await.unwrap_err();
        assert!(error.contains("Copy was not started"), "{name:?}: {error}");
    }
    assert!(mutation_trace(root, "rename-trace.jsonl").is_empty());
    let new_name = "a $literal 雪.bin";
    assert_eq!(
        run(&pane, generation, duplicate(new_name)).await.unwrap(),
        json!({"directory":"/","bytes_copied":12})
    );
    let renames = mutation_trace(root, "rename-trace.jsonl");
    assert_eq!(renames.len(), 1);
    assert!(renames[0][0].starts_with("/.w11term-copy-"));
    assert_eq!(renames[0][1], format!("/{new_name}"));
    assert_eq!(fs::read(root.join(new_name)).unwrap(), b"source\0bytes");
    assert_eq!(
        fs::read(root.join("original.bin")).unwrap(),
        b"source\0bytes"
    );
    assert_eq!(fs::read(root.join("existing.bin")).unwrap(), b"keep");
    assert!(!fs::read_dir(root).unwrap().any(|entry| {
        entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".w11term-copy-")
    }));
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn copy_uses_the_extension_or_relays_bounded_packets() {
    for (advertised, rejects) in [(false, false), (true, false), (true, true)] {
        let (pane, _, remote, opens, server) = fixture(false).await;
        let root = remote.path();
        let bytes: Vec<u8> = (0..70_000).map(|i| (i % 251) as u8).collect();
        fs::write(root.join("original.bin"), &bytes).unwrap();
        fs::create_dir(root.join("archive")).unwrap();
        fs::write(root.join("small-reads"), []).unwrap();
        fs::write(root.join("no-read-delay"), []).unwrap();
        fs::write(root.join("transfer-trace"), []).unwrap();
        if advertised {
            fs::write(root.join("fixture-copy-data"), []).unwrap();
        }
        if rejects {
            fs::write(root.join("reject-copy-data"), []).unwrap();
        }
        let generation = pane.frames.load().connection_generation;
        let channels = opens.load(Ordering::Relaxed);
        for expected in [None, Some(generation + 1)] {
            assert!(
                run(&pane, expected, copy())
                    .await
                    .unwrap_err()
                    .contains("not started")
            );
            assert_eq!(opens.load(Ordering::Relaxed), channels);
        }
        let result = run(&pane, Some(generation), copy()).await.unwrap();
        assert_eq!(
            result,
            json!({"directory":"/archive","bytes_copied":bytes.len()})
        );
        assert_eq!(archive_names(root), ["original.bin"]);
        assert_eq!(fs::read(root.join("archive/original.bin")).unwrap(), bytes);
        assert_eq!(fs::read(root.join("original.bin")).unwrap(), bytes);
        let trace = fs::read_to_string(root.join("transfer-trace")).unwrap();
        assert_eq!(trace.contains("COPY-DATA"), advertised, "{trace}");
        let offsets = |prefix: &str| {
            trace
                .lines()
                .filter_map(|line| line.strip_prefix(prefix))
                .map(|offset| offset.parse::<usize>().unwrap())
                .collect::<Vec<_>>()
        };
        let mut expected = Vec::new();
        if !advertised || rejects {
            expected.extend((0..bytes.len()).step_by(512));
        }
        assert_eq!(offsets("WRITE "), expected);
        if !expected.is_empty() {
            expected.push(bytes.len()); // Verify EOF after the final short packet.
        }
        assert_eq!(offsets("READ "), expected);
        server.abort();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn copy_keeps_existing_names_and_removes_failed_staging_files() {
    let (pane, _, remote, _, server) = fixture(false).await;
    let root = remote.path();
    let generation = Some(pane.frames.load().connection_generation);
    let bytes = vec![123; 70_000];
    fs::write(root.join("original.bin"), &bytes).unwrap();
    fs::create_dir(root.join("archive")).unwrap();
    fs::write(root.join("archive/original.bin"), b"existing").unwrap();
    let error = run(&pane, generation, copy()).await.unwrap_err();
    assert!(error.contains("already exists"), "{error}");
    assert_eq!(
        fs::read(root.join("archive/original.bin")).unwrap(),
        b"existing"
    );
    fs::remove_file(root.join("archive/original.bin")).unwrap();

    fs::write(root.join("tree-early-eof"), []).unwrap();
    let error = run(&pane, generation, copy()).await.unwrap_err();
    assert!(error.contains("source shrank"), "{error}");
    assert!(archive_names(root).is_empty());
    fs::remove_file(root.join("tree-early-eof")).unwrap();

    fs::write(root.join("race-next-rename"), []).unwrap();
    assert!(run(&pane, generation, copy()).await.is_err());
    assert_eq!(archive_names(root), ["original.bin"]);
    assert_eq!(
        fs::read(root.join("archive/original.bin")).unwrap(),
        b"racing entry"
    );
    assert_eq!(fs::read(root.join("original.bin")).unwrap(), bytes);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn successful_copy_data_status_does_not_publish_a_short_copy() {
    let (pane, _, remote, _, server) = fixture(false).await;
    let root = remote.path();
    fs::write(root.join("original.bin"), b"keep every byte").unwrap();
    fs::create_dir(root.join("archive")).unwrap();
    fs::write(root.join("fixture-copy-data"), []).unwrap();
    fs::write(root.join("short-copy-data"), []).unwrap();
    let generation = Some(pane.frames.load().connection_generation);
    let error = run(&pane, generation, copy()).await.unwrap_err();
    assert!(error.contains("did not stage a complete copy"), "{error}");
    assert!(archive_names(root).is_empty());
    assert_eq!(
        fs::read(root.join("original.bin")).unwrap(),
        b"keep every byte"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn copy_reports_lost_publication_acknowledgement_without_replay() {
    let (Source::Ssh(mut ssh), remote, _, server) = fixture_connections(false, 2).await else {
        unreachable!()
    };
    let root = remote.path();
    ssh.player.reconnect = true;
    fs::write(root.join("original.bin"), b"keep every byte").unwrap();
    fs::create_dir(root.join("archive")).unwrap();
    fs::write(root.join("rename-trace.jsonl"), []).unwrap();
    fs::write(root.join("disconnect-after-rename"), []).unwrap();
    let pane = Session::start(Source::Ssh(ssh));
    for generation in [1, 2] {
        tokio::time::timeout(Duration::from_secs(8), async {
            while pane.frames.load().connection_generation != generation {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        if generation == 1 {
            let error = run(&pane, Some(generation), copy()).await.unwrap_err();
            assert!(error.contains("publication outcome unknown"), "{error}");
        }
    }
    let renames = mutation_trace(root, "rename-trace.jsonl");
    assert_eq!(renames.len(), 1);
    assert!(renames[0][0].starts_with("/archive/.w11term-copy-"));
    assert_eq!(renames[0][1], "/archive/original.bin");
    assert_eq!(
        fs::read(root.join("archive/original.bin")).unwrap(),
        b"keep every byte"
    );
    assert_eq!(
        fs::read(root.join("original.bin")).unwrap(),
        b"keep every byte"
    );
    server.abort();
}

fn missing_source(relative: &str, size: u64, mtime: Option<u32>) -> Operation {
    Operation::ReadMissingSource {
        root: "/tree".into(),
        relative: relative.into(),
        size,
        mtime,
    }
}

fn create_missing(root: &str, relative: &str, bytes: Vec<u8>) -> Operation {
    Operation::CreateMissingFile {
        root: root.into(),
        relative: relative.into(),
        bytes,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn missing_file_relays_exact_bytes_between_approved_sessions_without_replacement() {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let (from, _, source, _, source_server) = fixture(false).await;
    let (to, _, dest, _, dest_server) = fixture(false).await;
    let read_gen = from.frames.load().connection_generation;
    let write_gen = to.frames.load().connection_generation;
    fs::create_dir_all(source.path().join("tree/data")).unwrap();
    fs::create_dir_all(dest.path().join("other/data")).unwrap();
    let relative = "data/backup 雪.bin";
    let original = source.path().join("tree").join(relative);
    let target = dest.path().join("other").join(relative);
    let bytes: Vec<u8> = (0..70_000).map(|offset| offset as u8).collect();
    fs::write(&original, &bytes).unwrap();
    let read = || missing_source(relative, bytes.len() as u64, None);
    let write = |bytes| create_missing("/other", relative, bytes);
    for generation in [None, Some(read_gen + 1)] {
        assert!(
            run(&from, generation, read())
                .await
                .unwrap_err()
                .contains("not started")
        );
    }
    for generation in [None, Some(write_gen + 1)] {
        assert!(
            run(&to, generation, write(vec![1]))
                .await
                .unwrap_err()
                .contains("not started")
        );
    }
    assert!(serde_json::to_value(read()).is_err());
    assert!(serde_json::to_value(write(vec![])).is_err());
    assert!(!target.exists());
    let encoded = run(&from, Some(read_gen), read()).await.unwrap();
    let copied = run(
        &to,
        Some(write_gen),
        write(STANDARD.decode(encoded.as_str().unwrap()).unwrap()),
    )
    .await
    .unwrap();
    assert_eq!(
        copied,
        json!({"path":"/other/data/backup 雪.bin","bytes":bytes.len()})
    );
    assert!(
        run(&to, Some(write_gen), write(vec![]))
            .await
            .unwrap_err()
            .contains("already exists")
    );
    assert_eq!(fs::read(original).unwrap(), bytes);
    assert_eq!(fs::read(target).unwrap(), bytes);
    assert_eq!(
        fs::read_dir(dest.path().join("other/data"))
            .unwrap()
            .count(),
        1
    );
    let empty = run(
        &to,
        Some(write_gen),
        create_missing("/", "empty", Vec::new()),
    )
    .await
    .unwrap();
    assert_eq!(empty, json!({"path":"/empty","bytes":0}));
    assert!(fs::read(dest.path().join("empty")).unwrap().is_empty());
    source_server.abort();
    dest_server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn missing_file_refuses_unsafe_paths_and_stale_source_metadata() {
    let (pane, _, remote, _, server) = fixture(false).await;
    let root = remote.path();
    let generation = Some(pane.frames.load().connection_generation);
    fs::create_dir_all(root.join("tree/data")).unwrap();
    let input = root.join("tree/data/file");
    fs::write(&input, b"file").unwrap();
    set_fixture_modified(&input, 1_700_000_000);
    let trace = root.join("transfer-trace");
    fs::write(&trace, []).unwrap();
    let read = || missing_source("data/file", 4, Some(1_700_000_000));
    let write = || create_missing("/tree", "data/other", vec![1]);
    for op in [
        missing_source("../escape", 4, None),
        missing_source("data/file", 5, None),
        missing_source("data/file", 4, Some(1_700_000_001)),
        missing_source("data/file", w11term::sftp::MISSING_FILE_MAX_BYTES + 1, None),
        create_missing("/tree", "../escape", vec![1]),
        create_missing("/tree", "absent/file", vec![1]),
        create_missing("/tree/..", "escape", vec![1]),
    ] {
        assert!(run(&pane, generation, op).await.is_err());
    }
    let link = root.join("folder-list-file-became-link");
    for part in ["/tree", "/tree/data", "/tree/data/file"] {
        fs::write(&link, part).unwrap();
        assert!(run(&pane, generation, read()).await.is_err());
        if part != "/tree/data/file" {
            assert!(run(&pane, generation, write()).await.is_err());
        }
    }
    fs::remove_file(link).unwrap();
    let redirect = root.join("tree-redirect");
    fs::write(&redirect, []).unwrap();
    assert!(run(&pane, generation, read()).await.is_err());
    assert!(run(&pane, generation, write()).await.is_err());
    fs::remove_file(redirect).unwrap();
    assert!(fs::read(&trace).unwrap().is_empty());

    // Change only mtime between the last read and CLOSE acknowledgement.
    let gate = root.join("hold-transfer-close");
    fs::write(&gate, []).unwrap();
    let (result, ()) = tokio::join!(run(&pane, generation, read()), async {
        cancellation::wait_for_packet(&trace, "CLOSE").await;
        set_fixture_modified(&input, 1_700_000_002);
        fs::remove_file(gate).unwrap();
    });
    let error = result.unwrap_err();
    assert!(error.contains("source changed during copy"), "{error}");
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn missing_file_cancellation_and_racing_create_clean_up_only_our_staging_file() {
    use w11term::sftp::{CHUNK, Job, TransferCancel};
    let (pane, _, remote, _, server) = fixture(false).await;
    let generation = Some(pane.frames.load().connection_generation);
    let root = remote.path();
    fs::create_dir(root.join("archive")).unwrap();
    let gate = root.join("hold-transfer-write");
    let trace = root.join("transfer-trace");
    fs::write(&trace, []).unwrap();
    fs::write(&gate, []).unwrap();
    let transfer = || create_missing("/archive", "file", vec![42; CHUNK * 3]);
    let (reply, done) = tokio::sync::oneshot::channel();
    let cancel = TransferCancel::default();
    pane.input
        .send(Command::Sftp(Job {
            expected_generation: generation,
            operation: transfer(),
            deadline: tokio::time::Instant::now() + Duration::from_secs(10),
            reply,
            progress: None,
            cancel: Some(cancel.clone()),
        }))
        .unwrap();
    cancellation::wait_for_packet(&trace, &format!("WRITE {CHUNK}")).await;
    let staged = archive_names(root);
    assert_eq!(staged.len(), 1);
    assert!(staged[0].starts_with(".w11term-copy-"));
    cancel.cancel();
    fs::remove_file(gate).unwrap();
    let error = done.await.unwrap().unwrap_err();
    assert!(error.contains("cancelled"), "{error}");
    assert!(archive_names(root).is_empty());

    fs::write(root.join("race-next-rename"), []).unwrap();
    assert!(run(&pane, generation, transfer()).await.is_err());
    assert_eq!(archive_names(root), ["file"]);
    assert_eq!(
        fs::read(root.join("archive/file")).unwrap(),
        b"racing entry"
    );
    server.abort();
}
