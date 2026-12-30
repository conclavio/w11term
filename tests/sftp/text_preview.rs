use super::*;
use w11term::sftp::{CHUNK, Job, Operation, TEXT_PREVIEW_MAX_BYTES, TransferCancel};

fn preview(path: &str) -> Operation {
    Operation::PreviewText { path: path.into() }
}

fn byte_search(size: usize, start: usize, forward: bool, needle: &[u8]) -> Operation {
    Operation::SearchBytes {
        path: "/entry".into(),
        start: start as u64,
        forward,
        needle: needle.to_vec(),
        expected_size: size as u64,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn byte_search_finds_nearest_exact_and_overlapping_hits_across_reads() {
    use w11term::sftp::ByteSearch;
    let (pane, _, remote, opens, server) = fixture(false).await;
    let generation = Some(pane.frames.load().connection_generation);
    let root = remote.path();
    let trace = root.join("transfer-trace");
    let mut data = vec![0; CHUNK * 2];
    let size = data.len();
    let needle = [0xff, 0, 0xff];
    data[CHUNK - 1..CHUNK + 2].copy_from_slice(&needle);
    fs::write(root.join("entry"), &data).unwrap();
    for (start, forward) in [(0, true), (size - 1, false)] {
        fs::write(&trace, []).unwrap();
        let op = byte_search(size, start, forward, &needle);
        let reply = guarded_job(&pane, generation, op).await.unwrap();
        let result: ByteSearch = serde_json::from_value(reply).unwrap();
        assert_eq!(result.next, None);
        let page = result.page.unwrap();
        assert_eq!(page.offset, CHUNK as u64 - 1);
        assert_eq!(page.bytes, data[CHUNK - 1..CHUNK + 255]);
        let log = fs::read_to_string(&trace).unwrap();
        let (first, second) = if forward { (0, CHUNK) } else { (CHUNK, 0) };
        assert_eq!(
            log.lines().collect::<Vec<_>>(),
            [
                "OPEN /entry",
                &format!("READ {first}"),
                &format!("READ {second}"),
                &format!("READ {}", CHUNK - 1),
                "CLOSE"
            ]
        );
    }
    data[0..5].copy_from_slice(&[0xff, 0, 0xff, 0, 0xff]);
    data[size - 3..].copy_from_slice(&needle);
    fs::write(root.join("entry"), &data).unwrap();
    for (start, forward, expected) in [
        (0, true, 0),
        (1, true, 2),
        (2, false, 2),
        (1, false, 0),
        (size - 1, false, size - 3),
    ] {
        fs::write(&trace, []).unwrap();
        let op = byte_search(size, start, forward, &needle);
        let reply = guarded_job(&pane, generation, op).await.unwrap();
        let result: ByteSearch = serde_json::from_value(reply).unwrap();
        let page = result.page.unwrap();
        assert_eq!(page.offset, expected as u64);
        assert!(page.bytes.starts_with(&needle));
        let log = fs::read_to_string(&trace).unwrap();
        assert_eq!(
            log.lines().filter(|line| line.starts_with("READ ")).count(),
            2
        );
    }
    assert_eq!(opens.load(Ordering::Relaxed), 2);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn byte_search_keeps_cross_window_matches_and_resumes_only_on_a_bounded_miss() {
    use w11term::sftp::ByteSearch;
    let (pane, _, remote, _, server) = fixture(false).await;
    let generation = Some(pane.frames.load().connection_generation);
    let n = 1024 * 1024;
    let mut data = vec![0; n + 3];
    data[..3].copy_from_slice(&[1, 2, 3]);
    data[n..].copy_from_slice(&[4, 5, 6]);
    fs::write(remote.path().join("entry"), &data).unwrap();
    fs::write(remote.path().join("no-read-delay"), []).unwrap();
    let search = |start, forward, needle: &[u8]| {
        guarded_job(
            &pane,
            generation,
            byte_search(data.len(), start, forward, needle),
        )
    };
    for (forward, first, last, edge, crossing) in [
        (true, 0, n, n - 1, [0, 4, 5]),
        (false, n + 2, 0, 1, [2, 3, 0]),
    ] {
        let reply = search(first, forward, &crossing).await.unwrap();
        let result: ByteSearch = serde_json::from_value(reply).unwrap();
        assert_eq!(result.page.unwrap().offset, edge as u64);
        let needle = &data[last..last + 3];
        let reply = search(first, forward, needle).await.unwrap();
        let result: ByteSearch = serde_json::from_value(reply).unwrap();
        assert!(result.page.is_none());
        assert_eq!(result.next, Some(last as u64));
        let reply = search(last, forward, needle).await.unwrap();
        let result: ByteSearch = serde_json::from_value(reply).unwrap();
        assert_eq!(result.page.unwrap().offset, last as u64);
        let reply = search(last, forward, &[0xaa; 3]).await.unwrap();
        assert_eq!(reply, json!({"page":null, "next":null}));
    }
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn byte_search_rejects_invalid_patterns_and_a_changed_file_size_before_reading() {
    let (pane, _, remote, _, server) = fixture(false).await;
    let generation = pane.frames.load().connection_generation;
    let root = remote.path();
    let trace = root.join("transfer-trace");
    fs::write(root.join("entry"), [0; 2]).unwrap();
    fs::write(&trace, []).unwrap();
    assert!(
        serde_json::from_value::<Operation>(json!({
            "op":"search-bytes", "path":"/entry", "start":0, "forward":true,
            "needle":[0], "expected_size":2
        }))
        .is_err()
    );
    for denied in [None, Some(generation + 1)] {
        assert!(
            guarded_job(&pane, denied, byte_search(2, 0, true, &[0]))
                .await
                .is_err()
        );
    }
    for needle in [&[][..], &[0; 65]] {
        let error = guarded_job(&pane, Some(generation), byte_search(2, 0, true, needle))
            .await
            .unwrap_err();
        assert!(error.contains("1 to 64"), "{error}");
    }
    assert!(fs::read(&trace).unwrap().is_empty());
    let error = guarded_job(&pane, Some(generation), byte_search(3, 0, true, &[0]))
        .await
        .unwrap_err();
    assert!(error.contains("changed size"), "{error}");
    assert_eq!(
        fs::read_to_string(&trace)
            .unwrap()
            .lines()
            .collect::<Vec<_>>(),
        ["OPEN /entry", "CLOSE"]
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn byte_preview_reads_only_the_requested_page_on_the_selected_connection() {
    let (pane, _, remote, opens, server) = fixture(false).await;
    let generation = pane.frames.load().connection_generation;
    let path = remote.path().join("binary 雪");
    let trace = remote.path().join("transfer-trace");
    let data = (0..=255u8).cycle().take(515).collect::<Vec<_>>();
    fs::write(&path, &data).unwrap();
    fs::write(&trace, []).unwrap();
    let operation = |offset| Operation::PreviewBytes {
        path: "/binary 雪".into(),
        offset,
    };
    assert!(
        serde_json::from_value::<Operation>(json!({"op":"preview-bytes","path":"/binary"}))
            .is_err()
    );
    for denied in [None, Some(generation + 1)] {
        assert!(guarded_job(&pane, denied, operation(None)).await.is_err());
    }
    assert!(fs::read(&trace).unwrap().is_empty());
    assert_eq!(opens.load(Ordering::Relaxed), 1);
    for (requested, range) in [
        (Some(0), 0..256),
        (Some(61), 61..317),
        (Some(256), 256..512),
        (None, 512..515),
    ] {
        fs::write(&trace, []).unwrap();
        let result = guarded_job(&pane, Some(generation), operation(requested))
            .await
            .unwrap();
        let page: w11term::sftp::BytePreview = serde_json::from_value(result).unwrap();
        assert_eq!(page.file_size, data.len() as u64);
        assert_eq!(page.offset, range.start as u64);
        assert_eq!(page.bytes, data[range]);
        assert_eq!(
            fs::read_to_string(&trace)
                .unwrap()
                .lines()
                .collect::<Vec<_>>(),
            ["OPEN /binary 雪", &format!("READ {}", page.offset), "CLOSE"]
        );
    }
    fs::write(&path, []).unwrap();
    for offset in [Some(0), None] {
        fs::write(&trace, []).unwrap();
        let result = guarded_job(&pane, Some(generation), operation(offset))
            .await
            .unwrap();
        assert_eq!(result, json!({"offset":0, "file_size":0, "bytes":[]}));
        assert_eq!(
            fs::read_to_string(&trace)
                .unwrap()
                .lines()
                .collect::<Vec<_>>(),
            ["OPEN /binary 雪", "CLOSE"]
        );
    }
    assert_eq!(opens.load(Ordering::Relaxed), 2);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn byte_preview_refuses_links_and_closes_the_handle_after_invalid_reads() {
    let (pane, _, remote, _, server) = fixture(false).await;
    let generation = Some(pane.frames.load().connection_generation);
    let root = remote.path();
    let trace = root.join("transfer-trace");
    fs::write(root.join("entry"), [0xff; 600]).unwrap();
    fs::write(&trace, []).unwrap();
    fs::create_dir(root.join("folder")).unwrap();
    fs::write(root.join("folder-list-file-became-link"), "/entry").unwrap();
    let operation = |path: &str, offset| Operation::PreviewBytes {
        path: path.into(),
        offset: Some(offset),
    };
    for path in ["/folder", "/entry"] {
        let error = guarded_job(&pane, generation, operation(path, 0))
            .await
            .unwrap_err();
        assert!(error.contains("regular file"), "{error}");
    }
    assert!(fs::read(&trace).unwrap().is_empty());
    fs::remove_file(root.join("folder-list-file-became-link")).unwrap();
    let error = guarded_job(&pane, generation, operation("/entry", 600))
        .await
        .unwrap_err();
    assert!(error.contains("outside"), "{error}");
    assert_eq!(
        fs::read_to_string(&trace)
            .unwrap()
            .lines()
            .collect::<Vec<_>>(),
        ["OPEN /entry", "CLOSE"]
    );
    for (flag, expected) in [
        ("tree-unknown-size", "did not report the file size"),
        ("tree-early-eof", "became shorter"),
        ("oversized-reads", "invalid byte preview response"),
    ] {
        fs::write(root.join(flag), []).unwrap();
        fs::write(&trace, []).unwrap();
        let error = guarded_job(&pane, generation, operation("/entry", 1))
            .await
            .unwrap_err();
        assert!(error.contains(expected), "{error}");
        assert_eq!(
            fs::read_to_string(&trace).unwrap().lines().last(),
            Some("CLOSE")
        );
        fs::remove_file(root.join(flag)).unwrap();
    }
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn file_tail_seeks_to_the_end_and_uses_fresh_metadata_on_each_read() {
    let (pane, _, remote, opens, server) = fixture(false).await;
    let generation = pane.frames.load().connection_generation;
    let root = remote.path();
    let path = root.join("log 雪.txt");
    let trace = root.join("transfer-trace");
    let old = format!("{}\nready 雪\r\n", "x".repeat(512 * 1024));
    fs::write(&path, &old).unwrap();
    fs::write(&trace, []).unwrap();
    let operation = || Operation::PreviewTail {
        path: "/log 雪.txt".into(),
    };
    for denied in [None, Some(generation + 1)] {
        assert!(guarded_job(&pane, denied, operation()).await.is_err());
    }
    assert!(fs::read(&trace).unwrap().is_empty());
    assert_eq!(opens.load(Ordering::Relaxed), 1);
    let first = guarded_job(&pane, Some(generation), operation())
        .await
        .unwrap();
    let first: w11term::sftp::FileTail = serde_json::from_value(first).unwrap();
    assert_eq!(first.text, "ready 雪\r\n");
    assert_eq!(first.file_size, old.len() as u64);
    assert!(first.omitted_prefix);
    let log = fs::read_to_string(&trace).unwrap();
    assert_eq!(log.lines().next(), Some("OPEN /log 雪.txt"));
    assert_eq!(
        log.lines().nth(1).unwrap(),
        format!("READ {}", old.len() - 65537)
    );
    assert_eq!(log.lines().last(), Some("CLOSE"));
    assert!(
        !log.lines()
            .any(|line| line == "READ 0" || line.starts_with("WRITE"))
    );

    let early_eof = root.join("tree-early-eof");
    fs::write(&early_eof, []).unwrap();
    fs::write(&trace, []).unwrap();
    let error = guarded_job(&pane, Some(generation), operation())
        .await
        .unwrap_err();
    assert!(error.contains("became shorter"), "{error}");
    assert_eq!(
        fs::read_to_string(&trace).unwrap().lines().last(),
        Some("CLOSE")
    );
    fs::remove_file(early_eof).unwrap();

    fs::rename(&path, root.join("old.log")).unwrap();
    fs::write(&path, "rotated\n").unwrap();
    let refreshed = guarded_job(&pane, Some(generation), operation())
        .await
        .unwrap();
    let refreshed: w11term::sftp::FileTail = serde_json::from_value(refreshed).unwrap();
    assert_eq!(refreshed.text, "rotated\n");
    assert!(!refreshed.omitted_prefix);
    fs::write(root.join("tree-unknown-size"), []).unwrap();
    fs::write(&trace, []).unwrap();
    let error = guarded_job(&pane, Some(generation), operation())
        .await
        .unwrap_err();
    assert!(error.contains("did not report the file size"), "{error}");
    assert_eq!(
        fs::read_to_string(&trace)
            .unwrap()
            .lines()
            .collect::<Vec<_>>(),
        ["OPEN /log 雪.txt", "CLOSE",]
    );
    assert_eq!(opens.load(Ordering::Relaxed), 2);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn image_preview_reads_only_regular_files_on_the_reviewed_connection() {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let (pane, _, remote, opens, server) = fixture(false).await;
    let generation = pane.frames.load().connection_generation;
    let root = remote.path();
    let image_file = root.join("map 雪.png");
    let trace = root.join("transfer-trace");
    image::RgbImage::from_pixel(80, 40, image::Rgb([37, 93, 168]))
        .save(&image_file)
        .unwrap();
    let original = fs::read(&image_file).unwrap();
    let image_preview = |path: &str| Operation::PreviewImage { path: path.into() };
    assert!(
        serde_json::from_value::<Operation>(json!({"op":"preview-image","path":"/map.png"}))
            .is_err()
    );
    for denied in [None, Some(generation + 1)] {
        assert!(
            guarded_job(&pane, denied, image_preview("/map 雪.png"))
                .await
                .is_err()
        );
    }
    assert_eq!(opens.load(Ordering::Relaxed), 1);

    fs::write(&trace, []).unwrap();
    let reply = guarded_job(&pane, Some(generation), image_preview("/map 雪.png"))
        .await
        .unwrap();
    assert_eq!(
        (reply["width"].as_u64(), reply["height"].as_u64()),
        (Some(80), Some(40))
    );
    let png = STANDARD.decode(reply["png"].as_str().unwrap()).unwrap();
    let bitmap = image::load_from_memory_with_format(&png, image::ImageFormat::Png)
        .unwrap()
        .into_rgba8();
    assert_eq!(bitmap.dimensions(), (80, 40));
    assert_eq!(bitmap.get_pixel(40, 20).0, [37, 93, 168, 255]);
    assert_eq!(fs::read(&image_file).unwrap(), original);
    let log = fs::read_to_string(&trace).unwrap();
    assert_eq!(log.lines().next(), Some("OPEN /map 雪.png"));
    assert_eq!(log.lines().last(), Some("CLOSE"));
    assert!(!log.contains("WRITE"));

    fs::File::create(root.join("large.png"))
        .unwrap()
        .set_len(8 * 1024 * 1024 + 1)
        .unwrap();
    fs::create_dir(root.join("directory.png")).unwrap();
    fs::write(&trace, []).unwrap();
    for (path, expected) in [("/large.png", "8 MiB"), ("/directory.png", "regular file")] {
        let error = guarded_job(&pane, Some(generation), image_preview(path))
            .await
            .unwrap_err();
        assert!(error.contains(expected), "{error}");
    }
    assert!(fs::read(&trace).unwrap().is_empty());
    assert_eq!(opens.load(Ordering::Relaxed), 2);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn preview_uses_the_selected_connection_and_preserves_original_utf8_bytes() {
    let (pane, _, root, opens, server) = fixture(false).await;
    let gen_id = pane.frames.load().connection_generation;
    assert_eq!(opens.load(Ordering::Relaxed), 1);
    for generation in [None, Some(gen_id + 1)] {
        assert!(
            guarded_job(&pane, generation, preview("/config 雪"))
                .await
                .is_err()
        );
    }
    assert_eq!(
        opens.load(Ordering::Relaxed),
        1,
        "invalid generation opened SFTP"
    );
    assert!(
        serde_json::from_value::<Operation>(json!({"op":"preview-text","path":"/test"})).is_err()
    );
    let original = "\u{feff}first\r\nsecond\n雪\t\x1b[31mend";
    fs::write(root.path().join("config 雪"), original).unwrap();
    fs::write(root.path().join("no-fstat"), []).unwrap();
    let trace = root.path().join("transfer-trace");
    fs::write(&trace, []).unwrap();
    let result = guarded_job(&pane, Some(gen_id), preview("/config 雪"))
        .await
        .unwrap();
    assert_eq!(
        result["text"].as_str().unwrap().as_bytes(),
        original.as_bytes()
    );
    assert_eq!(
        fs::read(root.path().join("config 雪")).unwrap(),
        original.as_bytes()
    );
    let log = fs::read_to_string(trace).unwrap();
    assert_eq!(log.lines().next(), Some("OPEN /config 雪"));
    assert_eq!(log.lines().last(), Some("CLOSE"));
    assert!(!log.contains("WRITE"));
    assert_eq!(
        opens.load(Ordering::Relaxed),
        2,
        "one shell and one SFTP channel"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn preview_enforces_the_limit_on_actual_reads_and_closes_after_errors() {
    let (pane, _, remote, _, server) = fixture(false).await;
    let generation = Some(pane.frames.load().connection_generation);
    let root = remote.path();
    let file = root.join("entry");
    let trace = root.join("transfer-trace");
    // This server omits both sizes and the type bits on FSTAT.
    fs::write(root.join("tree-unknown-size"), []).unwrap();
    fs::write(&file, vec![b'x'; TEXT_PREVIEW_MAX_BYTES]).unwrap();
    let max = guarded_job(&pane, generation, preview("/entry"))
        .await
        .unwrap();
    assert_eq!(max["text"].as_str().unwrap().len(), TEXT_PREVIEW_MAX_BYTES);
    for (bytes, message) in [
        (vec![b'a'; TEXT_PREVIEW_MAX_BYTES + 1], "256 KiB"),
        (b"contains\0NUL".to_vec(), "NUL"),
        (vec![0xff], "UTF-8"),
    ] {
        fs::write(&trace, []).unwrap();
        fs::write(&file, &bytes).unwrap();
        let error = guarded_job(&pane, generation, preview("/entry"))
            .await
            .unwrap_err();
        assert!(error.contains(message), "{error}");
        let log = fs::read_to_string(&trace).unwrap();
        assert!(log.contains("READ 0"));
        assert_eq!(log.lines().last(), Some("CLOSE"));
        assert!(!log.contains("WRITE"));
    }
    fs::create_dir(root.join("folder")).unwrap();
    fs::write(&trace, []).unwrap();
    let error = guarded_job(&pane, generation, preview("/folder"))
        .await
        .unwrap_err();
    assert!(error.contains("regular file"), "{error}");
    assert!(
        fs::read(&trace).unwrap().is_empty(),
        "a directory was opened"
    );
    fs::write(root.join("fstat-nonregular"), []).unwrap();
    let error = guarded_job(&pane, generation, preview("/entry"))
        .await
        .unwrap_err();
    assert!(
        error.contains("opened entry is not a regular file"),
        "{error}"
    );
    assert_eq!(
        fs::read_to_string(&trace)
            .unwrap()
            .lines()
            .collect::<Vec<_>>(),
        ["OPEN /entry", "CLOSE"]
    );
    fs::write(&trace, []).unwrap();
    fs::write(root.join("omit-lstat-permissions"), []).unwrap();
    let error = guarded_job(&pane, generation, preview("/entry"))
        .await
        .unwrap_err();
    assert!(error.contains("regular file"), "{error}");
    assert!(
        fs::read(&trace).unwrap().is_empty(),
        "unconfirmed file was opened"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancelled_text_preview_closes_the_remote_file_and_keeps_the_subsystem() {
    check_cancelled_preview(preview("/entry")).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancelled_byte_preview_closes_the_remote_file_and_keeps_the_subsystem() {
    check_cancelled_preview(Operation::PreviewBytes {
        path: "/entry".into(),
        offset: Some(CHUNK as u64),
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancelled_byte_search_closes_the_remote_file_and_keeps_the_subsystem() {
    check_cancelled_preview(byte_search(CHUNK * 3, CHUNK, true, &[0xaa])).await;
}

async fn check_cancelled_preview(operation: Operation) {
    let (pane, _, remote, opens, server) = fixture(false).await;
    let root = remote.path();
    let generation = Some(pane.frames.load().connection_generation);
    let trace = root.join("transfer-trace");
    let gate = root.join("hold-transfer-read");
    fs::write(root.join("entry"), vec![b'x'; CHUNK * 3]).unwrap();
    fs::write(&trace, []).unwrap();
    fs::write(&gate, []).unwrap();
    let cancel = TransferCancel::default();
    let (reply, result) = tokio::sync::oneshot::channel();
    pane.input
        .send(Command::Sftp(Job {
            expected_generation: generation,
            operation,
            deadline: tokio::time::Instant::now() + Duration::from_secs(8),
            reply,
            progress: None,
            cancel: Some(cancel.clone()),
        }))
        .unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        let expected = format!("READ {CHUNK}");
        while !fs::read_to_string(&trace)
            .unwrap()
            .lines()
            .any(|line| line == expected)
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("waiting for the remote READ at the chunk boundary");
    cancel.cancel();
    fs::remove_file(gate).unwrap();
    let error = result.await.unwrap().unwrap_err();
    assert!(error.contains("cancelled"), "{error}");
    let log = fs::read_to_string(trace).unwrap();
    assert_eq!(log.lines().last(), Some("CLOSE"));
    assert!(!log.contains("WRITE"));
    guarded_job(&pane, generation, Operation::Info)
        .await
        .unwrap();
    assert_eq!(
        opens.load(Ordering::Relaxed),
        2,
        "cancellation replaced the subsystem"
    );
    server.abort();
}
