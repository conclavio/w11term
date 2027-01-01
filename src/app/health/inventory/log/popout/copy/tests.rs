use super::*;
use std::io::Write as _;

fn sources(text: &str) -> [Source; 2] {
    let mut file = tempfile::tempfile().unwrap();
    file.write_all(text.as_bytes()).unwrap();
    let (_tx, mut rx) = tokio::sync::oneshot::channel();
    [
        Snapshot::new(text),
        Snapshot::from_file(file, &mut rx).unwrap(),
    ]
    .map(|snapshot| Source {
        title: "Journal".into(),
        snapshot,
        timestamps: TimestampFormat::Server,
    })
}

#[test]
fn full_entry_extends_beyond_preview_and_index_limits_and_uses_the_selected_clock() {
    let stamp = "2026-01-01T00:05:00.123Z";
    let line = format!("{stamp} {} durable end", "界".repeat(26_000));
    let log = format!("before\r\n{line}\r\nafter");
    for mut source in sources(&log) {
        let cancel = TransferCancel::default();
        assert_eq!(source.entry(1, &cancel).unwrap(), line);
        source.timestamps = TimestampFormat::Windows;
        assert_eq!(
            source.entry(1, &cancel).unwrap(),
            TimestampFormat::Windows.for_line(&line)
        );
        assert!(source.entry(3, &cancel).is_err());
        cancel.cancel();
        assert!(source.entry(1, &cancel).is_err());
    }
}

#[test]
fn full_entry_never_copies_an_over_limit_prefix_or_unescaped_controls() {
    let text = format!(
        "hello\u{1b}[31m\n{}x\nlast",
        "a".repeat(clipboard::MAX_TEXT)
    );
    for source in sources(&text) {
        let cancel = TransferCancel::default();
        assert!(!source.entry(0, &cancel).unwrap().contains('\u{1b}'));
        assert!(
            source
                .entry(1, &cancel)
                .unwrap_err()
                .to_string()
                .contains("1 MiB")
        );
        assert_eq!(source.entry(2, &cancel).unwrap(), "last");
    }
}

#[test]
fn copies_complete_matching_entries_across_pages_without_context_or_preview_clipping() {
    let long = format!("2026-11-01T01:00:00.750-08:00 hit {}", "雪".repeat(6000));
    let text = format!("{}{}", "skipped\nhit without time\n".repeat(PAGE + 1), long);
    let expected = format!("{}{}", "hit without time\r\n".repeat(PAGE + 1), long);
    for mut source in sources(&text) {
        source.snapshot.first = 400;
        let cancel = TransferCancel::default();
        let hits = Filtered::search(
            &source.snapshot.lines,
            &Query {
                text: "hit".into(),
                ..Default::default()
            },
            source.timestamps,
            &cancel,
        )
        .unwrap();
        assert_eq!(
            hits.matching_text(&source.snapshot, None, &cancel).unwrap(),
            expected
        );
        let reference = timing::Reference {
            line: 400,
            at: timing::stamp("2026-11-01T01:59:59.500-07:00").unwrap(),
        };
        let timed = hits
            .matching_text(&source.snapshot, Some(reference), &cancel)
            .unwrap();
        assert!(timed.starts_with(
            "Time from line 401 (2026-11-01T01:59:59.500-07:00)\r\n402\t—\thit without time\r\n"
        ));
        assert!(timed.ends_with(&format!("\r\n{}\t+1.25 s\t{long}", 403 + 2 * PAGE)));
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("timed.txt");
        hits.save_matches(&source.snapshot, Some(reference), &cancel, &path, false)
            .unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), timed.as_bytes());
        assert!(
            hits.save_matches(&source.snapshot, None, &cancel, &path, false)
                .is_err()
        );
        cancel.cancel();
        assert!(hits.matching_text(&source.snapshot, None, &cancel).is_err());
        assert!(
            hits.save_matches(&source.snapshot, None, &cancel, &path, true)
                .is_err()
        );
        assert_eq!(std::fs::read(&path).unwrap(), timed.as_bytes());
        assert_eq!(dir.path().read_dir().unwrap().count(), 1);
    }
}

#[test]
fn copying_matches_refuses_an_over_limit_set_instead_of_returning_a_partial_result() {
    let line = format!("hit {}", "a".repeat(32 * 1024));
    for source in sources(&format!("{line}\n").repeat(32)) {
        let cancel = TransferCancel::default();
        let hits = Filtered::search(
            &source.snapshot.lines,
            &Query {
                text: "hit".into(),
                ..Default::default()
            },
            source.timestamps,
            &cancel,
        )
        .unwrap();
        let err = hits
            .matching_text(&source.snapshot, None, &cancel)
            .unwrap_err();
        assert!(err.to_string().contains("1 MiB"));
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("matches.txt");
        hits.save_matches(&source.snapshot, None, &cancel, &path, false)
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            vec![line.as_str(); 32].join("\r\n")
        );
    }
}

#[test]
fn numbered_page_follows_original_lines_and_entry_target_tracks_visible_highlights_only() {
    let mut doc = Document::new(Snapshot::from_recent(RecentLogSnapshot {
        text: "abc\nhidden\nabc again".into(),
        dropped: 400,
        shortened: true,
    }));
    doc.selected_line = Some(1);
    let mut reader = Reader::new(doc.popout_source("Journal".into()).unwrap());
    assert_eq!(reader.active_line(), Some(1));
    let cancel = TransferCancel::default();
    let lines = &reader.source.snapshot.lines;
    let timestamps = reader.source.timestamps;
    let query = Query {
        text: "abc".into(),
        ..Default::default()
    };
    reader.page = Read::Search(query).run(lines, timestamps, &cancel).unwrap();
    assert_eq!(reader.active_line(), None);
    assert_eq!(reader.page_text(false), "abc\r\nabc again");
    assert_eq!(reader.page_text(true), "401\tabc\r\n403\tabc again");
    reader.page = reader
        .toggle_context()
        .unwrap()
        .run(lines, timestamps, &cancel)
        .unwrap();
    assert_eq!(reader.active_line(), Some(0));
    reader.page = reader
        .navigate(1)
        .unwrap()
        .run(lines, timestamps, &cancel)
        .unwrap();
    assert_eq!(reader.active_line(), Some(2));
}
