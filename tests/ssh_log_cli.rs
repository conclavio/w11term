use chrono::{DateTime, Local, TimeZone};
use pulldown_cmark::{Event, Parser, Tag};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    path::Path,
    process::{Command, Output},
};
use w11term::ssh::health::log_snapshot::{
    Header, archive,
    bookmarks::{digest_hex, portable},
};

fn run(directory: &Path, args: &[&str]) -> Output {
    run_verb(directory, "compare-ssh-logs", args)
}

fn run_verb(directory: &Path, verb: &str, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_w11term-cli"))
        .current_dir(directory)
        .arg(verb)
        .args(args)
        .output()
        .unwrap()
}

fn run_with_data_dir(directory: &Path, data: &str, verb: &str, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_w11term-cli"))
        .current_dir(directory)
        .env("W11TERM_DATA_DIR", directory.join(data))
        .arg(verb)
        .args(args)
        .output()
        .unwrap()
}

fn check(directory: &Path, args: &[&str], exit: i32) -> Value {
    let output = run_verb(directory, "check-ssh-logs", args);
    assert_eq!(
        output.status.code(),
        Some(exit),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

fn write_snapshot(path: &Path, coverage: &str, contents: &str) {
    fs::write(
        path,
        format!(
            "w11term SSH log snapshot\nSSH test@example:22\nSystem journal\nRetained live output\nOriginal log timestamps\n{coverage}\n{contents}"
        ),
    )
    .unwrap();
}

fn write_ranged_snapshot(path: &Path, from: &str, until: &str, contents: &str) {
    fs::write(
        path,
        format!(
            "w11term SSH log snapshot\nSSH test@example:22\nSystem journal\nFrom {from} · Before {until}\nOriginal log timestamps\n\n{contents}"
        ),
    )
    .unwrap();
}

fn report(output: Output) -> Value {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn exchanges_saved_log_bookmarks_offline() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let snapshot = root.join("web journal.txt");
    write_snapshot(
        &snapshot,
        "1000 earlier live lines dropped\n",
        "Startup\r\n\r\nLast retained entry",
    );
    fs::copy(&snapshot, root.join("moved journal.txt")).unwrap();
    write_snapshot(
        &root.join("changed journal.txt"),
        "1000 earlier live lines dropped\n",
        "Startup\r\n\r\nDifferent entry",
    );
    let digest = Sha256::digest(fs::read(&snapshot).unwrap()).into();
    let sha = digest_hex(&digest);
    let create = |name, rows: &[(usize, &str)]| {
        let entries = rows
            .iter()
            .map(|&(line, label)| (line, label.to_owned()))
            .collect();
        portable::write(File::create(root.join(name)).unwrap(), &digest, &entries).unwrap();
    };
    create(
        "initial.w11bookmarks",
        &[
            (1001, "Original startup"),
            (1002, "Blank"),
            (1003, "Final entry"),
        ],
    );
    create(
        "local.w11bookmarks",
        &[(1001, "Local startup"), (1002, "Blank")],
    );
    create("out-of-range.w11bookmarks", &[(1004, "Missing")]);

    let run = |store, verb, args: &[&str]| run_with_data_dir(root, store, verb, args);
    let import = "import-ssh-log-bookmarks";
    let export = "export-ssh-log-bookmarks";
    let list = "list-ssh-log-bookmarks";
    let initial = report(run(
        "pc-a",
        import,
        &["web journal.txt", "initial.w11bookmarks"],
    ));
    assert_eq!(initial["result"]["added"], 3);
    let export_args = ["web journal.txt", "--output-file", "handoff.w11bookmarks"];
    let saved = report(run("pc-a", export, &export_args));
    assert_eq!(saved["result"]["bookmark_count"], 3);
    assert_eq!(saved["result"]["snapshot_sha256"], sha);
    let handoff = root.join("handoff.w11bookmarks");
    let original_export = fs::read(&handoff).unwrap();
    assert_eq!(
        original_export,
        fs::read(root.join("initial.w11bookmarks")).unwrap()
    );

    let empty = report(run("pc-b", list, &["web journal.txt"]));
    assert_eq!(empty["result"]["bookmarks"], json!([]));
    report(run(
        "pc-b",
        import,
        &["web journal.txt", "local.w11bookmarks"],
    ));
    let imported = report(run(
        "pc-b",
        import,
        &["moved journal.txt", "handoff.w11bookmarks"],
    ));
    assert_eq!(imported["result"]["added"], 1);
    assert_eq!(imported["result"]["unchanged"], 1);
    assert_eq!(imported["result"]["conflicts"], 1);

    for (input, sidecar, message) in [
        (
            "changed journal.txt",
            "handoff.w11bookmarks",
            "different SSH log snapshot",
        ),
        (
            "web journal.txt",
            "out-of-range.w11bookmarks",
            "line 1004 is unavailable",
        ),
    ] {
        let rejected = run("pc-b", import, &[input, sidecar]);
        assert_eq!(rejected.status.code(), Some(1));
        let error = String::from_utf8_lossy(&rejected.stderr);
        assert!(error.contains(message), "{error}");
    }
    let existing = run("pc-b", export, &export_args);
    assert_eq!(existing.status.code(), Some(1));
    assert_eq!(fs::read(handoff).unwrap(), original_export);
    let listed = report(run("pc-b", list, &["web journal.txt"]));
    assert_eq!(listed["result"]["snapshot_sha256"], sha);
    assert_eq!(
        listed["result"]["bookmarks"],
        json!([
            {"line": 1001, "label": "Local startup"},
            {"line": 1002, "label": "Blank"},
            {"line": 1003, "label": "Final entry"}
        ])
    );
}

#[test]
fn bookmark_commands_use_the_standalone_digest_of_one_embedded_snapshot() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let bundle = "incident.w11log";
    let digests = {
        let sources = tempfile::tempdir().unwrap();
        let paths = ["left", "right"].map(|name| sources.path().join(name));
        write_snapshot(
            &paths[0],
            "80 earlier live lines dropped\n",
            "failed\r\n\r\nretried",
        );
        write_snapshot(&paths[1], "", "success\n");
        let digests: [[u8; 32]; 2] = paths
            .each_ref()
            .map(|path| Sha256::digest(fs::read(path).unwrap()).into());
        archive::write(
            &mut File::create(root.join(bundle)).unwrap(),
            paths.map(|file| ("same.txt".into(), File::open(file).unwrap())),
            Some("[0-9]+"),
        )
        .unwrap();
        digests
    };
    let run = |verb, args: &[&str]| run_with_data_dir(root, "pc", verb, args);
    let import = "import-ssh-log-bookmarks";
    let export = "export-ssh-log-bookmarks";
    let list = "list-ssh-log-bookmarks";
    for (index, role, line) in [(0, "before", 83), (1, "after", 1)] {
        let input = format!("{role}.w11bookmarks");
        let output = format!("{role}-copy.w11bookmarks");
        let digest = &digests[index];
        portable::write(
            File::create(root.join(&input)).unwrap(),
            digest,
            &[(line, "incident".into())].into_iter().collect(),
        )
        .unwrap();
        let receipt = report(run(import, &[bundle, "--side", role, &input]));
        assert_eq!(receipt["result"]["added"], 1);
        let listed = report(run(list, &[bundle, "--side", role]));
        assert_eq!(
            listed["result"]["bookmarks"],
            json!([{"line": line, "label": "incident"}])
        );
        let copied = report(run(
            export,
            &[bundle, "--output-file", &output, "--side", role],
        ));
        for reply in [receipt, listed, copied] {
            assert_eq!(reply["result"]["archive"]["side"], role);
            assert_eq!(reply["result"]["archive"]["file_name"], "same.txt");
            assert_eq!(reply["result"]["snapshot_sha256"], digest_hex(digest));
        }
        assert_eq!(
            fs::read(root.join(&input)).unwrap(),
            fs::read(root.join(&output)).unwrap()
        );
    }
    assert!(
        !run(import, &[bundle, "before.w11bookmarks", "--side", "after"])
            .status
            .success()
    );
    portable::write(
        File::create(root.join("past-end.w11bookmarks")).unwrap(),
        &digests[0],
        &[(84, "past end".into())].into_iter().collect(),
    )
    .unwrap();
    assert!(
        !run(
            import,
            &[bundle, "--side", "before", "past-end.w11bookmarks"]
        )
        .status
        .success()
    );
    for args in [
        &[bundle][..],
        &[bundle, "--side"],
        &[bundle, "--side", "invalid"],
        &[bundle, "--side", "before", "--side", "after"],
    ] {
        assert!(!run(list, args).status.success(), "{args:?}");
    }
}

#[test]
fn builds_an_incident_timeline_from_verified_saved_log_bookmarks() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let first = root.join("web.txt");
    let web = format!(
        "2026-11-01T08:11:00Z Web recovered\r\nBookmark without time\n2026-11-01T09:00:00Z {}\nUnmarked debug event",
        "oversized message ".repeat(5000)
    );
    write_snapshot(&first, "40 earlier live lines dropped\n", &web);
    write_snapshot(
        &root.join("database.txt"),
        "",
        "2026-11-01T00:10:00-08:00 Database stopped\n",
    );
    fs::copy(&first, root.join("duplicate.txt")).unwrap();
    let run = |verb, args: &[&str]| run_with_data_dir(root, "pc", verb, args);
    for (snapshot, rows) in [
        (
            "web.txt",
            vec![(41, "Recovery"), (42, "Follow-up"), (43, "Large entry")],
        ),
        ("database.txt", vec![(1, "Database stopped")]),
    ] {
        let digest = Sha256::digest(fs::read(root.join(snapshot)).unwrap()).into();
        let entries = rows
            .into_iter()
            .map(|(line, label)| (line, label.to_owned()))
            .collect();
        let sidecar = format!("{snapshot}.w11bookmarks");
        portable::write(
            File::create(root.join(&sidecar)).unwrap(),
            &digest,
            &entries,
        )
        .unwrap();
        report(run("import-ssh-log-bookmarks", &[snapshot, &sidecar]));
    }

    let build = "build-ssh-log-bookmark-timeline";
    let args = [
        "web.txt",
        "duplicate.txt",
        "database.txt",
        "--output-file",
        "incident.w11timeline",
    ];
    let receipt = report(run(build, &args));
    let result = &receipt["result"];
    assert_eq!(result["source_count"], 2);
    assert_eq!(result["bookmark_count"], 4);
    assert_eq!(result["untimestamped"], 1);
    let untimed = run(
        "correlate-ssh-log-timeline",
        &["incident.w11timeline", "--entry", "4"],
    );
    assert_eq!(untimed.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&untimed.stderr).contains("no timestamp"));
    let report_path = root.join("incident.w11timeline");
    let original = fs::read(&report_path).unwrap();
    let saved: Value = serde_json::from_slice(&original).unwrap();
    let incident = &saved["result"];
    assert_eq!(incident["format"], "w11term-ssh-log-bookmark-timeline-v1");
    let hits = incident["timeline"].as_array().unwrap();
    assert_eq!(
        hits.iter()
            .map(|hit| hit["bookmark_label"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["Database stopped", "Recovery", "Large entry", "Follow-up"]
    );
    assert_eq!(hits[1]["line"], 41);
    assert_eq!(hits[2]["line"], 43);
    assert!(hits[2]["text"].as_str().unwrap().ends_with('…'));
    assert_eq!(hits[3]["text"], "Bookmark without time");
    assert!(hits[3]["timestamp"].is_null());
    assert_eq!(
        DateTime::parse_from_rfc3339(hits[0]["timestamp"].as_str().unwrap()).unwrap(),
        DateTime::parse_from_rfc3339("2026-11-01T08:10:00Z").unwrap()
    );
    assert_eq!(run(build, &args).status.code(), Some(1));
    assert_eq!(fs::read(&report_path).unwrap(), original);

    let exported = run_verb(
        root,
        "export-ssh-log-timeline-markdown",
        &["incident.w11timeline"],
    );
    assert!(exported.status.success(), "{exported:?}");
    let markdown = String::from_utf8(exported.stdout).unwrap();
    assert!(markdown.starts_with("# SSH log bookmark timeline\n"));
    assert!(markdown.contains("No timestamp · Source 1 · Line 42 · ` Follow-up `"));
    assert!(
        markdown.find("` Database stopped `").unwrap() < markdown.find("` Recovery `").unwrap()
    );
    assert!(markdown.contains("Snapshot SHA-256"));

    report(run_verb(
        root,
        "pack-ssh-log-timeline",
        &[
            "incident.w11timeline",
            "--output-file",
            "incident.w11timelinebundle",
        ],
    ));
    let restored = report(run_verb(
        root,
        "unpack-ssh-log-timeline",
        &["incident.w11timelinebundle", "--output-dir", "restored"],
    ));
    let restored_report = restored["result"]["report"].as_str().unwrap();
    let restored: Value = serde_json::from_slice(&fs::read(restored_report).unwrap()).unwrap();
    assert_eq!(restored["result"]["timeline"], incident["timeline"]);

    let changed = web.replace("Unmarked debug event", "Altered debug event!");
    write_snapshot(
        &root.join("changed.txt"),
        "40 earlier live lines dropped\n",
        &changed,
    );
    let refused = run_verb(
        root,
        "relink-ssh-log-timeline",
        &[
            "incident.w11timeline",
            "--source",
            "0",
            "changed.txt",
            "--output-file",
            "changed.w11timeline",
        ],
    );
    assert_eq!(refused.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&refused.stderr).contains("bookmarked timeline fingerprint"));
    assert!(!root.join("changed.w11timeline").exists());

    let missing = run_with_data_dir(
        root,
        "other-pc",
        build,
        &["web.txt", "--output-file", "empty.w11timeline"],
    );
    assert_eq!(missing.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&missing.stderr).contains("no saved bookmarks"));
    assert!(!root.join("empty.w11timeline").exists());
}

#[test]
fn bookmark_timeline_saves_more_than_a_search_page_of_bookmarks() {
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    let snapshot = root.join("journal.txt");
    let lines = 256;
    write_snapshot(&snapshot, "", &"Log entry\n".repeat(lines));
    let digest = Sha256::digest(fs::read(&snapshot).unwrap()).into();
    let bookmarks = (1..=lines)
        .map(|line| (line, format!("Bookmark {line}")))
        .collect();
    portable::write(
        File::create(root.join("all.w11bookmarks")).unwrap(),
        &digest,
        &bookmarks,
    )
    .unwrap();
    report(run_with_data_dir(
        root,
        "pc",
        "import-ssh-log-bookmarks",
        &["journal.txt", "all.w11bookmarks"],
    ));
    report(run_with_data_dir(
        root,
        "pc",
        "build-ssh-log-bookmark-timeline",
        &["journal.txt", "--output-file", "bookmarks.w11timeline"],
    ));
    let result = report(run_verb(
        root,
        "pack-ssh-log-timeline",
        &[
            "bookmarks.w11timeline",
            "--output-file",
            "all.w11timelinebundle",
        ],
    ));
    assert_eq!(result["result"]["source_count"], 1);
    let timeline: Value =
        serde_json::from_slice(&fs::read(root.join("bookmarks.w11timeline")).unwrap()).unwrap();
    let hits = timeline["result"]["timeline"].as_array().unwrap();
    assert_eq!(hits.len(), lines);
    assert_eq!(hits.last().unwrap()["line"], lines);
}

#[test]
fn exports_saved_timeline_markdown_with_context_after_the_sources_move() {
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    prepare_timeline_for_cli_resume(root);
    let saved = root.join("initial.w11timeline");
    let mut payload: Value = serde_json::from_slice(&fs::read(&saved).unwrap()).unwrap();
    let suspect_text = "literal `` [link](https://example.invalid) <img>\n# injected heading";
    payload["result"]["query"] = suspect_text.into();
    payload["result"]["timeline"][0]["text"] = suspect_text.into();
    fs::write(&saved, serde_json::to_vec(&payload).unwrap()).unwrap();
    fs::remove_file(root.join("first.txt")).unwrap();
    fs::remove_file(root.join("next.txt")).unwrap();

    let verb = "export-ssh-log-timeline-markdown";
    let output = run_verb(root, verb, &["initial.w11timeline"]);
    assert!(output.status.success(), "{output:?}");
    let markdown = String::from_utf8(output.stdout).unwrap();
    assert!(markdown.starts_with("# SSH log timeline\n"));
    assert!(markdown.contains("More matching entries"));
    assert!(markdown.contains("**Source 1** · ` first.txt `"));
    assert!(markdown.contains("**Source 2** · ` next.txt `"));
    assert!(!markdown.contains(root.to_string_lossy().as_ref()));
    assert!(markdown.contains("### Source 1 · Lines 1–2"));
    assert!(markdown.contains("Line 2 · ` 2026-11-01T08:30:00Z ERROR second `"));
    let local_time = DateTime::parse_from_rfc3339("2026-11-01T08:30:00Z")
        .unwrap()
        .with_timezone(&Local)
        .to_rfc3339();
    assert!(markdown.contains(&format!("` {local_time} ` · Source 1 · Line 1")));
    let events = Parser::new(&markdown).collect::<Vec<_>>();
    assert!(events.iter().any(|event| matches!(
        event,
        Event::Code(text) if text.contains("[link](https://example.invalid) <img>\\n# injected heading")
    )));
    assert!(events.iter().all(|event| !matches!(
        event,
        Event::Html(_) | Event::InlineHtml(_) | Event::Start(Tag::Link { .. } | Tag::Image { .. })
    )));

    let args = ["initial.w11timeline", "--output-file", "handoff.md"];
    let receipt = report(run_verb(root, verb, &args));
    assert!(
        receipt["result"]["path"]
            .as_str()
            .unwrap()
            .ends_with("handoff.md")
    );
    assert_eq!(run_verb(root, verb, &args).status.code(), Some(1));
    assert_eq!(
        fs::read_to_string(root.join("handoff.md")).unwrap(),
        markdown
    );
}

