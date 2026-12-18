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
