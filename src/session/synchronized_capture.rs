use super::test_worker::{capture, feed, text, with_demo};
use super::*;
use crate::control::{CapturePng, Pane, Registry, Request};
use std::{future::poll_fn, pin::Pin, task::Poll};

async fn assert_pending<F: Future>(mut future: Pin<&mut F>) {
    assert!(
        poll_fn(|cx| Poll::Ready(future.as_mut().poll(cx).is_pending())).await,
        "control wait completed before the synchronized update was committed"
    );
}

#[test]
fn inspection_directory_follows_live_reports_only_for_the_current_shell() {
    let (tx, _rx) = mpsc::unbounded_channel();
    let mut term = terminal::create(TerminalSize::default(), tx);
    let events = crate::events::Events::default();
    let slot = ssh::ShareSlot::default();
    let read = |term: &wezterm_term::Terminal, generation| {
        PaneInspection::read(term, generation, &slot, &events, None, &Default::default()).0
    };
    events.command_stream(Some(7));
    assert!(read(&term, 7).reported_directory.is_none());
    term.advance_bytes(b"\x1b[?2026h\x1b]7;file://other.example/work%20tree\x07");
    let pending = read(&term, 7);
    assert!(pending.modes.synchronized);
    assert_eq!(
        pending.reported_directory.as_deref(),
        Some("file://other.example/work%20tree")
    );
    assert!(pending.running_command.is_none());
    assert!(read(&term, 8).reported_directory.is_none());
    term.advance_bytes(
        b"\x1b]133;C;cmdline_url=make\x07\x1b]133;D;0\x07\x1b]133;C;cmdline_url=make\x07",
    );
    let repeat = read(&term, 7);
    assert!(repeat.modes.synchronized);
    assert_eq!(repeat.running_baseline.unwrap().count, 1);
    assert!(read(&term, 8).running_baseline.is_none());
    term.advance_bytes(b"\x1b[?2026l");
    assert_eq!(
        read(&term, 7).reported_directory,
        pending.reported_directory
    );
    events.command_stream(None);
    assert!(read(&term, 7).reported_directory.is_none());
    assert!(read(&term, 7).running_baseline.is_none());
}

