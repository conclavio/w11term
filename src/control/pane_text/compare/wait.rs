use super::*;
use tokio::time::Instant;

const CHANGED: &str = "The target pane closed, disconnected or changed connection while waiting";

pub(super) async fn for_match(
    target: &Pane,
    capture: TextFrame,
    reference: Side,
    options: TextComparison,
    timeout: Duration,
) -> Result<(Side, Side, Value)> {
    let login = capture.frame.connection_generation;
    let events = Registry::pane_events(target).await?;
    let started = Instant::now();
    let deadline = started + timeout;
    let wait = async {
        let TextFrame { mut frame, updates } = capture;
        let mut before = reference;
        let mut checked = 0u64;
        loop {
            ensure!(frame.connection_generation == login, CHANGED);
            ensure!(
                frame.prompt.is_none(),
                "Cannot compare text during a credential or trust prompt"
            );
            let generation = frame.generation;
            let pane = target.clone();
            // One job per observed frame. Busy panes can coalesce updates without
            // accumulating work or re-reading the reference from the file system.
            let (original, after, matched) = tokio::task::spawn_blocking(move || {
                let after = Side::pane(&pane, &frame)?;
                let matched = options
                    .first_difference(&before.text, &after.text)
                    .is_none();
                anyhow::Ok((before, after, matched))
            })
            .await??;
            before = original;
            checked += 1;
            if matched || !updates.changed(generation, deadline).await || Instant::now() >= deadline
            {
                ensure!(
                    !after.text.is_empty(),
                    "Wait ended without visible text in the target pane"
                );
                return anyhow::Ok((
                    before,
                    after,
                    json!({
                        "timed_out": !matched,
                        "frames_checked": checked,
                        "elapsed_ms": started.elapsed().as_millis(),
                    }),
                ));
            }
            frame = updates.load();
        }
    };
    let result = tokio::select! {
        biased;
        _ = target.input.closed() => anyhow::bail!(CHANGED),
        _ = events.terminal_connection_changed(login), if login != 0 => anyhow::bail!(CHANGED),
        result = wait => result?,
    };
    ensure!(login == 0 || events.terminal_connection_is(login), CHANGED);
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        events::Events,
        terminal::{self, FrameStore},
    };

    fn frame(generation: u64, text: &str) -> Snapshot {
        let (tx, _) = mpsc::unbounded_channel();
        let mut term = terminal::create(
            TerminalSize {
                cols: 32,
                rows: 3,
                ..Default::default()
            },
            tx,
        );
        term.advance_bytes(text);
        let mut frame = Snapshot::capture(&term, None, generation, 0, String::new(), 0);
        frame.connection_generation = 7;
        frame
    }

    fn fixture(text: &str) -> (Pane, TextFrame, Events, Side) {
        let (input, mut requests) = mpsc::unbounded_channel();
        let events = Events::default();
        events.terminal_connected(7, true);
        let live = events.clone();
        tokio::spawn(async move {
            while let Some(Command::Events(reply)) = requests.recv().await {
                let _ = reply.send(live.clone());
            }
        });
        let target = Pane {
            id: 3,
            tab_id: 3,
            tab_title: None,
            pane_name: None,
            label: "fixture".into(),
            active: false,
            visible: false,
            read_only: true,
            input,
            capture: None,
        };
        let updates = FrameStore::new(frame(1, text));
        let reference = Side {
            label: "baseline".into(),
            text: "ready\n".into(),
            details: json!({}),
        };
        (
            target,
            TextFrame {
                frame: updates.load(),
                updates,
            },
            events,
            reference,
        )
    }

    #[tokio::test]
    async fn timestamp_wait_rechecks_each_frame_and_keeps_actual_text() {
        let (pane, capture, _, expected) = fixture("2026-12-13T00:00:00Z busy");
        capture
            .updates
            .publish(frame(2, "2026-12-13T00:00:01Z ready"));
        let options = TextComparison {
            ignore_line_endings: true,
            ignore_timestamps: true,
        };
        let (_, after, status) =
            for_match(&pane, capture, expected, options, Duration::from_secs(5))
                .await
                .unwrap();
        assert_eq!(status["frames_checked"], 2);
        assert_eq!(status["timed_out"], false);
        assert_eq!(after.text, "2026-12-13T00:00:01Z ready");
    }

    const IGNORE_ENDINGS: TextComparison = TextComparison {
        ignore_line_endings: true,
        ignore_timestamps: false,
    };

    #[tokio::test]
    async fn a_change_before_the_subscription_wakes_an_initially_blank_pane() {
        let (pane, capture, _, expected) = fixture("");
        capture.updates.publish(frame(2, "ready"));
        let (before, after, status) = for_match(
            &pane,
            capture,
            expected,
            IGNORE_ENDINGS,
            Duration::from_secs(5),
        )
        .await
        .unwrap();
        assert_eq!(before.text, "ready\n");
        assert_eq!(after.text, "ready");
        assert_eq!(after.details["generation"], 2);
        assert_eq!(status["frames_checked"], 2);
        assert_eq!(status["timed_out"], false);
    }

    #[tokio::test]
    async fn a_quiet_mismatch_times_out_without_recapturing_the_same_frame() {
        let (pane, capture, _, expected) = fixture("busy");
        let (_, after, status) = for_match(
            &pane,
            capture,
            expected,
            TextComparison::default(),
            Duration::from_millis(25),
        )
        .await
        .unwrap();
        assert_eq!(after.text, "busy");
        assert_eq!(status["frames_checked"], 1);
        assert_eq!(status["timed_out"], true);
    }

    #[tokio::test]
    async fn another_login_cannot_satisfy_a_wait_even_with_identical_output() {
        let (pane, capture, events, expected) = fixture("ready");
        events.terminal_connected(8, true);
        let error = for_match(
            &pane,
            capture,
            expected,
            IGNORE_ENDINGS,
            Duration::from_secs(5),
        )
        .await
        .err()
        .unwrap();
        assert!(error.to_string().contains("changed connection"));
    }
}
