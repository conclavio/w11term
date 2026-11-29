use super::*;
use w11term::sftp::{
    EntryKind, FileSizeRange, FilenameMatch, FilenameSearch, Job, ModifiedDateRange, Operation,
    SearchDownload, TransferCancel,
};

fn search(path: &str, query: &str) -> Operation {
    Operation::Find {
        path: path.into(),
        query: query.into(),
        regex: false,
        match_case: false,
        match_path: false,
        kind: None,
        exclude_dir_regex: String::new(),
        file_size: FileSizeRange::default(),
        modified_dates: ModifiedDateRange::default(),
        content_query: String::new(),
    }
}

fn hit(parent: &str, name: &str, kind: EntryKind) -> FilenameMatch {
    FilenameMatch {
        parent: parent.into(),
        name: name.into(),
        kind: Some(kind),
        mtime: None,
        size: None,
        content_match: None,
    }
}

#[test]
fn search_download_rejects_unsafe_components_and_collisions_between_folders() {
    let selected = hit("/tree/Logs", "shared.txt", EntryKind::File);
    for bad in [
        hit("/trees/Logs", "other.txt", EntryKind::File),
        hit("/tree/../Logs", "other.txt", EntryKind::File),
        hit("/tree/Logs", "NUL.txt", EntryKind::File),
        hit("/tree/logs", "different.txt", EntryKind::File),
        hit("/tree/Logs", "SHARED.TXT", EntryKind::File),
        hit("/tree/Logs", "other.txt", EntryKind::Symlink),
    ] {
        assert!(
            SearchDownload::new("/tree", [&selected, &bad]).is_err(),
            "{bad:?}"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn file_size_bounds_apply_before_the_result_cap_and_lookup_omitted_sizes() {
    let (pane, _, remote, _, server) = fixture(false).await;
    let root = remote.path();
    let tree = root.join("tree");
    fs::create_dir(&tree).unwrap();
    for index in 0..210 {
        fs::write(tree.join(format!("a-{index:03}.log")), [0]).unwrap();
    }
    for (name, size) in [
        ("z-empty.log", 0),
        ("z-min.log", 16),
        ("z-max.log", 32),
        ("z-above.log", 33),
    ] {
        fs::write(tree.join(name), vec![0; size]).unwrap();
    }
    fs::create_dir(tree.join("z-folder.log")).unwrap();
    fs::write(root.join("omit-listed-size"), "z-max.log").unwrap();
    let bounded = |query: &str, minimum, maximum| Operation::Find {
        path: "/tree".into(),
        query: query.into(),
        regex: false,
        match_case: false,
        match_path: false,
        kind: None,
        exclude_dir_regex: String::new(),
        file_size: FileSizeRange { minimum, maximum },
        modified_dates: ModifiedDateRange::default(),
        content_query: String::new(),
    };
    let invalid = guarded_job(&pane, None, bounded("", Some(32), Some(16)))
        .await
        .unwrap_err();
    assert!(
        invalid.contains("Minimum file size must be at most the maximum"),
        "{invalid}"
    );
    let found: FilenameSearch = serde_json::from_value(
        guarded_job(&pane, None, bounded("log", Some(16), Some(32)))
            .await
            .unwrap(),
    )
    .unwrap();
    assert!(found.scanned_entries > 200);
    assert!(!found.truncated);
    assert_eq!(
        found
            .matches
            .iter()
            .map(|hit| (hit.name.as_str(), hit.size))
            .collect::<Vec<_>>(),
        [("z-max.log", Some(32)), ("z-min.log", Some(16))]
    );

    let zero = || bounded("z-empty", Some(0), Some(0));
    let found = guarded_job(&pane, None, zero()).await.unwrap();
    assert_eq!(found["matches"].as_array().unwrap().len(), 1);
    assert_eq!(found["matches"][0]["size"], 0);
    fs::write(root.join("tree-unknown-size"), []).unwrap();
    let unknown = guarded_job(&pane, None, zero()).await.unwrap();
    assert!(unknown["matches"].as_array().unwrap().is_empty());
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn modification_dates_include_the_whole_utc_day_before_the_result_cap() {
    let (pane, _, remote, _, server) = fixture(false).await;
    let root = remote.path();
    let tree = root.join("tree");
    fs::create_dir_all(tree.join("nested")).unwrap();
    let midnight = 1_735_689_600;
    for index in 0..205 {
        let path = tree.join(format!("old-{index:03}.log"));
        fs::write(&path, b"old").unwrap();
        set_fixture_modified(&path, midnight - 1);
    }
    for (name, timestamp) in [
        ("start.log", midnight),
        ("nested/last.log", midnight + 86_399),
        ("nested/tomorrow.log", midnight + 86_400),
    ] {
        let path = tree.join(name);
        fs::write(&path, b"fixture").unwrap();
        set_fixture_modified(&path, timestamp);
    }
    set_fixture_modified(&tree.join("nested"), midnight - 1);
    fs::write(root.join("omit-listed-mtime"), "last.log").unwrap();
    fs::write(root.join("omit-listed-size"), "last.log").unwrap();

    let by_date = |from: &str, through: &str| Operation::Find {
        path: "/tree".into(),
        query: String::new(),
        regex: false,
        match_case: false,
        match_path: false,
        kind: None,
        exclude_dir_regex: String::new(),
        file_size: FileSizeRange::parse("1", "").unwrap(),
        modified_dates: ModifiedDateRange {
            from: from.into(),
            through: through.into(),
            ..Default::default()
        },
        content_query: String::new(),
    };
    let invalid = guarded_job(&pane, None, by_date("2025-01-02", "2025-01-01"))
        .await
        .unwrap_err();
    assert!(
        invalid.contains("Modified from must be on or before Modified through"),
        "{invalid}"
    );
    let scan = || by_date("2025-01-01", "2025-01-01");
    let found: FilenameSearch =
        serde_json::from_value(guarded_job(&pane, None, scan()).await.unwrap()).unwrap();
    assert!(found.scanned_entries > 200);
    assert!(!found.truncated);
    assert_eq!(
        found
            .matches
            .iter()
            .map(|hit| (hit.name.as_str(), hit.mtime, hit.size))
            .collect::<Vec<_>>(),
        [
            ("start.log", Some(midnight as u32), Some(7)),
            ("last.log", Some((midnight + 86_399) as u32), Some(7)),
        ]
    );
    fs::write(root.join("tree-unknown-mtime"), []).unwrap();
    let unknown = guarded_job(&pane, None, scan()).await.unwrap();
    assert!(unknown["matches"].as_array().unwrap().is_empty());
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn local_modification_dates_use_each_days_midnight_in_the_client_time_zone() {
    use chrono::{Days, Local, NaiveDate, TimeZone};

    let (pane, _, remote, _, server) = fixture(false).await;
    let day_start = |day: NaiveDate| {
        (0..24 * 60)
            .find_map(|minute| {
                Local
                    .from_local_datetime(&day.and_hms_opt(minute / 60, minute % 60, 0).unwrap())
                    .earliest()
            })
            .unwrap()
            .timestamp() as u64
    };
    // The Pacific clock changes on these dates, so the local days are 23 and 25 hours.
    for (month, day) in [(3, 9), (11, 2)] {
        let date = NaiveDate::from_ymd_opt(2025, month, day).unwrap();
        let start = day_start(date);
        let end = day_start(date.checked_add_days(Days::new(1)).unwrap());
        let date = date.to_string();
        let directory = remote.path().join(&date);
        fs::create_dir(&directory).unwrap();
        for (name, timestamp) in [
            ("before.log", start - 1),
            ("start.log", start),
            ("last.log", end - 1),
            ("after.log", end),
        ] {
            let path = directory.join(name);
            fs::write(&path, b"fixture").unwrap();
            set_fixture_modified(&path, timestamp);
        }
        let mut operation = search(&format!("/{date}"), ".log");
        let Operation::Find { modified_dates, .. } = &mut operation else {
            unreachable!();
        };
        *modified_dates = ModifiedDateRange {
            from: date.clone(),
            through: date,
            local_time: true,
        };
        let found: FilenameSearch =
            serde_json::from_value(guarded_job(&pane, None, operation).await.unwrap()).unwrap();
        let mut names: Vec<_> = found.matches.iter().map(|hit| hit.name.as_str()).collect();
        names.sort_unstable();
        assert_eq!(names, ["last.log", "start.log"]);
    }
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn content_search_uses_filename_filters_and_finds_the_original_line_excerpt() {
    let (pane, _, remote, _, server) = fixture(false).await;
    let tree = remote.path().join("tree");
    fs::create_dir_all(tree.join("nested")).unwrap();
    let text = format!("header\r\n{}[Résumé] found\r\nlast", "雪".repeat(170));
    fs::write(tree.join("nested/report.log"), text).unwrap();
    fs::write(tree.join("other.log"), "ordinary line\n").unwrap();
    fs::write(tree.join("binary.log"), b"\0[Resume]").unwrap();
    fs::write(
        tree.join("large.log"),
        vec![b'x'; w11term::sftp::TEXT_PREVIEW_MAX_BYTES + 1],
    )
    .unwrap();
    fs::write(tree.join("unrelated.txt"), "[Résumé]").unwrap();
    let request = |query: &str, content: &str, regex, match_case| Operation::Find {
        path: "/tree".into(),
        query: query.into(),
        regex,
        match_case,
        match_path: false,
        kind: None,
        exclude_dir_regex: String::new(),
        file_size: FileSizeRange::default(),
        modified_dates: ModifiedDateRange::default(),
        content_query: content.into(),
    };
    let invalid = guarded_job(&pane, None, request("", "[", true, false))
        .await
        .unwrap_err();
    assert!(invalid.contains("Invalid file text regex"), "{invalid}");
    let found: FilenameSearch = serde_json::from_value(
        guarded_job(&pane, None, request(".log", "[résumé]", false, false))
            .await
            .unwrap(),
    )
    .unwrap();
    let scan = found.content_scan.unwrap();
    assert_eq!((scan.inspected, scan.skipped), (2, 2));
    assert_eq!(found.matches.len(), 1);
    let hit = &found.matches[0];
    assert_eq!((&*hit.parent, &*hit.name), ("/tree/nested", "report.log"));
    let matched = hit.content_match.as_ref().unwrap();
    assert_eq!(matched.line, 2);
    assert!(matched.excerpt.starts_with('…'));
    assert!(matched.excerpt.contains("[Résumé] found"));
    assert!(matched.excerpt.chars().count() <= 162);
    let sensitive = guarded_job(&pane, None, request(".log", "[résumé]", false, true))
        .await
        .unwrap();
    assert!(sensitive["matches"].as_array().unwrap().is_empty());
    let regex = guarded_job(&pane, None, request("", r"\[Résumé\] found$", true, true))
        .await
        .unwrap();
    assert_eq!(regex["matches"].as_array().unwrap().len(), 1);
    assert_eq!(regex["matches"][0]["content_match"]["line"], 2);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn content_search_reports_when_its_file_read_limit_leaves_more_to_scan() {
    let (pane, _, remote, _, server) = fixture(false).await;
    let tree = remote.path().join("tree");
    fs::create_dir(&tree).unwrap();
    for index in 0..257 {
        fs::write(tree.join(format!("file-{index:03}.log")), b"ordinary").unwrap();
    }
    let (reply, response) = tokio::sync::oneshot::channel();
    pane.input
        .send(Command::Sftp(Job {
            expected_generation: None,
            deadline: tokio::time::Instant::now() + Duration::from_secs(60),
            reply,
            progress: None,
            cancel: None,
            operation: Operation::Find {
                path: "/tree".into(),
                query: String::new(),
                regex: false,
                match_case: false,
                match_path: false,
                kind: Some(EntryKind::File),
                exclude_dir_regex: String::new(),
                file_size: FileSizeRange::default(),
                modified_dates: ModifiedDateRange::default(),
                content_query: "no match".into(),
            },
        }))
        .unwrap();
    let response = response.await.unwrap().unwrap();
    assert_eq!(response["truncated"], true);
    assert_eq!(response["content_scan"]["inspected"], 256);
    assert_eq!(response["content_scan"]["skipped"], 0);
    assert!(response["matches"].as_array().unwrap().is_empty());
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn filename_search_returns_reported_metadata_and_keeps_zero_distinct_from_unknown() {
    let (pane, _, remote, _, server) = fixture(false).await;
    let root = remote.path();
    let tree = root.join("tree");
    fs::create_dir_all(tree.join("folder.log")).unwrap();
    fs::write(tree.join("big.log"), b"12345").unwrap();
    fs::write(tree.join("empty.log"), []).unwrap();
    set_fixture_modified(&tree.join("big.log"), 1_690_000_000);
    set_fixture_modified(&tree.join("empty.log"), 1_690_000_001);
    fs::write(root.join("omit-listed-mode"), "big.log").unwrap();

    let found: FilenameSearch = serde_json::from_value(
        guarded_job(&pane, None, search("/tree", ".log"))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        found
            .matches
            .iter()
            .map(|hit| (hit.name.as_str(), hit.size))
            .collect::<Vec<_>>(),
        [
            ("big.log", Some(5)),
            ("empty.log", Some(0)),
            ("folder.log", None)
        ]
    );
    assert_eq!(found.matches[0].mtime, Some(1_690_000_000));
    assert_eq!(found.matches[1].mtime, Some(1_690_000_001));

    fs::write(root.join("tree-unknown-size"), []).unwrap();
    let missing = guarded_job(&pane, None, search("/tree", "big.log"))
        .await
        .unwrap();
    assert!(missing["matches"][0].get("size").is_none());
    assert_eq!(missing["matches"][0]["mtime"], 1_690_000_000);
    let legacy: FilenameMatch = serde_json::from_value(json!({
        "parent": "/tree", "name": "old.log", "kind": "file"
    }))
    .unwrap();
    assert_eq!((legacy.mtime, legacy.size), (None, None));
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn marked_search_download_preserves_paths_and_publishes_only_complete_folders() {
    let (pane, _, remote, _, server) = fixture(false).await;
    let root = remote.path().join("tree");
    fs::create_dir_all(root.join("primary")).unwrap();
    fs::create_dir_all(root.join("backup")).unwrap();
    fs::write(root.join("primary/report.txt"), b"primary").unwrap();
    fs::write(root.join("primary/ignore.txt"), b"unmarked").unwrap();
    fs::write(root.join("backup/report.txt"), b"backup").unwrap();
    fs::write(root.join("backup/keep.txt"), b"inside the marked folder").unwrap();
    let local = tempfile::tempdir().unwrap();
    let destination = local.path().join("Reports");
    let selection = [
        hit("/tree/backup", "report.txt", EntryKind::File),
        hit("/tree", "backup", EntryKind::Directory),
        hit("/tree/primary", "report.txt", EntryKind::File),
    ];
    let op = |local: PathBuf, hits: &[FilenameMatch]| Operation::GetSearch {
        selection: SearchDownload::new("/tree", hits).unwrap(),
        local,
        preserve_mtime: false,
    };
    let generation = Some(pane.frames.load().connection_generation);
    let reply = guarded_job(&pane, generation, op(destination.clone(), &selection))
        .await
        .unwrap();
    assert_eq!(reply["files"], 3);
    assert_eq!(
        fs::read(destination.join("primary/report.txt")).unwrap(),
        b"primary"
    );
    assert_eq!(
        fs::read(destination.join("backup/report.txt")).unwrap(),
        b"backup"
    );
    assert_eq!(
        fs::read(destination.join("backup/keep.txt")).unwrap(),
        b"inside the marked folder"
    );
    assert!(!destination.join("primary/ignore.txt").exists());
    let rejected = guarded_job(&pane, generation, op(destination.clone(), &selection))
        .await
        .unwrap_err();
    assert!(
        rejected.contains("local destination already exists"),
        "{rejected}"
    );

    let interrupted = local.path().join("Missing");
    let mut missing = selection.to_vec();
    missing.push(hit("/tree/primary", "zz-vanished.txt", EntryKind::File));
    let rejected = guarded_job(&pane, generation, op(interrupted.clone(), &missing))
        .await
        .unwrap_err();
    assert!(rejected.contains("No such file"), "{rejected}");
    assert!(!interrupted.exists());
    assert_eq!(fs::read_dir(local.path()).unwrap().count(), 1);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn filename_search_uses_regex_and_case_options_and_rejects_bad_patterns_before_scanning() {
    let (pane, _, remote, _, server) = fixture(false).await;
    let folder = remote.path().join("logs");
    fs::create_dir(&folder).unwrap();
    let trace = remote.path().join("listing-trace");
    fs::write(&trace, []).unwrap();
    for name in [
        "Report-01.log",
        "report-02.log",
        "Report-old.log",
        "Report-03.txt",
    ] {
        fs::write(folder.join(name), []).unwrap();
    }
    let options = |query: &str, regex, match_case| Operation::Find {
        path: "/logs".into(),
        query: query.into(),
        regex,
        match_case,
        match_path: false,
        kind: None,
        exclude_dir_regex: String::new(),
        file_size: FileSizeRange::default(),
        modified_dates: ModifiedDateRange::default(),
        content_query: String::new(),
    };
    let error = guarded_job(&pane, None, options("(", true, false))
        .await
        .unwrap_err();
    assert!(error.contains("Invalid filename regex"), "{error}");
    assert!(fs::read(&trace).unwrap().is_empty());
    for (query, regex, match_case, names) in [
        (
            r"^Report-[0-9]+\.log$",
            true,
            false,
            &["Report-01.log", "report-02.log"][..],
        ),
        (r"^Report-[0-9]+\.log$", true, true, &["Report-01.log"][..]),
        ("report-", false, true, &["report-02.log"][..]),
    ] {
        let result: FilenameSearch = serde_json::from_value(
            guarded_job(&pane, None, options(query, regex, match_case))
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(
            result
                .matches
                .iter()
                .map(|hit| hit.name.as_str())
                .collect::<Vec<_>>(),
            names
        );
    }
    let legacy = serde_json::json!({"op":"find","path":"/logs","query":"report-"});
    let parsed: Operation = serde_json::from_value(legacy.clone()).unwrap();
    assert!(matches!(
        parsed,
        Operation::Find {
            regex: false,
            match_case: false,
            match_path: false,
            kind: None,
            ..
        }
    ));
    assert_eq!(serde_json::to_value(parsed).unwrap(), legacy);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn filename_type_limits_results_without_skipping_subdirectories() {
    let (pane, _, remote, _, server) = fixture(false).await;
    let top = remote.path().join("tree");
    fs::create_dir_all(top.join("branch/nested")).unwrap();
    for n in 0..205 {
        fs::write(top.join(format!("{n:03}.log")), []).unwrap();
    }
    fs::write(top.join("branch/nested/report.log"), []).unwrap();
    directory_junction(&top, "linked", top.join("branch").to_str().unwrap());
    for (query, regex, kind, expected) in [
        ("", false, EntryKind::Directory, &["branch", "nested"][..]),
        ("^report\\.log$", true, EntryKind::File, &["report.log"][..]),
        ("", false, EntryKind::Symlink, &["linked"][..]),
    ] {
        let result: FilenameSearch = serde_json::from_value(
            guarded_job(
                &pane,
                None,
                Operation::Find {
                    path: "/tree".into(),
                    query: query.into(),
                    regex,
                    match_case: false,
                    match_path: false,
                    kind: Some(kind),
                    exclude_dir_regex: String::new(),
                    file_size: FileSizeRange::default(),
                    modified_dates: ModifiedDateRange::default(),
                    content_query: String::new(),
                },
            )
            .await
            .unwrap(),
        )
        .unwrap();
        assert!(!result.truncated);
        assert_eq!(result.scanned_directories, 3);
        assert!(result.scanned_entries > 200);
        assert!(result.matches.iter().all(|hit| hit.kind == Some(kind)));
        assert_eq!(
            result
                .matches
                .iter()
                .map(|hit| hit.name.as_str())
                .collect::<Vec<_>>(),
            expected
        );
    }
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn relative_path_matching_uses_the_canonical_search_root_and_full_components() {
    let (pane, _, remote, _, server) = fixture(false).await;
    let root = remote.path();
    for folder in [
        "tree/Raw Logs/雪",
        "tree/other/雪",
        "tree/previous Raw Logs/雪",
    ] {
        fs::create_dir_all(root.join(folder)).unwrap();
        fs::write(root.join(folder).join("report.txt"), b"fixture").unwrap();
    }
    fs::write(root.join("tree/root.txt"), []).unwrap();
    fs::create_dir_all(root.join("canonical-parent/sub")).unwrap();
    fs::write(root.join("canonical-parent/sub/report.txt"), []).unwrap();
    for (root, query, regex, match_case, match_path, expected) in [
        (
            "/tree",
            "^Raw Logs/雪/report\\.txt$",
            true,
            true,
            true,
            &["/tree/Raw Logs/雪"][..],
        ),
        (
            "/tree",
            "raw logs/雪/report",
            false,
            false,
            true,
            &["/tree/Raw Logs/雪", "/tree/previous Raw Logs/雪"][..],
        ),
        ("/tree", "raw logs/雪/report", false, true, true, &[][..]),
        ("/tree", "^/Raw Logs/", true, true, true, &[][..]),
        ("/tree", "Raw Logs/雪/report", false, true, false, &[][..]),
        (
            "/tree",
            "^report\\.txt$",
            true,
            true,
            false,
            &[
                "/tree/Raw Logs/雪",
                "/tree/other/雪",
                "/tree/previous Raw Logs/雪",
            ][..],
        ),
        ("/tree", "^root\\.txt$", true, true, true, &["/tree"][..]),
        (
            "alias",
            r"^sub/report\.txt$",
            true,
            true,
            true,
            &["/canonical-parent/sub"][..],
        ),
        (
            "/",
            "^tree/Raw Logs/雪/report\\.txt$",
            true,
            true,
            true,
            &["/tree/Raw Logs/雪"][..],
        ),
    ] {
        let found: FilenameSearch = serde_json::from_value(
            guarded_job(
                &pane,
                None,
                Operation::Find {
                    path: root.into(),
                    query: query.into(),
                    regex,
                    match_case,
                    match_path,
                    kind: Some(EntryKind::File),
                    exclude_dir_regex: String::new(),
                    file_size: FileSizeRange::default(),
                    modified_dates: ModifiedDateRange::default(),
                    content_query: String::new(),
                },
            )
            .await
            .unwrap(),
        )
        .unwrap();
        assert_eq!(
            found
                .matches
                .iter()
                .map(|hit| hit.parent.as_str())
                .collect::<Vec<_>>(),
            expected,
            "{root} {query}"
        );
    }
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn excluded_folders_are_neither_results_nor_opened_and_exclusions_respect_case() {
    let (pane, _, remote, _, server) = fixture(false).await;
    let root = remote.path();
    for path in ["tree/.GIT", "tree/src/node_modules", "tree/vendor"] {
        fs::create_dir_all(root.join(path)).unwrap();
    }
    for path in [
        "tree/.GIT/ignored.txt",
        "tree/src/node_modules/ignored.txt",
        "tree/src/keep.txt",
        "tree/vendor/node_modules",
    ] {
        fs::write(root.join(path), []).unwrap();
    }
    let trace = root.join("listing-trace");
    fs::write(&trace, []).unwrap();
    let query = |pattern: &str, match_case| Operation::Find {
        path: "/tree".into(),
        query: String::new(),
        regex: false,
        match_case,
        match_path: false,
        kind: None,
        exclude_dir_regex: pattern.into(),
        file_size: FileSizeRange::default(),
        modified_dates: ModifiedDateRange::default(),
        content_query: String::new(),
    };
    let invalid = guarded_job(&pane, None, query("[", false))
        .await
        .unwrap_err();
    assert!(
        invalid.contains("Invalid folder exclusion regex"),
        "{invalid}"
    );
    assert!(fs::read(&trace).unwrap().is_empty());

    let found: FilenameSearch = serde_json::from_value(
        guarded_job(&pane, None, query(r"(^|/)(\.git|node_modules)$", false))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        found
            .matches
            .iter()
            .map(|hit| (hit.parent.as_str(), hit.name.as_str()))
            .collect::<Vec<_>>(),
        [
            ("/tree", "src"),
            ("/tree", "vendor"),
            ("/tree/src", "keep.txt"),
            ("/tree/vendor", "node_modules")
        ]
    );
    assert_eq!(found.excluded_directories, 2);
    assert_eq!(found.scanned_directories, 3);
    assert_eq!(found.skipped_directories, 0);
    assert!(!found.truncated);
    #[cfg(feature = "ui-smoke")]
    {
        let wire = fs::read_to_string(&trace).unwrap();
        let opened: std::collections::BTreeSet<_> = wire
            .lines()
            .filter_map(|request| request.strip_prefix("OPENDIR "))
            .collect();
        assert_eq!(
            opened,
            std::collections::BTreeSet::from(["/tree", "/tree/src", "/tree/vendor"])
        );
    }
    let sensitive: FilenameSearch = serde_json::from_value(
        guarded_job(&pane, None, query(r"(^|/)(\.git|node_modules)$", true))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(sensitive.excluded_directories, 1);
    assert!(
        sensitive
            .matches
            .iter()
            .any(|hit| hit.parent == "/tree/.GIT" && hit.name == "ignored.txt")
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn excluded_folders_leave_directory_budget_for_the_rest_of_the_search() {
    let (pane, _, remote, _, server) = fixture(false).await;
    let tree = remote.path().join("tree");
    fs::create_dir_all(tree.join("keep")).unwrap();
    fs::write(tree.join("keep/report.txt"), []).unwrap();
    for index in 0..130 {
        fs::create_dir(tree.join(format!("cache-{index:03}"))).unwrap();
    }
    let found: FilenameSearch = serde_json::from_value(
        guarded_job(
            &pane,
            None,
            Operation::Find {
                path: "/tree".into(),
                query: r"^keep/report\.txt$".into(),
                regex: true,
                match_case: false,
                match_path: true,
                kind: Some(EntryKind::File),
                exclude_dir_regex: r"^cache-[0-9]+$".into(),
                file_size: FileSizeRange::default(),
                modified_dates: ModifiedDateRange::default(),
                content_query: String::new(),
            },
        )
        .await
        .unwrap(),
    )
    .unwrap();
    assert_eq!(found.excluded_directories, 130);
    assert_eq!(found.scanned_directories, 2);
    assert!(!found.truncated);
    assert_eq!(found.matches.len(), 1);
    assert_eq!(found.matches[0].parent, "/tree/keep");
    assert_eq!(found.matches[0].name, "report.txt");
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn recursive_filename_search_finds_literal_unicode_and_does_not_traverse_links() {
    let (pane, _, remote, _, server) = fixture(false).await;
    let root = remote.path();
    let parent = root.join("tree");
    let outside = root.join("outside");
    fs::create_dir_all(parent.join("nested")).unwrap();
    fs::create_dir(&outside).unwrap();
    fs::write(parent.join("nested/[Ångström].txt"), []).unwrap();
    fs::write(parent.join("nested/Ångström.txt"), []).unwrap();
    fs::write(outside.join("[ångström]-outside.txt"), []).unwrap();
    directory_junction(&parent, "linked", outside.to_str().unwrap());
    fs::write(root.join("omit-listed-mode"), "nested").unwrap();
    let result: FilenameSearch = serde_json::from_value(
        guarded_job(&pane, None, search("/tree", "[ångSTRÖM]"))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(result.root, "/tree");
    assert_eq!(result.scanned_directories, 2);
    assert!(!result.truncated);
    assert_eq!(result.matches.len(), 1);
    assert_eq!(result.matches[0].parent, "/tree/nested");
    assert_eq!(result.matches[0].name, "[Ångström].txt");
    assert_eq!(result.matches[0].kind, Some(EntryKind::File));
    for (name, kind) in [
        ("nested", EntryKind::Directory),
        ("linked", EntryKind::Symlink),
    ] {
        let result: FilenameSearch = serde_json::from_value(
            guarded_job(&pane, None, search("/tree", name))
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(result.matches.len(), 1);
        assert_eq!(result.matches[0].kind, Some(kind));
    }
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn recursive_filename_search_caps_matches_and_closes_its_handle() {
    let (pane, _, remote, _, server) = fixture(false).await;
    let folder = remote.path().join("tree");
    fs::create_dir(&folder).unwrap();
    fs::write(remote.path().join("listing-trace"), []).unwrap();
    fs::write(remote.path().join("trace-directory-close"), []).unwrap();
    for n in 0..225 {
        fs::write(folder.join(format!("entry-{n}.log")), []).unwrap();
    }
    let found = guarded_job(&pane, None, search("/tree", ".log"))
        .await
        .unwrap();
    assert_eq!(found["matches"].as_array().unwrap().len(), 200);
    assert_eq!(found["truncated"], true);
    let trace = fs::read_to_string(remote.path().join("listing-trace")).unwrap();
    assert_eq!(trace.lines().last(), Some("CLOSE DIR"));
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[cfg(feature = "ui-smoke")]
async fn ongoing_directory_pages_report_progress_and_cancel_with_partial_results() {
    use tokio::sync::{oneshot, watch};
    use w11term::sftp::{JobProgress, SearchProgress};

    let (pane, _, remote, _, server) = fixture(false).await;
    let tree = remote.path().join("tree");
    fs::create_dir(&tree).unwrap();
    for index in 0..20 {
        fs::write(tree.join(format!("file-{index:02}.log")), []).unwrap();
    }
    fs::write(remote.path().join("slow-search-page"), []).unwrap();
    let (sender, mut progress) = watch::channel(SearchProgress::default());
    let (reply, response) = oneshot::channel();
    let cancel = TransferCancel::default();
    pane.input
        .send(Command::Sftp(Job {
            expected_generation: None,
            operation: search("/tree", ".log"),
            deadline: tokio::time::Instant::now() + Duration::from_secs(10),
            reply,
            progress: Some(JobProgress::Search(sender)),
            cancel: Some(cancel.clone()),
        }))
        .unwrap();

    let mid_scan = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            progress.changed().await.unwrap();
            let current = progress.borrow_and_update().clone();
            if current.scanned_entries > 0 {
                break current;
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(mid_scan.folder, "/tree");
    assert_eq!(mid_scan.scanned_directories, 0);
    assert_eq!(mid_scan.scanned_entries, mid_scan.matches);
    assert!(mid_scan.matches < 20);
    cancel.cancel();
    let found: FilenameSearch = serde_json::from_value(response.await.unwrap().unwrap()).unwrap();
    assert!(found.cancelled);
    assert!(found.matches.len() >= mid_scan.matches);
    assert!(found.matches.len() < 20);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn recursive_filename_search_cancels_an_in_flight_directory_open() {
    let (pane, _, remote, _, server) = fixture(false).await;
    let root = remote.path();
    fs::create_dir_all(root.join("tree/child")).unwrap();
    fs::write(root.join("tree/child/inside.log"), []).unwrap();
    fs::write(root.join("listing-trace"), []).unwrap();
    let hold = root.join("hold-opendir");
    fs::write(&hold, "/tree/child").unwrap();
    let cancel = TransferCancel::default();
    let (reply, response) = tokio::sync::oneshot::channel();
    pane.input
        .send(Command::Sftp(Job {
            expected_generation: Some(pane.frames.load().connection_generation),
            operation: search("/tree", ".log"),
            deadline: tokio::time::Instant::now() + Duration::from_secs(10),
            reply,
            progress: None,
            cancel: Some(cancel.clone()),
        }))
        .unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while !root.join("opendir-paused").exists() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the child directory open");
    cancel.cancel();
    fs::remove_file(hold).unwrap();
    let result = response.await.unwrap().unwrap();
    assert_eq!(result["cancelled"], true);
    assert!(result["matches"].as_array().unwrap().is_empty());
    assert_eq!(
        guarded_job(
            &pane,
            None,
            Operation::Ls {
                path: "/tree".into()
            }
        )
        .await
        .unwrap()["entries"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    server.abort();
}
