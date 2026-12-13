use super::{Command, Session};
use crate::{options::Source, search::PaneSearchPreview};
use tokio::sync::oneshot;
use wezterm_term::TerminalSize;

async fn preview(pane: &Session, query: &str) -> PaneSearchPreview {
    let (reply, response) = oneshot::channel();
    pane.input
        .send(Command::SearchPreview {
            query: query.into(),
            reply,
        })
        .unwrap();
    response.await.unwrap()
}

async fn barrier(pane: &Session) {
    let (reply, response) = oneshot::channel();
    pane.input.send(Command::Frames(reply)).unwrap();
    response.await.unwrap();
}

#[tokio::test]
async fn find_edges_reveal_and_copy_the_first_and_last_hits_in_a_read_only_pane() {
    let pane = Session::start_sized(
        Source::Demo,
        TerminalSize {
            cols: 40,
            rows: 2,
            ..Default::default()
        },
    );
    pane.input
        .send(Command::Paste(
            "edge-one\nsecond\nedge-two\nfourth\nedge-three".into(),
        ))
        .unwrap();
    pane.input.send(Command::SetReadOnly(true)).unwrap();
    pane.input
        .send(Command::Search {
            query: "edge-[a-z]+".into(),
            sensitive: true,
            regex: true,
            whole_word: false,
        })
        .unwrap();
    for (newest, index, text) in [(false, 0, "edge-one"), (true, 2, "edge-three")] {
        pane.input.send(Command::SearchEdge { newest }).unwrap();
        barrier(&pane).await;
        let frame = pane.frames.load();
        let found = frame.search.as_ref().unwrap();
        assert_eq!(found.total, 3);
        assert_eq!(found.selected, Some(index));
        assert_eq!(frame.scroll_offset == 0, newest);
        assert!(found.visible.iter().any(|(selected, _)| *selected));
        assert_eq!(
            found.matched_text,
            Some(crate::search::MatchText::Complete(text.into()))
        );
    }
}

#[tokio::test]
async fn pane_search_previews_and_failed_or_cancelled_choices_preserve_find_and_view() {
    let size = TerminalSize {
        cols: 24,
        rows: 2,
        ..Default::default()
    };
    let pane = Session::start_sized(Source::Demo, size);
    let other = Session::start_sized(Source::Demo, size);
    for p in [&pane, &other] {
        p.input
            .send(Command::Paste(
                "hit here\nsecond\nthird\nfourth\nend".into(),
            ))
            .unwrap();
        p.input.send(Command::SetReadOnly(true)).unwrap();
        p.input
            .send(Command::Search {
                query: "^end".into(),
                sensitive: true,
                regex: true,
                whole_word: false,
            })
            .unwrap();
    }
    barrier(&pane).await;
    barrier(&other).await;
    // Identical text is still on two distinct screens. Compare each pane
    // with its own original Find state, including the bound bookmark action.
    let other_before = other.frames.load();
    let before = pane.frames.load();
    assert_eq!(before.scroll_offset, 0);
    assert_eq!(before.search.as_ref().unwrap().total, 1);
    let anchor = preview(&pane, "hit").await.first.unwrap().1;
    let wrong = preview(&other, "hit").await.first.unwrap().1;
    for (source, radius, correct) in [
        (&anchor, 0, true),
        (&anchor, 2, true),
        (&anchor, 5, true),
        (&anchor, 6, false),
        (&wrong, 2, false),
    ] {
        let (reply, response) = oneshot::channel();
        pane.input
            .send(Command::SearchPreviewContext {
                anchor: source.clone(),
                radius,
                reply,
            })
            .unwrap();
        let lines = response.await.unwrap();
        if correct {
            let lines = lines.unwrap();
            let row = lines
                .iter()
                .position(|line| !line.occurrences.is_empty())
                .unwrap();
            assert!(lines[row].text.contains("hit here"));
            if radius == 0 {
                assert_eq!(lines.len(), 1);
            } else {
                assert_eq!(lines[row + 1].text, "second");
                assert_eq!(lines[row + 2].text, "third");
                if radius == 5 {
                    assert_eq!(lines[row + 3].text, "fourth");
                }
            }
        } else {
            assert!(lines.is_err());
        }
    }
    let (reply, response) = oneshot::channel();
    pane.input
        .send(Command::SearchReveal {
            query: "hit".into(),
            anchor: wrong,
            reply,
        })
        .unwrap();
    assert!(!response.await.unwrap());
    let (reply, response) = oneshot::channel();
    drop(response);
    pane.input
        .send(Command::SearchReveal {
            query: "hit".into(),
            anchor: anchor.clone(),
            reply,
        })
        .unwrap();
    barrier(&pane).await;
    let after = pane.frames.load();
    assert_eq!(before.generation, after.generation);
    assert_eq!(before.scroll_offset, after.scroll_offset);
    assert_eq!(before.search, after.search);

    let (reply, response) = oneshot::channel();
    pane.input
        .send(Command::SearchReveal {
            query: "hit".into(),
            anchor,
            reply,
        })
        .unwrap();
    assert!(response.await.unwrap());
    barrier(&pane).await;
    let after = pane.frames.load();
    let search = after.search.as_ref().unwrap();
    assert_eq!(search.query, "hit");
    assert!(!search.regex && !search.sensitive);
    assert_eq!(search.selected, Some(0));
    assert_eq!(search.visible.len(), 1);
    assert!(after.scroll_offset > 0);
    assert_eq!(other.frames.load().search, other_before.search);
    assert_eq!(
        other.frames.load().scroll_offset,
        other_before.scroll_offset
    );
}
