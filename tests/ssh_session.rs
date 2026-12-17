//! A real SSH handshake and remote-PTY protocol on loopback. No user server/credentials involved.
use russh::{
    Channel, ChannelId, Pty,
    keys::{Algorithm, HashAlg, PrivateKey, PublicKey},
    server,
};
use std::{sync::Arc, time::Duration};
use tokio::{net::TcpListener, sync::mpsc};
use w11term::{
    clipboard::RemoteClipboardPolicy,
    control::{self, Pane, Registry, Request},
    options::{Authentication, Source, SshOptions},
    prompts::{Answer, Question},
    session::{Command, Session},
};
use wezterm_term::{KeyCode, KeyModifiers, TerminalSize};

#[derive(Debug, PartialEq)]
enum Observed {
    Pty(String, u32, u32),
    Env(String, String),
    Resize(u32, u32),
    Data(Vec<u8>),
}

struct Peer {
    identity: PublicKey,
    allow_none: bool,
    events: mpsc::UnboundedSender<Observed>,
}

impl server::Handler for Peer {
    type Error = russh::Error;
    async fn auth_none(&mut self, user: &str) -> Result<server::Auth, Self::Error> {
        Ok(if self.allow_none && user == "terminal-test" {
            server::Auth::Accept
        } else {
            server::Auth::Reject {
                proceed_with_methods: None,
                partial_success: false,
            }
        })
    }
    async fn auth_publickey(
        &mut self,
        user: &str,
        key: server::VerifiedPublicKey<'_>,
    ) -> Result<server::Auth, Self::Error> {
        Ok(
            if user == "terminal-test" && key.public_key == &self.identity {
                server::Auth::Accept
            } else {
                server::Auth::Reject {
                    proceed_with_methods: None,
                    partial_success: false,
                }
            },
        )
    }
    async fn channel_open_session(
        &mut self,
        _channel: Channel<server::Msg>,
        reply: server::ChannelOpenHandle,
        _session: &mut server::Session,
    ) -> Result<(), Self::Error> {
        reply.accept().await;
        Ok(())
    }
    async fn pty_request(
        &mut self,
        channel: ChannelId,
        term: &str,
        cols: u32,
        rows: u32,
        _width: u32,
        _height: u32,
        _modes: &[(Pty, u32)],
        session: &mut server::Session,
    ) -> Result<(), Self::Error> {
        self.events
            .send(Observed::Pty(term.into(), cols, rows))
            .unwrap();
        session.channel_success(channel)?;
        Ok(())
    }
    async fn env_request(
        &mut self,
        _: ChannelId,
        name: &str,
        value: &str,
        _: &mut server::Session,
    ) -> Result<(), Self::Error> {
        self.events
            .send(Observed::Env(name.into(), value.into()))
            .unwrap();
        Ok(())
    }
    async fn shell_request(
        &mut self,
        channel: ChannelId,
        session: &mut server::Session,
    ) -> Result<(), Self::Error> {
        session.channel_success(channel)?;
        session.data(
            channel,
            b"\x1b[?2004h\x1b[2J\x1b[Hremote ready\r\n\x1b[c\x1b[6n".as_slice(),
        )?;
        Ok(())
    }
    async fn window_change_request(
        &mut self,
        channel: ChannelId,
        cols: u32,
        rows: u32,
        _width: u32,
        _height: u32,
        session: &mut server::Session,
    ) -> Result<(), Self::Error> {
        self.events.send(Observed::Resize(cols, rows)).unwrap();
        if (cols, rows) == (113, 37) {
            session.data(
                channel,
                b"\x1b[?1003l\x1b[?1006l\x1b[?1049l\x1b[>0q".as_slice(),
            )?;
        }
        Ok(())
    }
    async fn data(
        &mut self,
        channel: ChannelId,
        data: &[u8],
        session: &mut server::Session,
    ) -> Result<(), Self::Error> {
        self.events.send(Observed::Data(data.to_vec())).unwrap();
        if data == b"x" {
            session.data(channel, b"x".as_slice())?;
        } else if data == b"\x1b[2;1R" {
            // An editor selects a blinking underline, disables blinking, then
            // asks for the exact style it can save and later restore.
            session.data(
                channel,
                b"\x1b[3 q\x1b[?12l\x1bP$q q\x1b\\\x1b[0 q".as_slice(),
            )?;
        } else if data == b"\x1bP1$r4 q\x1b\\" {
            // Stock Vim probes for undercurl and resets the pen in the same write.
            session.data(channel, b"\x1b[0m\x1b[4:3m\x1bP$qm\x1b\\\x1b[0m".as_slice())?;
        } else if data == b"\x1bP1$r0;4:3m\x1b\\" {
            session.data(
                channel,
                b"\x1b[1;34mXY\x1b[0m\r\x1b[2;1;2;2#|\x1b[2K".as_slice(),
            )?;
        } else if data == b"\x1b[0;1;34m" {
            session.data(
                channel,
                concat!(
                    "\x1b7\x1b[3;1H\x1b[1\"qprotected header\x1b[0\"q transient\x1b[?2K",
                    "\x1b[4;1HLaXXXXfR\x1b[35;4;3;4;6$x\x1b[4;4;4;4$z",
                    "\x1b[4;1;4;8;1;5;2;1$v",
                    "\x1b[2*x\x1b[5;2;5;4;1;4$r\x1b[5;2;5;4#|\x1bP$q*x\x1b\\",
                    "\x1b[6;1HABCDEF\x1b[7;1H123456\x1b[6;7r\x1b[6;3H\x1b[2'}\x1b['~",
                    "\x1b[6;1H\x1b6\x1b9\x1b[2 A\x1b[ @\x1b[6n\x1b[r",
                    "\x1b[1\"q\x1bP$q\"q\x1b\\\x1b8",
                    "\x1bP2$t4/12\x1b\\\x1b[2$w",
                    "\x1b7\x1b[6G\x1b[5;0W\x1b[2$w\x1b[?5W\x1b[2$w\x1b8",
                    "\x1b[#P\x1b[#R\x1b[#Q\x1b[#R",
                    "\x1b]21;cursor=#123456;cursor=?;x=?\x07",
                    "\x1b]22;>pointer,ew-resize\x07\x1b]22;?__current__,wait,zoom-in\x07",
                )
                .as_bytes(),
            )?;
        } else if let Some(bytes) = data.strip_prefix(b"\0sync:") {
            session.data(channel, bytes.to_vec())?;
        }
        Ok(())
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ssh_pty_roundtrip_queries_input_and_resize() {
    roundtrip(false, None, RemoteClipboardPolicy::AnyPane, None).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn keyless_ssh_roundtrip_without_an_agent() {
    roundtrip(
        true,
        Some("xterm-sixel"),
        RemoteClipboardPolicy::Disabled,
        None,
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn encrypted_openssh_key_retries_locally_and_authenticates_the_ssh_shell() {
    roundtrip(
        false,
        None,
        RemoteClipboardPolicy::Disabled,
        Some("fixture-only key passphrase"),
    )
    .await;
}

async fn roundtrip(
    allow_none: bool,
    terminal_type: Option<&str>,
    clipboard_policy: RemoteClipboardPolicy,
    passphrase: Option<&str>,
) {
    tokio::time::timeout(Duration::from_secs(10), async {
        let host_key = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).unwrap();
        let identity = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).unwrap();
        let key_file = tempfile::NamedTempFile::new().unwrap();
        let key = passphrase.map_or_else(
            || identity.clone(),
            |passphrase| identity.encrypt(&mut rand::rng(), passphrase).unwrap(),
        );
        std::fs::write(
            key_file.path(),
            key.to_openssh(russh::keys::ssh_key::LineEnding::LF)
                .unwrap()
                .as_bytes(),
        )
        .unwrap();
        let pin = host_key
            .public_key()
            .fingerprint(HashAlg::Sha256)
            .to_string();
        let config = Arc::new(server::Config {
            keys: vec![host_key],
            auth_rejection_time: Duration::ZERO,
            ..Default::default()
        });
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (events, mut observed) = mpsc::unbounded_channel();
        let peer = Peer {
            identity: identity.public_key().clone(),
            allow_none,
            events,
        };
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let running = server::run_stream(config, stream, peer).await.unwrap();
            let _ = running.await;
        });
        let initial_size = if allow_none {
            TerminalSize {
                cols: 170,
                rows: 48,
                ..TerminalSize::default()
            }
        } else {
            TerminalSize::default()
        };
        let session = Session::start_configured(
            Source::Ssh(SshOptions {
                command_notifications: Default::default(),
                long_command_seconds: Default::default(),
                scrollback_lines: Default::default(),
                color_scheme: Default::default(),
                connect_timeout_seconds: None,
                keepalive: Default::default(),
                font_size: None,
                tab_color: Default::default(),
                terminal_type: terminal_type
                    .map(|name| name.to_owned().try_into().unwrap())
                    .unwrap_or_default(),
                host: "127.0.0.1".into(),
                user: "terminal-test".into(),
                port,
                authentication: if allow_none {
                    Authentication::None
                } else {
                    Authentication::identity(key_file.path(), None)
                },
                agent_pipe: None,
                host_key: Some(pin),
                host_key_alias: None,
                proxy_jump: Vec::new(),
                local_forwards: Vec::new(),
                durable: false,
                dotfiles: None,
                tool_bundle: None,
                group_prompt: None,
                remote_starting_directory: String::new(),
                player: Default::default(),
            }),
            initial_size,
            clipboard_policy,
        );
        if let Some(passphrase) = passphrase {
            for (retry, value) in [(false, "wrong passphrase"), (true, passphrase)] {
                let question = loop {
                    if let Some(prompt) = session.prompts.current()
                        && matches!(
                            prompt.question,
                            Question::IdentityPassphrase { retry: actual, .. } if actual == retry
                        )
                    {
                        break prompt;
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                };
                assert_eq!(session.frames.load().connection_generation, 0);
                assert!(observed.try_recv().is_err());
                assert!(!serde_json::to_string(&question).unwrap().contains(passphrase));
                session
                    .prompts
                    .answer(question.id, Answer::IdentityPassphrase {
                        passphrase: value.to_owned().into(),
                        remember: false,
                    })
                    .unwrap();
            }
        }
        assert_eq!(
            next(&mut observed, &session).await,
            Observed::Pty(
                terminal_type.unwrap_or("xterm-256color").into(),
                initial_size.cols as u32,
                initial_size.rows as u32
            )
        );
        assert_eq!(
            next(&mut observed, &session).await,
            Observed::Env("COLORTERM".into(), "truecolor".into())
        );
        let expected_da1 = if clipboard_policy == RemoteClipboardPolicy::Disabled {
            b"\x1b[?65;4;6;18;22c".as_slice()
        } else {
            b"\x1b[?65;4;6;18;22;52c".as_slice()
        };
        assert_eq!(
            next(&mut observed, &session).await,
            Observed::Data(expected_da1.to_vec())
        );
        assert_eq!(
            next(&mut observed, &session).await,
            Observed::Data(b"\x1b[2;1R".to_vec())
        );
        assert_eq!(
            next(&mut observed, &session).await,
            Observed::Data(b"\x1bP1$r4 q\x1b\\".to_vec())
        );
        assert_eq!(
            next(&mut observed, &session).await,
            Observed::Data(b"\x1bP1$r0;4:3m\x1b\\".to_vec())
        );
        assert_eq!(
            next(&mut observed, &session).await,
            Observed::Data(b"\x1b[0;1;34m".to_vec())
        );
        assert_eq!(
            next(&mut observed, &session).await,
            Observed::Data(b"\x1b[0;1;4m".to_vec())
        );
        assert_eq!(
            next(&mut observed, &session).await,
            Observed::Data(b"\x1bP1$r2*x\x1b\\".to_vec())
        );
        assert_eq!(
            next(&mut observed, &session).await,
            Observed::Data(b"\x1b[6;2R".to_vec())
        );
        assert_eq!(
            next(&mut observed, &session).await,
            Observed::Data(b"\x1bP1$r1\"q\x1b\\".to_vec())
        );
        assert_eq!(
            next(&mut observed, &session).await,
            Observed::Data(b"\x1bP2$u4/12\x1b\\".to_vec())
        );
        assert_eq!(
            next(&mut observed, &session).await,
            Observed::Data(b"\x1bP2$u6\x1b\\".to_vec())
        );
        let default_stops = (9..=initial_size.cols)
            .step_by(8)
            .map(|column| column.to_string())
            .collect::<Vec<_>>()
            .join("/");
        assert_eq!(
            next(&mut observed, &session).await,
            Observed::Data(format!("\x1bP2$u{default_stops}\x1b\\").into_bytes())
        );
        for expected in [b"\x1b[?1;1#Q", b"\x1b[?0;1#Q"] {
            assert_eq!(next(&mut observed, &session).await, Observed::Data(expected.to_vec()));
        }
        assert_eq!(next(&mut observed, &session).await,
            Observed::Data(b"\x1b]21;cursor=rgb:12/34/56;unknown=eA\x1b\\".to_vec()));
        assert_eq!(next(&mut observed, &session).await, Observed::Data(b"\x1b]22;ew-resize,1,0\x1b\\".to_vec()));
        let generation = session.events.shell_generation().expect("running shell");
        for (text, connection) in [
            ("stale input", generation + 1),
            ("current input", generation),
        ] {
            session
                .input
                .send(
                    Command::Composed(text.into())
                        .mirrored_keyboard(connection)
                        .unwrap(),
                )
                .unwrap();
        }
        assert_eq!(
            next(&mut observed, &session).await,
            Observed::Data(b"current input".to_vec())
        );
        session
            .input
            .send(Command::Resize(TerminalSize {
                cols: 100,
                rows: 30,
                pixel_width: 1000,
                pixel_height: 600,
                dpi: 96,
            }))
            .unwrap();
        assert_eq!(
            next(&mut observed, &session).await,
            Observed::Resize(100, 30)
        );
        session
            .input
            .send(Command::Key {
                key: KeyCode::Char('x'),
                modifiers: KeyModifiers::NONE,
                down: true,
                repeat: false,
            })
            .unwrap();
        assert_eq!(
            next(&mut observed, &session).await,
            Observed::Data(b"x".to_vec())
        );
        let started = std::time::Instant::now();
        loop {
            let frame = session.frames.load();
            let text = frame
                .rows
                .iter()
                .map(|l| l.as_str().trim_end().to_owned())
                .collect::<Vec<_>>()
                .join("\n");
            assert!(
                started.elapsed() < Duration::from_secs(2),
                "echo not published: gen={} bytes={} cursor={:?}, text={text:?}, {}",
                frame.generation,
                frame.bytes_received,
                frame.cursor,
                frame.status
            );
            if text.contains(
                "remote ready\nx\nprotected header\nLa# ##fR\n La# ##fR\n  AB CDEF\n  12 3456",
            ) {
                assert!(!text.contains("transient"));
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        if allow_none {
            use base64::Engine;
            session
                .input
                .send(Command::Paste("one\ntwo".into()))
                .unwrap();
            let Observed::Data(pasted) = next(&mut observed, &session).await else {
                panic!("missing bracketed paste");
            };
            assert!(pasted.starts_with(b"\x1b[200~"));
            assert!(pasted.ends_with(b"\x1b[201~"));
            let registry = Registry::default();
            registry.replace([Pane {
                id: 7,
                tab_id: 2,
                tab_title: None,
                pane_name: None,
                label: "loopback".into(),
                active: false,
                visible: false,
                read_only: false,
                capture: None,
                input: session.input.clone(),
            }]);
            let discovery = tempfile::tempdir().unwrap();
            let server = control::Server::start_in_directory(
                registry.clone(),
                |_, _, _| anyhow::bail!("capture unavailable in transport test"),
                discovery.path().into(),
            )
            .unwrap();
            let pid = Some(std::process::id());
            let reply = control::call(pid, &Request::List).await.unwrap();
            assert!(reply.ok, "{reply:?}");
            let sessions = &reply.result.unwrap()["sessions"];
            assert_eq!(sessions[0]["id"], 7);
            assert_eq!(sessions[0]["tab_id"], 2);
            assert_eq!(sessions[0]["cols"], 100);
            assert_eq!(sessions[0]["active"], false);
            assert_eq!(sessions[0]["visible"], false);
            let generation = sessions[0]["connection_generation"].as_u64().unwrap();
            let generation = std::num::NonZeroU64::new(generation).unwrap();
            let bytes = b"BOARD\r\x07\x1b[C\0\xff";
            let reply = control::call(
                pid,
                &Request::SendText {
                    pane: 7,
                    data_base64: base64::engine::general_purpose::STANDARD.encode(bytes),
                    no_paste: true,
                    connection_generation: Some(generation),
                },
            )
            .await
            .unwrap();
            assert!(reply.ok, "{reply:?}");
            let written = reply.result.unwrap();
            assert_eq!(written["bytes_written"], bytes.len());
            assert_eq!(written["connection_generation"], generation.get());
            assert_eq!(
                next(&mut observed, &session).await,
                Observed::Data(bytes.to_vec())
            );
            let reply = control::call(pid, &Request::GetText { pane: 7 })
                .await
                .unwrap();
            assert!(reply.ok, "{reply:?}");
            assert!(
                reply.result.unwrap()["text"]
                    .as_str()
                    .unwrap()
                    .contains("remote ready\nx")
            );
            let reply = control::call(pid, &Request::GetText { pane: 999 })
                .await
                .unwrap();
            assert!(!reply.ok);
            assert!(reply.error.unwrap().contains("unknown pane"));
            let reply = control::call(
                pid,
                &Request::SendText {
                    pane: 7,
                    data_base64: "eA==".into(),
                    no_paste: false,
                    connection_generation: None,
                },
            )
            .await
            .unwrap();
            assert!(!reply.ok);
            verify_read_only(&session, &mut observed, pid).await;
            // Discovery is removed, the socket disappears, and no fallback server is started.
            drop(server);
            assert!(control::call(pid, &Request::List).await.is_err());
        }
        let (tx, rx) = tokio::sync::oneshot::channel();
        session.input.send(Command::Observe(tx)).unwrap();
        let mut output = rx.await.unwrap();
        async fn echoed(
            session: &Session,
            output: &mut tokio::sync::broadcast::Receiver<Vec<u8>>,
            bytes: &[u8],
        ) -> w11term::terminal::Snapshot {
            let mut request = b"\0sync:".to_vec();
            request.extend(bytes);
            let (tx, rx) = tokio::sync::oneshot::channel();
            session.input.send(Command::Raw(request, tx)).unwrap();
            rx.await.unwrap().unwrap();
            let received = tokio::time::timeout(Duration::from_secs(2), output.recv())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(received, bytes);
            let (tx, rx) = tokio::sync::oneshot::channel();
            session.input.send(Command::Capture(tx)).unwrap();
            rx.await.unwrap().0
        }
        // Leave older history behind after unscrolling so clamping alone
        // cannot explain why the displayed viewport follows the restored row.
        let base = echoed(&session, &mut output, b"\x1b[2J\x1b[HBASE").await;
        let old = echoed(&session, &mut output, b"\x1b[22J\x1b[HOLD").await;
        assert_eq!(old.first_stable_row, base.first_stable_row + 1);
        let held = echoed(&session, &mut output, b"\x1b[?2026h\rNEW").await;
        assert_eq!(held.generation, old.generation);
        assert!(held.rows[0].as_str().starts_with("OLD"));
        let done = echoed(&session, &mut output, b"\x1b[?2026l").await;
        assert_eq!(done.generation, old.generation + 1);
        assert!(done.rows[0].as_str().starts_with("NEW"));
        let archived = echoed(&session, &mut output, b"\x1b[22J\x1b[HAFTER").await;
        assert!(archived.rows[0].as_str().starts_with("AFTER"));
        assert_eq!(archived.first_stable_row, done.first_stable_row + 1);
        session.input.send(Command::Scroll(1)).unwrap();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        assert!(session.frames.changed(archived.generation, deadline).await);
        let history = session.frames.load();
        assert_eq!(history.scroll_offset, 1);
        assert!(history.rows[0].as_str().starts_with("NEW"));
        assert!(history.rows[1].as_str().starts_with("AFTER"));
        let held = echoed(&session, &mut output, b"\x1b[?2026h\x1b[+T").await;
        assert_eq!(held.generation, archived.generation);
        assert_eq!(session.frames.load().generation, history.generation);
        let restored = echoed(&session, &mut output, b"\x1b[?2026l").await;
        assert_eq!(session.frames.load().scroll_offset, 0);
        assert_eq!(restored.first_stable_row, history.first_stable_row);
        assert!(restored.rows[0].as_str().starts_with("NEW"));
        assert!(restored.rows[1].as_str().starts_with("AFTER"));
        let vscode = echoed(
            &session,
            &mut output,
            b"\r\n\x1b]633;A\x07\x1b]633;P;Cwd=/tmp/work\\x20tree\x07$ \x1b]633;B\x07shown\r\n\
              \x1b]633;E;git\\x20status;fixture-nonce\x07\x1b]633;C\x07vscode-output\x1b]633;D;17\x07",
        ).await;
        assert_eq!(vscode.reported_directory.as_deref(), Some("file://127.0.0.1/tmp/work%20tree"));
        let command = vscode.command_history.back().unwrap();
        assert_eq!(command.command.as_deref(), Some("git status"));
        assert_eq!(command.exit_code, Some(17));
        assert_eq!(command.output.as_deref(), Ok("vscode-output"));
        let saved = echoed(&session, &mut output, b"\x1b]11;#123456\x07").await;
        assert_eq!(saved.pointer_shape, Some(wezterm_term::PointerShape::EastWest));
        let pushed = echoed(&session, &mut output, b"\x1b[#P").await;
        assert_eq!(pushed.generation, saved.generation);
        let unchanged = echoed(&session, &mut output, b"\x1b]21;background=red;background=#123456\x07").await;
        assert_eq!(unchanged.generation, saved.generation);
        let temporary = echoed(&session, &mut output, b"\x1b]21;background=#fedcba\x07").await;
        assert_ne!(temporary.palette, saved.palette);
        let held = echoed(&session, &mut output, b"\x1b[?2026h\x1b[#Q").await;
        assert_eq!(held.generation, temporary.generation);
        assert_eq!(held.palette, temporary.palette);
        let restored = echoed(&session, &mut output, b"\x1b[?2026l").await;
        assert_eq!(restored.generation, temporary.generation + 1);
        assert_eq!(restored.palette, saved.palette);
        drop(session);
        tokio::time::timeout(Duration::from_secs(2), server)
            .await
            .expect("server session did not close")
            .unwrap();
    })
    .await
    .expect("loopback SSH session timed out");
}

async fn verify_read_only(
    session: &Session,
    observed: &mut mpsc::UnboundedReceiver<Observed>,
    pid: Option<u32>,
) {
    use wezterm_term::{MouseButton, MouseEvent, MouseEventKind};
    let modes = b"\0sync:\x1b[?1049h\x1b[?1003h\x1b[?1006h\x1b[?2004h";
    let (reply, result) = tokio::sync::oneshot::channel();
    session
        .input
        .send(Command::Raw(modes.to_vec(), reply))
        .unwrap();
    result.await.unwrap().unwrap();
    assert_eq!(
        next(observed, session).await,
        Observed::Data(modes.to_vec())
    );
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    loop {
        let f = session.frames.load();
        if f.alternate && f.mouse_grabbed {
            break;
        }
        assert!(session.frames.changed(f.generation, deadline).await);
    }
    session.input.send(Command::SetReadOnly(true)).unwrap();
    for input in [
        Command::Key {
            key: KeyCode::Enter,
            modifiers: KeyModifiers::NONE,
            down: true,
            repeat: false,
        },
        Command::DetailedKey {
            key: KeyCode::Char('a'),
            details: Default::default(),
            modifiers: KeyModifiers::NONE,
            down: true,
            repeat: false,
        },
        Command::Text("text".into()),
        Command::Composed("変換".into()),
        Command::Paste("bracketed".into()),
        Command::Mouse(MouseEvent {
            kind: MouseEventKind::Press,
            button: MouseButton::Left,
            x: 1,
            y: 1,
            x_pixel_offset: 0,
            y_pixel_offset: 0,
            modifiers: KeyModifiers::NONE,
        }),
        Command::Wheel(-1, KeyModifiers::NONE),
    ] {
        session.input.send(input).unwrap();
    }
    let current = std::num::NonZeroU64::new(session.ssh_connection_generation().unwrap()).unwrap();
    for connection_generation in [None, Some(current)] {
        let reply = control::call(
            pid,
            &Request::SendText {
                pane: 7,
                data_base64: "eA==".into(),
                no_paste: true,
                connection_generation,
            },
        )
        .await
        .unwrap();
        assert!(!reply.ok && reply.error.unwrap().contains("read-only"));
    }
    session
        .input
        .send(Command::Resize(TerminalSize {
            cols: 113,
            rows: 37,
            ..Default::default()
        }))
        .unwrap();
    // Every blocked command preceded this resize; the server asks for a
    // terminal version after observing it, while the pane is still locked.
    assert_eq!(next(observed, session).await, Observed::Resize(113, 37));
    assert_eq!(
        next(observed, session).await,
        Observed::Data(format!("\x1bP>|w11term {}\x1b\\", env!("CARGO_PKG_VERSION")).into_bytes())
    );
    session.input.send(Command::SetReadOnly(false)).unwrap();
    session
        .input
        .send(Command::Composed("ready".into()))
        .unwrap();
    assert_eq!(
        next(observed, session).await,
        Observed::Data(b"ready".to_vec())
    );
}

async fn next(observed: &mut mpsc::UnboundedReceiver<Observed>, session: &Session) -> Observed {
    tokio::time::timeout(Duration::from_secs(3), observed.recv())
        .await
        .unwrap_or_else(|_| panic!("SSH event timed out: {}", session.frames.load().status))
        .expect("server event channel closed")
}