#[test]
fn filters_the_saved_timeline_in_report_order_without_opening_snapshots() {
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    prepare_timeline_for_cli_resume(root);
    report(run_verb(
        root,
        "resume-ssh-log-timeline",
        &[
            "initial.w11timeline",
            "--limit",
            "3",
            "--output-file",
            "page.w11timeline",
        ],
    ));
    fs::remove_file(root.join("first.txt")).unwrap();
    fs::remove_file(root.join("next.txt")).unwrap();

    let verb = "export-ssh-log-timeline-markdown";
    let query = "^next.txt error !fourth";
    let filtered = run_verb(root, verb, &["page.w11timeline", "--filter", query]);
    assert!(filtered.status.success(), "{filtered:?}");
    let markdown = String::from_utf8(filtered.stdout).unwrap();
    assert!(markdown.contains(query));
    assert!(markdown.contains("1 of 3 saved entries"));
    assert!(markdown.contains("**Entry 3**"));
    assert!(markdown.contains("**Source 2**"));
    assert!(markdown.contains("ERROR third"));
    assert!(!markdown.contains("**Entry 2**"));
    assert!(!markdown.contains("**Entry 4**"));
    assert!(!markdown.contains("first.txt"));
    assert!(!markdown.contains("## Saved context"));

    let receipt = report(run_verb(
        root,
        verb,
        &[
            "page.w11timeline",
            "--output-file",
            "filtered.md",
            "--filter",
            query,
        ],
    ));
    assert_eq!(receipt["ok"], true);
    assert_eq!(
        fs::read_to_string(root.join("filtered.md")).unwrap(),
        markdown
    );

    let empty = run_verb(root, verb, &["page.w11timeline", "--filter", "absent"]);
    assert!(empty.status.success(), "{empty:?}");
    let empty = String::from_utf8(empty.stdout).unwrap();
    assert!(empty.contains("0 of 3 saved entries"));
    assert!(empty.contains("No entries match this filter."));
    assert!(!empty.contains("**Entry"));

    for flags in [
        &["--filter"][..],
        &["--filter", " "],
        &["--filter", "--output-file", "invalid.md"],
        &["--filter", "first", "--filter", "second"],
    ] {
        let mut args = vec!["page.w11timeline"];
        args.extend_from_slice(flags);
        let invalid = run_verb(root, verb, &args);
        assert_eq!(invalid.status.code(), Some(1), "{invalid:?}");
        assert!(String::from_utf8_lossy(&invalid.stderr).contains("--filter"));
    }
    assert!(!root.join("invalid.md").exists());
}

#[test]
fn correlates_a_continued_timeline_entry_across_all_sources() {
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    let anchor = concat!(
        "2026-11-01T08:00:00Z ANCHOR warmup\n",
        "2026-11-01T08:30:00.250Z ANCHOR incident [report](https://example.invalid) <b>\n",
    );
    write_snapshot(&root.join("anchor.txt"), "", anchor);
    write_snapshot(
        &root.join("nearby.txt"),
        "40 earlier live lines dropped\n",
        &format!(
            concat!(
                "2026-11-01T01:30:00.250-08:00 repeated hour\n",
                "2026-11-01T01:30:00.200-07:00 too early\n",
                "2026-11-01T01:30:00.750-07:00 nearby {}\n",
                "2026-11-01T01:30:00.750-07:00 duplicate timestamp\n",
            ),
            "雪".repeat(1000)
        ),
    );
    write_snapshot(
        &root.join("early.txt"),
        "",
        "2026-11-01T08:29:00Z prior record\n",
    );
    write_snapshot(&root.join("untimed.txt"), "", "plain message\n");
    write_snapshot(
        &root.join("optional.txt"),
        "",
        "2026-11-01T08:31:00Z optional record\n",
    );
    report(run_verb(
        root,
        "search-ssh-logs",
        &[
            "anchor.txt",
            "nearby.txt",
            "early.txt",
            "untimed.txt",
            "optional.txt",
            "--timeline",
            "--limit",
            "1",
            "--output-file",
            "initial.w11timeline",
            "ANCHOR",
        ],
    ));
    report(run_verb(
        root,
        "resume-ssh-log-timeline",
        &[
            "initial.w11timeline",
            "--output-file",
            "continued.w11timeline",
        ],
    ));

    let correlate = |entry| {
        run_verb(
            root,
            "correlate-ssh-log-timeline",
            &["continued.w11timeline", "--entry", entry],
        )
    };
    let reply = report(correlate("2"));
    let result = &reply["result"];
    let local_stamp = |time| {
        DateTime::parse_from_rfc3339(time)
            .unwrap()
            .with_timezone(&Local)
            .to_rfc3339()
    };
    assert_eq!(result["anchor"]["entry"], 2);
    assert_eq!(result["anchor"]["line"], 2);
    assert_eq!(
        result["anchor"]["timestamp"],
        local_stamp("2026-11-01T08:30:00.250Z")
    );
    let sources = result["sources"].as_array().unwrap();
    assert_eq!(sources.len(), 5);
    assert_eq!(sources[0]["status"], "matched");
    assert_eq!(sources[0]["delta_ms"], 0);
    assert_eq!(sources[1]["file_index"], 1);
    assert_eq!(sources[1]["line"], 43);
    assert_eq!(
        sources[1]["timestamp"],
        local_stamp("2026-11-01T08:30:00.750Z")
    );
    assert_eq!(sources[1]["delta_ms"], 500);
    assert_eq!(sources[1]["shortened"], true);
    let excerpt = sources[1]["text"].as_str().unwrap();
    assert!(excerpt.starts_with("2026-11-01T01:30:00.750-07:00 nearby "));
    assert!(excerpt.ends_with('…') && excerpt.len() <= 2048);
    assert_eq!(sources[2]["status"], "no_entry");
    assert_eq!(
        sources[2]["latest_timestamp"],
        local_stamp("2026-11-01T08:29:00Z")
    );
    assert_eq!(sources[3]["status"], "no_entry");
    assert!(sources[3]["latest_timestamp"].is_null());
    assert_eq!(sources[4]["status"], "matched");

    let markdown = run_verb(
        root,
        "correlate-ssh-log-timeline",
        &[
            "continued.w11timeline",
            "--entry",
            "2",
            "--format",
            "markdown",
        ],
    );
    assert!(markdown.status.success(), "{markdown:?}");
    let markdown = String::from_utf8(markdown.stdout).unwrap();
    assert!(markdown.starts_with("# SSH log source comparison\n"));
    assert!(markdown.contains("**Timeline entry 2**"));
    assert!(markdown.contains("### Source 2 · ` nearby.txt `"));
    assert!(markdown.contains("Line 43"));
    assert!(markdown.contains("+500 ms"));
    assert!(markdown.contains("shortened excerpt"));
    assert!(markdown.contains("Latest captured time"));
    assert!(markdown.contains("No timestamped entries"));
    assert!(!markdown.contains(root.to_string_lossy().as_ref()));
    let events = Parser::new(&markdown).collect::<Vec<_>>();
    assert!(events.iter().any(|event| matches!(event, Event::Code(text) if text.contains("[report](https://example.invalid) <b>"))));
    assert!(events.iter().all(|event| !matches!(
        event,
        Event::Html(_) | Event::InlineHtml(_) | Event::Start(Tag::Link { .. })
    )));

    let saved_json = report(run_verb(
        root,
        "correlate-ssh-log-timeline",
        &[
            "continued.w11timeline",
            "--entry",
            "2",
            "--output-file",
            "handoff.json",
        ],
    ));
    assert!(
        saved_json["result"]["path"]
            .as_str()
            .unwrap()
            .ends_with("handoff.json")
    );
    let json_content: Value =
        serde_json::from_slice(&fs::read(root.join("handoff.json")).unwrap()).unwrap();
    assert_eq!(json_content, reply);

    let invalid = correlate("1");
    assert_eq!(invalid.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("not in this saved report"));
    fs::remove_file(root.join("optional.txt")).unwrap();
    write_snapshot(
        &root.join("anchor.txt"),
        "",
        &anchor.replace("ANCHOR incident", "changed incident"),
    );
    let partial = correlate("2");
    assert_eq!(partial.status.code(), Some(1), "{partial:?}");
    let partial: Value = serde_json::from_slice(&partial.stdout).unwrap();
    assert_eq!(partial["ok"], false);
    let sources = partial["result"]["sources"].as_array().unwrap();
    assert_eq!(sources[0]["status"], "unavailable");
    assert!(
        sources[0]["error"]
            .as_str()
            .unwrap()
            .contains("saved entry at line 2")
    );
    assert_eq!(sources[1]["line"], 43);
    assert_eq!(sources[4]["status"], "unavailable");

    let args = [
        "continued.w11timeline",
        "--entry",
        "2",
        "--format",
        "markdown",
        "--output-file",
        "partial.md",
    ];
    let saved = run_verb(root, "correlate-ssh-log-timeline", &args);
    assert_eq!(saved.status.code(), Some(1), "{saved:?}");
    let receipt: Value = serde_json::from_slice(&saved.stdout).unwrap();
    assert_eq!(receipt["ok"], false);
    assert!(
        receipt["result"]["path"]
            .as_str()
            .unwrap()
            .ends_with("partial.md")
    );
    let saved = fs::read_to_string(root.join("partial.md")).unwrap();
    assert_eq!(saved.matches("Source unavailable").count(), 2);
    assert!(saved.contains("Line 43"));
    assert!(!saved.contains(root.to_string_lossy().as_ref()));
    let duplicate = run_verb(root, "correlate-ssh-log-timeline", &args);
    assert_eq!(duplicate.status.code(), Some(1));
    assert!(duplicate.stdout.is_empty());
    assert_eq!(fs::read_to_string(root.join("partial.md")).unwrap(), saved);
}

#[test]
fn whole_word_comparison_filters_counts_order_and_check_limits_together() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    write_snapshot(&path.join("old"), "", "ready\n");
    write_snapshot(
        &path.join("new"),
        "",
        "already\nready\nready_count\nready雪\n",
    );
    let filter = [
        "old",
        "new",
        "--filter",
        "read|ready",
        "--regex",
        "--whole-word",
    ];
    let default = report(run(path, &["old", "new", "--filter", "ready"]));
    assert_eq!(default["rows"].as_array().unwrap().len(), 3);
    assert!(
        default["metadata"]["view"]["filter"]
            .get("whole_word")
            .is_none()
    );
    let compared = report(run(path, &filter));
    assert_eq!(compared["rows"], json!([]));
    let options = &compared["metadata"]["view"]["filter"];
    assert_eq!(options["whole_word"], true);
    assert_eq!(options["regex"], true);
    let order = report(run(
        path,
        &[filter.as_slice(), &["--first-difference"]].concat(),
    ));
    assert_eq!(order["equal"], true);
    assert_eq!(order["matched_pairs"], 1);
    assert_eq!(&order["filter"], options);
    let limits = ["--max-new", "0", "--require-same-order"];
    let verdict = check(path, &[filter.as_slice(), &limits].concat(), 0);
    assert_eq!(verdict["matched_changes"], 0);
    assert_eq!(&verdict["filter"], options);
    let failed = check(path, &[&filter[..5], &limits].concat(), 2);
    assert_eq!(failed["matched_changes"], 3);
    for extra in [
        &["--whole-word"][..],
        &["--filter", "x", "--whole-word", "--whole-word"],
    ] {
        let args = [&["old", "new"][..], extra].concat();
        assert!(!run(path, &args).status.success());
        assert!(
            !run_verb(path, "check-ssh-logs", &[args.as_slice(), &limits].concat())
                .status
                .success()
        );
    }
}

#[test]
fn first_difference_detects_reordered_duplicates_with_unchanged_counts() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    write_snapshot(
        &root.join("a"),
        "80 earlier live lines dropped\n",
        "2026-02-01T10:00:00Z start\r\nretry\r\nretry\r\nready\r\n",
    );
    write_snapshot(
        &root.join("b"),
        "",
        "2026-04-02T11:30:00Z start\nretry\nready\nretry",
    );
    let counts = report(run(root, &["a", "b"]));
    assert_eq!(counts["rows"], json!([]));
    let mismatch = report(run(root, &["a", "b", "--first-difference"]));
    assert_eq!(mismatch["equal"], false);
    assert_eq!(mismatch["matched_pairs"], 2);
    assert_eq!(mismatch["before"]["previous_line"], 82);
    assert_eq!(mismatch["before"]["dropped"], 80);
    assert_eq!(
        mismatch["before"]["entry"],
        json!({"line":83,"message":"retry","text":"retry"})
    );
    assert_eq!(mismatch["after"]["entry"]["line"], 3);
    assert_eq!(mismatch["after"]["entry"]["message"], "ready");
    let swapped = report(run(root, &["a", "b", "--first-difference", "--swap"]));
    assert_eq!(swapped["before"], mismatch["after"]);
    assert_eq!(swapped["after"], mismatch["before"]);
    let repeats = report(run(
        root,
        &[
            "a",
            "b",
            "--first-difference",
            "--filter",
            "^RETRY$",
            "--regex",
        ],
    ));
    assert_eq!(repeats["equal"], true);
    assert_eq!(repeats["matched_pairs"], 2);
    assert_eq!(repeats["after"]["previous_line"], 4);
    assert!(repeats["before"]["entry"].is_null());
}

#[test]
fn ordered_log_timing_compares_repeated_steps_across_clock_offsets_and_filters() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    write_snapshot(
        &root.join("a"),
        "80 earlier live lines dropped\n",
        concat!(
            "2026-11-01T01:59:59.900-07:00 start\n",
            "2026-11-01T01:00:00.100-08:00 retry 1\n",
            "unrelated\n",
            "2026-11-01T01:00:00.300-08:00 retry 2\n",
            "2026-11-01T01:00:00.600-08:00 ready\n",
        ),
    );
    write_snapshot(
        &root.join("b"),
        "",
        concat!(
            "2025-01-02T10:00:00Z start\n",
            "2025-01-02T10:00:00.2Z retry 7\n",
            "2025-01-02T10:00:01.2Z retry 8\n",
            "2025-01-02T10:00:01.3Z ready\n",
        ),
    );
    report(run(
        root,
        &[
            "a",
            "b",
            "--archive",
            "--group-regex",
            "[0-9]+",
            "--output-file",
            "pair.w11log",
        ],
    ));
    let mut args = vec![
        "pair.w11log",
        "--first-difference",
        "--filter",
        "^(start|retry|ready)",
        "--regex",
    ];
    let diff = report(run(root, &args));
    assert_eq!(diff["equal"], true);
    assert_eq!(diff["matched_pairs"], 4);
    let timing = &diff["step_timing"];
    assert_eq!(timing["comparable_steps"], 3);
    assert_eq!(timing["missing_timestamps"], 0);
    assert_eq!(timing["reversed_timestamps"], 0);
    assert_eq!(
        timing["largest_delay"],
        json!({
            "step": 2, "from_message": "retry *", "to_message": "retry *",
            "before": {"from_line":82,"to_line":84,"elapsed_ms":200},
            "after": {"from_line":2,"to_line":3,"elapsed_ms":1000},
            "delta_ms":800
        })
    );
    assert_eq!(timing["largest_speedup"]["delta_ms"], -200);
    assert_eq!(timing["largest_speedup"]["step"], 3);
    args.push("--swap");
    let swapped = report(run(root, &args));
    let reversed = &swapped["step_timing"];
    assert_eq!(
        reversed["largest_speedup"]["before"],
        timing["largest_delay"]["after"]
    );
    assert_eq!(reversed["largest_speedup"]["delta_ms"], -800);
    assert_eq!(reversed["largest_delay"]["delta_ms"], 200);
}

#[test]
fn ordered_timing_does_not_bridge_uncertain_steps_or_compare_beyond_divergence() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    write_snapshot(
        &root.join("a"),
        "",
        concat!(
            "2026-02-01T00:00:00Z start\nno clock\n",
            "2026-02-01T00:01:00.000001Z a\n2026-02-01T00:01:00Z b\n",
            "2026-02-01T00:01:01Z c\n2026-02-01T00:01:02Z d\n2026-02-01T00:01:03Z stop",
        ),
    );
    write_snapshot(
        &root.join("b"),
        "",
        concat!(
            "2026-02-01T00:00:00Z start\n2026-02-01T00:00:00Z no clock\n",
            "2026-02-01T00:00:00Z a\n2026-02-01T00:00:00Z b\n",
            "2026-02-01T00:00:02Z c\n2026-02-01T00:00:04Z d\n2026-02-01T23:59:59Z diverged",
        ),
    );
    let diff = report(run(root, &["a", "b", "--first-difference"]));
    assert_eq!(diff["matched_pairs"], 6);
    assert_eq!(diff["before"]["entry"]["message"], "stop");
    let timing = &diff["step_timing"];
    assert_eq!(timing["comparable_steps"], 2);
    assert_eq!(timing["missing_timestamps"], 2);
    assert_eq!(timing["reversed_timestamps"], 1);
    assert_eq!(timing["largest_delay"]["step"], 4);
    assert_eq!(timing["largest_delay"]["delta_ms"], 1000);
    assert!(timing["largest_speedup"].is_null());
}

#[test]
fn first_difference_reads_only_saved_members_and_preserves_roles_under_swap() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let bundle = "same.w11log";
    {
        let originals = tempfile::tempdir().unwrap();
        let paths = ["a", "b"].map(|name| originals.path().join(name));
        write_snapshot(&paths[0], "", "request 10\nrequest 11");
        write_snapshot(&paths[1], "", "request 20\nrequest 21\nrequest 22");
        archive::write(
            &mut File::create(root.join(bundle)).unwrap(),
            paths.map(|path| ("journal.txt".into(), File::open(path).unwrap())),
            Some("[0-9]+"),
        )
        .unwrap();
    }
    let args = [
        bundle,
        "--first-difference",
        "--swap",
        "--output-file",
        "order.json",
    ];
    let saved = report(run(root, &args));
    assert!(
        saved["result"]["path"]
            .as_str()
            .unwrap()
            .ends_with("order.json")
    );
    let diff: Value = serde_json::from_slice(&fs::read(root.join("order.json")).unwrap()).unwrap();
    assert_eq!(diff["matched_pairs"], 2);
    assert_eq!(diff["equal"], false);
    assert_eq!(diff["before"]["archive_side"], "after");
    assert_eq!(diff["after"]["archive_side"], "before");
    assert_eq!(
        diff["before"]["entry"],
        json!({"line":3,"message":"request *","text":"request 22"})
    );
    assert!(diff["after"]["entry"].is_null());
    assert_eq!(diff["after"]["previous_line"], 2);
    assert!(!run(root, &args).status.success());
    let plain = report(run(
        root,
        &[bundle, "--first-difference", "--clear-grouping"],
    ));
    assert_eq!(plain["matched_pairs"], 0);
    assert_eq!(plain["before"]["entry"]["text"], "request 10");
    assert!(plain["before"]["previous_line"].is_null());
}