#[tokio::test(start_paused = true)]
async fn inspect_reads_live_modes_during_a_held_frame_without_enabling_the_gui_inspector() {
    let size = TerminalSize {
        cols: 80,
        rows: 24,
        pixel_width: 800,
        pixel_height: 480,
        dpi: 144,
    };
    with_demo(size, async |input, frames| {
        let registry = Registry::default();
        registry.replace([Pane {
            id: 7,
            tab_id: 2,
            tab_title: None,
            pane_name: None,
            label: "background".into(),
            active: false,
            visible: false,
            read_only: true,
            capture: None,
            input: input.clone(),
        }]);
        let old = feed(&input, "shell").await;
        let get_text = || {
            registry.execute(
                Request::GetText { pane: 7 },
                Arc::new(|_, _, _| unreachable!()),
            )
        };
        let shell = get_text().await.unwrap();
        assert!(shell["text"].as_str().unwrap().contains("shell"));
        feed(
            &input,
            "\x1b[?2026h\x1b[?1049h\x1b[?2004h\x1b[?2048h\x1b[?1000h\x1b[?1016h\x1b[>3u",
        )
        .await;
        input.send(Command::SetReadOnly(true)).unwrap();
        let request: Request =
            serde_json::from_value(serde_json::json!({"verb":"inspect","pane":7})).unwrap();
        let modes = registry
            .execute(request, Arc::new(|_, _, _| unreachable!()))
            .await
            .unwrap();
        assert_eq!(
            modes,
            serde_json::json!({
                "pane":7, "connection_generation":0, "cols":80, "rows":24,
                "pixel_width":800, "pixel_height":480, "dpi":144, "alternate_screen":true,
                "bracketed_paste":true, "synchronized_output":true, "in_band_resize":true,
                "mouse":{"click":true, "drag":false, "motion":false, "encoding":"sgr-pixels"},
                "keyboard":{"encoding":"kitty", "flags":3}
            })
        );
        assert!(frames.inspection().is_none());
        assert_eq!(frames.load().generation, old.generation);
        assert!(!frames.load().alternate);
        assert_eq!(get_text().await.unwrap(), shell);
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn changing_scheme_recolors_read_only_scrollback_and_commits_at_sync_boundaries() {
    let size = TerminalSize {
        rows: 3,
        cols: 40,
        ..Default::default()
    };
    with_demo(size, async |input, frames| {
        feed(&input, "first\nsecond\nthird\nfourth\nfifth").await;
        input.send(Command::ScrollEdge(true)).unwrap();
        input.send(Command::SetReadOnly(true)).unwrap();
        let old_live = capture(&input).await;
        let old_view = frames.load();
        assert!(old_view.scroll_offset > 0);
        input
            .send(Command::SetColorScheme(ColorScheme::OneHalfLight))
            .unwrap();
        let light = capture(&input).await;
        let light_view = frames.load();
        assert_eq!(light.palette.background, (0xfa, 0xfa, 0xfa).into());
        assert_eq!(light_view.palette, light.palette);
        assert_eq!(light_view.scroll_offset, old_view.scroll_offset);
        assert_eq!(text(&light_view), text(&old_view));
        assert_eq!(text(&light), text(&old_live));
        assert_eq!(light.connection_generation, old_live.connection_generation);
        input
            .send(Command::SetColorScheme(ColorScheme::OneHalfLight))
            .unwrap();
        assert_eq!(capture(&input).await.generation, light.generation);

        input.send(Command::SetReadOnly(false)).unwrap();
        let held = feed(&input, "\x1b[?2026h").await;
        let held_view = frames.load();
        input
            .send(Command::SetColorScheme(ColorScheme::OneHalfDark))
            .unwrap();
        let still_held = capture(&input).await;
        assert_eq!(still_held.palette, held.palette);
        assert_eq!(still_held.generation, held.generation);
        assert_eq!(frames.load().generation, held_view.generation);
        let committed = feed(&input, "\x1b[?2026l").await;
        assert_eq!(
            committed.generation,
            held.generation.max(held_view.generation) + 1
        );
        assert_eq!(committed.palette.background, (0x28, 0x2c, 0x34).into());
        assert_eq!(text(&committed), text(&held));
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn fragmented_update_and_control_capture_share_the_committed_frame() {
    let size = TerminalSize {
        cols: 40,
        rows: 8,
        pixel_width: 400,
        pixel_height: 160,
        dpi: 96,
    };
    with_demo(size, async |input, frames| {
        let registry = Registry::default();
        registry.replace([Pane {
            id: 1,
            tab_id: 5,
            tab_title: None,
            pane_name: None,
            label: "test".into(),
            active: true,
            visible: true,
            read_only: false,
            capture: None,
            input: input.clone(),
        }]);

        let old = feed(&input, "old HUD").await;
        for piece in [
            "\x1b[?20",
            "26h",
            "\rnew HUD",
            "\x1b[2;1Hnew picture",
            "\x1b]133;C\x07\x1b]133;D;4\x07",
        ] {
            let partial = feed(&input, piece).await;
            assert_eq!(partial.generation, old.generation);
            assert_eq!(text(&partial), text(&old));
            assert_eq!(text(&frames.load()), text(&old));
        }
        let expected = text(&old);
        let screenshot: CapturePng = Arc::new(move |frame, _, _| {
            assert_eq!(text(frame), expected);
            Ok((400, 160))
        });
        let screen = Box::pin(registry.execute(Request::GetText { pane: 1 }, screenshot.clone()))
            .await
            .unwrap();
        assert!(screen["text"].as_str().unwrap().contains("old HUD"));
        assert_eq!(screen["generation"], old.generation);
        assert_eq!(screen["connection_generation"], 0);
        for view in [TextView::Screen, TextView::Viewport] {
            let (reply, receive) = tokio::sync::oneshot::channel();
            input.send(Command::TextFrame { view, reply }).unwrap();
            let committed = receive.await.unwrap().unwrap().frame;
            assert_eq!(committed.generation, old.generation);
            let visible = terminal::export_viewport(&committed).unwrap();
            assert!(visible.contains("old HUD"));
            assert!(!visible.contains("new picture"));
        }
        // The callback inspects the snapshot without writing a PNG. No
        // temporary directory or filesystem access is needed for this capture.
        let image = Box::pin(registry.execute(
            Request::Screenshot {
                pane: 1,
                path: std::env::temp_dir().join("unused.png"),
            },
            screenshot.clone(),
        ))
        .await
        .unwrap();
        assert_eq!(image["generation"], old.generation);
        // Keep the concurrent request dispatcher futures off the Windows test stack.
        let matched_path = std::env::temp_dir().join("matched.png");
        let captured = Arc::new(std::sync::Mutex::new(None));
        let saved = Arc::clone(&captured);
        let expected_path = matched_path.clone();
        let capture_match: CapturePng = Arc::new(move |frame, captured_size, path| {
            assert_eq!(path, expected_path);
            assert_eq!(captured_size, size);
            *saved.lock().unwrap() = Some((frame.generation, text(frame)));
            Ok((400, 160))
        });
        let wait = |pattern: &str, after_frame, screenshot_path: Option<_>| {
            let capture_png = if screenshot_path.is_some() {
                capture_match.clone()
            } else {
                screenshot.clone()
            };
            Box::pin(registry.execute(
                Request::WaitForText {
                    pane: 1,
                    pattern: pattern.into(),
                    regex: false,
                    connection_generation: None,
                    after_frame: Some(after_frame),
                    screenshot_path,
                    timeout_seconds: 1,
                },
                capture_png,
            ))
        };
        let future_cursor = wait("HUD", old.generation + 1, None).await.unwrap_err();
        assert!(future_cursor.to_string().contains("ahead of this pane"));
        let relative_path = wait("HUD", old.generation, Some("relative.png".into()))
            .await
            .unwrap_err();
        assert!(relative_path.to_string().contains("path must be absolute"));
        let mut waiting = wait("new picture", old.generation, Some(matched_path.clone()));
        let mut recurring = wait("HUD", old.generation, None);
        let mut completion = Box::pin(registry.execute(
            Request::WaitCommand {
                pane: 1,
                after_id: old.latest_command_id,
                connection_generation: 0,
                command: None,
                timeout_seconds: 1,
                output_file: None,
            },
            screenshot.clone(),
        ));
        assert_pending(waiting.as_mut()).await; // queues Command::Frames
        assert_pending(recurring.as_mut()).await;
        assert_pending(completion.as_mut()).await;
        capture(&input).await; // FIFO barrier: the worker has replied to Frames
        assert_pending(waiting.as_mut()).await; // matcher has checked the held frame
        assert_pending(recurring.as_mut()).await; // HUD already appears in the held frame
        assert_pending(completion.as_mut()).await;
        let done = feed(&input, "\x1b[?2026l").await;
        let completed = completion.await.unwrap();
        assert_eq!(completed["id"], old.latest_command_id + 1);
        assert_eq!(completed["exit_code"], 4);
        // Let the wait choose the committed match. The renderer then runs
        // off-thread, while the terminal remains free to publish another frame.
        let next = recurring.await.unwrap();
        // Poll once to latch the frame. The blocking renderer can finish
        // before the poll returns, so this poll need not return Pending.
        let capture_reply = poll_fn(|cx| Poll::Ready(waiting.as_mut().poll(cx))).await;
        let later = feed(&input, "\r\x1b[2Jlater frame").await;
        assert!(later.generation > done.generation);
        let found = match capture_reply {
            Poll::Ready(result) => result,
            Poll::Pending => waiting.await,
        }
        .unwrap();
        assert!(text(&done).contains("new HUD\nnew picture"));
        assert_eq!(done.generation, old.generation + 1);
        assert_eq!(found["generation"], done.generation);
        assert_eq!(
            found["screenshot"],
            serde_json::json!({
                "path": matched_path, "width": 400, "height": 160
            })
        );
        assert_eq!(
            *captured.lock().unwrap(),
            Some((done.generation, text(&done)))
        );
        assert_eq!(next["generation"], done.generation);
        assert!(next.get("screenshot").is_none());
    })
    .await;
}
