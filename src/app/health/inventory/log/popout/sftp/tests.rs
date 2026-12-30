use super::*;
use crate::app::log_index::Index;
use std::{io::Write, sync::Mutex};

fn input(focus: Option<usize>, start: usize) -> anyhow::Result<Input> {
    let mut file = tempfile::tempfile()?;
    for line in 0..2100 {
        writeln!(
            file,
            "{} {line}",
            if line % 2 == 0 { "hit" } else { "miss" }
        )?;
    }
    let cancel = TransferCancel::default();
    let index = Index::build(Arc::new(file), &cancel)?;
    let page = Arc::new(index.page(start, focus, &cancel)?);
    let capture = ReaderCapture {
        path: "/var/log/sample file.log".into(),
        stats: index.stats(),
        index: Arc::new(Mutex::new(index)),
        focus,
        timestamps: TimestampFormat::Server,
        page,
        query: focus.map(|_| Query {
            text: "^hit ".into(),
            regex: true,
            match_case: true,
            whole_word: false,
        }),
    };
    cancel.cancel();
    Ok(capture.reader_input("test@example:22".into()).unwrap())
}

#[test]
fn unselected_pages_keep_the_first_row_or_show_the_end_of_the_tail() -> anyhow::Result<()> {
    for (first, expected) in [(0, 0), (500, 500), (2052, 2068)] {
        let input = input(None, first)?;
        assert!(input.feed.is_none() && input.sftp_query.is_none());
        let reader = Reader::new(input.opening);
        assert_eq!(reader.focus, None);
        assert_eq!(reader.position, expected);
        assert_eq!(reader.page.rows.len(), PAGE);
        assert_eq!(reader.page.rows.last().unwrap().line, expected + PAGE - 1);
        assert!(reader.source.title.contains("test@example:22"));
        assert!(reader.source.title.contains("/var/log/sample file.log"));
    }
    Ok(())
}

#[test]
fn search_handoff_finds_the_original_rank_even_at_the_end_of_a_wider_sftp_page()
-> anyhow::Result<()> {
    let input = input(Some(2098), 2051)?;
    let reader = Reader::new(input.opening);
    assert_eq!(reader.focus, Some(2098));
    assert_eq!(reader.page.rows.last().unwrap().line, 2098);
    let query = input.sftp_query.unwrap();
    let cancel = TransferCancel::default();
    let page = reader
        .source
        .sftp_match(query.clone(), 2098, reader.position, &cancel)?;
    assert_eq!(page.first, 1049);
    assert_eq!(page.context.unwrap().line, 2098);
    assert_eq!(page.rows.last().unwrap().highlight, Some(0..4));
    assert!(page.filter.unwrap().query == query);
    assert!(
        reader
            .source
            .sftp_match(query.clone(), 2097, reader.position, &cancel)
            .is_err()
    );
    cancel.cancel();
    assert!(
        reader
            .source
            .sftp_match(query, 2098, reader.position, &cancel)
            .is_err()
    );
    Ok(())
}