#[test]
fn ordered_log_scan_stops_at_the_first_difference_and_refuses_uncertain_matches() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let long = "x".repeat(65537);
    write_snapshot(&root.join("a"), "", &format!("a\n{long}\n"));
    write_snapshot(&root.join("b"), "", "b\nx\n");
    let args = ["a", "b", "--first-difference"];
    let first = report(run(root, &args));
    assert_eq!(first["matched_pairs"], 0);
    assert_eq!(first["before"]["entry"]["text"], "a");
    for flags in [
        &["--sort", "last"][..],
        &["--category", "all"],
        &["--first-difference"],
        &["--archive", "--output-file", "bad.w11log"],
        &["--filter", "(", "--regex"],
        &["--group-regex", "("],
    ] {
        assert!(
            !run(root, &[&args[..], flags].concat()).status.success(),
            "{flags:?}"
        );
    }
    assert!(!root.join("bad.w11log").exists());
    write_snapshot(&root.join("b"), "", "a\nx\n");
    let failed = run(
        root,
        &["a", "b", "--first-difference", "--output-file", "bad.json"],
    );
    assert!(!failed.status.success());
    assert!(String::from_utf8_lossy(&failed.stderr).contains("64 KiB"));
    assert!(!root.join("bad.json").exists());
}

#[test]
fn searches_archived_log_sides_with_context_and_no_originals() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let bundle = path.join("pair.w11log");
    {
        let sources = tempfile::tempdir().unwrap();
        let [before, after] = ["old", "new"].map(|name| sources.path().join(name));
        write_snapshot(
            &before,
            "80 earlier live lines dropped\n",
            "fail 1\nretry\nfail 2",
        );
        write_snapshot(&after, "", "fail 3\nafter only");
        archive::write(
            &mut File::create(&bundle).unwrap(),
            [before, after].map(|file| ("journal.txt".into(), File::open(file).unwrap())),
            Some("[0-9]+"),
        )
        .unwrap();
    }
    let search = |args: &[&str]| {
        let command = [&["pair.w11log"][..], args].concat();
        report(run_verb(path, "search-ssh-log", &command))["result"].clone()
    };
    let first = search(&["--side", "before", "--limit", "1", "fail"]);
    assert_eq!(
        first["archive"],
        json!({"side":"before","file_name":"journal.txt","grouping_regex":"[0-9]+"})
    );
    assert_eq!(first["match_count"], 2);
    assert_eq!(first["next_after_line"], 81);
    assert_eq!(first["retained_lines"], 3);
    let last = search(&[
        "--after-line",
        "81",
        "--side",
        "before",
        "--context",
        "2",
        "--regex",
        "fail [0-9]$",
    ]);
    assert_eq!(last["matches"], json!([{"line":83,"text":"fail 2"}]));
    assert_eq!(last["context"][0]["lines"][2]["text"], "fail 2");
    let after = search(&["--side", "after", "--context", "1", "fail"]);
    assert_eq!(after["archive"]["side"], "after");
    assert_eq!(after["retained_lines"], 2);
    assert_eq!(after["matches"], json!([{"line":1,"text":"fail 3"}]));
    assert_eq!(after["context"][0]["lines"][1]["text"], "after only");
    assert_eq!(fs::read_dir(path).unwrap().count(), 1);

    let mut truncated = fs::read(bundle).unwrap();
    truncated.pop();
    fs::write(path.join("short.w11log"), truncated).unwrap();
    write_snapshot(&path.join("file.txt"), "", "fail\n");
    for args in [
        vec!["pair.w11log", "--side", "unknown", "fail"],
        vec!["pair.w11log", "--side", "before", "--side", "after", "fail"],
        vec!["short.w11log", "--side", "before", "fail"],
        vec!["file.txt", "--side", "after", "fail"],
    ] {
        let output = run_verb(path, "search-ssh-log", &args);
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
    }
}

#[test]
fn follows_an_exact_comparison_key_back_to_its_unmasked_entries() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    write_snapshot(&path.join("old.txt"), "", "request 8 failed\n");
    write_snapshot(
        &path.join("current.txt"),
        "5 earlier live lines dropped\n",
        concat!(
            "2026-10-01T08:00:00Z request 11 failed\n",
            "Request 12 failed\n",
            "request 13 failed later\n",
            "request 14 failed\r\n",
            "request other failed\n",
            "\n",
        ),
    );
    report(run(
        path,
        &[
            "old.txt",
            "current.txt",
            "--archive",
            "--group-regex",
            "[0-9]+",
            "--output-file",
            "pair.w11log",
        ],
    ));
    let comparison = report(run(path, &["pair.w11log", "--category", "frequency"]));
    let row = &comparison["rows"][0];
    let message = row["message"].as_str().unwrap();
    assert_eq!(message, "request * failed");
    let search = |flags: &[&str]| report(run_verb(path, "search-ssh-log", flags))["result"].clone();
    let saved = search(&[
        "pair.w11log",
        "--side",
        "after",
        "--exact-message",
        "--context",
        "1",
        "--original-timestamps",
        message,
    ]);
    assert_eq!(saved["match_count"], row["after_count"]);
    assert_eq!(saved["exact_message"]["grouping_regex"], "[0-9]+");
    assert_eq!(
        saved["matches"],
        json!([
            {"line":6, "text":"2026-10-01T08:00:00Z request 11 failed"},
            {"line":9, "text":"request 14 failed"}
        ])
    );
    assert_eq!(saved["context"][0]["lines"][1]["text"], "Request 12 failed");
    let next = search(&[
        "current.txt",
        "--exact-message",
        "--group-regex",
        "[0-9]+",
        "--after-line",
        "6",
        message,
    ]);
    assert_eq!(next["matches"][0]["line"], 9);
    assert_eq!(next["match_count"], 1);
    let raw = search(&[
        "pair.w11log",
        "--side",
        "after",
        "--clear-grouping",
        "--exact-message",
        "request 11 failed",
    ]);
    assert_eq!(raw["matches"][0]["line"], 6);
    assert_eq!(raw["archive"]["grouping_regex"], "[0-9]+");
    assert!(raw["exact_message"]["grouping_regex"].is_null());
    let custom = search(&[
        "pair.w11log",
        "--side",
        "after",
        "--group-regex",
        "[a-z0-9]+",
        "--exact-message",
        "* * *",
    ]);
    assert_eq!(custom["match_count"], 3);
    assert_eq!(
        search(&["current.txt", "--exact-message", ""])["matches"][0]["line"],
        11
    );
    assert_eq!(
        search(&["pair.w11log", "--side", "after", message])["match_count"],
        0
    );
}

#[test]
fn archived_search_stops_before_attached_watch_evidence() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let header = "w11term SSH log snapshot\nSSH dev@example:22\nSystem journal\nRecent entries\nOriginal log timestamps\n\n";
    let watch = r#"{"event":"attached watch"}"#;
    let body = "last event";
    let manifest = json!({
        "version": 3,
        "sources": [{"name":"empty.txt","bytes":header.len()},
                    {"name":"events.txt","bytes":header.len()+body.len()}],
        "watch_bytes": [watch.len(), 0],
    });
    fs::write(
        path.join("pair.w11log"),
        format!("w11term SSH log comparison\n{manifest}\n{header}{header}{body}{watch}"),
    )
    .unwrap();
    let search = |side| {
        report(run_verb(
            path,
            "search-ssh-log",
            &["pair.w11log", "--side", side, "--context", "5", "event"],
        ))["result"]
            .clone()
    };
    assert_eq!(search("before")["retained_lines"], 0);
    let after = search("after");
    assert_eq!(after["matches"], json!([{"line":1,"text":body}]));
    assert_eq!(after["context"][0]["lines"][0]["text"], body);
}

#[test]
fn ranks_gaps_across_all_matching_log_entries_not_just_the_returned_page() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    write_snapshot(
        &root.join("ticks"),
        "100 earlier live lines dropped\n",
        concat!(
            "2026-11-01T01:59:58-07:00 heartbeat 1\n",
            "2026-11-01T01:59:59-07:00 heartbeat 2\n",
            "unrelated output\n",
            "2026-11-01T01:00:09-08:00 heartbeat 3\n",
            "2026-11-01T01:00:14-08:00 heartbeat 4\n",
            "2026-11-01T01:00:24-08:00 heartbeat 5\n",
        ),
    );
    write_snapshot(
        &root.join("other"),
        "",
        "2026-11-01T11:20:59Z heartbeat 6\n",
    );
    report(run(
        root,
        &[
            "ticks",
            "other",
            "--archive",
            "--group-regex",
            "[0-9]+",
            "--output-file",
            "pair.w11log",
        ],
    ));
    let results = report(run_verb(
        root,
        "search-ssh-log",
        &[
            "pair.w11log",
            "--side",
            "before",
            "--gaps",
            "--limit",
            "2",
            "--exact-message",
            "heartbeat *",
        ],
    ));
    let result = &results["result"];
    assert_eq!(result["match_count"], 5);
    assert_eq!(result["next_after_line"], 102);
    assert_eq!(result["matches"].as_array().unwrap().len(), 2);
    let gaps = &result["gaps"];
    assert_eq!(gaps["measured"], 4);
    let longest = gaps["longest"].as_array().unwrap();
    assert_eq!(longest.len(), 2);
    assert_eq!(longest[0]["elapsed_ms"], 10000);
    assert_eq!(longest[0]["from_match"], 2);
    assert_eq!(longest[0]["from_line"], 102);
    assert_eq!(longest[0]["to_line"], 104);
    assert_eq!(longest[1]["from_line"], 105);
    assert_eq!(longest[1]["to_line"], 106);
    for (name, time) in [
        ("from_time", "2026-11-01T08:59:59Z"),
        ("to_time", "2026-11-01T09:00:09Z"),
    ] {
        let local = DateTime::parse_from_rfc3339(time)
            .unwrap()
            .with_timezone(&Local);
        assert_eq!(longest[0][name], local.to_rfc3339());
    }
    let window = report(run_verb(
        root,
        "search-ssh-log",
        &[
            "ticks",
            "--gaps",
            "--after-line",
            "102",
            "--before",
            "2026-11-01T09:00:24Z",
            "heartbeat",
        ],
    ));
    let scoped = &window["result"]["gaps"];
    assert_eq!(scoped["measured"], 1);
    assert_eq!(scoped["longest"][0]["elapsed_ms"], 5000);
    assert_eq!(scoped["longest"][0]["from_line"], 104);
    assert_eq!(scoped["longest"][0]["from_match"], 1);
}

#[test]
fn gap_search_separates_files_and_marks_uncertain_intervals() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    write_snapshot(
        &root.join("a"),
        "",
        &format!(
            concat!(
                "2026-02-01T00:00:00Z heartbeat\nheartbeat\n",
                "2026-02-01T00:00:01Z heartbeat\n2026-02-01T00:00:00Z heartbeat\n",
                "{}\n2026-02-01T00:05:00Z heartbeat\n2026-02-01T00:05:00.120Z heartbeat\n"
            ),
            "x".repeat(65537)
        ),
    );
    write_snapshot(&root.join("b"), "", "2026-02-01T00:10:00Z heartbeat\n");
    let results = report(run_verb(
        root,
        "search-ssh-logs",
        &["a", "b", "--gaps", "--regex", "HEARTBEAT$"],
    ));
    let files = &results["result"]["files"];
    let gaps = &files[0]["gaps"];
    assert_eq!(gaps["measured"], 1);
    assert_eq!(gaps["missing_timestamps"], 2);
    assert_eq!(gaps["reversed_timestamps"], 1);
    assert_eq!(gaps["interrupted"], 1);
    assert_eq!(gaps["longest"][0]["elapsed_ms"], 120);
    assert_eq!(gaps["longest"][0]["from_line"], 6);
    assert_eq!(files[1]["gaps"]["longest"], json!([]));
    let invalid = run_verb(
        root,
        "search-ssh-logs",
        &["a", "b", "--gaps", "--timeline", "heartbeat"],
    );
    assert_eq!(invalid.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("--gaps cannot be combined"));
}

#[test]
fn searches_a_saved_log_offline_and_pages_by_original_line() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let oversized = "Disk[0] ".repeat(9_000);
    write_snapshot(
        &path.join("worker log.txt"),
        "1000 earlier live lines dropped\nSome live lines were shortened\n",
        &format!(
            "Disk[0] failed\r\n\r\n{oversized}\nDISK[0] retrying\ndisk0 ready\ndisk[0] settled"
        ),
    );
    let search = |args: &[&str]| {
        let mut command = vec!["worker log.txt"];
        command.extend_from_slice(args);
        let output = report(run_verb(path, "search-ssh-log", &command));
        assert_eq!(output["ok"], true);
        output["result"].clone()
    };

    let first = search(&["--limit", "1", "Disk[0]"]);
    assert_eq!(
        first,
        serde_json::json!({
            "endpoint": "test@example:22",
            "source": "System journal",
            "dropped_lines": 1000,
            "shortened": true,
            "retained_lines": 6,
            "oversized_lines": 1,
            "match_count": 3,
            "next_after_line": 1001,
            "matches": [{"line": 1001, "text": "Disk[0] failed"}],
        })
    );
    let cursor = first["next_after_line"].to_string();
    let rest = search(&["--after-line", &cursor, "Disk[0]"]);
    assert_eq!(rest["match_count"], 2);
    assert!(rest["next_after_line"].is_null());
    assert_eq!(
        rest["matches"],
        serde_json::json!([
            {"line": 1004, "text": "DISK[0] retrying"},
            {"line": 1006, "text": "disk[0] settled"}
        ])
    );
    assert_eq!(
        search(&["--regex", "--match-case", r"^disk\[0\]"])["matches"],
        serde_json::json!([{"line": 1006, "text": "disk[0] settled"}])
    );
    let empty = search(&["--after-line", "1006", "Disk[0]"]);
    assert_eq!(empty["match_count"], 0);
    assert_eq!(empty["matches"], serde_json::json!([]));
}

#[test]
fn saved_log_search_matches_the_selected_timestamp_display() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let stamp = "2026-11-01T08:30:01Z";
    let local = DateTime::parse_from_rfc3339(stamp)
        .unwrap()
        .with_timezone(&Local)
        .to_rfc3339();
    write_snapshot(
        &path.join("snap.txt"),
        "",
        &format!("{stamp} started\n--literal option"),
    );
    let search = |args: &[&str]| {
        let mut command = vec!["snap.txt"];
        command.extend_from_slice(args);
        report(run_verb(path, "search-ssh-log", &command))["result"]["matches"].clone()
    };
    assert_eq!(
        search(&[&local]),
        serde_json::json!([{"line": 1, "text": format!("{local} started")}])
    );
    assert_eq!(
        search(&["--original-timestamps", stamp]),
        serde_json::json!([{"line": 1, "text": format!("{stamp} started")}])
    );
    assert_eq!(
        search(&["--", "--literal"]),
        serde_json::json!([{"line": 2, "text": "--literal option"}])
    );
    let context = report(run_verb(
        path,
        "search-ssh-log",
        &["snap.txt", "--context", "1", "--", "--literal"],
    ));
    assert_eq!(
        context["result"]["context"][0]["lines"][0]["text"],
        format!("{local} started")
    );
}

#[test]
fn saved_log_context_merges_windows_and_uses_the_returned_matches_as_anchors() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    write_snapshot(
        &path.join("snap.txt"),
        "10 earlier live lines dropped\n",
        concat!(
            "marker first\ncontext for two markers\nmarker second\nafter second\n",
            "gap one\ngap two\ngap three\nbefore third\nmarker third\nafter third\nmarker last",
        ),
    );
    let search = |args: &[&str]| {
        let mut command = vec!["snap.txt", "--context"];
        command.extend_from_slice(args);
        report(run_verb(path, "search-ssh-log", &command))["result"].clone()
    };
    let first = search(&["1", "--limit", "3", "--regex", "^marker "]);
    assert_eq!(first["match_count"], 4);
    assert_eq!(first["next_after_line"], 19);
    assert_eq!(first["matches"].as_array().unwrap().len(), 3);
    let line = |line, text, matched| serde_json::json!({"line": line, "text": text, "matched": matched, "shortened": false});
    assert_eq!(
        first["context"],
        serde_json::json!([
            {"first_line": 11, "last_line": 14, "lines": [
                line(11, "marker first", true), line(12, "context for two markers", false),
                line(13, "marker second", true), line(14, "after second", false),
            ]},
            {"first_line": 18, "last_line": 20, "lines": [
                line(18, "before third", false), line(19, "marker third", true),
                line(20, "after third", false),
            ]}
        ])
    );
    let second = search(&["2", "--after-line", "19", "--regex", "^marker "]);
    assert_eq!(second["match_count"], 1);
    assert!(second["next_after_line"].is_null());
    assert_eq!(
        second["context"],
        serde_json::json!([{"first_line": 19, "last_line": 21, "lines": [
            line(19, "marker third", false), line(20, "after third", false),
            line(21, "marker last", true),
        ]}])
    );
    let empty = search(&["20", "absent"]);
    assert_eq!(empty["context"], serde_json::json!([]));
}

#[test]
fn saved_log_context_shortens_long_utf8_lines_without_affecting_exact_matches() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let oversized = "雪".repeat(30_000);
    let full_match = format!("marker {}", "🛠".repeat(1_000));
    write_snapshot(
        &path.join("snap.txt"),
        "",
        &format!("{oversized}\r\n{full_match}\r\nshort\r\n"),
    );
    let reply = report(run_verb(
        path,
        "search-ssh-log",
        &["snap.txt", "--context", "1", "marker"],
    ));
    let result = &reply["result"];
    assert_eq!(result["match_count"], 1);
    assert_eq!(result["oversized_lines"], 1);
    assert_eq!(result["matches"][0]["text"], full_match);

    let context = result["context"][0]["lines"].as_array().unwrap();
    assert_eq!(context.len(), 3);
    assert_eq!(context[0]["line"], 1);
    assert_eq!(context[0]["matched"], false);
    assert_eq!(context[0]["shortened"], true);
    assert_eq!(
        context[0]["text"].as_str().unwrap(),
        format!("{}…", "雪".repeat(681))
    );
    assert_eq!(context[1]["line"], 2);
    assert_eq!(context[1]["matched"], true);
    assert_eq!(context[1]["shortened"], true);
    assert_eq!(
        context[1]["text"].as_str().unwrap(),
        format!("marker {}…", "🛠".repeat(509))
    );
    assert_eq!(
        context[2],
        serde_json::json!({"line": 3, "text": "short", "matched": false, "shortened": false})
    );
}

