use super::*;
use tokio::sync::watch;
use w11term::ssh::health::LogFollowSnapshot;

fn tail(first: usize, len: usize) -> Option<LogFollowSnapshot> {
    Some(LogFollowSnapshot {
        first,
        lines: (first..first + len)
            .map(|n| Arc::from(format!("row {n}")))
            .collect(),
        shortened: first > 0,
    })
}

fn subscribed(feed: live::Feed) -> Reader {
    let mut reader = open(&document(0));
    reader.live = live::Live::new(feed);
    reader
}

#[test]
fn popouts_pause_independently_and_only_read_the_latest_retained_tail() {
    let (sender, feed) = watch::channel(None);
    let mut a = subscribed(feed.clone());
    let mut b = subscribed(feed);
    let fixed = a.page.rows.clone();
    sender.send_replace(tail(50, 40));
    a.poll_tail();
    assert_eq!(a.page.rows, fixed);
    a.resume_tail();
    b.resume_tail();
    assert_eq!(a.position, 8);
    assert_eq!(a.page.rows.len(), PAGE);
    assert_eq!(a.page.rows[0].text, "row 58");
    assert_eq!(a.source.snapshot.first, 50);
    assert!(a.source.snapshot.shortened);
    a.live.pause();
    sender.send_replace(tail(53, 40));
    sender.send_replace(tail(57, 40));
    a.poll_tail();
    b.poll_tail();
    assert_eq!(a.page.rows[0].text, "row 58");
    assert_eq!(b.page.rows[0].text, "row 65");
    a.resume_tail();
    assert_eq!(a.page.rows, b.page.rows);
    drop(a);
    assert_eq!(sender.receiver_count(), 1);
}

#[test]
fn resuming_after_navigation_discards_old_positions_and_cancels_a_slow_search() {
    let (sender, feed) = watch::channel(tail(0, 50));
    let mut reader = subscribed(feed);
    reader.resume_tail();
    jump(&mut reader, "3");
    assert!(!reader.live.following());
    assert!(reader.history.can_back());
    reader.resume_tail();
    assert!(!reader.history.can_back());
    assert!(reader.focus.is_none());
    reader.query.text = "row".into();
    let ticket = reader.prepare();
    assert!(!reader.live.following());
    let result = run(&reader, Read::Search(reader.query.clone()));
    let canceled = reader.pending.as_ref().unwrap().cancel.clone();
    sender.send_replace(tail(100, 3));
    reader.resume_tail();
    assert!(canceled.is_cancelled());
    reader.loaded(ticket, result);
    assert!(reader.page.filter.is_none());
    assert!(reader.query.text.is_empty());
    assert_eq!(reader.page.rows.len(), 3);
    assert_eq!(reader.page.rows[0].text, "row 100");
    reader.set_destination("102".into());
    assert!(!reader.live.following());
}

#[test]
fn closing_delivers_the_final_snapshot_only_to_followers_and_never_rebinds() {
    let (sender, feed) = watch::channel(tail(0, 1));
    let mut active = subscribed(feed.clone());
    let mut paused = subscribed(feed);
    active.resume_tail();
    paused.resume_tail();
    paused.live.pause();
    sender.send_replace(tail(1, 3));
    drop(sender);
    for reader in [&mut active, &mut paused] {
        reader.poll_tail();
        reader.resume_tail();
        assert!(reader.live.ended());
        assert!(!reader.live.following() && !reader.live.available());
    }
    assert_eq!(active.page.rows.last().unwrap().text, "row 3");
    assert_eq!(paused.page.rows.last().unwrap().text, "row 0");
    assert!(!open(&document(0)).live.available());
}