#[test]
fn saved_log_search_rejects_invalid_input_before_reporting_results() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    write_snapshot(&path.join("snap.txt"), "", "some log text");
    fs::write(path.join("raw.txt"), "not a saved snapshot\n").unwrap();
    write_snapshot(
        &path.join("overflow.txt"),
        &format!("{} earlier live lines dropped\n", usize::MAX),
        "log",
    );
    for (args, error) in [
        (&["snap.txt", "--regex", "["][..], "Invalid log search"),
        (
            &["snap.txt", "--exact-message", "--regex", "log"],
            "case-sensitive",
        ),
        (
            &["snap.txt", "--exact-message", "--match-case", "log"],
            "case-sensitive",
        ),
        (
            &["snap.txt", "--exact-message", "--whole-word", "log"],
            "case-sensitive",
        ),
        (
            &["snap.txt", "--whole-word", "--whole-word", "log"],
            "only once",
        ),
        (
            &["snap.txt", "--group-regex", "x", "log"],
            "require --exact-message",
        ),
        (
            &["snap.txt", "--exact-message", "--group-regex", "[", "log"],
            "Invalid grouping regex",
        ),
        (
            &[
                "snap.txt",
                "--clear-grouping",
                "--exact-message",
                "--group-regex",
                "a",
                "log",
            ],
            "Choose --group-regex",
        ),
        (&["snap.txt", "--context", "0", "log"], "positive integer"),
        (
            &["snap.txt", "--context", "21", "log"],
            "--context cannot exceed",
        ),
        (&["snap.txt", "--context", "log"], "positive integer"),
        (
            &["snap.txt", "--limit", "201", "log"],
            "--limit cannot exceed",
        ),
        (
            &["snap.txt", "--after-line", "0", "log"],
            "positive integer",
        ),
        (&["snap.txt", "--regex", "--regex", "log"], "only once"),
        (&["raw.txt", "log"], "Choose an exported SSH log snapshot"),
        (&["overflow.txt", "log"], "line count is out of range"),
    ] {
        let output = run_verb(path, "search-ssh-log", args);
        assert_eq!(output.status.code(), Some(1));
        assert!(output.stdout.is_empty());
        let reply: Value = serde_json::from_slice(&output.stderr).unwrap();
        assert_eq!(reply["ok"], false);
        assert!(reply["error"].as_str().unwrap().contains(error), "{reply}");
    }
}

#[test]
fn searches_journal_and_sftp_snapshots_together_with_per_file_context_and_cursors() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    write_snapshot(
        &path.join("journal log.txt"),
        "300 earlier live lines dropped\n",
        "unrelated\n2026-11-01T08:30:00Z disk failed\nkeep this context\ndisk failed again",
    );
    let mut sftp = Vec::new();
    Header::write_sftp_preamble(&mut sftp, "tester@peer:2222", "/var/log/app.log").unwrap();
    sftp.extend(b"2026-11-01T09:30:00Z DISK FAILED\r\nsubsequent context");
    fs::write(path.join("sftp.txt"), sftp).unwrap();
    write_snapshot(&path.join("empty-results.txt"), "", "disk recovered");

    let reply = report(run_verb(
        path,
        "search-ssh-logs",
        &[
            "journal log.txt",
            "sftp.txt",
            "empty-results.txt",
            "--regex",
            "--original-timestamps",
            "--limit",
            "1",
            "--context",
            "1",
            "disk fail[ea]d",
        ],
    ));
    assert_eq!(reply["version"], w11term::control::VERSION);
    assert_eq!(reply["ok"], true);
    let result = &reply["result"];
    assert_eq!(result["match_count"], 3);
    assert_eq!(result["failed_files"], 0);
    let results = result["files"].as_array().unwrap();
    assert_eq!(results.len(), 3);
    assert_eq!(results[0]["path"], "journal log.txt");
    assert_eq!(results[0]["dropped_lines"], 300);
    assert_eq!(results[0]["match_count"], 2);
    assert_eq!(results[0]["next_after_line"], 302);
    assert_eq!(
        results[0]["matches"],
        serde_json::json!([
            {"line": 302, "text": "2026-11-01T08:30:00Z disk failed"}
        ])
    );
    assert_eq!(
        results[0]["context"][0]["lines"][2]["text"],
        "keep this context"
    );
    assert_eq!(results[1]["path"], "sftp.txt");
    assert_eq!(results[1]["endpoint"], "tester@peer:2222");
    assert_eq!(results[1]["source"], "SFTP log /var/log/app.log");
    assert_eq!(
        results[1]["matches"],
        serde_json::json!([
            {"line": 1, "text": "2026-11-01T09:30:00Z DISK FAILED"}
        ])
    );
    assert!(results[1]["next_after_line"].is_null());
    assert_eq!(
        results[1]["context"][0]["lines"][1]["text"],
        "subsequent context"
    );
    assert_eq!(results[2]["path"], "empty-results.txt");
    assert_eq!(results[2]["matches"], serde_json::json!([]));
    assert_eq!(results[2]["context"], serde_json::json!([]));
}

#[test]
fn reports_unreadable_batch_inputs_and_continues_to_later_files() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    fs::write(path.join("raw.txt"), "missing snapshot header\n").unwrap();
    write_snapshot(&path.join("later.txt"), "", "--disk failed\n--DISK failed");
    let missing = r"missing folder\lost.txt";
    let output = run_verb(
        path,
        "search-ssh-logs",
        &[
            missing,
            "raw.txt",
            "later.txt",
            "--match-case",
            "--",
            "--disk",
        ],
    );
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stderr.is_empty());
    let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(reply["ok"], false);
    assert!(reply["error"].is_string());
    let result = &reply["result"];
    assert_eq!(result["failed_files"], 2);
    assert_eq!(result["match_count"], 1);
    assert_eq!(result["files"][0]["path"], missing);
    assert!(
        result["files"][0]["error"]
            .as_str()
            .unwrap()
            .contains("Opening the SSH log snapshot")
    );
    assert_eq!(result["files"][1]["path"], "raw.txt");
    assert!(
        result["files"][1]["error"]
            .as_str()
            .unwrap()
            .contains("Choose an exported SSH log snapshot")
    );
    assert_eq!(result["files"][2]["path"], "later.txt");
    assert_eq!(
        result["files"][2]["matches"],
        serde_json::json!([
            {"line": 1, "text": "--disk failed"}
        ])
    );
}

#[test]
fn validates_batch_search_options_before_writing_the_report() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let mut too_many = vec!["snapshot.txt"; 33];
    too_many.push("test");
    for (args, error) in [
        (&["test"][..], "Provide SSH log snapshot paths"),
        (&["snapshot.txt", "--regex", "["], "Invalid log search"),
        (
            &["snapshot.txt", "--after-line", "1", "test"],
            "resume from --after-line",
        ),
        (
            &["snapshot.txt", "--context", "21", "test"],
            "--context cannot exceed",
        ),
        (too_many.as_slice(), "Search up to 32 SSH log snapshots"),
    ] {
        let output = run_verb(path, "search-ssh-logs", args);
        assert_eq!(output.status.code(), Some(1));
        assert!(output.stdout.is_empty());
        let reply: Value = serde_json::from_slice(&output.stderr).unwrap();
        assert_eq!(reply["ok"], false);
        assert!(reply["error"].as_str().unwrap().contains(error), "{reply}");
    }
}

#[test]
fn restricts_matches_to_absolute_time_without_losing_original_lines_or_context() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let lower = "[2026-11-01 01:30:00.250-0700] disk failed at the lower bound";
    let upper = "2026-11-01T01:30:00-08:00 disk failed at the upper bound";
    let untimestamped = "2026-11-01 01:30:00 disk failed without an offset";
    let followup = "2026-11-01T08:31:00Z disk failed again";
    let oversized = "x".repeat(70_000);
    write_snapshot(
        &path.join("journal.txt"),
        "500 earlier live lines dropped\n",
        &format!(
            "{upper}\n{untimestamped}\n{lower}\n2026-11-01T08:30:00.249999999Z disk failed too early\n{followup}\n2026-11-01T09:29:59Z ready\n2026-11-01T08:32:00Z disk failed {oversized}\nstack trace"
        ),
    );
    let from = "2026-11-01T01:30:00.250-07:00";
    let before = "2026-11-01T09:30:00Z";
    let search = |options: &[&str]| {
        let mut args = vec![
            "journal.txt",
            "--from",
            from,
            "--before",
            before,
            "--original-timestamps",
        ];
        args.extend_from_slice(options);
        args.push("disk failed");
        report(run_verb(path, "search-ssh-log", &args))["result"].clone()
    };
    let first = search(&["--limit", "1", "--context", "2"]);
    assert_eq!(first["match_count"], 2);
    assert_eq!(first["retained_lines"], 8);
    assert_eq!(first["oversized_lines"], 1);
    assert_eq!(first["next_after_line"], 503);
    assert_eq!(
        first["matches"],
        serde_json::json!([{"line": 503, "text": lower}])
    );
    assert_eq!(first["context"][0]["first_line"], 501);
    assert_eq!(first["context"][0]["lines"][0]["text"], upper);
    assert_eq!(first["context"][0]["lines"][0]["matched"], false);
    assert_eq!(first["context"][0]["lines"][1]["text"], untimestamped);
    assert_eq!(first["context"][0]["lines"][2]["matched"], true);
    let local = |instant| {
        DateTime::parse_from_rfc3339(instant)
            .unwrap()
            .with_timezone(&Local)
            .to_rfc3339()
    };
    assert_eq!(
        first["time_window"],
        serde_json::json!({
            "from": local(from),
            "before": local(before),
            "lines_in_window": 4,
            "untimestamped_lines": 2,
        })
    );

    let next = search(&["--after-line", "503"]);
    assert_eq!(next["match_count"], 1);
    assert_eq!(
        next["matches"],
        serde_json::json!([{"line": 505, "text": followup}])
    );
    assert!(next["next_after_line"].is_null());
    assert_eq!(next["time_window"], first["time_window"]);
}

#[test]
fn batch_search_resolves_local_bounds_and_reports_files_without_timestamps() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let cutoff = Local
        .with_ymd_and_hms(2026, 6, 15, 12, 0, 0)
        .single()
        .unwrap();
    let earlier = (cutoff - chrono::Duration::seconds(1))
        .to_utc()
        .to_rfc3339();
    let boundary = cutoff.to_utc().to_rfc3339();
    let mut sftp = Vec::new();
    Header::write_sftp_preamble(&mut sftp, "tester@peer:2222", "/var/log/app.log").unwrap();
    sftp.extend(format!("{earlier} incident\r\n{boundary} incident").bytes());
    fs::write(path.join("sftp.txt"), sftp).unwrap();
    write_snapshot(
        &path.join("undated.txt"),
        "",
        "incident without a timestamp",
    );

    for (bound, expected_line, from, before) in [
        ("--before", 1, None, Some(cutoff.to_rfc3339())),
        ("--from", 2, Some(cutoff.to_rfc3339()), None),
    ] {
        let reply = report(run_verb(
            path,
            "search-ssh-logs",
            &[
                "sftp.txt",
                "undated.txt",
                bound,
                "2026-06-15 12:00",
                "incident",
            ],
        ));
        assert_eq!(reply["result"]["match_count"], 1);
        let results = &reply["result"]["files"];
        assert_eq!(results[0]["match_count"], 1);
        assert_eq!(results[0]["matches"][0]["line"], expected_line);
        assert_eq!(
            results[0]["time_window"],
            serde_json::json!({
                "from": from,
                "before": before,
                "lines_in_window": 1,
                "untimestamped_lines": 0,
            })
        );
        assert_eq!(results[1]["match_count"], 0);
        assert_eq!(results[1]["time_window"]["lines_in_window"], 0);
        assert_eq!(results[1]["time_window"]["untimestamped_lines"], 1);
    }
}

#[test]
fn rejects_invalid_time_windows_before_opening_snapshots() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    for verb in ["search-ssh-log", "search-ssh-logs"] {
        for (args, message) in [
            (
                &["--from", "yesterday", "incident"][..],
                "Invalid --from timestamp",
            ),
            (
                &["--before", "incident"],
                "--before requires a date and time",
            ),
            (
                &[
                    "--from",
                    "2026-11-01T01:30:00-08:00",
                    "--before",
                    "2026-11-01T09:30:00Z",
                    "incident",
                ],
                "--from must be earlier than --before",
            ),
        ] {
            let mut command = vec!["absent.txt"];
            command.extend_from_slice(args);
            let output = run_verb(path, verb, &command);
            assert_eq!(output.status.code(), Some(1));
            assert!(output.stdout.is_empty());
            let reply: Value = serde_json::from_slice(&output.stderr).unwrap();
            assert_eq!(reply["ok"], false);
            assert!(
                reply["error"].as_str().unwrap().contains(message),
                "{reply}"
            );
        }
    }
}

#[test]
fn timeline_pages_all_sources_by_instant_input_order_and_original_line() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    write_snapshot(
        &path.join("journal.txt"),
        "20 earlier live lines dropped\n",
        concat!(
            "2026-11-01T01:30:00-08:00 ERROR second occurrence\n",
            "[2026-11-01 01:30:00.250-0700] ERROR first journal tie\n",
            "2026-11-01T07:59:00Z ERROR too early\n",
            "ERROR no timestamp\n",
            "2026-11-01T08:30:00.25Z ERROR second journal tie",
        ),
    );
    let mut sftp = Vec::new();
    Header::write_sftp_preamble(&mut sftp, "tester@peer:2222", "/var/log/app.log").unwrap();
    sftp.extend(
        concat!(
            "2026-11-01T08:30:00.25Z ERROR SFTP tie\r\n",
            "2026-11-01T08:29:59.999Z ERROR earliest\r\n",
            "2026-11-01T10:00:00Z ERROR beyond the window\r\n",
            "2026-11-01T09:30:00Z ERROR other second occurrence",
        )
        .bytes(),
    );
    fs::write(path.join("sftp.txt"), sftp).unwrap();
    let search = |after: Option<&str>| {
        let mut args = vec![
            "journal.txt",
            "sftp.txt",
            "--timeline",
            "--limit",
            "2",
            "--original-timestamps",
            "--from",
            "2026-11-01T08:29:00Z",
            "--before",
            "2026-11-01T10:00:00Z",
        ];
        if let Some(after) = after {
            args.extend(["--after-entry", after]);
        }
        args.push("ERROR");
        report(run_verb(path, "search-ssh-logs", &args))["result"].clone()
    };
    let locations = |result: &Value| {
        result["timeline"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| {
                (
                    row["path"].as_str().unwrap().to_owned(),
                    row["line"].as_u64().unwrap(),
                )
            })
            .collect::<Vec<_>>()
    };
    let first = search(None);
    assert_eq!(first["match_count"], 6);
    assert_eq!(first["files"][0]["path"], "journal.txt");
    assert_eq!(first["files"][0]["match_count"], 3);
    assert_eq!(first["files"][0]["time_window"]["untimestamped_lines"], 1);
    assert_eq!(first["files"][1]["match_count"], 3);
    assert_eq!(
        locations(&first),
        [("sftp.txt".into(), 2), ("journal.txt".into(), 22)]
    );
    let expected_local = DateTime::parse_from_rfc3339("2026-11-01T08:29:59.999Z")
        .unwrap()
        .with_timezone(&Local)
        .to_rfc3339();
    assert_eq!(first["timeline"][0]["timestamp"], expected_local);
    assert_eq!(
        first["timeline"][0]["text"],
        "2026-11-01T08:29:59.999Z ERROR earliest"
    );

    let second = search(first["next_after_entry"].as_str());
    assert_eq!(second["match_count"], 4);
    assert_eq!(
        locations(&second),
        [("journal.txt".into(), 25), ("sftp.txt".into(), 1)]
    );
    let third = search(second["next_after_entry"].as_str());
    assert_eq!(third["match_count"], 2);
    assert_eq!(
        locations(&third),
        [("journal.txt".into(), 21), ("sftp.txt".into(), 4)]
    );
    assert!(third["next_after_entry"].is_null());
}

#[test]
fn timeline_discards_candidates_from_a_file_that_fails_during_the_scan() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    write_snapshot(
        &path.join("broken.txt"),
        &format!("{} earlier live lines dropped\n", usize::MAX - 1),
        "2026-11-01T08:00:00Z first ERROR\n2026-11-01T08:01:00Z overflow ERROR",
    );
    write_snapshot(
        &path.join("valid.txt"),
        "",
        "2026-11-01T08:02:00Z valid ERROR\nERROR without a timestamp",
    );
    let output = run_verb(
        path,
        "search-ssh-logs",
        &[
            "broken.txt",
            "valid.txt",
            "--timeline",
            "--context",
            "1",
            "ERROR",
        ],
    );
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stderr.is_empty());
    let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(reply["ok"], false);
    let result = &reply["result"];
    assert_eq!(result["failed_files"], 1);
    assert_eq!(result["match_count"], 1);
    assert!(
        result["files"][0]["error"]
            .as_str()
            .unwrap()
            .contains("line count is out of range")
    );
    assert_eq!(result["timeline"].as_array().unwrap().len(), 1);
    assert_eq!(result["timeline"][0]["path"], "valid.txt");
    assert_eq!(result["timeline"][0]["line"], 1);
    assert_eq!(result["timeline"][0]["file_index"], 1);
    assert_eq!(result["files"][1]["time_window"]["untimestamped_lines"], 1);
    assert_eq!(
        result["files"][1]["context"][0]["lines"][1]["text"],
        "ERROR without a timestamp"
    );
    assert!(result["next_after_entry"].is_null());
}

#[test]
fn timeline_context_merges_only_the_source_ranges_around_hits_on_the_current_page() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    write_snapshot(
        &path.join("journal.txt"),
        "900 earlier live lines dropped\n",
        concat!(
            "2026-11-01T10:30:02Z ERROR journal late\n",
            "message beside the late hit\n",
            "2026-11-01T10:29:00Z window opens after this\n",
            "2026-11-01T10:30:00.25Z ERROR journal early\n",
            "untimestamped exception detail\n",
            "2026-11-01T10:30:00.5Z ERROR journal middle\n",
            "2026-11-01T10:31:00Z exclusive end",
        ),
    );
    let mut sftp = Vec::new();
    Header::write_sftp_preamble(&mut sftp, "user@peer:2222", "/var/log/app.log").unwrap();
    sftp.extend(
        concat!(
            "2026-11-01T10:30:00Z ERROR SFTP earliest\r\n",
            "untimestamped retry detail\r\n",
            "2026-11-01T10:30:00.25Z ERROR SFTP tie\r\n",
            "after both SFTP hits",
        )
        .bytes(),
    );
    fs::write(path.join("sftp.txt"), sftp).unwrap();
    write_snapshot(
        &path.join("last.txt"),
        "",
        "2026-11-01T10:30:04Z ERROR last source",
    );
    let search = |after: Option<&str>| {
        let mut args = vec![
            "journal.txt",
            "sftp.txt",
            "last.txt",
            "--timeline",
            "--context",
            "2",
            "--limit",
            "3",
            "--from",
            "2026-11-01T10:30:00Z",
            "--before",
            "2026-11-01T10:31:00Z",
            "--original-timestamps",
        ];
        if let Some(after) = after {
            args.extend(["--after-entry", after]);
        }
        args.push("ERROR");
        report(run_verb(path, "search-ssh-logs", &args))["result"].clone()
    };
    let lines = |block: &Value| {
        block["lines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| {
                (
                    row["line"].as_u64().unwrap(),
                    row["matched"].as_bool().unwrap(),
                )
            })
            .collect::<Vec<_>>()
    };
    let first = search(None);
    assert_eq!(first["match_count"], 6);
    assert_eq!(first["timeline"][0]["file_index"], 1);
    assert_eq!(first["timeline"][1]["file_index"], 0);
    let journal = &first["files"][0]["context"][0];
    assert_eq!(journal["first_line"], 902);
    assert_eq!(journal["last_line"], 906);
    assert_eq!(
        lines(journal),
        [
            (902, false),
            (903, false),
            (904, true),
            (905, false),
            (906, false)
        ]
    );
    assert_eq!(
        journal["lines"][1]["text"],
        "2026-11-01T10:29:00Z window opens after this"
    );
    assert_eq!(
        journal["lines"][3]["text"],
        "untimestamped exception detail"
    );
    let sftp = first["files"][1]["context"].as_array().unwrap();
    assert_eq!(sftp.len(), 1);
    assert_eq!(
        lines(&sftp[0]),
        [(1, true), (2, false), (3, true), (4, false)]
    );
    assert_eq!(first["files"][2]["context"], serde_json::json!([]));

    let next = search(Some(first["next_after_entry"].as_str().unwrap()));
    assert_eq!(next["match_count"], 3);
    assert_eq!(next["timeline"][0]["line"], 906);
    assert_eq!(next["timeline"][1]["line"], 901);
    let journal = next["files"][0]["context"].as_array().unwrap();
    assert_eq!(journal.len(), 1);
    assert_eq!(
        lines(&journal[0]),
        [
            (901, true),
            (902, false),
            (903, false),
            (904, false),
            (905, false),
            (906, true),
            (907, false)
        ]
    );
    assert_eq!(next["files"][1]["context"], serde_json::json!([]));
    assert_eq!(lines(&next["files"][2]["context"][0]), [(1, true)]);
    assert!(next["next_after_entry"].is_null());
}

#[test]
fn validates_timeline_options_before_opening_files() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    for (args, message) in [
        (
            &["--after-entry", "0.000000000/1:1"][..],
            "--after-entry requires --timeline",
        ),
        (
            &["--timeline", "--after-entry", "invalid"],
            "Invalid --after-entry cursor",
        ),
        (
            &["--timeline", "--after-entry", "0.000000000/2:1"],
            "outside the input list",
        ),
        (
            &["--timeline", "--context", "21"],
            "--context cannot exceed",
        ),
    ] {
        let mut command = vec!["absent.txt"];
        command.extend_from_slice(args);
        command.push("ERROR");
        let output = run_verb(path, "search-ssh-logs", &command);
        assert_eq!(output.status.code(), Some(1));
        assert!(output.stdout.is_empty());
        let reply: Value = serde_json::from_slice(&output.stderr).unwrap();
        assert!(
            reply["error"].as_str().unwrap().contains(message),
            "{reply}"
        );
    }
}

#[test]
fn saves_a_reopenable_partial_timeline_without_replacing_an_existing_report() {
    use w11term::ssh::health::log_snapshot::timeline_report::Report;

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    write_snapshot(
        &path.join("journal.txt"),
        "",
        "2026-11-01T08:30:00Z ERROR service unavailable\nretry scheduled",
    );
    fs::create_dir(path.join("reports")).unwrap();
    let relative = "reports/incident.w11timeline";
    let args = [
        "journal.txt",
        "missing.txt",
        "--timeline",
        "--context",
        "1",
        "--output-file",
        relative,
        "ERROR",
    ];
    let output = run_verb(path, "search-ssh-logs", &args);
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stderr.is_empty());
    let receipt: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(receipt["ok"], false);
    let report_path = Path::new(receipt["result"]["path"].as_str().unwrap());
    assert!(report_path.is_absolute());
    let saved = Report::open(report_path).unwrap();
    assert_eq!(saved.query, "ERROR");
    assert_eq!(saved.match_count, 1);
    assert_eq!(saved.failed_files, 1);
    assert!(saved.files[0].path.is_absolute());
    assert_eq!(saved.files[0].path.file_name().unwrap(), "journal.txt");
    assert!(saved.files[1].error.is_some());
    assert_eq!(saved.timeline[0].line.get(), 1);
    assert_eq!(saved.files[0].context()[0].lines[1].text, "retry scheduled");

    let original = fs::read(report_path).unwrap();
    let mut damaged: Value = serde_json::from_slice(&original).unwrap();
    assert_eq!(damaged["version"], w11term::control::VERSION);
    assert_eq!(damaged["ok"], false);
    let files = &damaged["result"]["files"];
    assert_eq!(files[0]["match_count"], 1);
    assert_eq!(files[0]["retained_lines"], 2);
    assert_eq!(files[0]["time_window"]["untimestamped_lines"], 1);
    assert!(files[1].get("time_window").is_none());
    assert!(files[1].get("context").is_none());

    let output = run_verb(path, "search-ssh-logs", &args);
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert_eq!(fs::read(report_path).unwrap(), original);
    damaged["result"]["timeline"][0]["file_index"] = 100.into();
    let damaged_path = path.join("damaged.w11timeline");
    fs::write(&damaged_path, serde_json::to_vec(&damaged).unwrap()).unwrap();
    assert!(
        Report::open(&damaged_path)
            .err()
            .unwrap()
            .to_string()
            .contains("source index")
    );
}

#[test]
fn whole_word_log_search_retains_boundaries_across_resumed_timeline_pages() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    write_snapshot(
        &path.join("app.txt"),
        "",
        concat!(
            "2026-11-01T08:30:00Z errors\n",
            "2026-11-01T08:31:00Z ERROR: first\n",
            "2026-11-01T08:32:00Z error_count\n",
            "2026-11-01T08:33:00Z 雪error\n",
            "2026-11-01T08:34:00Z (error)\n",
        ),
    );
    let search = |flags: &[&str]| report(run_verb(path, "search-ssh-log", flags));
    assert_eq!(search(&["app.txt", "error"])["result"]["match_count"], 5);
    let matches = search(&["app.txt", "--whole-word", "error"]);
    assert_eq!(matches["result"]["match_count"], 2);
    assert_eq!(matches["result"]["matches"][0]["line"], 2);
    assert_eq!(matches["result"]["matches"][1]["line"], 5);

    report(run_verb(
        path,
        "search-ssh-logs",
        &[
            "app.txt",
            "--whole-word",
            "--regex",
            "--timeline",
            "--limit",
            "1",
            "--output-file",
            "search.w11timeline",
            "err|error",
        ],
    ));
    let resume = || {
        report(run_verb(
            path,
            "resume-ssh-log-timeline",
            &["search.w11timeline"],
        ))
    };
    let next = resume();
    assert_eq!(next["result"]["timeline"][0]["line"], 5);
    assert_eq!(next["result"]["timeline"].as_array().unwrap().len(), 1);
    let md = run_verb(
        path,
        "export-ssh-log-timeline-markdown",
        &["search.w11timeline"],
    );
    assert!(md.status.success());
    assert!(
        String::from_utf8(md.stdout)
            .unwrap()
            .contains("· whole word")
    );

    // Reports produced before this option existed continue to use substring matching.
    let file = path.join("search.w11timeline");
    let mut saved: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    let options = saved["result"]["search"].as_object_mut().unwrap();
    assert_eq!(options.remove("whole_word"), Some(json!(true)));
    fs::write(file, serde_json::to_vec(&saved).unwrap()).unwrap();
    assert_eq!(resume()["result"]["timeline"][0]["line"], 3);
}

#[test]
fn saved_timeline_resume_retains_the_query_and_requires_the_last_entry_cursor() {
    use w11term::ssh::health::log_snapshot::{text::TimestampFormat, timeline_report::Report};

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    write_snapshot(
        &path.join("journal.txt"),
        "",
        concat!(
            "2026-11-01T08:30:00Z ERROR first\n",
            "2026-11-01T08:31:00Z ERROR second\n",
        ),
    );
    let from = "2026-11-01T01:00:00-07:00";
    let before = "2026-11-01T01:45:00-07:00";
    let args = [
        "journal.txt",
        "--timeline",
        "--limit",
        "1",
        "--context",
        "2",
        "--regex",
        "--match-case",
        "--original-timestamps",
        "--from",
        from,
        "--before",
        before,
        "--output-file",
        "incident.w11timeline",
        "^2026.*Z ERROR",
    ];
    let output = run_verb(path, "search-ssh-logs", &args);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report_path = path.join("incident.w11timeline");
    let report = Report::open(&report_path).unwrap();
    let (search, cursor) = report.continuation().unwrap();
    assert!(search.regex && search.match_case);
    assert!(search.timestamps == TimestampFormat::Server);
    assert_eq!(search.context_lines, Some(2));
    assert_eq!(report.entry_offset, 0);
    for (observed, expected) in [(&search.from, from), (&search.before, before)] {
        assert_eq!(
            chrono::DateTime::parse_from_rfc3339(observed.as_deref().unwrap()).unwrap(),
            chrono::DateTime::parse_from_rfc3339(expected).unwrap(),
        );
    }
    assert_eq!(
        Some(cursor.token().as_str()),
        report.next_after_entry.as_deref()
    );

    let mut json: Value = serde_json::from_slice(&fs::read(&report_path).unwrap()).unwrap();
    let actual = cursor.token();
    let (instant, _) = actual.split_once('/').unwrap();
    json["result"]["next_after_entry"] = format!("{instant}/1:2").into();
    fs::write(&report_path, serde_json::to_vec(&json).unwrap()).unwrap();
    let load = Report::open(&report_path).unwrap();
    assert!(load.continuation().is_none());
    assert_eq!(load.timeline.len(), 1);

    json["result"]["next_after_entry"] = actual.into();
    json["result"].as_object_mut().unwrap().remove("search");
    fs::write(&report_path, serde_json::to_vec(&json).unwrap()).unwrap();
    let legacy = Report::open(&report_path).unwrap();
    assert!(legacy.continuation().is_none());
    assert_eq!(legacy.timeline.len(), 1);
}

fn prepare_timeline_for_cli_resume(path: &Path) {
    write_snapshot(
        &path.join("first.txt"),
        "",
        concat!(
            "2026-11-01T08:30:00Z ERROR first\n",
            "2026-11-01T08:30:00Z ERROR second\n",
            "2026-11-01T08:30:01Z error lowercase\n",
            "2026-11-01T08:30:10Z ERROR excluded\n",
        ),
    );
    write_snapshot(
        &path.join("next.txt"),
        "",
        concat!(
            "2026-11-01T08:30:00Z ERROR third\n",
            "2026-11-01T08:30:04Z ERROR fourth\n",
        ),
    );
    report(run_verb(
        path,
        "search-ssh-logs",
        &[
            "first.txt",
            "next.txt",
            "--timeline",
            "--limit",
            "1",
            "--regex",
            "--match-case",
            "--original-timestamps",
            "--from",
            "2026-11-01T01:30:00-07:00",
            "--before",
            "2026-11-01T01:30:10-07:00",
            "--context",
            "1",
            "--output-file",
            "initial.w11timeline",
            "^2026.*Z ERROR",
        ],
    ));
}

#[test]
fn cli_resumes_saved_timeline_pages_across_tied_sources() {
    use w11term::ssh::health::log_snapshot::timeline_report::Report;

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    prepare_timeline_for_cli_resume(path);
    let resume = |args: &[&str]| run_verb(path, "resume-ssh-log-timeline", args);
    let reply = report(resume(&["initial.w11timeline", "--limit", "1"]));
    let result = &reply["result"];
    assert_eq!(result["entry_offset"], 1);
    assert_eq!(result["match_count"], 3);
    assert_eq!(result["timeline"][0]["line"], 2);
    assert_eq!(
        result["timeline"][0]["text"],
        "2026-11-01T08:30:00Z ERROR second"
    );
    assert_eq!(
        result["files"][0]["context"][0]["lines"][2]["text"],
        "2026-11-01T08:30:01Z error lowercase"
    );
    assert!(result["next_after_entry"].is_string());

    let save = [
        "initial.w11timeline",
        "--limit",
        "1",
        "--output-file",
        "second.w11timeline",
    ];
    let receipt = report(resume(&save));
    let saved_path = Path::new(receipt["result"]["path"].as_str().unwrap());
    assert!(saved_path.is_absolute());
    assert_eq!(receipt["result"]["returned_hits"], 1);
    assert_eq!(receipt["result"]["has_more"], true);
    let saved = Report::open(saved_path).unwrap();
    assert_eq!(saved.entry_offset, 1);
    assert!(saved.continuation().is_some());
    let original = fs::read(saved_path).unwrap();
    let duplicate = resume(&save);
    assert_eq!(duplicate.status.code(), Some(1));
    assert!(duplicate.stdout.is_empty());
    assert_eq!(fs::read(saved_path).unwrap(), original);

    let tail = report(resume(&["second.w11timeline"]));
    let tail = &tail["result"];
    assert_eq!(tail["entry_offset"], 2);
    assert_eq!(tail["match_count"], 2);
    assert_eq!(tail["timeline"][0]["file_index"], 1);
    assert_eq!(
        tail["timeline"][0]["text"],
        "2026-11-01T08:30:00Z ERROR third"
    );
    assert_eq!(
        tail["timeline"][1]["text"],
        "2026-11-01T08:30:04Z ERROR fourth"
    );
    assert!(tail["next_after_entry"].is_null());
    let receipt = report(resume(&[
        "second.w11timeline",
        "--output-file",
        "last.w11timeline",
    ]));
    assert_eq!(receipt["result"]["returned_hits"], 2);
    assert_eq!(receipt["result"]["has_more"], false);
    let exhausted = resume(&["last.w11timeline"]);
    assert_eq!(exhausted.status.code(), Some(1));
    assert!(exhausted.stdout.is_empty());
    let diagnostic: Value = serde_json::from_slice(&exhausted.stderr).unwrap();
    assert!(
        diagnostic["error"]
            .as_str()
            .unwrap()
            .contains("no more hits")
    );
}

#[test]
fn cli_checks_saved_timeline_cursors_and_reports_partial_sources() {
    use w11term::ssh::health::log_snapshot::timeline_report::Report;

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    prepare_timeline_for_cli_resume(path);
    let resume = |args: &[&str]| run_verb(path, "resume-ssh-log-timeline", args);

    let mut legacy: Value =
        serde_json::from_slice(&fs::read(path.join("initial.w11timeline")).unwrap()).unwrap();
    legacy["result"].as_object_mut().unwrap().remove("search");
    fs::write(
        path.join("legacy.w11timeline"),
        serde_json::to_vec(&legacy).unwrap(),
    )
    .unwrap();
    for (args, reason) in [
        (&["legacy.w11timeline"][..], "no usable search settings"),
        (
            &["missing.w11timeline", "--limit", "201"][..],
            "--limit cannot exceed 200",
        ),
        (
            &["missing.w11timeline", "--limit", "1", "--limit", "2"][..],
            "only once",
        ),
    ] {
        let output = resume(args);
        assert_eq!(output.status.code(), Some(1));
        assert!(output.stdout.is_empty());
        let diagnostic: Value = serde_json::from_slice(&output.stderr).unwrap();
        assert!(
            diagnostic["error"].as_str().unwrap().contains(reason),
            "{diagnostic}"
        );
    }

    fs::rename(path.join("next.txt"), path.join("moved.txt")).unwrap();
    let partial = resume(&[
        "initial.w11timeline",
        "--output-file",
        "partial.w11timeline",
    ]);
    assert_eq!(partial.status.code(), Some(1));
    assert!(partial.stderr.is_empty());
    let receipt: Value = serde_json::from_slice(&partial.stdout).unwrap();
    assert_eq!(receipt["ok"], false);
    assert_eq!(receipt["result"]["returned_hits"], 1);
    assert_eq!(receipt["result"]["has_more"], false);
    let saved = Report::open(&path.join("partial.w11timeline")).unwrap();
    assert_eq!(saved.failed_files, 1);
    assert!(saved.files[1].error.is_some());
    assert_eq!(saved.timeline[0].line.get(), 2);

    let anchor = path.join("first.txt");
    let replaced = fs::read_to_string(&anchor)
        .unwrap()
        .replace("08:30:00Z ERROR first", "08:30:02Z ERROR first");
    fs::write(anchor, replaced).unwrap();
    let invalid = resume(&[
        "initial.w11timeline",
        "--output-file",
        "unverified.w11timeline",
    ]);
    assert_eq!(invalid.status.code(), Some(1));
    assert!(invalid.stdout.is_empty());
    assert!(!path.join("unverified.w11timeline").exists());
    let diagnostic: Value = serde_json::from_slice(&invalid.stderr).unwrap();
    assert!(
        diagnostic["error"]
            .as_str()
            .unwrap()
            .contains("Verifying the saved timeline position")
    );
}

#[test]
fn cli_relinks_several_moved_snapshots_and_resumes_the_new_report() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    prepare_timeline_for_cli_resume(path);
    fs::create_dir(path.join("moved logs")).unwrap();
    let moved = ["moved logs/first.txt", "moved logs/next.txt"];
    fs::rename(path.join("first.txt"), path.join(moved[0])).unwrap();
    fs::rename(path.join("next.txt"), path.join(moved[1])).unwrap();
    // Windows file selection can supply this extended-length local drive path.
    let canonical_next = fs::canonicalize(path.join(moved[1])).unwrap();
    let initial = path.join("initial.w11timeline");
    let original = fs::read(&initial).unwrap();
    let relink = |destination: &str| {
        run_verb(
            path,
            "relink-ssh-log-timeline",
            &[
                "initial.w11timeline",
                "--source",
                "0",
                moved[0],
                "--source",
                "1",
                canonical_next.to_str().unwrap(),
                "--output-file",
                destination,
            ],
        )
    };
    let receipt = report(relink("relinked.w11timeline"));
    assert_eq!(receipt["result"]["has_more"], true);
    assert_eq!(receipt["result"]["failed_files"], 0);
    assert_eq!(fs::read(&initial).unwrap(), original);
    let destination = Path::new(receipt["result"]["path"].as_str().unwrap());
    assert!(destination.is_absolute());
    let mut expected: Value = serde_json::from_slice(&original).unwrap();
    for (index, moved) in moved.into_iter().enumerate() {
        let source = &receipt["result"]["sources"][index];
        assert_eq!(source["file_index"], index);
        let local = Path::new(source["path"].as_str().unwrap());
        assert!(local.is_absolute());
        assert_eq!(
            fs::canonicalize(local).unwrap(),
            fs::canonicalize(path.join(moved)).unwrap()
        );
        expected["result"]["files"][index]["path"] = source["path"].clone();
    }
    expected["result"]["timeline"][0]["path"] = receipt["result"]["sources"][0]["path"].clone();
    let saved = fs::read(destination).unwrap();
    assert_eq!(serde_json::from_slice::<Value>(&saved).unwrap(), expected);

    let resumed = report(run_verb(
        path,
        "resume-ssh-log-timeline",
        &["relinked.w11timeline"],
    ));
    assert_eq!(resumed["result"]["entry_offset"], 1);
    assert_eq!(
        resumed["result"]["timeline"][0]["text"],
        "2026-11-01T08:30:00Z ERROR second"
    );
    assert_eq!(
        resumed["result"]["timeline"][1]["text"],
        "2026-11-01T08:30:00Z ERROR third"
    );
    assert_eq!(
        resumed["result"]["timeline"][2]["text"],
        "2026-11-01T08:30:04Z ERROR fourth"
    );
    assert!(resumed["result"]["next_after_entry"].is_null());

    for (destination, before) in [
        ("initial.w11timeline", original),
        ("relinked.w11timeline", saved),
    ] {
        let duplicate = relink(destination);
        assert_eq!(duplicate.status.code(), Some(1));
        assert!(duplicate.stdout.is_empty());
        assert_eq!(fs::read(path.join(destination)).unwrap(), before);
    }
}

#[test]
fn cli_relink_rejects_the_entire_batch_if_any_replacement_is_invalid() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    prepare_timeline_for_cli_resume(path);
    write_snapshot(
        &path.join("incomplete.txt"),
        "",
        "2026-11-01T08:30:00Z ERROR third",
    );
    let original = fs::read(path.join("initial.w11timeline")).unwrap();
    let cases = [
        (
            &[
                "--source",
                "0",
                "first.txt",
                "--source",
                "1",
                "incomplete.txt",
            ][..],
            "Verifying replacement for timeline source index 1",
        ),
        (
            &["--source", "0", "missing.txt", "--source", "0", "first.txt"][..],
            "Specify timeline source index 0 only once",
        ),
        (
            &["--source", "2", "missing.txt"][..],
            "Timeline source index 2 is out of range",
        ),
        (&["--source", "1"][..], "--source requires a snapshot path"),
    ];
    for (changes, reason) in cases {
        let mut args = vec![
            "initial.w11timeline",
            "--output-file",
            "relinked.w11timeline",
        ];
        args.extend_from_slice(changes);
        let output = run_verb(path, "relink-ssh-log-timeline", &args);
        assert_eq!(output.status.code(), Some(1));
        assert!(output.stdout.is_empty());
        let diagnostic: Value = serde_json::from_slice(&output.stderr).unwrap();
        assert!(
            diagnostic["error"].as_str().unwrap().contains(reason),
            "{diagnostic}"
        );
        assert!(!path.join("relinked.w11timeline").exists());
        assert_eq!(
            fs::read(path.join("initial.w11timeline")).unwrap(),
            original
        );
    }
}

#[test]
fn portable_timeline_restores_snapshot_bytes_and_resumes_in_a_new_directory() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    prepare_timeline_for_cli_resume(path);
    let initial = fs::read(path.join("initial.w11timeline")).unwrap();
    let expected = ["first.txt", "next.txt"].map(|name| fs::read(path.join(name)).unwrap());

    let pack = || {
        run_verb(
            path,
            "pack-ssh-log-timeline",
            &[
                "initial.w11timeline",
                "--output-file",
                "incident.w11timelinebundle",
            ],
        )
    };
    let packed = report(pack());
    assert_eq!(packed["result"]["source_count"], 2);
    let archive = fs::read(path.join("incident.w11timelinebundle")).unwrap();
    let original_path = path.join("first.txt");
    let original_path = serde_json::to_string(&original_path).unwrap();
    assert!(
        !archive
            .windows(original_path.len())
            .any(|bytes| bytes == original_path.as_bytes())
    );
    assert_eq!(pack().status.code(), Some(1));
    assert_eq!(
        fs::read(path.join("incident.w11timelinebundle")).unwrap(),
        archive
    );

    fs::rename(path.join("first.txt"), path.join("moved-first")).unwrap();
    fs::rename(path.join("next.txt"), path.join("moved-next")).unwrap();
    let unpack = || {
        run_verb(
            path,
            "unpack-ssh-log-timeline",
            &[
                "incident.w11timelinebundle",
                "--output-dir",
                "new incident folder",
            ],
        )
    };
    let restored = report(unpack());
    let result = &restored["result"];
    let directory = Path::new(result["directory"].as_str().unwrap());
    let timeline = Path::new(result["report"].as_str().unwrap());
    assert_eq!(timeline, directory.join("timeline.w11timeline"));
    let mut report_json: Value = serde_json::from_slice(&initial).unwrap();
    for (index, bytes) in expected.into_iter().enumerate() {
        let source = Path::new(result["sources"][index].as_str().unwrap());
        assert_eq!(source.parent(), Some(directory));
        assert_eq!(fs::read(source).unwrap(), bytes);
        report_json["result"]["files"][index]["path"] = result["sources"][index].clone();
    }
    report_json["result"]["timeline"][0]["path"] = result["sources"][0].clone();
    let restored_json = fs::read(timeline).unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&restored_json).unwrap(),
        report_json
    );

    let resumed = report(run_verb(
        path,
        "resume-ssh-log-timeline",
        &[timeline.to_str().unwrap()],
    ));
    assert_eq!(resumed["result"]["entry_offset"], 1);
    assert_eq!(
        resumed["result"]["timeline"][0]["text"],
        "2026-11-01T08:30:00Z ERROR second"
    );
    assert_eq!(
        resumed["result"]["timeline"][1]["text"],
        "2026-11-01T08:30:00Z ERROR third"
    );
    assert_eq!(
        resumed["result"]["timeline"][2]["text"],
        "2026-11-01T08:30:04Z ERROR fourth"
    );
    assert!(resumed["result"]["next_after_entry"].is_null());

    assert_eq!(unpack().status.code(), Some(1));
    assert_eq!(fs::read(timeline).unwrap(), restored_json);
}

#[test]
fn portable_timeline_includes_only_requested_and_verified_bookmark_files() {
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    prepare_timeline_for_cli_resume(root);
    let source = root.join("first.txt");
    let digest = Sha256::digest(fs::read(source).unwrap()).into();
    let mut expected = Vec::new();
    portable::write(
        &mut expected,
        &digest,
        &[(2, "Review second event".into())].into(),
    )
    .unwrap();
    fs::write(root.join("marks.w11bookmarks"), &expected).unwrap();
    let send = |verb, args: &[&str]| run_with_data_dir(root, "sender", verb, args);
    let receive = |verb, args: &[&str]| run_with_data_dir(root, "recipient", verb, args);
    report(send(
        "import-ssh-log-bookmarks",
        &["first.txt", "marks.w11bookmarks"],
    ));

    for (name, destination, include) in [
        ("plain.w11timelinebundle", "plain", false),
        ("marked.w11timelinebundle", "with marks", true),
    ] {
        let mut args = vec!["initial.w11timeline", "--output-file", name];
        if include {
            args.push("--include-bookmarks");
        }
        report(send("pack-ssh-log-timeline", &args));
        let archive = fs::read(root.join(name)).unwrap();
        let manifest: Value =
            serde_json::from_slice(archive.split(|&byte| byte == b'\n').nth(1).unwrap()).unwrap();
        let restored = report(receive(
            "unpack-ssh-log-timeline",
            &[name, "--output-dir", destination],
        ));
        let result = &restored["result"];
        let first = root.join(destination).join("snapshot-01.w11bookmarks");
        assert!(
            !root
                .join(destination)
                .join("snapshot-02.w11bookmarks")
                .exists()
        );
        if include {
            assert_eq!(manifest["version"], 2);
            assert_eq!(fs::read(first).unwrap(), expected);
            assert_eq!(
                result["bookmark_files"],
                json!([{
                    "snapshot": result["sources"][0],
                    "path": root.join(destination).join("snapshot-01.w11bookmarks"),
                    "bookmark_count": 1
                }])
            );
        } else {
            assert_eq!(manifest["version"], 1);
            assert!(manifest.get("bookmarks").is_none());
            assert!(!first.exists());
            assert!(result.get("bookmark_files").is_none());
        }
    }

    let snapshot = "with marks/snapshot-01.txt";
    let sidecar = "with marks/snapshot-01.w11bookmarks";
    let listed = report(receive("list-ssh-log-bookmarks", &[snapshot]));
    assert_eq!(listed["result"]["bookmarks"], json!([]));
    let imported = report(receive("import-ssh-log-bookmarks", &[snapshot, sidecar]));
    assert_eq!(imported["result"]["added"], 1);
    let listed = report(receive("list-ssh-log-bookmarks", &[snapshot]));
    assert_eq!(
        listed["result"]["bookmarks"],
        json!([{"line": 2, "label": "Review second event"}])
    );

    // Recompute the record checksum to exercise content verification after the checksum passes.
    let marked = fs::read(root.join("marked.w11timelinebundle")).unwrap();
    let offset = marked
        .windows(expected.len())
        .position(|bytes| bytes == expected)
        .unwrap();
    let end = offset + expected.len();
    let hash_end = end + digest.len();
    for (pattern, replacement, reason) in [
        (
            digest_hex(&digest),
            "0".repeat(64),
            "different SSH log snapshot",
        ),
        (
            r#""line": 2"#.into(),
            r#""line": 9"#.into(),
            "line 9 is unavailable",
        ),
    ] {
        let mut forged = marked.clone();
        let position = expected
            .windows(pattern.len())
            .position(|bytes| bytes == pattern.as_bytes())
            .unwrap();
        forged[offset + position..offset + position + pattern.len()]
            .copy_from_slice(replacement.as_bytes());
        let checksum = Sha256::digest(&forged[offset..end]);
        forged[end..hash_end].copy_from_slice(&checksum);
        fs::write(root.join("forged.w11timelinebundle"), forged).unwrap();
        let rejected = receive(
            "unpack-ssh-log-timeline",
            &["forged.w11timelinebundle", "--output-dir", "rejected"],
        );
        assert_eq!(rejected.status.code(), Some(1));
        let error = String::from_utf8_lossy(&rejected.stderr);
        assert!(error.contains(reason), "{error}");
        assert!(!root.join("rejected").exists());
    }
}

#[test]
fn portable_timeline_rejects_bad_archives_and_does_not_publish_partial_output() {
    let workspace = tempfile::tempdir().unwrap();
    let path = workspace.path();
    prepare_timeline_for_cli_resume(path);
    report(run_verb(
        path,
        "pack-ssh-log-timeline",
        &[
            "initial.w11timeline",
            "--output-file",
            "valid.w11timelinebundle",
        ],
    ));
    let valid = fs::read(path.join("valid.w11timelinebundle")).unwrap();
    let mut corrupt = valid.clone();
    *corrupt.last_mut().unwrap() ^= 0x01;
    let mut trailing = valid.clone();
    trailing.push(0);
    for (bytes, expected) in [
        (corrupt.as_slice(), "checksum does not match"),
        (&valid[..valid.len() - 1], "length does not match"),
        (trailing.as_slice(), "length does not match"),
    ] {
        fs::write(path.join("invalid.w11timelinebundle"), bytes).unwrap();
        let output = run_verb(
            path,
            "unpack-ssh-log-timeline",
            &["invalid.w11timelinebundle", "--output-dir", "restored"],
        );
        assert_eq!(output.status.code(), Some(1));
        assert!(output.stdout.is_empty());
        let error: Value = serde_json::from_slice(&output.stderr).unwrap();
        assert!(
            error["error"].as_str().unwrap().contains(expected),
            "{error}"
        );
        assert!(!path.join("restored").exists());
        assert!(fs::read_dir(path).unwrap().all(|entry| {
            !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".w11term-log-timeline-")
        }));
    }

    let anchor = path.join("first.txt");
    let changed = fs::read_to_string(&anchor)
        .unwrap()
        .replace("ERROR first", "ERROR changed");
    fs::write(anchor, changed).unwrap();
    let output = run_verb(
        path,
        "pack-ssh-log-timeline",
        &[
            "initial.w11timeline",
            "--output-file",
            "rejected.w11timelinebundle",
        ],
    );
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    let error: Value = serde_json::from_slice(&output.stderr).unwrap();
    assert!(
        error["error"]
            .as_str()
            .unwrap()
            .contains("does not match the saved entry")
    );
    assert!(!path.join("rejected.w11timelinebundle").exists());
}

#[test]
fn compares_first_entry_timing_in_ranged_snapshots_and_archives() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    for (name, from, until, content) in [
        (
            "before.txt",
            "2026-11-01T01:30:00-07:00",
            "2026-11-01T01:31:00-07:00",
            concat!(
                "2026-11-01T08:30:01.250Z request 100 settled\n",
                "2026-11-01T08:30:02Z frequency\n",
                "2026-11-01T08:30:10Z on time\n",
                "2026-11-01T08:30:22Z long move\n",
                "2026-11-01T08:31:00Z outside range\n",
            ),
        ),
        (
            "after.txt",
            "2026-11-01T01:30:00-08:00",
            "2026-11-01T01:31:00-08:00",
            concat!(
                "2026-11-01T01:30:02-0800 long move\n",
                "2026-11-01T01:30:03.750-0800 request 200 settled\n",
                "2026-11-01T01:30:05-0800 frequency\n",
                "2026-11-01T01:30:06-0800 frequency\n",
                "2026-11-01T01:30:10-0800 on time\n",
                "2026-11-01T01:30:12-0800 outside range\n",
            ),
        ),
    ] {
        write_ranged_snapshot(&path.join(name), from, until, content);
    }
    let snapshots = ["before.txt", "after.txt", "--group-regex", "[0-9]+"];
    let all = report(run(path, &snapshots));
    assert_eq!(all["metadata"]["first_entry_timing_changes"], 3);
    assert_eq!(all["metadata"]["counts"]["unchanged"], 4);
    assert_eq!(all["rows"].as_array().unwrap().len(), 1);
    assert_eq!(
        all["rows"][0]["first_entry_timing"],
        serde_json::json!({"before_ms": 2000, "after_ms": 5000, "delta_ms": 3000})
    );
    assert_eq!(all["timing_rows"].as_array().unwrap().len(), 3);

    let view = ["--category", "timing", "--sort", "change", "--swap"];
    let mut direct = snapshots.to_vec();
    direct.extend(view);
    let expected = report(run(path, &direct));
    assert_eq!(
        expected["metadata"]["view"]["order"],
        "largest_timing_shift"
    );
    let rows = expected["rows"].as_array().unwrap();
    assert_eq!(rows[0]["message"], "long move");
    assert_eq!(rows[0]["first_entry_timing"]["delta_ms"], 20000);
    assert_eq!(rows[1]["message"], "frequency");
    assert_eq!(rows[1]["before_last_line"], 4);
    assert_eq!(rows[1]["after_last_line"], 2);
    assert_eq!(rows[2]["message"], "request * settled");
    assert_eq!(rows[2]["category"], "timing");
    assert_eq!(rows[2]["delta"], 0);
    assert_eq!(rows[2]["before_line"], 2);
    assert_eq!(rows[2]["after_line"], 1);
    assert_eq!(
        rows[2]["first_entry_timing"],
        serde_json::json!({"before_ms": 3750, "after_ms": 1250, "delta_ms": -2500})
    );
    let mut pack = snapshots.to_vec();
    pack.extend(["--archive", "--output-file", "timing.w11log"]);
    assert_eq!(report(run(path, &pack))["ok"], true);
    let mut from_archive = vec!["timing.w11log"];
    from_archive.extend(view);
    assert_eq!(report(run(path, &from_archive)), expected);

    write_snapshot(&path.join("recent.txt"), "", "long move\n");
    let mixed = run(path, &["recent.txt", "after.txt", "--category", "timing"]);
    assert_eq!(mixed.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&mixed.stderr).contains("capture windows on both logs"));

    let delay_check = |limit| {
        [
            "--filter",
            r"^request \* settled$",
            "--regex",
            "--max-missing",
            "0",
            "--max-delay-ms",
            limit,
        ]
    };
    let exceeded = check(
        path,
        &[snapshots.as_slice(), &delay_check("2499")].concat(),
        2,
    );
    assert_eq!(exceeded["outcome"], "exceeded");
    assert_eq!(exceeded["matched_changes"], 0);
    assert_eq!(exceeded["checks"][0]["outcome"], "passed");
    assert_eq!(
        exceeded["checks"][1],
        serde_json::json!({
            "metric": "largest_first_entry_delay_ms",
            "maximum": 2499,
            "observed": 2500,
            "outcome": "exceeded",
        })
    );
    assert_eq!(
        exceeded["first_entry_timing"],
        serde_json::json!({
            "ranged_captures": true,
            "comparable_messages": 1,
            "unmeasurable_messages": 0,
            "largest_delay": {
                "message": "request * settled",
                "before_line": 1,
                "after_line": 2,
                "before_ms": 1250,
                "after_ms": 3750,
                "delay_ms": 2500,
            },
        })
    );
    assert_eq!(
        check(
            path,
            &[&["timing.w11log"][..], &delay_check("2499")].concat(),
            2
        ),
        exceeded
    );
    let on_limit = check(
        path,
        &[&["timing.w11log"][..], &delay_check("2500")].concat(),
        0,
    );
    assert_eq!(on_limit["checks"][1]["observed"], 2500);
    let earlier = check(
        path,
        &[&["timing.w11log", "--swap"][..], &delay_check("0")].concat(),
        0,
    );
    assert_eq!(earlier["checks"][1]["observed"], 0);
    assert_eq!(earlier["first_entry_timing"]["comparable_messages"], 1);
    assert!(earlier["first_entry_timing"]["largest_delay"].is_null());
}

#[test]
fn delay_check_requires_measurable_shared_messages() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    for (name, contents) in [
        (
            "before.txt",
            concat!(
                "no first stamp\n",
                "2026-07-01T12:00:01Z ready\n",
                "2026-07-01T12:00:06Z no first stamp\n",
                "2026-07-01T12:01:00Z exclusive boundary\n",
            ),
        ),
        (
            "after.txt",
            concat!(
                "2026-07-01T12:00:01Z ready\n",
                "2026-07-01T12:00:07Z no first stamp\n",
                "2026-07-01T12:00:10Z exclusive boundary\n",
            ),
        ),
    ] {
        write_ranged_snapshot(
            &path.join(name),
            "2026-07-01T12:00:00Z",
            "2026-07-01T12:01:00Z",
            contents,
        );
    }
    let args = ["before.txt", "after.txt", "--max-delay-ms", "0"];
    let report = check(path, &args, 1);
    assert_eq!(report["outcome"], "inconclusive");
    assert_eq!(report["checks"][0]["observed"], 0);
    assert_eq!(report["first_entry_timing"]["comparable_messages"], 1);
    assert_eq!(report["first_entry_timing"]["unmeasurable_messages"], 2);
    let allowed = check(path, &[args.as_slice(), &["--allow-partial"]].concat(), 0);
    assert_eq!(allowed["checks"][0]["observed"], 0);
    assert!(allowed["first_entry_timing"]["largest_delay"].is_null());

    for (filter, unmeasurable) in [("no first stamp", 1), ("absent", 0)] {
        let empty = check(
            path,
            &[args.as_slice(), &["--filter", filter, "--allow-partial"]].concat(),
            1,
        );
        assert_eq!(empty["outcome"], "inconclusive");
        assert!(empty["checks"][0]["observed"].is_null());
        assert_eq!(empty["first_entry_timing"]["comparable_messages"], 0);
        assert_eq!(
            empty["first_entry_timing"]["unmeasurable_messages"],
            unmeasurable
        );
    }
    write_snapshot(&path.join("recent.txt"), "", "ready\n");
    let mixed = check(
        path,
        &[
            "recent.txt",
            "after.txt",
            "--max-delay-ms",
            "0",
            "--allow-partial",
        ],
        1,
    );
    assert_eq!(mixed["first_entry_timing"]["ranged_captures"], false);
    assert!(mixed["checks"][0]["observed"].is_null());
}

#[test]
fn compares_snapshots_and_saved_groups_offline_with_the_same_json() {
    let fixture = tempfile::tempdir().unwrap();
    let path = fixture.path();
    fs::write(
        path.join("old.txt"),
        "w11term SSH log snapshot\nSSH old@example:22\nSystem journal\nRetained live output\nOriginal log timestamps\n2 earlier live lines dropped\n\n\
        2026-11-01T00:05:00Z request 100 failed\nrequest 101 failed\nhealthy\n",
    ).unwrap();
    fs::write(
        path.join("new.txt"),
        "w11term SSH log snapshot\nSSH new@example:2222\nSystem journal\nFrom 2026-11-01T00:05:00Z · Before 2026-11-01T09:30:00Z\nOriginal log timestamps\n\n\
        request 201 failed\nrequest 202 failed\nrequest 203 failed\nrequest 204 failed\nrequest 205 failed\nnew alert\nhealthy\n",
    ).unwrap();

    let original = report(run(path, &["old.txt", "new.txt"]));
    assert_eq!(original["kind"], "w11term-ssh-log-comparison");
    assert_eq!(original["version"], 1);
    assert_eq!(original["metadata"]["view"]["scope"], "all");
    assert_eq!(original["metadata"]["counts"]["new"], 6);
    assert_eq!(original["metadata"]["counts"]["missing"], 2);
    assert_eq!(original["metadata"]["counts"]["unchanged"], 1);
    assert_eq!(original["rows"].as_array().unwrap().len(), 8);

    let rule = "[0-9]+";
    let archived = path.join("pair.w11log");
    archive::write(
        &mut File::create(&archived).unwrap(),
        [
            ("old.txt".into(), File::open(path.join("old.txt")).unwrap()),
            ("new.txt".into(), File::open(path.join("new.txt")).unwrap()),
        ],
        Some(rule),
    )
    .unwrap();
    let view = [
        "--category",
        "all",
        "--sort",
        "change",
        "--filter",
        r"^(request \* failed|new alert)$",
        "--regex",
        "--match-case",
        "--swap",
    ];
    let mut raw_args = vec!["old.txt", "new.txt", "--group-regex", rule];
    raw_args.extend(view);
    let direct = report(run(path, &raw_args));
    let mut saved_args = vec!["pair.w11log"];
    saved_args.extend(view);
    fs::rename(path.join("old.txt"), path.join("moved-old.txt")).unwrap();
    fs::rename(path.join("new.txt"), path.join("moved-new.txt")).unwrap();
    let saved = report(run(path, &saved_args));
    assert_eq!(saved, direct);
    assert_eq!(saved["metadata"]["grouping_regex"], rule);
    assert_eq!(saved["metadata"]["before"]["file_name"], "new.txt");
    assert_eq!(saved["metadata"]["after"]["dropped_lines"], 2);
    let scope = &saved["metadata"]["before"]["scope"];
    for (bound, value) in [
        ("from", "2026-11-01T00:05:00Z"),
        ("before", "2026-11-01T09:30:00Z"),
    ] {
        assert_eq!(
            scope[bound],
            DateTime::parse_from_rfc3339(value)
                .unwrap()
                .with_timezone(&Local)
                .to_rfc3339()
        );
    }
    let rows = saved["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["message"], "request * failed");
    assert_eq!(rows[0]["category"], "frequency");
    assert_eq!(rows[0]["delta"], -3);
    assert_eq!(rows[0]["before_line"], 1);
    assert_eq!(rows[0]["after_line"], 3);
    assert_eq!(rows[0]["before_last_line"], 5);
    assert_eq!(rows[0]["after_last_line"], 4);
    assert_eq!(rows[1]["category"], "missing");
    assert!(rows[1]["after_line"].is_null());
    assert_eq!(rows[1]["before_last_line"], 6);
    assert_eq!(rows[1]["after_last_line"], serde_json::Value::Null);

    let by_last = report(run(path, &["pair.w11log", "--sort", "last"]));
    assert_eq!(by_last["metadata"]["view"]["order"], "last_occurrence");
    assert_eq!(by_last["rows"][0]["message"], "new alert");
    assert_eq!(by_last["rows"][1]["message"], "request * failed");
    let reversed = report(run(
        path,
        &["pair.w11log", "--sort", "last", "--swap", "--filter", "e"],
    ));
    assert_eq!(reversed["rows"][0]["message"], "request * failed");
    assert_eq!(reversed["rows"][1]["message"], "new alert");
    assert_eq!(reversed["rows"][1]["category"], "missing");

    let args = [
        "pair.w11log",
        "--clear-grouping",
        "--output-file",
        "result.json",
    ];
    let receipt = report(run(path, &args));
    assert_eq!(receipt["ok"], true);
    let written = fs::read(path.join("result.json")).unwrap();
    let restored: Value = serde_json::from_slice(&written).unwrap();
    assert_eq!(restored, original);
    let refused = run(path, &args);
    assert!(!refused.status.success());
    assert_eq!(fs::read(path.join("result.json")).unwrap(), written);
}

#[test]
fn rejects_invalid_arguments_and_malformed_inputs_without_creating_a_report() {
    let fixture = tempfile::tempdir().unwrap();
    let path = fixture.path();
    fs::write(path.join("broken.w11log"), b"invalid archive").unwrap();
    for args in [
        vec!["broken.w11log", "--regex"],
        vec!["broken.w11log", "--filter", "--swap"],
        vec!["broken.w11log", "--clear-grouping", "--group-regex", "x"],
        vec!["broken.w11log", "--sort", "unknown"],
        vec!["broken.w11log", "--output-file", "bad.json"],
    ] {
        let output = run(path, &args);
        assert_eq!(output.status.code(), Some(1));
        assert!(output.stdout.is_empty());
        let error: Value = serde_json::from_slice(&output.stderr).unwrap();
        assert_eq!(error["ok"], false);
    }
    assert!(!path.join("bad.json").exists());
}

#[test]
fn packs_original_snapshots_and_repacks_with_stable_names_and_order() {
    let fixture = tempfile::tempdir().unwrap();
    let path = fixture.path();
    let header = "w11term SSH log snapshot\r\nSSH test@example:22\r\nSystem journal\r\nRecent entries\r\nOriginal log timestamps\r\n\r\n";
    let before = [header.as_bytes(), b"request 100 failed\r\nraw \xff\r\n"].concat();
    let after = [
        header.as_bytes(),
        b"request 101 failed\r\nrequest 102 failed\r\nraw \xff\r\n",
    ]
    .concat();
    fs::write(path.join("before log.txt"), &before).unwrap();
    fs::write(path.join("after log.txt"), &after).unwrap();
    let args = [
        "before log.txt",
        "after log.txt",
        "--archive",
        "--output-file",
        "pair.w11log",
        "--group-regex",
        "[0-9]+",
    ];
    let receipt = report(run(path, &args));
    assert_eq!(receipt["ok"], true);
    assert_eq!(
        receipt["result"]["path"],
        path.join("pair.w11log").to_str().unwrap()
    );
    let packed = fs::read(path.join("pair.w11log")).unwrap();
    assert!(!run(path, &args).status.success());
    assert_eq!(fs::read(path.join("pair.w11log")).unwrap(), packed);

    let archived = archive::extract(
        File::open(path.join("pair.w11log")).unwrap(),
        &Default::default(),
    )
    .unwrap();
    assert_eq!(archived.names, ["before log.txt", "after log.txt"]);
    assert_eq!(archived.grouping.as_deref(), Some("[0-9]+"));
    assert_eq!(fs::read(&archived.files[0]).unwrap(), before);
    assert_eq!(fs::read(&archived.files[1]).unwrap(), after);
    let direct = report(run(
        path,
        &["before log.txt", "after log.txt", "--group-regex", "[0-9]+"],
    ));
    fs::rename(path.join("before log.txt"), path.join("moved-before.txt")).unwrap();
    fs::rename(path.join("after log.txt"), path.join("moved-after.txt")).unwrap();
    assert_eq!(report(run(path, &["pair.w11log"])), direct);
    assert_eq!(
        check(path, &["pair.w11log", "--max-increase", "0"], 2)["outcome"],
        "exceeded"
    );

    report(run(
        path,
        &[
            "pair.w11log",
            "--archive",
            "--swap",
            "--output-file",
            "reversed.w11log",
        ],
    ));
    let reversed = report(run(path, &["reversed.w11log"]));
    assert_eq!(reversed, report(run(path, &["pair.w11log", "--swap"])));
    assert_eq!(reversed["metadata"]["before"]["file_name"], "after log.txt");
    assert_eq!(reversed["metadata"]["grouping_regex"], "[0-9]+");

    report(run(
        path,
        &[
            "reversed.w11log",
            "--archive",
            "--clear-grouping",
            "--output-file",
            "exact.w11log",
        ],
    ));
    assert_eq!(
        report(run(path, &["exact.w11log"])),
        report(run(path, &["pair.w11log", "--swap", "--clear-grouping"]))
    );
}

#[test]
fn unpacks_both_original_files_and_reports_their_labels_and_grouping() {
    let fixture = tempfile::tempdir().unwrap();
    let path = fixture.path();
    let header = "w11term SSH log snapshot\r\nSSH test@example:22\r\nSystem journal\r\nRecent entries\r\nOriginal log timestamps\r\n\r\n";
    let before = [header.as_bytes(), b"request 100 failed\r\nraw \xff\r\n"].concat();
    let after = [header.as_bytes(), b"request 201 failed\r\nnew alert"].concat();
    for (dir, bytes) in [("old", &before), ("new", &after)] {
        fs::create_dir(path.join(dir)).unwrap();
        fs::write(path.join(dir).join("worker.txt"), bytes).unwrap();
    }
    report(run(
        path,
        &[
            "old/worker.txt",
            "new/worker.txt",
            "--archive",
            "--swap",
            "--group-regex",
            "[0-9]+",
            "--output-file",
            "pair.w11log",
        ],
    ));

    let args = ["pair.w11log", "--output-dir", "extracted pair"];
    let receipt = report(run_verb(path, "unpack-ssh-logs", &args));
    let directory = path.join("extracted pair");
    let before_file = directory.join("before.txt");
    let after_file = directory.join("after.txt");
    assert_eq!(receipt["ok"], true);
    assert_eq!(
        receipt["result"],
        serde_json::json!({
            "path": directory,
            "before": {"name": "worker.txt", "path": before_file},
            "after": {"name": "worker.txt", "path": after_file},
            "grouping_regex": "[0-9]+",
        })
    );
    assert_eq!(fs::read(&before_file).unwrap(), after);
    assert_eq!(fs::read(&after_file).unwrap(), before);
    assert_eq!(fs::read_dir(&directory).unwrap().count(), 2);
    let original = report(run(path, &["pair.w11log"]));
    let recovered = report(run(
        path,
        &[
            "extracted pair/before.txt",
            "extracted pair/after.txt",
            "--group-regex",
            "[0-9]+",
        ],
    ));
    assert_eq!(recovered["rows"], original["rows"]);
    assert_eq!(
        recovered["metadata"]["counts"],
        original["metadata"]["counts"]
    );

    fs::write(&before_file, b"operator edits").unwrap();
    let refused = run_verb(path, "unpack-ssh-logs", &args);
    assert_eq!(refused.status.code(), Some(1));
    assert_eq!(fs::read(&before_file).unwrap(), b"operator edits");
    assert_eq!(fs::read(&after_file).unwrap(), before);
}

#[test]
fn unpack_validates_both_snapshots_before_publishing_and_cleans_failed_staging() {
    let fixture = tempfile::tempdir().unwrap();
    let path = fixture.path();
    write_snapshot(&path.join("valid.txt"), "", "healthy\n");
    fs::write(path.join("bad.txt"), "not a snapshot").unwrap();
    let bundle = path.join("bad.w11log");
    archive::write(
        &mut File::create(&bundle).unwrap(),
        [
            (
                "valid.txt".into(),
                File::open(path.join("valid.txt")).unwrap(),
            ),
            ("bad.txt".into(), File::open(path.join("bad.txt")).unwrap()),
        ],
        None,
    )
    .unwrap();
    let bytes = fs::read(&bundle).unwrap();
    fs::write(path.join("truncated.w11log"), &bytes[..bytes.len() - 1]).unwrap();
    for (args, message) in [
        (
            vec!["bad.w11log", "--output-dir", "failed"],
            "Validating the After log",
        ),
        (
            vec!["truncated.w11log", "--output-dir", "failed"],
            "length does not match",
        ),
        (
            vec!["bad.w11log", "--output-dir", "absent/failed"],
            "parent directory does not exist",
        ),
        (
            vec!["bad.w11log", "--output-dir", "valid.txt"],
            "destination already exists",
        ),
        (
            vec!["bad.w11log", "--output-dir", "failed", "--swap"],
            "NEW_DIRECTORY",
        ),
    ] {
        let failed = run_verb(path, "unpack-ssh-logs", &args);
        assert_eq!(failed.status.code(), Some(1));
        assert!(failed.stdout.is_empty());
        let error: Value = serde_json::from_slice(&failed.stderr).unwrap();
        assert_eq!(error["ok"], false);
        assert!(
            error["error"].as_str().unwrap().contains(message),
            "{error}"
        );
    }
    assert_eq!(fs::read_dir(path).unwrap().count(), 4);
    assert!(!path.join("failed").exists());
}

#[test]
fn rejects_archive_row_options_and_invalid_snapshots_before_publishing() {
    let fixture = tempfile::tempdir().unwrap();
    let path = fixture.path();
    write_snapshot(&path.join("valid.txt"), "", "healthy\n");
    fs::write(path.join("invalid.txt"), "not a snapshot").unwrap();
    for args in [
        vec!["valid.txt", "valid.txt", "--archive"],
        vec![
            "valid.txt",
            "valid.txt",
            "--archive",
            "--output-file",
            "bad.w11log",
            "--group-regex",
            "[",
        ],
        vec![
            "valid.txt",
            "valid.txt",
            "--archive",
            "--output-file",
            "bad.w11log",
            "--sort",
            "message",
        ],
        vec![
            "valid.txt",
            "valid.txt",
            "--archive",
            "--output-file",
            "bad.w11log",
            "--category",
            "all",
        ],
        vec![
            "valid.txt",
            "valid.txt",
            "--archive",
            "--output-file",
            "bad.w11log",
            "--filter",
            "healthy",
        ],
        vec![
            "valid.txt",
            "invalid.txt",
            "--archive",
            "--output-file",
            "bad.w11log",
        ],
        vec!["invalid.txt", "--archive", "--output-file", "bad.w11log"],
    ] {
        let error = run(path, &args);
        assert_eq!(error.status.code(), Some(1));
        assert!(error.stdout.is_empty());
        assert_eq!(
            serde_json::from_slice::<Value>(&error.stderr).unwrap()["ok"],
            false
        );
        assert!(!path.join("bad.w11log").exists());
    }
    assert_eq!(fs::read_dir(path).unwrap().count(), 2);
}

#[test]
fn checks_message_order_independently_of_counts_and_reports_lines_without_text() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    write_snapshot(
        &root.join("a"),
        "",
        "2026-07-01T00:00:01Z start\nprivate marker\nready\n",
    );
    write_snapshot(
        &root.join("b"),
        "",
        "2026-08-01T00:00:01Z start\nready\nprivate marker\n",
    );
    let counts = check(root, &["a", "b", "--max-new", "0"], 0);
    assert!(counts.get("message_order").is_none());
    let order = check(
        root,
        &["a", "b", "--max-new", "0", "--require-same-order"],
        2,
    );
    assert_eq!(order["outcome"], "exceeded");
    assert_eq!(order["matched_changes"], 0);
    assert_eq!(order["checks"][0]["outcome"], "passed");
    assert_eq!(
        order["checks"][1],
        json!({
            "metric":"order_mismatch", "observed":1, "maximum":0, "outcome":"exceeded",
        })
    );
    assert_eq!(
        order["message_order"],
        json!({
            "status":"different","matched_pairs":1,"before_line":2,"after_line":2,
        })
    );
    assert!(!order.to_string().contains("private marker"));
    let same = check(
        root,
        &[
            "a",
            "b",
            "--filter",
            "^(START|READY)$",
            "--regex",
            "--require-same-order",
        ],
        0,
    );
    assert_eq!(
        same["message_order"],
        json!({"status":"equal","matched_pairs":2})
    );
    assert_eq!(same["checks"][0]["observed"], 0);
    let empty = check(
        root,
        &[
            "a",
            "b",
            "--filter",
            "absent",
            "--require-same-order",
            "--allow-partial",
        ],
        1,
    );
    assert_eq!(empty["message_order"]["status"], "no_matches");
    assert_eq!(empty["checks"][0]["outcome"], "inconclusive");
    assert!(empty["checks"][0]["observed"].is_null());
}

#[test]
fn order_checks_preserve_archive_grouping_and_coverage_guards() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    write_snapshot(
        &root.join("a"),
        "10 earlier live lines dropped\n",
        "request 1\nrequest 2",
    );
    write_snapshot(&root.join("b"), "", "request 4\nrequest 5\nrequest 6\n");
    report(run(
        root,
        &[
            "a",
            "b",
            "--group-regex",
            "[0-9]+",
            "--archive",
            "--output-file",
            "pair.w11log",
        ],
    ));
    let args = ["pair.w11log", "--require-same-order", "--swap"];
    let partial = check(root, &args, 1);
    assert_eq!(partial["outcome"], "inconclusive");
    assert_eq!(partial["incomplete_sources"], json!(["after"]));
    assert_eq!(
        partial["message_order"],
        json!({
            "status":"different","matched_pairs":2,"before_line":3,"after_line":null,
        })
    );
    let receipt = check(
        root,
        &[
            &args[..],
            &["--allow-partial", "--output-file", "gate.json"],
        ]
        .concat(),
        2,
    );
    assert_eq!(receipt["ok"], true);
    let report: Value = serde_json::from_slice(&fs::read(root.join("gate.json")).unwrap()).unwrap();
    assert_eq!(report["outcome"], "exceeded");
    assert_eq!(report["message_order"], partial["message_order"]);
    let ungrouped = check(
        root,
        &[&args[..], &["--clear-grouping", "--allow-partial"]].concat(),
        2,
    );
    assert_eq!(ungrouped["message_order"]["after_line"], 11);
    write_snapshot(
        &root.join("a"),
        "",
        &format!("request 4\n{}\nrequest 5\nrequest 6\n", "x".repeat(65537)),
    );
    let oversize = check(
        root,
        &["a", "b", "--require-same-order", "--allow-partial"],
        1,
    );
    assert_eq!(oversize["message_order"]["status"], "oversized_lines");
    assert_eq!(oversize["outcome"], "inconclusive");
}

#[test]
fn checks_repeated_step_delays_without_recording_matched_log_text() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let before = "2026-06-01T08:00:00Z start\n2026-06-01T08:00:01Z private-marker 1\n2026-06-01T08:00:02Z private-marker 2\n";
    let after = "2025-04-09T04:00:00Z start\n2025-04-09T04:00:01Z private-marker 3\n2025-04-09T04:00:02.950Z private-marker 4\n";
    write_snapshot(&root.join("a"), "", before);
    write_snapshot(&root.join("b"), "", after);
    report(run(
        root,
        &[
            "a",
            "b",
            "--archive",
            "--group-regex",
            "[0-9]+",
            "--output-file",
            "pair.w11log",
        ],
    ));
    let checked = check(
        root,
        &[
            "pair.w11log",
            "--require-same-order",
            "--max-step-delay-ms",
            "949",
        ],
        2,
    );
    assert_eq!(checked["message_order"]["status"], "equal");
    assert_eq!(checked["matched_changes"], 0);
    assert_eq!(checked["checks"][0]["outcome"], "passed");
    assert_eq!(
        checked["checks"][1],
        json!({
            "metric":"largest_step_delay_ms", "maximum":949, "observed":950, "outcome":"exceeded"
        })
    );
    assert_eq!(checked["step_timing"]["comparable_steps"], 2);
    assert_eq!(
        checked["step_timing"]["largest_delay"],
        json!({
            "step":2,"delay_ms":950,
            "before":{"from_line":2,"to_line":3,"elapsed_ms":1000},
            "after":{"from_line":2,"to_line":3,"elapsed_ms":1950}
        })
    );
    assert!(!checked.to_string().contains("private-marker"));
    let equal = check(root, &["pair.w11log", "--max-step-delay-ms", "950"], 0);
    assert_eq!(equal["checks"].as_array().unwrap().len(), 1);
    assert_eq!(equal["checks"][0]["observed"], 950);
    let swapped = check(
        root,
        &["pair.w11log", "--max-step-delay-ms", "0", "--swap"],
        0,
    );
    assert_eq!(swapped["checks"][0]["observed"], 0);
    assert!(swapped["step_timing"]["largest_delay"].is_null());
    let filtered = check(
        root,
        &[
            "pair.w11log",
            "--max-step-delay-ms",
            "0",
            "--filter",
            "marker",
        ],
        2,
    );
    assert_eq!(filtered["step_timing"]["largest_delay"]["step"], 1);
    assert_eq!(
        filtered["step_timing"]["largest_delay"]["before"]["from_line"],
        2
    );
    let order_only = check(root, &["pair.w11log", "--require-same-order"], 0);
    assert!(order_only.get("step_timing").is_none());
}

#[test]
fn step_budget_requires_explicit_partial_coverage_and_at_least_one_measured_interval() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let base = "2026-06-01T08:00:00Z start\n2026-06-01T08:00:01Z ready\n";
    let slow = "2026-06-01T09:00:00Z start\n2026-06-01T09:00:03Z ready\n";
    let required = ["a", "b", "--max-step-delay-ms", "0"];
    let partial = [&required[..], &["--allow-partial"]].concat();
    write_snapshot(&root.join("a"), "", base);
    write_snapshot(&root.join("b"), "", &format!("{slow}extra\n"));
    let mismatch = check(root, &required, 1);
    assert_eq!(mismatch["message_order"]["status"], "different");
    assert_eq!(mismatch["checks"][0]["observed"], 2000);
    assert_eq!(mismatch["outcome"], "inconclusive");
    check(root, &partial, 2);
    let missing = "no stamp\n2026-06-01T12:00:00Z next\n2026-06-01T11:00:00Z reversed\n";
    write_snapshot(&root.join("a"), "", &format!("{base}{missing}"));
    write_snapshot(&root.join("b"), "", &format!("{slow}{missing}"));
    let incomplete = check(root, &required, 1);
    assert_eq!(incomplete["step_timing"]["missing_timestamps"], 2);
    assert_eq!(incomplete["step_timing"]["reversed_timestamps"], 1);
    assert_eq!(incomplete["step_timing"]["comparable_steps"], 1);
    check(root, &partial, 2);
    for text in ["start", "absent", "no stamp"] {
        let result = check(root, &[partial.as_slice(), &["--filter", text]].concat(), 1);
        assert!(result["checks"][0]["observed"].is_null());
    }
    write_snapshot(&root.join("a"), "5 earlier live lines dropped\n", base);
    write_snapshot(&root.join("b"), "", slow);
    check(root, &required, 1);
    let retained = check(root, &partial, 2);
    assert_eq!(
        retained["step_timing"]["largest_delay"]["before"]["from_line"],
        6
    );
    write_snapshot(
        &root.join("a"),
        "",
        &format!("{base}{}\n", "z".repeat(65537)),
    );
    let skipped = check(root, &partial, 1);
    assert_eq!(skipped["message_order"]["status"], "oversized_lines");
    assert!(skipped["checks"][0]["observed"].is_null());
}

#[test]
fn checks_inclusive_budgets_for_new_messages_and_count_increases() {
    let fixture = tempfile::tempdir().unwrap();
    let path = fixture.path();
    write_snapshot(
        &path.join("before.txt"),
        "",
        "request 100 failed\nrequest 101 failed\nhealthy\n",
    );
    write_snapshot(
        &path.join("after.txt"),
        "",
        "healthy\nrequest 200 failed\nrequest 201 failed\nrequest 202 failed\nrequest 203 failed\nrequest 204 failed\nnew alert\nignored\n",
    );
    let base = [
        "before.txt",
        "after.txt",
        "--group-regex",
        "[0-9]+",
        "--filter",
        r"^(request \* failed|new alert)$",
        "--regex",
    ];
    let args = |new, increase| {
        [
            base.as_slice(),
            &["--max-new", new, "--max-increase", increase],
        ]
        .concat()
    };
    let pass = check(path, &args("1", "3"), 0);
    assert_eq!(pass["kind"], "w11term-ssh-log-check");
    assert_eq!(pass["version"], 1);
    assert_eq!(pass["outcome"], "passed");
    assert_eq!(pass["matched_changes"], 2);
    assert_eq!(pass["checks"][0]["observed"], 1);
    assert_eq!(pass["checks"][1]["observed"], 3);
    assert_eq!(pass["largest_increase"]["message"], "request * failed");
    assert_eq!(pass["largest_increase"]["before_line"], 1);
    assert_eq!(pass["largest_increase"]["after_line"], 2);
    assert_eq!(pass["largest_increase"]["before_last_line"], 2);
    assert_eq!(pass["largest_increase"]["after_last_line"], 6);
    assert!(pass.get("largest_decrease").is_none());

    let fail = check(path, &args("0", "2"), 2);
    assert_eq!(fail["outcome"], "exceeded");
    assert_eq!(fail["checks"][0]["outcome"], "exceeded");
    assert_eq!(fail["checks"][1]["outcome"], "exceeded");

    let reversed = check(path, &[args("0", "0"), vec!["--swap"]].concat(), 0);
    assert_eq!(reversed["checks"][0]["observed"], 0);
    assert_eq!(reversed["checks"][1]["observed"], 0);
    assert!(reversed["largest_increase"].is_null());

    let no_matches = check(
        path,
        &[
            "before.txt",
            "after.txt",
            "--filter",
            "absent",
            "--max-new",
            "0",
        ],
        0,
    );
    assert_eq!(no_matches["matched_changes"], 0);
}

#[test]
fn checks_missing_messages_and_decreases_in_grouped_saved_logs() {
    let fixture = tempfile::tempdir().unwrap();
    let path = fixture.path();
    write_snapshot(
        &path.join("before.txt"),
        "",
        "unchanged\naudit 100 started\naudit 101 started\naudit 102 started\nheartbeat\nheartbeat\nheartbeat\nheartbeat\ncleanup completed\n",
    );
    write_snapshot(
        &path.join("after.txt"),
        "",
        "unchanged\nheartbeat\nrecovered\n",
    );
    report(run(
        path,
        &[
            "before.txt",
            "after.txt",
            "--archive",
            "--output-file",
            "deploy.w11log",
            "--group-regex",
            "[0-9]+",
        ],
    ));
    let limits = |missing, decrease| {
        [
            "deploy.w11log",
            "--filter",
            "^(audit|heartbeat|cleanup)",
            "--regex",
            "--max-missing",
            missing,
            "--max-decrease",
            decrease,
        ]
    };
    let pass = check(path, &limits("2", "3"), 0);
    assert_eq!(pass["matched_changes"], 3);
    assert_eq!(
        pass["checks"],
        serde_json::json!([
            {"metric": "missing_messages", "maximum": 2, "observed": 2, "outcome": "passed"},
            {"metric": "largest_count_decrease", "maximum": 3, "observed": 3, "outcome": "passed"},
        ])
    );
    assert_eq!(
        pass["largest_decrease"],
        serde_json::json!({
            "message": "audit * started", "before_count": 3, "after_count": 0,
            "before_line": 2, "after_line": null, "decrease": 3,
            "before_last_line": 4, "after_last_line": null,
        })
    );
    let fail = check(path, &limits("1", "2"), 2);
    assert_eq!(fail["checks"][0]["outcome"], "exceeded");
    assert_eq!(fail["checks"][1]["outcome"], "exceeded");

    let decreased = check(
        path,
        &[
            "deploy.w11log",
            "--max-decrease",
            "2",
            "--filter",
            "heartbeat",
        ],
        2,
    );
    assert_eq!(decreased["checks"][0]["observed"], 3);
    assert_eq!(decreased["largest_decrease"]["before_line"], 5);
    assert_eq!(decreased["largest_decrease"]["after_line"], 2);
    let reversed = check(
        path,
        &[
            "deploy.w11log",
            "--swap",
            "--max-missing",
            "0",
            "--max-decrease",
            "0",
            "--filter",
            "^(audit|heartbeat|cleanup)",
            "--regex",
        ],
        0,
    );
    assert_eq!(reversed["checks"][0]["observed"], 0);
    assert_eq!(reversed["checks"][1]["observed"], 0);
    assert!(reversed.get("largest_decrease").is_none());
    assert_eq!(reversed["largest_increase"]["increase"], 3);
}

#[test]
fn makes_disappearance_checks_inconclusive_with_incomplete_logs() {
    let fixture = tempfile::tempdir().unwrap();
    let path = fixture.path();
    write_snapshot(&path.join("before.txt"), "", "started\nstarted\n");
    write_snapshot(
        &path.join("after.txt"),
        "1 earlier live lines dropped\n",
        "finished\n",
    );
    let args = [
        "before.txt",
        "after.txt",
        "--max-missing",
        "0",
        "--max-decrease",
        "1",
    ];
    let incomplete = check(path, &args, 1);
    assert_eq!(incomplete["outcome"], "inconclusive");
    assert_eq!(
        incomplete["incomplete_sources"],
        serde_json::json!(["after"])
    );
    assert_eq!(incomplete["checks"][0]["outcome"], "inconclusive");
    assert_eq!(incomplete["checks"][1]["outcome"], "inconclusive");
    assert_eq!(incomplete["largest_decrease"]["decrease"], 2);
    let captured = check(path, &[args.as_slice(), &["--allow-partial"]].concat(), 2);
    assert_eq!(captured["checks"][0]["outcome"], "exceeded");
    assert_eq!(captured["checks"][1]["outcome"], "exceeded");
}

#[test]
fn reports_incomplete_bundle_coverage_and_supports_checking_captured_rows() {
    let fixture = tempfile::tempdir().unwrap();
    let path = fixture.path();
    write_snapshot(
        &path.join("before.txt"),
        "2 earlier live lines dropped\nSome live lines were shortened\n",
        "healthy\n",
    );
    write_snapshot(
        &path.join("after.txt"),
        "",
        &format!("healthy\nnew alert\n{}\n", "x".repeat(65_537)),
    );
    archive::write(
        &mut File::create(path.join("pair.w11log")).unwrap(),
        [
            (
                "before.txt".into(),
                File::open(path.join("before.txt")).unwrap(),
            ),
            (
                "after.txt".into(),
                File::open(path.join("after.txt")).unwrap(),
            ),
        ],
        None,
    )
    .unwrap();
    let args = [
        "pair.w11log",
        "--max-new",
        "0",
        "--max-increase",
        "0",
        "--output-file",
        "check.json",
    ];
    assert_eq!(check(path, &args, 1)["ok"], true);
    let written = fs::read(path.join("check.json")).unwrap();
    let report: Value = serde_json::from_slice(&written).unwrap();
    assert_eq!(report["outcome"], "inconclusive");
    assert_eq!(report["before"]["dropped_lines"], 2);
    assert_eq!(report["before"]["some_lines_shortened"], true);
    assert_eq!(report["after"]["oversized_lines_skipped"], 1);
    assert_eq!(
        report["incomplete_sources"],
        serde_json::json!(["before", "after"])
    );
    assert_eq!(report["checks"][0]["observed"], 1);
    assert_eq!(report["checks"][0]["outcome"], "inconclusive");
    let args = [
        "pair.w11log",
        "--max-new",
        "0",
        "--allow-partial",
        "--output-file",
        "captured.json",
    ];
    assert_eq!(check(path, &args, 2)["ok"], true);
    let captured: Value =
        serde_json::from_slice(&fs::read(path.join("captured.json")).unwrap()).unwrap();
    assert_eq!(captured["allow_partial"], true);
    assert_eq!(captured["outcome"], "exceeded");
    assert_eq!(captured["largest_increase"]["after_line"], 2);
    assert!(captured["largest_increase"]["before_line"].is_null());
}

#[test]
fn rejects_invalid_checks_without_opening_inputs_or_creating_reports() {
    let fixture = tempfile::tempdir().unwrap();
    let path = fixture.path();
    for args in [
        vec!["missing.w11log"],
        vec!["missing.w11log", "--max-new", "-1"],
        vec!["missing.w11log", "--max-delay-ms", "-1"],
        vec!["missing.w11log", "--max-delay-ms", "1.5"],
        vec!["missing.w11log", "--max-step-delay-ms", "-1"],
        vec!["missing.w11log", "--max-step-delay-ms", "1.5"],
        vec![
            "missing.w11log",
            "--max-step-delay-ms",
            "100",
            "--max-step-delay-ms",
            "200",
        ],
        vec![
            "missing.w11log",
            "--max-delay-ms",
            "0",
            "--max-delay-ms",
            "1",
        ],
        vec![
            "missing.w11log",
            "--max-increase",
            "1",
            "--max-increase",
            "2",
        ],
        vec!["missing.w11log", "--max-new", "0", "--category", "new"],
    ] {
        let output = run_verb(path, "check-ssh-logs", &args);
        assert_eq!(output.status.code(), Some(1));
        assert!(output.stdout.is_empty());
        let error: Value = serde_json::from_slice(&output.stderr).unwrap();
        assert_eq!(error["ok"], false);
        assert!(
            !error["error"]
                .as_str()
                .unwrap()
                .contains("Opening the SSH log")
        );
    }
}
