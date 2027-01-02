//! Real SSH + SFTP packets, a temporary server filesystem, and the public CLI/pipe.
use russh::{Channel, ChannelId, server};
use russh_sftp::protocol::*;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use w11term::{
    control::{self, Pane, Registry, Request},
    options::{Authentication, Source, SshOptions},
    session::{Command, Session},
};

struct Peer {
    channels: HashMap<ChannelId, Channel<server::Msg>>,
    wire: Option<tokio::sync::mpsc::UnboundedSender<in_band_resize::Wire>>,
    keep_after_eof: HashSet<ChannelId>,
    #[cfg(feature = "ui-smoke")]
    scratchpad_checks: [Option<ChannelId>; 3],
    #[cfg(feature = "ui-smoke")]
    process_step: u64,
    #[cfg(feature = "ui-smoke")]
    withheld_session_open: Option<server::ChannelOpenHandle>,
    root: PathBuf,
    opens: Arc<AtomicUsize>,
    posix_entries: text_save::PosixEntries,
    reject: bool,
}

fn fixture_distro(root: &Path) -> &'static str {
    if root.join("ubuntu-linux-perf").exists() {
        "ubuntu-linux-perf"
    } else {
        "ubuntu"
    }
}

fn capture_probe_response(root: &Path, tool: &str, normal: impl Into<Vec<u8>>) -> Vec<u8> {
    if fs::read_to_string(root.join("missing-diagnostic-tool")).is_ok_and(|missing| missing == tool)
    {
        let distro = fixture_distro(root);
        return format!("w11term-{tool}-unavailable-v1\t{distro}\tapt-get\t0\n").into_bytes();
    }
    normal.into()
}

fn process_thread_ticks(root: &Path) -> (u64, u64) {
    let ticks = |name, default| {
        fs::read_to_string(root.join(name))
            .ok()
            .and_then(|value| value.trim().parse::<u64>().ok())
            .unwrap_or(default)
    };
    (
        ticks("profile-start-ticks", 7),
        ticks("thread-start-ticks", 8),
    )
}

fn syscall_thread_identity(root: &Path) -> String {
    let (process, thread) = process_thread_ticks(root);
    format!("{process}:thread:43:{thread}:fixture-identity")
}

fn trace_session_channel(root: &Path, event: &str, channel: ChannelId) -> anyhow::Result<()> {
    let trace = root.join("session-channel-trace");
    if trace.is_file() {
        fs::OpenOptions::new()
            .append(true)
            .open(trace)?
            .write_all(format!("{event} {channel}\n").as_bytes())?;
    }
    Ok(())
}

#[cfg(feature = "ui-smoke")]
fn trace_live_log(root: &Path, event: &str) -> anyhow::Result<()> {
    let mut trace = fs::OpenOptions::new()
        .append(true)
        .open(root.join("live-log-trace"))?;
    writeln!(trace, "{event}")?;
    Ok(())
}

#[cfg(feature = "ui-smoke")]
const PREVIOUS_JOURNAL_BOOT: &str = "9bad41f738254cc5b7e928eba53a1615";

#[cfg(feature = "ui-smoke")]
const INVOCATION_JOURNAL_FILTER: &str = concat!(
    " --system --unit='worker@canonical.service' -- _SYSTEMD_INVOCATION_ID=0123456789abcdef0123456789abcdef",
    " + OBJECT_SYSTEMD_INVOCATION_ID=0123456789abcdef0123456789abcdef",
    " + INVOCATION_ID=0123456789abcdef0123456789abcdef",
    " + USER_INVOCATION_ID=0123456789abcdef0123456789abcdef",
);

#[cfg(feature = "ui-smoke")]
const OLDER_INVOCATION: &str = "ffffffffffffffffffffffffffffffff";

#[cfg(feature = "ui-smoke")]
const CURRENT_INVOCATION: &str = "0123456789abcdef0123456789abcdef";

#[cfg(feature = "ui-smoke")]
fn fixture_invocation_unit(root: &Path) -> String {
    fs::read_to_string(root.join("invocation-journal-unit"))
        .unwrap_or_else(|_| "worker@canonical.service".into())
}

#[cfg(feature = "ui-smoke")]
fn invocation_fixture_severity(root: &Path, arguments: &str, id: &str) -> Option<&'static str> {
    let (_, expected) = INVOCATION_JOURNAL_FILTER.split_once(" -- ").unwrap();
    let (options, fields) = arguments.split_once(" -- ")?;
    if fields != expected.replace(CURRENT_INVOCATION, id) {
        return None;
    }
    let unit = format!(" --system --unit='{}'", fixture_invocation_unit(root));
    match options.strip_prefix(&unit)? {
        "" => Some(""),
        " --priority=warning" => Some("-warning"),
        " --priority=err" => Some("-error"),
        _ => None,
    }
}

#[cfg(feature = "ui-smoke")]
fn system_journal_fixture(root: &Path, command: &str, base: &str) -> Option<&'static str> {
    if !root.join("system-journal-mode").is_file() {
        return None;
    }
    let suffix = command.strip_prefix(base)?;
    match suffix {
        "" => Some(""),
        " --priority=warning" => Some("-warning"),
        " --priority=err" => Some("-error"),
        suffix if suffix.strip_prefix(" --priority=err --boot=") == Some(PREVIOUS_JOURNAL_BOOT) => {
            Some("-previous-error")
        }
        _ => None,
    }
}

#[cfg(feature = "ui-smoke")]
fn service_journal_severity(command: &str, base: &str) -> Option<&'static str> {
    match command.strip_prefix(base)? {
        " --priority=warning" => Some("-warning"),
        " --priority=err" => Some("-error"),
        _ => None,
    }
}

const PERF_DATA_FIXTURE: &[u8] = b"PERFILE2\0\xff\r\nraw perf fixture\0";
static CONTROL_PIPE_FIXTURE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
const SYSCALL_FIXTURE: &[u8] =
    b"720 1700000000.000001 openat(AT_FDCWD, \"missing\", O_RDONLY) = -1 ENOENT (No such file or directory) <0.000002>\n";

// Without -f, strace writes a bare timestamp rather than a PID prefix.
fn thread_syscall_fixture() -> &'static [u8] {
    SYSCALL_FIXTURE.strip_prefix(b"720 ").unwrap()
}

// Classic little-endian pcap, one captured packet with a four-byte payload.
const PCAP_FIXTURE: &[u8] = b"\xd4\xc3\xb2\xa1\x02\0\x04\0\0\0\0\0\0\0\0\0\xc0\0\0\0\x01\0\0\0\
    \x01\0\0\0\0\0\0\0\x04\0\0\0\x04\0\0\0\xab\xcd\xef\x01";

fn packet_ring_segment(slot: u8) -> Vec<u8> {
    let mut bytes = PCAP_FIXTURE.to_vec();
    *bytes.last_mut().unwrap() = slot + 10;
    bytes
}

fn packet_digest(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn packet_capture_ready(
    session: &mut server::Session,
    channel: ChannelId,
    reason: &str,
    bad_digest: bool,
    remote: &Path,
) -> anyhow::Result<()> {
    let rolling = remote.join("segment-0.pcap").is_file();
    let line = if rolling {
        let segments = [(1, 1), (2, 0)].map(|(sequence, slot)| {
            let bytes = packet_ring_segment(slot);
            json!({"sequence": sequence, "bytes": bytes.len(), "sha256": packet_digest(&bytes)})
        });
        let manifest = json!({"packets": 3, "segments": segments});
        format!("w11term-packet-ring-v1\t{reason}\t{manifest}\n")
    } else {
        let capture = fs::read(remote.join("capture.pcap"))?;
        let sha256 = if bad_digest {
            "0".repeat(64)
        } else {
            packet_digest(&capture)
        };
        format!(
            "w11term-packet-ready-v1\t{reason}\t{}\t{sha256}\n",
            capture.len()
        )
    };
    session.extended_data(
        channel,
        1,
        if rolling {
            b"3 packets captured\n3 packets received by filter\n0 packets dropped by kernel\n"
                .to_vec()
        } else {
            b"1 packet captured\n2 packets received by filter\n0 packets dropped by kernel\n"
                .to_vec()
        },
    )?;
    session.data(channel, line.into_bytes())?;
    Ok(())
}

fn hold_profile_for_stop(
    root: &Path,
    channel: ChannelId,
    raw: bool,
    response: &[u8],
) -> std::io::Result<bool> {
    if !root.join("profile-wait-for-stop").is_file() {
        return Ok(false);
    }
    let mut payload = Vec::new();
    if raw {
        payload.extend_from_slice(perf_data_header().as_bytes());
        payload.extend_from_slice(PERF_DATA_FIXTURE);
    }
    payload.extend_from_slice(response);
    fs::write(root.join(format!("profile-stop-{channel}")), payload)?;
    Ok(true)
}

fn perf_data_header() -> String {
    use sha2::{Digest, Sha256};
    let digest: String = Sha256::digest(PERF_DATA_FIXTURE)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!(
        "w11term-perf-data-v1\t{}\t{digest}\n",
        PERF_DATA_FIXTURE.len()
    )
}

fn set_fixture_modified(path: &std::path::Path, seconds: u64) -> std::time::SystemTime {
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::Storage::FileSystem::{FILE_FLAG_BACKUP_SEMANTICS, FILE_WRITE_ATTRIBUTES};

    let time = std::time::UNIX_EPOCH + Duration::from_secs(seconds);
    fs::OpenOptions::new()
        .access_mode(FILE_WRITE_ATTRIBUTES.0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(path)
        .unwrap()
        .set_modified(time)
        .unwrap();
    time
}

impl server::Handler for Peer {
    type Error = anyhow::Error;
    async fn auth_none(&mut self, _user: &str) -> anyhow::Result<server::Auth> {
        #[cfg(feature = "ui-smoke")]
        if self.root.join("authorized-key").is_file()
            || self.root.join("authorized-certificate").is_file()
        {
            return Ok(server::Auth::reject());
        }
        #[cfg(feature = "ui-smoke")]
        if self.root.join("authenticated-users").is_file() {
            writeln!(
                fs::OpenOptions::new()
                    .append(true)
                    .open(self.root.join("authenticated-users"))?,
                "{_user}"
            )?;
        }
        Ok(server::Auth::Accept)
    }
    #[cfg(feature = "ui-smoke")]
    async fn auth_publickey_offered(
        &mut self,
        _user: &str,
        offer: server::PublicKeyOffer<'_>,
    ) -> anyhow::Result<server::Auth> {
        let path = self.root.join("offered-key-trace");
        if path.is_file() {
            writeln!(
                fs::OpenOptions::new().append(true).open(path)?,
                "{}",
                offer.public_key.fingerprint(russh::keys::HashAlg::Sha256)
            )?;
        }
        Ok(server::Auth::Accept)
    }
    #[cfg(feature = "ui-smoke")]
    async fn auth_publickey(
        &mut self,
        _user: &str,
        key: server::VerifiedPublicKey<'_>,
    ) -> anyhow::Result<server::Auth> {
        let allowed = self.root.join("authorized-key");
        if !allowed.is_file() {
            return Ok(server::Auth::reject());
        }
        let expected = russh::keys::PublicKey::from_openssh(&fs::read_to_string(allowed)?)?;
        Ok(if key.public_key.key_data() == expected.key_data() {
            server::Auth::Accept
        } else {
            server::Auth::reject()
        })
    }
    #[cfg(feature = "ui-smoke")]
    async fn auth_openssh_certificate(
        &mut self,
        _user: &str,
        certificate: &russh::keys::Certificate,
    ) -> anyhow::Result<server::Auth> {
        let path = self.root.join("authorized-certificate");
        if !path.is_file() {
            return Ok(server::Auth::reject());
        }
        let expected = russh::keys::load_openssh_certificate(path)?;
        Ok(if *certificate == expected {
            server::Auth::Accept
        } else {
            server::Auth::reject()
        })
    }
    async fn channel_open_session(
        &mut self,
        channel: Channel<server::Msg>,
        reply: server::ChannelOpenHandle,
        _: &mut server::Session,
    ) -> anyhow::Result<()> {
        self.opens.fetch_add(1, Ordering::Relaxed);
        let id = channel.id();
        trace_session_channel(&self.root, "open", id)?;
        let gate = self.root.join("hold-session-open");
        while gate.is_file() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        #[cfg(feature = "ui-smoke")]
        if self.root.join("refuse-session-open").is_file() {
            reply
                .reject(russh::ChannelOpenFailure::AdministrativelyProhibited)
                .await;
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if self.root.join("withhold-session-open").is_file() {
            // Keep the SSH connection responsive while leaving the request unanswered.
            self.withheld_session_open = Some(reply);
            return Ok(());
        }
        self.channels.insert(id, channel);
        reply.accept().await;
        trace_session_channel(&self.root, "accepted", id)?;
        Ok(())
    }
    async fn channel_open_direct_tcpip(
        &mut self,
        channel: Channel<server::Msg>,
        host: &str,
        port: u32,
        origin: &str,
        origin_port: u32,
        reply: server::ChannelOpenHandle,
        _: &mut server::Session,
    ) -> anyhow::Result<()> {
        let trace = self.root.join("forward-trace");
        if trace.is_file() {
            writeln!(
                fs::OpenOptions::new().append(true).open(trace)?,
                "{host}:{port} {origin}:{origin_port}"
            )?;
        }
        let allowed = fs::read_to_string(self.root.join("forward-port"))
            .ok()
            .and_then(|s| s.trim().parse::<u16>().ok());
        let Some(target) = allowed.filter(|p| {
            host == "127.0.0.1"
                && u32::from(*p) == port
                && !self.root.join("forward-refuse").is_file()
        }) else {
            reply
                .reject(russh::ChannelOpenFailure::AdministrativelyProhibited)
                .await;
            return Ok(());
        };
        let Ok(mut socket) =
            tokio::net::TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, target)).await
        else {
            reply.reject(russh::ChannelOpenFailure::ConnectFailed).await;
            return Ok(());
        };
        self.keep_after_eof.insert(channel.id());
        reply.accept().await;
        tokio::spawn(async move {
            let _ = tokio::io::copy_bidirectional(&mut channel.into_stream(), &mut socket).await;
        });
        Ok(())
    }
    async fn pty_request(
        &mut self,
        c: ChannelId,
        _: &str,
        cols: u32,
        rows: u32,
        _: u32,
        _: u32,
        _: &[(russh::Pty, u32)],
        s: &mut server::Session,
    ) -> anyhow::Result<()> {
        #[cfg(feature = "ui-smoke")]
        if self.root.join("pty-trace").is_file() {
            writeln!(
                fs::OpenOptions::new()
                    .append(true)
                    .open(self.root.join("pty-trace"))?,
                "{c}"
            )?;
        }
        let grid_trace = self.root.join("pty-grid-trace");
        if cfg!(feature = "ui-smoke") && grid_trace.is_file() {
            writeln!(
                fs::OpenOptions::new().append(true).open(grid_trace)?,
                "{cols}x{rows}"
            )?;
        }
        s.channel_success(c)?;
        Ok(())
    }
    async fn window_change_request(
        &mut self,
        channel: ChannelId,
        cols: u32,
        rows: u32,
        width: u32,
        height: u32,
        session: &mut server::Session,
    ) -> anyhow::Result<()> {
        if let Some(wire) = &self.wire {
            let _ = wire.send(in_band_resize::Wire::Window(
                channel,
                [cols, rows, width, height],
            ));
        }
        if cfg!(feature = "ui-smoke")
            && self.root.join("keyboard-input.bin").exists()
            && !self.root.join("quiet-resize").exists()
        {
            if self.root.join("redraw-on-resize").is_file() {
                writeln!(
                    fs::OpenOptions::new()
                        .append(true)
                        .open(self.root.join("redraw-on-resize"))?,
                    "{cols}x{rows} pixels {width}x{height}"
                )?;
                // Readline redraws PS1 with a lone OSC 133 B. Report the PTY
                // width separately so the UI test can wait for this exact redraw.
                session.data(channel, b"\r\x1b[K\r$ \x1b]133;B\x07".as_slice())?;
                session.data(channel, format!("\x1b]2;redrawn-{cols}\x07").into_bytes())?;
            } else {
                session.data(
                    channel,
                    format!("\r\nssh-grid-{cols}x{rows}\r\n").into_bytes(),
                )?;
            }
        }
        Ok(())
    }
    async fn exec_request(
        &mut self,
        c: ChannelId,
        command: &[u8],
        s: &mut server::Session,
    ) -> anyhow::Result<()> {
        trace_session_channel(&self.root, "exec", c)?;
        #[cfg(feature = "ui-smoke")]
        if command == b"tui snapshot" && self.root.join("tui-idle.json").is_file() {
            let file = if self.root.join("tui-release").is_file() {
                "tui-active.json"
            } else {
                "tui-idle.json"
            };
            let snapshot = fs::read(self.root.join(file))?;
            // Signal only after choosing the sample so releasing the gate cannot
            // change an in-flight response.
            trace_session_channel(&self.root, "snapshot", c)?;
            s.channel_success(c)?;
            s.data(c, snapshot)?;
            s.exit_status_request(c, 0)?;
            s.eof(c)?;
            s.close(c)?;
            return Ok(());
        }
        if compose_follow_startup::respond(&self.root, command, c, s)? {
            return Ok(());
        }
        if docker_bounded_logs::respond(&self.root, command, c, s)? {
            return Ok(());
        }
        if recent_journal::respond(&self.root, command, c, s)? {
            return Ok(());
        }
        if command.starts_with(b"LC_ALL=C docker container logs --timestamps ")
            && let Ok(id) = fs::read_to_string(self.root.join("docker-log-streams-id"))
        {
            if command == format!(
                "LC_ALL=C docker container logs --timestamps --since=2026-01-01T00:05:00Z --until=2026-01-01T00:09:59.999999999Z -- {id}"
            ).as_bytes() {
                s.channel_success(c)?;
                s.data(c, b"first stdout line\nlast stdout ".to_vec())?;
                s.extended_data(c, 1, b"middle stderr line\n".to_vec())?;
                s.data(c, b"line\nstdout tail".to_vec())?;
                s.extended_data(c, 1, b"stderr tail".to_vec())?;
                s.exit_status_request(c, 0)?;
            } else if command
                == format!("LC_ALL=C docker container logs --timestamps --tail=200 -- {id}")
                    .as_bytes()
            {
                s.channel_success(c)?;
                s.extended_data(c, 1, b"fixture Docker ".to_vec())?;
                s.data(c, b"unrelated stdout\n".to_vec())?;
                s.extended_data(c, 1, b"permission denied".to_vec())?;
                s.exit_status_request(c, 7)?;
            } else {
                s.channel_failure(c)?;
                return Ok(());
            }
            s.eof(c)?;
            s.close(c)?;
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if command.starts_with(b"/bin/sh -c '# w11term-health-systemd-timer-control-v1")
            && let Ok(mode) = fs::read_to_string(self.root.join("timer-control-mode"))
        {
            let Some(verb) = ["start", "stop", "restart", "enable", "disable"].into_iter().find(|verb| {
                command.ends_with(format!(
                    " w11term-health-systemd-timer-control 'cache-refresh.timer' {verb} 'cache.service'"
                ).as_bytes())
            }) else {
                s.channel_failure(c)?;
                return Ok(());
            };
            writeln!(
                fs::OpenOptions::new()
                    .append(true)
                    .open(self.root.join("timer-control-trace"))?,
                "{c} {verb}"
            )?;
            s.channel_success(c)?;
            if mode == "retarget" {
                s.extended_data(
                    c,
                    1,
                    b"The units activated by this timer changed. Refresh timer details.\n".to_vec(),
                )?;
                s.exit_status_request(c, 1)?;
                s.eof(c)?;
                s.close(c)?;
                return Ok(());
            }
            let root = self.root.clone();
            let handle = s.handle();
            tokio::spawn(async move {
                if mode == "hold"
                    && tokio::time::timeout(Duration::from_secs(12), async {
                        while !root.join("timer-control-release").is_file() {
                            tokio::time::sleep(Duration::from_millis(20)).await;
                        }
                    })
                    .await
                    .is_err()
                {
                    return;
                }
                if mode != "no-status" {
                    let details = root.join("systemd-timer-details-output");
                    let inventory = root.join("systemd-timers-output");
                    let marker = "\n--w11term-timer-properties--\n";
                    let changed = (|| -> anyhow::Result<()> {
                        let before = fs::read_to_string(&details)?;
                        if matches!(verb, "enable" | "disable") {
                            let (previous, selected) = if verb == "enable" {
                                ("disabled", "enabled")
                            } else {
                                ("enabled", "disabled")
                            };
                            let files = root.join("systemd-timer-files-output");
                            let listing = fs::read_to_string(&files)?;
                            fs::write(
                                details,
                                before.replace(
                                    &format!("UnitFileState={previous}\n"),
                                    &format!("UnitFileState={selected}\n"),
                                ),
                            )?;
                            fs::write(
                                files,
                                listing.replace(
                                    &format!("cache-refresh.timer {previous} "),
                                    &format!("cache-refresh.timer {selected} "),
                                ),
                            )?;
                            return Ok(());
                        }
                        let (_, properties) = before.split_once(marker).unwrap();
                        let after = properties.replace(
                            "ActiveState=active\nSubState=waiting",
                            "ActiveState=inactive\nSubState=dead",
                        );
                        fs::write(
                            details,
                            format!("[]{marker}{after}Triggers=cache.service\n"),
                        )?;
                        let mut rows: Vec<serde_json::Value> =
                            serde_json::from_slice(&fs::read(&inventory)?)?;
                        rows.retain(|row| row["unit"] != "cache-refresh.timer");
                        fs::write(inventory, serde_json::to_vec(&rows)?)?;
                        Ok(())
                    })();
                    if changed.is_ok() {
                        let _ = handle.exit_status_request(c, 0).await;
                    }
                }
                let _ = handle.eof(c).await;
                let _ = handle.close(c).await;
            });
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if command.starts_with(b"/bin/sh -c '# w11term-health-systemd-service-enablement-v1")
            && let Ok(mode) = fs::read_to_string(self.root.join("service-enablement-mode"))
        {
            let scope = "w11term-health-systemd-service-enablement";
            let canonical = "'worker@canonical.service'";
            let file = "'/etc/systemd/system/worker@.service'";
            let Some((selected, verb)) =
                [("'worker@demo.service'", "disable"), (canonical, "enable")]
                    .into_iter()
                    .find(|(selected, verb)| {
                        command.ends_with(
                            format!(" {scope} {selected} {canonical} {file} {verb}").as_bytes(),
                        )
                    })
            else {
                s.channel_failure(c)?;
                return Ok(());
            };
            writeln!(
                fs::OpenOptions::new()
                    .append(true)
                    .open(self.root.join("service-enablement-trace"))?,
                "{c} {selected} {canonical} {file} {verb}"
            )?;
            s.channel_success(c)?;
            if mode == "retargeted" {
                s.extended_data(
                    c,
                    1,
                    b"The reviewed service identity changed. Refresh service details.\n".to_vec(),
                )?;
                s.exit_status_request(c, 1)?;
            } else {
                let state = if verb == "disable" {
                    fs::write(self.root.join("service-enablement-alias-removed"), [])?;
                    "disabled"
                } else {
                    "enabled"
                };
                fs::write(
                    self.root.join("service-details-output"),
                    format!(
                        "Id=worker@canonical.service\nNames=worker@canonical.service\nDescription=Demo worker\nLoadState=loaded\nActiveState=inactive\nSubState=dead\nUnitFileState={state}\nFragmentPath=/etc/systemd/system/worker@.service\n"
                    ),
                )?;
                fs::write(
                    self.root.join("services-output"),
                    format!(
                        "w11term-systemd-services-v1\nloaded\nworker@canonical.service loaded inactive dead Demo worker\nsshd.service loaded active running SSH server\ninstalled\nworker@canonical.service {state} enabled\nend\n"
                    ),
                )?;
                s.exit_status_request(c, 0)?;
            }
            s.eof(c)?;
            s.close(c)?;
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if let Ok(mode) = fs::read_to_string(self.root.join("service-control-mode"))
            && let Some(command) = std::str::from_utf8(command)
                .ok()
                .filter(|command| command.starts_with("LC_ALL=C SYSTEMD_COLORS=0 systemctl "))
        {
            let mut trace = fs::OpenOptions::new()
                .append(true)
                .open(self.root.join("service-control-trace"))?;
            writeln!(trace, "{c} {command}")?;
            let Some(verb) = ["start", "stop", "restart"].into_iter().find(|verb| {
                command == format!("LC_ALL=C SYSTEMD_COLORS=0 systemctl --system --no-ask-password --no-pager {verb} -- 'worker@demo.service'")
            }) else {
                s.channel_failure(c)?;
                return Ok(());
            };
            s.channel_success(c)?;
            if mode == "denied" {
                s.extended_data(c, 1, b"Access denied by the service manager\n".to_vec())?;
                s.exit_status_request(c, 1)?;
                s.eof(c)?;
                s.close(c)?;
                return Ok(());
            }
            let root = self.root.clone();
            let handle = s.handle();
            tokio::spawn(async move {
                if mode == "hold"
                    && tokio::time::timeout(Duration::from_secs(12), async {
                        while !root.join("service-control-release").is_file() {
                            tokio::time::sleep(Duration::from_millis(20)).await;
                        }
                    })
                    .await
                    .is_err()
                {
                    return;
                }
                let status = if verb == "stop" {
                    "inactive dead"
                } else {
                    "active running"
                };
                let contents = format!(
                    "w11term-systemd-services-v1\nloaded\nworker@demo.service loaded {status} Demo worker\nsshd.service loaded active running SSH server\ninstalled\nworker@demo.service enabled enabled\nend\n"
                );
                if fs::write(root.join("services-output"), contents).is_ok() && mode != "no-status"
                {
                    let _ = handle.exit_status_request(c, 0).await;
                }
                let _ = handle.eof(c).await;
                let _ = handle.close(c).await;
            });
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if self.root.join("live-log-trace").is_file()
            && let Ok(command) = std::str::from_utf8(command)
            && command.starts_with("exec env LC_ALL=C ")
            && (!command.starts_with("exec env LC_ALL=C docker events ")
                || self.root.join("wait-for-log").is_file())
        {
            let docker = command.contains("docker container logs ");
            if self.root.join("wait-for-log").is_file() {
                let journal = "exec env LC_ALL=C SYSTEMD_COLORS=0 SYSTEMD_URLIFY=0 journalctl --no-pager --quiet --output=short-iso --lines=0 --follow --system";
                if command.starts_with("exec env LC_ALL=C docker events ") {
                    let projection: String = include_str!("../src/ssh/health/docker/events.gotmpl")
                        .lines()
                        .map(str::trim)
                        .collect();
                    if command != format!("exec env LC_ALL=C docker events --format '{projection}'")
                    {
                        s.channel_failure(c)?;
                        return Ok(());
                    }
                    s.channel_success(c)?;
                    if self.root.join("docker-cli-missing").is_file() {
                        s.extended_data(
                            c,
                            1,
                            b"env: 'docker': No such file or directory\n".to_vec(),
                        )?;
                        s.exit_status_request(c, 127)?;
                        s.eof(c)?;
                        s.close(c)?;
                        return Ok(());
                    }
                    let event = |name: &str, service: &str, action: &str| {
                        format!(
                            "{}\n",
                            serde_json::json!({
                                "kind":"container", "action":action, "id":"a".repeat(64), "scope":"local",
                                "name":name,"compose_project":"demo","compose_service":service,
                                "time":1782864310, "time_nano":1782864310375000000i64, "exit_code":"137"
                            })
                        )
                    };
                    s.extended_data(c, 1, event("diagnostic", "api", "die").into_bytes())?;
                    s.data(
                        c,
                        [
                            event("other", "db", "die"),
                            event("first", "api", "die"),
                            event("second", "api", "die"),
                            event("gone", "api", "destroy"),
                        ]
                        .concat()
                        .into_bytes(),
                    )?;
                } else if command == format!("{journal} --priority=warning") {
                    s.channel_success(c)?;
                    s.data(
                        c,
                        b"Starting\n2026-07-01T00:05:04+0000 app: deployed 42\napp: deployed 43\n"
                            .to_vec(),
                    )?;
                } else if command == journal {
                    s.channel_success(c)?;
                } else if command
                    == format!(
                        "exec env LC_ALL=C docker container logs --timestamps --tail=0 --follow -- {}",
                        "a".repeat(64)
                    )
                {
                    s.channel_success(c)?;
                    s.extended_data(
                        c,
                        1,
                        b"ready CLI diagnostic\n2026-07-01T00:05:06.000000003Z Ready container\n"
                            .to_vec(),
                    )?;
                } else {
                    s.channel_failure(c)?;
                    return Ok(());
                }
                // Only streams left open need a client TERM and close.
                trace_live_log(&self.root, &format!("follow {c} {command}"))?;
                return Ok(());
            }
            let invocation = command
                .strip_prefix(
                    "exec env LC_ALL=C SYSTEMD_COLORS=0 SYSTEMD_URLIFY=0 journalctl --no-pager --quiet --output=short-iso --lines=200 --follow",
                )
                .and_then(|arguments| invocation_fixture_severity(&self.root, arguments, CURRENT_INVOCATION))
                .filter(|severity| self.root.join(format!("live-log-invocation{severity}-output")).is_file());
            let system = system_journal_fixture(
                &self.root,
                command,
                "exec env LC_ALL=C SYSTEMD_COLORS=0 SYSTEMD_URLIFY=0 journalctl --no-pager --quiet --output=short-iso --lines=200 --follow --system",
            );
            let kernel = self.root.join("live-log-kernel-output").is_file()
                && command
                    == "exec env LC_ALL=C SYSTEMD_COLORS=0 SYSTEMD_URLIFY=0 journalctl --no-pager --quiet --output=short-iso --lines=200 --follow --system --priority=err -- _TRANSPORT=kernel";
            let service_follow = "exec env LC_ALL=C SYSTEMD_COLORS=0 SYSTEMD_URLIFY=0 journalctl --no-pager --quiet --output=short-iso --lines=200 --follow --unit='worker@demo.service'";
            let service_severity =
                service_journal_severity(command, service_follow).filter(|severity| {
                    self.root
                        .join(format!("live-log{severity}-output"))
                        .is_file()
                });
            let exact = if docker {
                let selected = fs::read_to_string(self.root.join("docker-id"))?;
                command
                    == format!(
                        "exec env LC_ALL=C docker container logs --timestamps --tail=200 --follow -- {selected}"
                    )
            } else {
                command == service_follow
                    || service_severity.is_some()
                    || system.is_some()
                    || invocation.is_some()
                    || kernel
            };
            trace_live_log(&self.root, &format!("follow {c} {command}"))?;
            if !exact {
                s.channel_failure(c)?;
                return Ok(());
            }
            s.channel_success(c)?;
            let handle = s.handle();
            let root = self.root.clone();
            tokio::spawn(async move {
                let suffix = invocation.map_or_else(
                    || system.or(service_severity).unwrap_or_default().to_owned(),
                    |severity| format!("-invocation{severity}"),
                );
                let output = if kernel {
                    root.join("live-log-kernel-output")
                } else {
                    root.join(format!("live-log{suffix}-output"))
                };
                // A reader can pause and resume several times before the
                // sidebar stops following. Keep feeding it until channel
                // close, with a backstop for an abandoned UI test.
                let _ = tokio::time::timeout(Duration::from_secs(120), async {
                    let mut sent = 0;
                    if docker {
                        handle
                            .extended_data(c, 1, b"docker follow stderr\n".to_vec())
                            .await
                            .ok()?;
                    }
                    loop {
                        if fs::read_to_string(root.join("live-log-trace")).is_ok_and(|trace| {
                            trace.lines().any(|line| line == format!("close {c}"))
                        }) {
                            return Some(());
                        }
                        if let Ok(bytes) = fs::read(&output)
                            && bytes.len() > sent
                        {
                            handle.data(c, bytes[sent..].to_vec()).await.ok()?;
                            sent = bytes.len();
                        }
                        tokio::time::sleep(Duration::from_millis(15)).await;
                    }
                })
                .await;
            });
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if let Some((_, arguments)) = std::str::from_utf8(command)
            .ok()
            .filter(|command| command.starts_with("/bin/bash -c '# w11term-health-disk-v1"))
            .and_then(|command| command.rsplit_once(" w11term-health-disk "))
            && let Ok(mode) = fs::read_to_string(self.root.join("disk-mode"))
        {
            let (mount, argument) = arguments.split_once(' ').unwrap();
            let (argument, device) = argument
                .split_once(' ')
                .map_or((argument, None), |(path, device)| (path, Some(device)));
            let encoded = argument
                .strip_prefix('\'')
                .unwrap()
                .strip_suffix('\'')
                .unwrap();
            let mut directory = Vec::new();
            let (chunks, remainder) = encoded.as_bytes().as_chunks::<5>();
            anyhow::ensure!(remainder.is_empty(), "invalid fixture path");
            for chunk in chunks {
                anyhow::ensure!(chunk.starts_with(b"\\0"), "invalid fixture octal byte");
                directory.push(u8::from_str_radix(std::str::from_utf8(&chunk[2..])?, 8)?);
            }
            let directory = String::from_utf8(directory)?;
            let (device, operation) = device
                .and_then(|args| args.split_once(' '))
                .map_or((device, "scan"), |(id, operation)| (Some(id), operation));
            let device = device.filter(|arg| *arg != "''");
            let device = device.map_or_else(String::new, |device| format!(" device={device}"));
            writeln!(
                fs::OpenOptions::new()
                    .append(true)
                    .open(self.root.join("disk-trace"))?,
                "{operation} {c} {mount} {directory}{device}"
            )?;
            let header = b"w11term-health-disk-v1\0".as_slice();
            let payload = match (mount, directory.as_str(), operation) {
                ("1", "/", "inodes") => b"w11term-health-inodes-v1\0\0disk-end=timeout\0".to_vec(),
                ("1", "/", "inodes extended") => [
                    b"w11term-health-inodes-v1\0".as_slice(),
                    b"980\t/var\0",
                    b"1024\t/\0",
                    b"\0disk-end=complete\0",
                ]
                .concat(),
                ("1", "/", "scan") => [
                    header,
                    b"1073741824\t/opt\0",
                    b"2147483648\t/\0",
                    b"\0disk-end=complete\0",
                ]
                .concat(),
                ("22", "/data archive", "inodes") => [
                    b"w11term-health-inodes-v1\0".as_slice(),
                    b"22\t/data archive/logs\0",
                    b"1001\t/data archive/media\0",
                    b"1024\t/data archive\0",
                    b"\0disk-end=complete\0",
                ]
                .concat(),
                ("22", "/data archive/logs", "inodes") => [
                    b"w11term-health-inodes-v1\0".as_slice(),
                    b"1\t/data archive/logs/old\0",
                    b"\0disk-end=partial\0",
                ]
                .concat(),
                ("22", "/data archive/logs", "files") => [
                    b"w11term-health-files-v1\0device=93\0".as_slice(),
                    b"93\t0\t1073741824\t/data archive/logs/sparse.data\0",
                    b"93\t8192\t4194304\t/data archive/logs/access.log\0",
                    b"94\t16384\t8388608\t/data archive/logs/foreign\0",
                    b"\0disk-end=partial\0",
                ]
                .concat(),
                ("22", "/data archive", "scan") => [
                    header,
                    b"2147483648\t/data archive/media\0",
                    b"3221225472\t/data archive/logs\0",
                    b"5368709120\t/data archive\0",
                    b"\0disk-end=complete\0",
                ]
                .concat(),
                ("22", "/data archive/logs", "scan") => [
                    header,
                    b"4096\t/data archive/logs/old\0",
                    b"\0disk-end=partial\0",
                ]
                .concat(),
                _ => anyhow::bail!("unexpected disk scan target {mount} {directory}"),
            };
            s.channel_success(c)?;
            let handle = s.handle();
            let release = self.root.join("disk-release");
            tokio::spawn(async move {
                if mode == "hold"
                    && tokio::time::timeout(Duration::from_secs(12), async {
                        while !release.is_file() {
                            tokio::time::sleep(Duration::from_millis(20)).await;
                        }
                    })
                    .await
                    .is_err()
                {
                    return;
                }
                let _ = handle.data(c, payload).await;
                let _ = handle.exit_status_request(c, 0).await;
                let _ = handle.eof(c).await;
                let _ = handle.close(c).await;
            });
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if let Ok(expected) = fs::read(self.root.join("journal-services-command"))
            && command.starts_with(b"LC_ALL=C SYSTEMD_COLORS=0 SYSTEMD_URLIFY=0 journalctl --system --no-pager --quiet --reverse --output=json ")
        {
            writeln!(
                fs::OpenOptions::new()
                    .append(true)
                    .open(self.root.join("journal-services-trace"))?,
                "{c} {}",
                String::from_utf8_lossy(command)
            )?;
            let Some(window) = expected
                .split(|&byte| byte == b'\n')
                .position(|line| line.strip_suffix(b"\r").unwrap_or(line) == command)
            else {
                s.channel_failure(c)?;
                return Ok(());
            };
            let output = match fs::read(self.root.join(format!("journal-services-output-{window}"))) {
                Ok(output) => output,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    fs::read(self.root.join("journal-services-output"))?
                }
                Err(error) => return Err(error.into()),
            };
            s.channel_success(c)?;
            s.data(c, output)?;
            s.exit_status_request(c, 0)?;
            s.eof(c)?;
            s.close(c)?;
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if self.root.join("kernel-journal-trace").is_file()
            && let Ok(command) = std::str::from_utf8(command)
            && let Some(query) = command
                .strip_prefix("LC_ALL=C SYSTEMD_COLORS=0 SYSTEMD_URLIFY=0 journalctl --no-pager --quiet --output=short-iso ")
                .and_then(|query| query.strip_suffix(" -- _TRANSPORT=kernel"))
        {
            writeln!(
                fs::OpenOptions::new().append(true).open(self.root.join("kernel-journal-trace"))?,
                "{c} {query}"
            )?;
            let record = match query {
                "--lines=200 --system" => "kernel: nvme controller reset",
                "--lines=200 --system --priority=err" => "kernel: recent out-of-memory error",
                query if query == format!("--lines=200 --system --priority=err --boot={PREVIOUS_JOURNAL_BOOT}") => {
                    "kernel: previous boot out-of-memory error"
                }
                query if query == format!("--since=@1782864300 --until=@1782864599.999999 --system --priority=err --boot={PREVIOUS_JOURNAL_BOOT}") => {
                    "kernel: historical out-of-memory error"
                }
                _ => {
                    s.channel_failure(c)?;
                    return Ok(());
                }
            };
            s.channel_success(c)?;
            s.data(c, format!("2026-07-01T00:05:01+0000 {record}\n").into_bytes())?;
            s.exit_status_request(c, 0)?;
            s.eof(c)?;
            s.close(c)?;
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if self.root.join("timer-capture-trace").is_file()
            && let Ok(command) = std::str::from_utf8(command)
            && let Some(query) = command.strip_prefix(
                "LC_ALL=C SYSTEMD_COLORS=0 SYSTEMD_URLIFY=0 journalctl --no-pager --quiet --output=short-iso ",
            )
            && let Some((window, filter)) = query.split_once(" --system --unit='cache-refresh.timer'")
        {
            let record = match (window, filter) {
                ("--lines=200", suffix) if suffix == format!(" --priority=warning --boot={PREVIOUS_JOURNAL_BOOT}") => {
                    "2026-11-01T08:55:00+0000 timer entered waiting state\n"
                }
                ("--since=@1793521800 --until=@1793525399.999999", suffix)
                    if suffix == format!(" --priority=err --boot={PREVIOUS_JOURNAL_BOOT}") =>
                {
                    "2026-11-01T08:50:00+0000 timer failed to schedule\n"
                }
                _ => {
                    s.channel_failure(c)?;
                    return Ok(());
                }
            };
            writeln!(
                fs::OpenOptions::new().append(true).open(self.root.join("timer-capture-trace"))?,
                "{c} {query}"
            )?;
            s.channel_success(c)?;
            s.data(c, record.as_bytes().to_vec())?;
            s.exit_status_request(c, 0)?;
            s.eof(c)?;
            s.close(c)?;
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if let Ok(mode) = fs::read_to_string(self.root.join("log-history-mode"))
            && let Ok(command) = std::str::from_utf8(command)
            && command.contains(" --since=")
        {
            writeln!(
                fs::OpenOptions::new()
                    .append(true)
                    .open(self.root.join("log-history-trace"))?,
                "{c} {command}"
            )?;
            if mode == "docker-windows" {
                let expected = fs::read_to_string(self.root.join("log-history-docker-windows"))?;
                let Some(index) = expected.lines().position(|expected| expected == command) else {
                    s.channel_failure(c)?;
                    return Ok(());
                };
                let stdout =
                    fs::read(self.root.join(format!("log-history-docker-{index}-stdout")))?;
                let stderr =
                    fs::read(self.root.join(format!("log-history-docker-{index}-stderr")))?;
                s.channel_success(c)?;
                s.data(c, stdout)?;
                s.extended_data(c, 1, stderr)?;
                s.exit_status_request(c, 0)?;
                s.eof(c)?;
                s.close(c)?;
                return Ok(());
            }
            let command_windows = (mode == "command-window")
                .then(|| fs::read_to_string(self.root.join("log-history-command-windows")).ok())
                .flatten();
            let mut windows = command_windows.as_deref().unwrap_or_default().lines();
            let journal_window = windows.next();
            let docker_window = windows.next();
            let docker_entry = windows.next().map(str::to_owned);
            let docker = fs::read_to_string(self.root.join("docker-id")).is_ok_and(|id| {
                command == format!(
                    "LC_ALL=C docker container logs --timestamps --since=2026-01-01T00:05:00Z --until=2026-01-01T00:09:59.999999999Z -- {id}"
                ) || docker_window.is_some_and(|window| {
                    command == format!("LC_ALL=C docker container logs --timestamps {window} -- {id}")
                })
            });
            let journal_prefix = "LC_ALL=C SYSTEMD_COLORS=0 SYSTEMD_URLIFY=0 journalctl --no-pager --quiet --output=short-iso";
            let command_journal = journal_window.is_some_and(|window| {
                command == format!("{journal_prefix} {window} --unit='worker@demo.service'")
            });
            let preset_journal = mode == "presets"
                && command
                    .strip_prefix("LC_ALL=C SYSTEMD_COLORS=0 SYSTEMD_URLIFY=0 journalctl --no-pager --quiet --output=short-iso --since=@")
                    .and_then(|options| options.strip_suffix(".999999 --unit='worker@demo.service'"))
                    .and_then(|options| options.split_once(" --until=@"))
                    .is_some_and(|(from, through)| {
                        matches!((from.parse::<i64>(), through.parse::<i64>()),
                            (Ok(from), Ok(through)) if from >= 0 && from <= through)
                    });
            let repeated_window = "LC_ALL=C SYSTEMD_COLORS=0 SYSTEMD_URLIFY=0 journalctl --no-pager --quiet --output=short-iso --since=@1793521800 --until=@1793525399.999999 --unit='worker@demo.service'";
            let repeated_hour = mode == "repeated-hour"
                && (command == repeated_window
                    || command == format!("{repeated_window} --boot={PREVIOUS_JOURNAL_BOOT}")
                    || command
                        == format!(
                            "{repeated_window} --priority=err --boot={PREVIOUS_JOURNAL_BOOT}"
                        ));
            let journal = preset_journal
                || command_journal
                || repeated_hour
                || command
                    == "LC_ALL=C SYSTEMD_COLORS=0 SYSTEMD_URLIFY=0 journalctl --no-pager --quiet --output=short-iso --since=@1782864300 --until=@1782864599.999999 --unit='worker@demo.service'";
            let system = system_journal_fixture(
                &self.root,
                command,
                "LC_ALL=C SYSTEMD_COLORS=0 SYSTEMD_URLIFY=0 journalctl --no-pager --quiet --output=short-iso --since=@1782864300 --until=@1782864599.999999 --system",
            );
            let fixture_window = (mode == "journal-windows")
                .then(|| fs::read_to_string(self.root.join("log-history-journal-windows")).ok())
                .flatten()
                .and_then(|windows| {
                    let suffix = command.strip_prefix(journal_prefix)?.strip_prefix(' ')?;
                    windows.lines().position(|window| window == suffix)
                });
            let fixture_output = fixture_window.and_then(|index| {
                fs::read(
                    self.root
                        .join(format!("log-history-journal-window-{index}")),
                )
                .ok()
            });
            let command_system = journal_window
                .is_some_and(|window| command == format!("{journal_prefix} {window} --system"));
            let oom_range = mode == "oom-window"
                && fs::read_to_string(self.root.join("oom-journal-boot")).is_ok_and(|boot| {
                    let suffix = format!(".999999 --system --boot={boot} -- _TRANSPORT=kernel");
                    command
                        .strip_prefix(journal_prefix)
                        .and_then(|query| query.strip_prefix(" --since=@"))
                        .and_then(|query| query.strip_suffix(&suffix))
                        .and_then(|query| query.split_once(" --until=@"))
                        .is_some_and(|(from, until)| {
                            matches!(
                                (from.parse::<i64>(), until.parse::<i64>()),
                                (Ok(from), Ok(until)) if from > 0 && from <= until
                            )
                        })
                });
            if !docker
                && !journal
                && system.is_none()
                && !command_system
                && !oom_range
                && fixture_window.is_none()
            {
                s.channel_failure(c)?;
                return Ok(());
            }
            s.channel_success(c)?;
            let handle = s.handle();
            tokio::spawn(async move {
                if mode == "overflow" {
                    const CHUNK: usize = 64 * 1024;
                    for _ in 0..=w11term::ssh::health::LOG_RANGE_MAX_BYTES / CHUNK {
                        if handle.data(c, vec![b'x'; CHUNK]).await.is_err() {
                            return;
                        }
                    }
                } else if oom_range {
                    let _ = handle
                        .data(
                            c,
                            b"kernel: memory: usage 49152kB, limit 49152kB, failcnt 15\n\
                              kernel: swap: usage 0kB, limit 0kB, failcnt 2\n\
                              kernel: Memory cgroup stats for /system.slice:\n\
                              kernel: oom-kill:constraint=CONSTRAINT_MEMCG,oom_memcg=/system.slice,task_memcg=/system.slice/fixture.service,task=fixture,pid=891,uid=0\n\
                              kernel: Memory cgroup out of memory: Killed process 891 (fixture) total-vm:8192kB, anon-rss:1024kB, file-rss:0kB, shmem-rss:0kB, UID:0\n"
                                .to_vec(),
                        )
                        .await;
                } else if command_system || command_journal || fixture_window.is_some() {
                    let _ = handle
                        .data(
                            c,
                            fixture_output
                                .unwrap_or_else(|| b"command window journal event\n".to_vec()),
                        )
                        .await;
                } else if docker && mode == "command-window" {
                    let entry =
                        docker_entry.unwrap_or_else(|| "command window docker stderr".into());
                    let _ = handle
                        .extended_data(c, 1, format!("{entry}\n").into_bytes())
                        .await;
                } else if docker {
                    let _ = handle
                        .data(
                            c,
                            b"2026-01-01T00:05:00.000000000Z historical docker stdout\n".to_vec(),
                        )
                        .await;
                    let _ = handle
                        .extended_data(
                            c,
                            1,
                            b"2026-01-01T00:09:59.999999999Z historical docker stderr\n".to_vec(),
                        )
                        .await;
                    if mode == "large" {
                        let batch = b"Historical output with enough data to span the original response limit and many pages.\n"
                            .repeat(250);
                        for _ in 0..80 {
                            if handle.data(c, batch.clone()).await.is_err() {
                                return;
                            }
                        }
                        let _ = handle
                            .data(
                                c,
                                b"2026-01-01T00:09:59.999999999Z historical docker final marker\n"
                                    .to_vec(),
                            )
                            .await;
                    }
                } else if let Some(severity) = system {
                    let error = if severity == "-previous-error" {
                        "2026-07-01T00:05:01+0000 kernel: historical previous boot error\n"
                    } else {
                        "2026-07-01T00:05:01+0000 kernel: historical system event\n"
                    };
                    let _ = handle.data(c, error.as_bytes().to_vec()).await;
                    if severity.is_empty() {
                        let _ = handle
                            .data(
                                c,
                                b"2026-07-01T00:05:03+0000 sshd[22]: historical system login\n"
                                    .to_vec(),
                            )
                            .await;
                    }
                } else if repeated_hour {
                    let _ = handle
                        .data(
                            c,
                            b"2026-11-01T08:50:00+0000 historical service event\n".to_vec(),
                        )
                        .await;
                } else if preset_journal {
                    let _ = handle.data(c, b"preset journal result\n".to_vec()).await;
                } else {
                    let _ = handle
                        .data(
                            c,
                            b"2026-07-01T00:05:03+0000 historical journal record\n".to_vec(),
                        )
                        .await;
                }
                let _ = handle.exit_status_request(c, 0).await;
                let _ = handle.eof(c).await;
                let _ = handle.close(c).await;
            });
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if command.starts_with(b"/bin/sh -c '# w11term-health-docker-restart-policy-v1")
            && let Ok(mode) = fs::read_to_string(self.root.join("docker-restart-mode"))
        {
            let id = fs::read_to_string(self.root.join("docker-id"))?;
            let scope = "w11term-health-docker-restart-policy";
            let expected = if mode == "stale" {
                "no"
            } else {
                "unless-stopped"
            };
            let suffix = format!(" {scope} {id} '{id} false {expected} 0' on-failure:3");
            if !command.ends_with(suffix.as_bytes()) {
                s.channel_failure(c)?;
                return Ok(());
            }
            writeln!(
                fs::OpenOptions::new()
                    .append(true)
                    .open(self.root.join("docker-restart-trace"))?,
                "{c} {id} {expected} 0 on-failure:3"
            )?;
            let path = self.root.join("docker-inspect");
            let mut details: serde_json::Value = serde_json::from_slice(&fs::read(&path)?)?;
            s.channel_success(c)?;
            if mode == "stale" {
                details["restart_policy"] = "unless-stopped".into();
                fs::write(path, serde_json::to_vec(&details)?)?;
                s.extended_data(
                    c,
                    1,
                    b"The container or its restart policy changed. Refresh container details.\n"
                        .to_vec(),
                )?;
                s.exit_status_request(c, 1)?;
            } else {
                details["restart_policy"] = "on-failure".into();
                details["restart_max_retries"] = 3.into();
                fs::write(path, serde_json::to_vec(&details)?)?;
                s.exit_status_request(c, 0)?;
            }
            s.eof(c)?;
            s.close(c)?;
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if let Ok(mode) = fs::read_to_string(self.root.join("docker-control-mode"))
            && let Ok(command) = std::str::from_utf8(command)
            && command.starts_with("actual=$(LC_ALL=C docker container inspect ")
        {
            let selected = fs::read_to_string(self.root.join("docker-id"))?;
            let Some(verb) = ["start", "stop", "restart"].into_iter().find(|verb| {
                command == format!(
                    "actual=$(LC_ALL=C docker container inspect --format '{{{{.Id}}}}' -- {selected}) || exit $?\n\
                     if [ \"$actual\" != '{selected}' ]; then\n\
                     printf '%s\\n' 'Docker no longer reports the reviewed container ID' >&2\n\
                     exit 1\n\
                     fi\n\
                     exec env LC_ALL=C docker container {verb} -- {selected}"
                )
            }) else {
                s.channel_failure(c)?;
                return Ok(());
            };
            s.channel_success(c)?;
            if mode != "replaced" {
                let mut trace = fs::OpenOptions::new()
                    .append(true)
                    .open(self.root.join("docker-control-trace"))?;
                writeln!(trace, "{c} {verb} {selected}")?;
            }
            let error: Option<&[u8]> = match mode.as_str() {
                "denied" => Some(b"Access denied by the Docker daemon\n"),
                "replaced" => Some(b"Docker no longer reports the reviewed container ID\n"),
                _ => None,
            };
            if let Some(error) = error {
                s.extended_data(c, 1, error.to_vec())?;
                s.exit_status_request(c, 1)?;
                s.eof(c)?;
                s.close(c)?;
                return Ok(());
            }
            let inventory_path = self.root.join("docker-list");
            let list = fs::read_to_string(&inventory_path)?;
            let mut rows = list
                .lines()
                .map(serde_json::from_str::<serde_json::Value>)
                .collect::<Result<Vec<_>, _>>()?;
            let container = rows
                .iter_mut()
                .find(|row| row["ID"].as_str() == Some(&selected))
                .ok_or_else(|| anyhow::anyhow!("Missing selected Docker fixture"))?;
            let (state, status) = if verb == "stop" {
                ("exited", "Exited after stop")
            } else {
                ("running", "Up after restart")
            };
            container["State"] = state.into();
            container["Status"] = status.into();
            let list = rows
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("\n");
            let release = self.root.join("docker-control-release");
            let handle = s.handle();
            tokio::spawn(async move {
                if mode == "hold"
                    && tokio::time::timeout(Duration::from_secs(12), async {
                        while !release.is_file() {
                            tokio::time::sleep(Duration::from_millis(20)).await;
                        }
                    })
                    .await
                    .is_err()
                {
                    return;
                }
                if fs::write(inventory_path, list).is_ok() && mode != "no-status" {
                    let _ = handle.exit_status_request(c, 0).await;
                }
                let _ = handle.eof(c).await;
                let _ = handle.close(c).await;
            });
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if let Ok(mode) = fs::read_to_string(self.root.join("docker-ranking-mode"))
            && let Ok(command) = std::str::from_utf8(command)
            && let Some(ids) = command.strip_prefix(
                "LC_ALL=C docker container stats --no-stream --no-trunc --format '{{json .}}' -- ",
            )
        {
            let selected = fs::read_to_string(self.root.join("docker-id"))?;
            let sibling = format!("{}2", "a".repeat(63));
            let ids: Vec<_> = ids.split(' ').collect();
            if ids != [&selected] && ids != [&selected, &sibling] && ids != [&sibling, &selected] {
                s.channel_failure(c)?;
                return Ok(());
            }
            writeln!(
                fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(self.root.join("docker-ranking-trace"))?,
                "{c} {mode} {}",
                ids.join(" ")
            )?;
            s.channel_success(c)?;
            if mode == "hold" {
                return Ok(());
            }
            let selected_id = if mode == "replaced" {
                "c".repeat(64)
            } else {
                selected
            };
            let (cpu, memory) = match mode.as_str() {
                "live" => ("128.50%", "64MiB / 128MiB"),
                "export" => ("64.25%", "32MiB / 64MiB"),
                _ => ("218.75%", "32MiB / 64MiB"),
            };
            let primary = json!({
                "ID": selected_id, "CPUPerc": cpu, "MemUsage": memory,
                "MemPerc": "50.00%", "NetIO": "--", "BlockIO": "--", "PIDs": "7"
            });
            let mut output = format!("{primary}\n");
            if ids.len() == 2 && matches!(mode.as_str(), "ok" | "live" | "export") {
                let peer = json!({
                    "ID": sibling, "CPUPerc": "23.75%", "MemUsage": "1.25GiB / 4GiB",
                    "MemPerc": "31.25%", "NetIO": "--", "BlockIO": "--", "PIDs": "1"
                });
                output.insert_str(0, &format!("{peer}\n"));
            }
            s.data(c, output.into_bytes())?;
            s.exit_status_request(c, 0)?;
            s.eof(c)?;
            s.close(c)?;
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if let Ok(mode) = fs::read_to_string(self.root.join("docker-usage-mode"))
            && let Ok(command) = std::str::from_utf8(command)
            && command.starts_with("LC_ALL=C docker container stats ")
        {
            let selected = fs::read_to_string(self.root.join("docker-id"))?;
            if command
                != format!(
                    "LC_ALL=C docker container stats --no-stream --no-trunc --format '{{{{json .}}}}' -- {selected}"
                )
            {
                s.channel_failure(c)?;
                return Ok(());
            }
            writeln!(
                fs::OpenOptions::new()
                    .append(true)
                    .open(self.root.join("docker-trace"))?,
                "{c} {command}"
            )?;
            s.channel_success(c)?;
            if mode == "hold" {
                return Ok(());
            }
            let id = if mode == "replaced" {
                format!("{}2", "a".repeat(63))
            } else {
                selected
            };
            let cpu = if mode == "multicore" {
                "218.75%"
            } else {
                "23.75%"
            };
            let mut usage = json!({
                "ID": id, "CPUPerc": cpu, "MemUsage": "32MiB / 256MiB", "MemPerc": "12.50%",
                "NetIO": "20kB / 5kB", "BlockIO": "9kB / 3kB", "PIDs": "7"
            });
            let fields = usage
                .as_object_mut()
                .expect("Docker stats fixture is an object");
            match mode.as_str() {
                "missing-cpu" => {
                    fields.remove("CPUPerc");
                }
                "missing-memory" => {
                    fields.insert("MemUsage".into(), json!("0B / 0B"));
                    fields.insert("MemPerc".into(), json!("0.00%"));
                }
                "missing-network-io" => {
                    fields.insert("NetIO".into(), json!("--"));
                }
                "missing-block-io" => {
                    fields.remove("BlockIO");
                }
                "missing-tasks" => {
                    fields.insert("PIDs".into(), json!("--"));
                }
                _ => {}
            }
            s.data(c, serde_json::to_vec(&usage)?)?;
            s.exit_status_request(c, 0)?;
            s.eof(c)?;
            s.close(c)?;
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if command.starts_with(b"/bin/sh -c '# w11term-docker-container-shell-v1")
            && self.root.join("docker-shell-trace").is_file()
        {
            let id = fs::read_to_string(self.root.join("docker-id"))?;
            let probe =
                include_str!("../src/ssh/health/docker/container_shell.sh").replace('\'', "'\\''");
            let expected = format!("/bin/sh -c '{probe}' w11term-docker-container-shell {id}");
            if command != expected.as_bytes() {
                s.channel_failure(c)?;
                return Ok(());
            }
            let ptys = fs::read_to_string(self.root.join("pty-trace"))?;
            if !ptys.lines().skip(1).any(|channel| channel == c.to_string()) {
                s.channel_failure(c)?;
                return Ok(());
            }
            fs::write(self.root.join(format!("docker-shell-{c}")), [])?;
            writeln!(
                fs::OpenOptions::new()
                    .append(true)
                    .open(self.root.join("docker-shell-trace"))?,
                "{c} {id}"
            )?;
            s.channel_success(c)?;
            s.data(c, b"container-shell-ready\r\n".as_slice())?;
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if command.starts_with(b"/bin/sh -c '# w11term-docker-filesystem-v1")
            && let Ok(mode) = fs::read_to_string(self.root.join("docker-filesystem-mode"))
        {
            let id = fs::read_to_string(self.root.join("docker-id"))?;
            let probe = include_str!("../src/ssh/health/docker/filesystem_changes.sh")
                .replace('\'', "'\\''");
            let expected = format!("/bin/sh -c '{probe}' w11term-docker-filesystem {id}");
            let copy = format!("{expected} '/data/new file\nD forged'");
            if command == copy.as_bytes() {
                trace_live_log(&self.root, &format!("filesystem-copy {c} {id}"))?;
                s.channel_success(c)?;
                s.data(c, fs::read(self.root.join("docker-filesystem-copy.tar"))?)?;
                s.exit_status_request(c, 0)?;
                s.eof(c)?;
                s.close(c)?;
                return Ok(());
            }
            if command != expected.as_bytes() {
                s.channel_failure(c)?;
                return Ok(());
            }
            fs::write(
                self.root.join(format!("docker-filesystem-request-{c}")),
                mode,
            )?;
            s.channel_success(c)?;
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if command.starts_with(b"/bin/sh -c '# w11term-health-docker-processes-v1")
            && let Ok(mode) = fs::read_to_string(self.root.join("docker-processes-mode"))
        {
            let id = fs::read_to_string(self.root.join("docker-id"))?;
            if !command.ends_with(format!(" w11term-docker-processes-v1 {id}").as_bytes())
                || !command
                    .windows(b"comm=COMMAND".len())
                    .any(|window| window == b"comm=COMMAND")
            {
                s.channel_failure(c)?;
                return Ok(());
            }
            writeln!(
                fs::OpenOptions::new()
                    .append(true)
                    .open(self.root.join("docker-processes-trace"))?,
                "{c} {id}"
            )?;
            s.channel_success(c)?;
            if mode == "changed" {
                s.extended_data(
                    c,
                    1,
                    b"The container changed while reading its processes. Refresh the process list.\n".to_vec(),
                )?;
                s.exit_status_request(c, 1)?;
                s.eof(c)?;
                s.close(c)?;
                return Ok(());
            }
            let bytes = if mode == "inactive" {
                format!("w11term-docker-processes-v1 {id} exited\n").into_bytes()
            } else {
                fs::read(self.root.join("docker-processes"))?
            };
            let release = self.root.join("docker-processes-release");
            let handle = s.handle();
            tokio::spawn(async move {
                if mode == "hold"
                    && tokio::time::timeout(Duration::from_secs(10), async {
                        while !release.is_file() {
                            tokio::time::sleep(Duration::from_millis(20)).await;
                        }
                    })
                    .await
                    .is_err()
                {
                    return;
                }
                let _ = handle.data(c, bytes).await;
                let _ = handle.exit_status_request(c, 0).await;
                let _ = handle.eof(c).await;
                let _ = handle.close(c).await;
            });
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if self.root.join("docker-compose-activity").is_file()
            && let Ok(command) = std::str::from_utf8(command)
            && let Some(options) = command.strip_prefix(
                "LC_ALL=C docker events --since=1h --until=-1s --filter=type=container ",
            )
            && let Some(options) =
                options.strip_prefix("--filter 'label=com.docker.compose.project=edge-prod' ")
        {
            let scope = if options.starts_with("--format ") {
                "project"
            } else if options
                .starts_with("--filter 'label=com.docker.compose.service=worker' --format ")
            {
                "worker"
            } else {
                s.channel_failure(c)?;
                return Ok(());
            };
            trace_live_log(&self.root, &format!("compose-activity {c} {scope}"))?;
            let events = fs::read(self.root.join("docker-compose-activity"))?;
            s.channel_success(c)?;
            s.data(c, events)?;
            s.exit_status_request(c, 0)?;
            s.eof(c)?;
            s.close(c)?;
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if self.root.join("docker-activity-live-output").is_file()
            && let Ok(command) = std::str::from_utf8(command)
            && let Some((window, compose_worker)) = ["15m", "1h", "24h"].into_iter().find_map(|window| {
                let options = command.strip_prefix(&format!("exec env LC_ALL=C docker events --since={window} "))?;
                if options.starts_with("--format ") {
                    Some((window, false))
                } else if options.starts_with(
                    "--filter=type=container --filter 'label=com.docker.compose.project=edge-prod' --filter 'label=com.docker.compose.service=worker' --format "
                ) {
                    Some((window, true))
                } else {
                    None
                }
            })
        {
            if command.contains("--until")
                || !command.contains(r#"index .Actor.Attributes "name""#)
                || command.contains("{{json .Actor.Attributes}}")
            {
                s.channel_failure(c)?;
                return Ok(());
            }
            let fixture = if compose_worker {
                trace_live_log(&self.root, &format!("compose-activity-follow {c} {window} worker"))?;
                "docker-compose-activity"
            } else {
                trace_live_log(&self.root, &format!("activity-follow {c} {window}"))?;
                "docker-activity"
            };
            s.channel_success(c)?;
            let root = self.root.clone();
            let output = root.join(format!("{fixture}-live-output"));
            let replay = fs::read(root.join(fixture))?;
            let handle = s.handle();
            tokio::spawn(async move {
                let closed = format!("close {c}");
                let Ok(mut lines) = fs::read(&output) else {
                    return;
                };
                let mut sent = lines.len();
                let mut first = replay;
                first.push(b'\n');
                first.append(&mut lines);
                if handle.data(c, first).await.is_err() {
                    return;
                }
                let _ = tokio::time::timeout(Duration::from_secs(45), async {
                    loop {
                        if fs::read_to_string(root.join("live-log-trace"))
                            .is_ok_and(|trace| trace.lines().any(|line| line == closed))
                        {
                            break;
                        }
                        if let Ok(bytes) = fs::read(&output)
                            && let Some(extra) = bytes.get(sent..).filter(|extra| !extra.is_empty())
                        {
                            if handle.data(c, extra.to_vec()).await.is_err() {
                                break;
                            }
                            sent = bytes.len();
                        }
                        tokio::time::sleep(Duration::from_millis(25)).await;
                    }
                })
                .await;
            });
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if let Ok(command) = std::str::from_utf8(command)
            && command.starts_with("/bin/sh -c ")
            && let Some((_, arguments)) = command.rsplit_once(" w11term-docker-event-range ")
        {
            let mut arguments = arguments.splitn(4, ' ');
            let (Some(since), Some(through), Some(id), Some(projection)) = (
                arguments.next(),
                arguments.next(),
                arguments.next(),
                arguments.next(),
            ) else {
                s.channel_failure(c)?;
                return Ok(());
            };
            if !projection.contains(r#"index .Actor.Attributes "exitCode""#)
                || projection.contains("{{json .Actor}}")
                || projection.contains("{{json .Actor.Attributes}}")
            {
                s.channel_failure(c)?;
                return Ok(());
            }
            let paired_windows = self.root.join("docker-events-paired-windows");
            if paired_windows.is_file() {
                let request = format!("{since} {through} {id}");
                let expected = fs::read_to_string(paired_windows)?;
                writeln!(
                    fs::OpenOptions::new()
                        .append(true)
                        .open(self.root.join("docker-events-paired-trace"))?,
                    "{c} {request}"
                )?;
                let Some(index) = expected.lines().position(|window| window == request) else {
                    s.channel_failure(c)?;
                    return Ok(());
                };
                let events = fs::read(self.root.join(format!("docker-events-paired-{index}")))?;
                s.channel_success(c)?;
                s.data(c, events)?;
                s.exit_status_request(c, 0)?;
                s.eof(c)?;
                s.close(c)?;
                return Ok(());
            }
            let selected = fs::read_to_string(self.root.join("docker-id"))?;
            let expected = fs::read_to_string(self.root.join("docker-events-range-window"))?;
            if id != selected || format!("{since} {through}") != expected {
                s.channel_failure(c)?;
                return Ok(());
            }
            writeln!(
                fs::OpenOptions::new()
                    .append(true)
                    .open(self.root.join("docker-events-range-trace"))?,
                "{c} {since} {through} {id}"
            )?;
            let events = fs::read(self.root.join("docker-events-range"))?;
            let release = self.root.join("docker-events-range-release");
            s.channel_success(c)?;
            let handle = s.handle();
            tokio::spawn(async move {
                if tokio::time::timeout(Duration::from_secs(10), async {
                    while !release.is_file() {
                        tokio::time::sleep(Duration::from_millis(20)).await;
                    }
                })
                .await
                .is_err()
                {
                    return;
                }
                let _ = handle.data(c, events).await;
                let _ = handle.exit_status_request(c, 0).await;
                let _ = handle.eof(c).await;
                let _ = handle.close(c).await;
            });
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if self.root.join("docker-events-mode").is_file()
            && let Ok(command) = std::str::from_utf8(command)
            && command.starts_with("LC_ALL=C docker events --since=")
        {
            let id = fs::read_to_string(self.root.join("docker-id"))?;
            let query = ["15m", "1h", "24h"].into_iter().find_map(|window| {
                let bounds = format!("LC_ALL=C docker events --since={window} --until=-1s ");
                let options = command.strip_prefix(&bounds)?;
                if options.starts_with(&format!(
                    "--filter=type=container --filter=container={id} --format "
                )) {
                    Some((window, "docker-events", false))
                } else if options.starts_with("--format ")
                    && options.contains(r#"index .Actor.Attributes "name""#)
                {
                    Some((window, "docker-activity", true))
                } else {
                    None
                }
            });
            let Some((window, fixture, activity)) = query.filter(|_| {
                command.contains(r#"index .Actor.Attributes "exitCode""#)
                    && !command.contains("{{json .Actor}}")
                    && !command.contains("{{json .Actor.Attributes}}")
            }) else {
                s.channel_failure(c)?;
                return Ok(());
            };
            let mode = fs::read_to_string(self.root.join(format!("{fixture}-mode")))?;
            let target = if activity { &mode } else { &id };
            writeln!(
                fs::OpenOptions::new()
                    .append(true)
                    .open(self.root.join(format!("{fixture}-trace")))?,
                "{c} {window} {target}"
            )?;
            let events = match mode.as_str() {
                "empty" => String::new(),
                "invalid" => "invalid event data\n".to_owned(),
                "replaced" => fs::read_to_string(self.root.join("docker-events"))?
                    .replace(&id, &format!("{}2", "a".repeat(63))),
                _ => fs::read_to_string(self.root.join(fixture))?,
            };
            s.channel_success(c)?;
            let release = self.root.join(format!("{fixture}-release"));
            let handle = s.handle();
            tokio::spawn(async move {
                if mode == "hold"
                    && tokio::time::timeout(Duration::from_secs(10), async {
                        while !release.is_file() {
                            tokio::time::sleep(Duration::from_millis(20)).await;
                        }
                    })
                    .await
                    .is_err()
                {
                    return;
                }
                let _ = handle.data(c, events.into_bytes()).await;
                let _ = handle.exit_status_request(c, 0).await;
                let _ = handle.eof(c).await;
                let _ = handle.close(c).await;
            });
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if let Ok(mode) = fs::read_to_string(self.root.join("docker-health-mode"))
            && let Ok(command) = std::str::from_utf8(command)
            && command.starts_with("LC_ALL=C docker container inspect --format ")
            && command.contains("\"failing_streak\"")
        {
            let selected = fs::read_to_string(self.root.join("docker-id"))?;
            if !command.ends_with(&format!(" -- {selected}"))
                || command.contains("Env")
                || !command.contains(r#"index . "Output""#)
            {
                s.channel_failure(c)?;
                return Ok(());
            }
            writeln!(
                fs::OpenOptions::new()
                    .append(true)
                    .open(self.root.join("docker-health-trace"))?,
                "{c} {selected}"
            )?;
            let source = if mode == "newer" {
                "docker-health-newer"
            } else {
                "docker-health"
            };
            let mut result: serde_json::Value =
                serde_json::from_slice(&fs::read(self.root.join(source))?)?;
            if mode == "replaced" {
                result["id"] = format!("{}2", "a".repeat(63)).into();
                result["state"]["status"] = "wrong container".into();
            } else if mode == "empty" {
                result["state"] = serde_json::Value::Null;
            }
            s.channel_success(c)?;
            let result = serde_json::to_vec(&result)?;
            let release = self.root.join("docker-health-release");
            let handle = s.handle();
            tokio::spawn(async move {
                if mode == "hold"
                    && tokio::time::timeout(Duration::from_secs(10), async {
                        while !release.is_file() {
                            tokio::time::sleep(Duration::from_millis(20)).await;
                        }
                    })
                    .await
                    .is_err()
                {
                    return;
                }
                let _ = handle.data(c, result).await;
                let _ = handle.exit_status_request(c, 0).await;
                let _ = handle.eof(c).await;
                let _ = handle.close(c).await;
            });
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if let Ok(mode) = fs::read_to_string(self.root.join("docker-compose-logs-mode"))
            && let Ok(command) = std::str::from_utf8(command)
            && command
                .starts_with("actual=$(LC_ALL=C docker container inspect --format '{{.Id}}' -- ")
            && let Some((guard, logs)) =
                command.rsplit_once("exec env LC_ALL=C docker container logs --timestamps ")
        {
            let selected = fs::read_to_string(self.root.join("docker-id"))?;
            let sibling = fs::read_to_string(self.root.join("docker-peer-id"))?;
            let source = [selected.as_str(), sibling.as_str()]
                .into_iter()
                .find(|id| {
                    guard.starts_with(&format!(
                        "actual=$(LC_ALL=C docker container inspect --format '{{{{.Id}}}}' -- {id})"
                    )) && guard.contains(&format!("if [ \"$actual\" != '{id}' ]"))
                });
            let Some(id) = source else {
                s.channel_failure(c)?;
                return Ok(());
            };
            let recent = logs == format!("--tail=100 -- {id}");
            if logs == format!("--tail=100 --follow -- {id}") {
                trace_live_log(&self.root, &format!("project-follow {c} {id}"))?;
                s.channel_success(c)?;
                let mode = fs::read_to_string(self.root.join("docker-compose-follow-mode"))?;
                if mode == "partial" && id == sibling {
                    s.extended_data(c, 1, b"project live access denied\n".to_vec())?;
                    s.exit_status_request(c, 1)?;
                    s.eof(c)?;
                    s.close(c)?;
                    return Ok(());
                }
                if id == selected {
                    s.data(
                        c,
                        b"2026-07-01T00:04:00.000000001Z follow gateway\n".to_vec(),
                    )?;
                } else {
                    s.extended_data(
                        c,
                        1,
                        b"2026-07-01T00:04:00.000000002Z follow worker stderr\n".to_vec(),
                    )?;
                }
                let root = self.root.clone();
                let updates = root.join("docker-compose-follow-output");
                let mut sent = fs::metadata(&updates)?.len() as usize;
                let handle = s.handle();
                if id == selected {
                    tokio::spawn(async move {
                        let closed = format!("close {c}");
                        let _ = tokio::time::timeout(Duration::from_secs(30), async {
                            loop {
                                if fs::read_to_string(root.join("live-log-trace"))
                                    .is_ok_and(|trace| trace.lines().any(|line| line == closed))
                                {
                                    break;
                                }
                                if let Ok(bytes) = fs::read(&updates)
                                    && let Some(extra) =
                                        bytes.get(sent..).filter(|extra| !extra.is_empty())
                                {
                                    if handle.data(c, extra.to_vec()).await.is_err() {
                                        break;
                                    }
                                    sent = bytes.len();
                                }
                                tokio::time::sleep(Duration::from_millis(25)).await;
                            }
                        })
                        .await;
                    });
                }
                return Ok(());
            }
            let ranged = logs
                == format!(
                    "--since=2026-07-01T00:01:00Z --until=2026-07-01T00:02:59.999999999Z -- {id}"
                );
            if !recent && !ranged {
                s.channel_failure(c)?;
                return Ok(());
            }
            writeln!(
                fs::OpenOptions::new()
                    .append(true)
                    .open(self.root.join("docker-compose-logs-trace"))?,
                "{c} {id} {}",
                if recent { "recent" } else { "ranged" }
            )?;
            s.channel_success(c)?;
            if mode == "denied" || (mode == "partial" && id == sibling) {
                s.extended_data(c, 1, b"project log access denied\n".to_vec())?;
                s.exit_status_request(c, 1)?;
                s.eof(c)?;
                s.close(c)?;
                return Ok(());
            }
            let gateway = id == selected;
            let release = self.root.join("docker-compose-logs-release");
            let handle = s.handle();
            tokio::spawn(async move {
                if mode == "hold"
                    && tokio::time::timeout(Duration::from_secs(7), async {
                        while !release.is_file() {
                            tokio::time::sleep(Duration::from_millis(20)).await;
                        }
                    })
                    .await
                    .is_err()
                {
                    return;
                }
                if gateway {
                    let _ = handle
                        .data(
                            c,
                            b"2026-07-01T00:02:00.000000001Z gateway begin\n".to_vec(),
                        )
                        .await;
                    let _ = handle
                        .extended_data(
                            c,
                            1,
                            b"2026-07-01T00:02:00.000000003Z gateway error\n".to_vec(),
                        )
                        .await;
                } else {
                    let _ = handle
                        .data(c, b"2026-07-01T00:02:00.000000002Z worker saved\n".to_vec())
                        .await;
                }
                let _ = handle.exit_status_request(c, 0).await;
                let _ = handle.eof(c).await;
                let _ = handle.close(c).await;
            });
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if let Ok(command) = std::str::from_utf8(command)
            && let Some(format) = command
                .strip_prefix("LC_ALL=C docker system df --verbose --format '")
                .and_then(|format| format.strip_suffix('\''))
            && !format.contains(".Labels")
            && !format.contains(".Command")
            && let Some((fixture, _)) = [
                (
                    "docker-container-disk",
                    include_str!("../src/ssh/health/docker/container_disk_usage.gotmpl"),
                ),
                (
                    "docker-image-disk",
                    include_str!("../src/ssh/health/docker/image_disk_usage.gotmpl"),
                ),
                (
                    "docker-volume-disk",
                    include_str!("../src/ssh/health/docker/volume_disk_usage.gotmpl"),
                ),
                (
                    "docker-build-cache-disk",
                    include_str!("../src/ssh/health/docker/build_cache_disk_usage.gotmpl"),
                ),
            ]
            .into_iter()
            .find(|(_, template)| format == template.lines().map(str::trim).collect::<String>())
            && let Ok(mode) = fs::read_to_string(self.root.join(format!("{fixture}-mode")))
        {
            writeln!(
                fs::OpenOptions::new()
                    .append(true)
                    .open(self.root.join(format!("{fixture}-trace")))?,
                "{c} {mode}"
            )?;
            let bytes = match mode.as_str() {
                "invalid" => b"invalid Docker response\n".to_vec(),
                "empty" => fs::read(self.root.join(format!("{fixture}-empty")))?,
                _ => fs::read(self.root.join(fixture))?,
            };
            let release = self.root.join(format!("{fixture}-release"));
            s.channel_success(c)?;
            let handle = s.handle();
            tokio::spawn(async move {
                if mode == "hold"
                    && tokio::time::timeout(Duration::from_secs(10), async {
                        while !release.is_file() {
                            tokio::time::sleep(Duration::from_millis(20)).await;
                        }
                    })
                    .await
                    .is_err()
                {
                    return;
                }
                let _ = handle.data(c, bytes).await;
                let _ = handle.exit_status_request(c, 0).await;
                let _ = handle.eof(c).await;
                let _ = handle.close(c).await;
            });
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if let Ok(mode) = fs::read_to_string(self.root.join("docker-disk-usage-mode"))
            && command == b"LC_ALL=C docker system df --format '{{json .}}'"
        {
            writeln!(
                fs::OpenOptions::new()
                    .append(true)
                    .open(self.root.join("docker-disk-usage-trace"))?,
                "{c} {mode}"
            )?;
            s.channel_success(c)?;
            if mode == "cancel" {
                return Ok(());
            }
            let summary = fs::read_to_string(self.root.join("docker-disk-usage"))?;
            let bytes = if mode == "incomplete" {
                summary.lines().next().unwrap_or("").as_bytes().to_vec()
            } else {
                summary.into_bytes()
            };
            let release = self.root.join("docker-disk-usage-release");
            let handle = s.handle();
            tokio::spawn(async move {
                if mode == "hold"
                    && tokio::time::timeout(Duration::from_secs(10), async {
                        while !release.is_file() {
                            tokio::time::sleep(Duration::from_millis(20)).await;
                        }
                    })
                    .await
                    .is_err()
                {
                    return;
                }
                let _ = handle.data(c, bytes).await;
                let _ = handle.exit_status_request(c, 0).await;
                let _ = handle.eof(c).await;
                let _ = handle.close(c).await;
            });
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if let Ok(id) = fs::read_to_string(self.root.join("docker-image-id"))
            && let Ok(command) = std::str::from_utf8(command)
            && let Some((name, arguments)) = if command
                .starts_with("LC_ALL=C docker image inspect --format ")
            {
                if command.ends_with(&format!(" -- {id}")) {
                    Some(("docker-image", id.clone()))
                } else {
                    fs::read_to_string(self.root.join("docker-image-untagged-id"))
                        .ok()
                        .filter(|id| command.ends_with(&format!(" -- {id}")))
                        .map(|id| ("docker-image-untagged", id))
                }
            } else if command.starts_with(&format!(
                "LC_ALL=C docker container ls --all --no-trunc --filter 'ancestor={id}' --format "
            )) {
                Some(("docker-image-candidates", id.clone()))
            } else if let Some((projection, ids)) = command.split_once(" -- ")
                && projection
                    == r#"LC_ALL=C docker container inspect --format '{"id":{{json .Id}},"image":{{json (index . "Image")}}}'"#
            {
                Some(("docker-image-identities", ids.to_owned()))
            } else {
                None
            }
        {
            if [".Config", ".Env", ".Labels", ".GraphDriver"]
                .iter()
                .any(|key| command.contains(key))
            {
                s.channel_failure(c)?;
                return Ok(());
            }
            writeln!(
                fs::OpenOptions::new()
                    .append(true)
                    .open(self.root.join("docker-image-trace"))?,
                "{c} {name} {arguments}"
            )?;
            let mode = fs::read_to_string(self.root.join("docker-image-mode"))?;
            let mut bytes = fs::read(self.root.join(name))?;
            if name == "docker-image" && mode == "replaced" {
                let mut image: serde_json::Value = serde_json::from_slice(&bytes)?;
                image["id"] = format!("sha256:{}", "f".repeat(64)).into();
                image["tags"] = serde_json::json!(["other:latest"]);
                bytes = serde_json::to_vec(&image)?;
            }
            let release = self.root.join("docker-image-release");
            s.channel_success(c)?;
            let handle = s.handle();
            tokio::spawn(async move {
                if name == "docker-image"
                    && mode == "hold"
                    && tokio::time::timeout(Duration::from_secs(10), async {
                        while !release.is_file() {
                            tokio::time::sleep(Duration::from_millis(20)).await;
                        }
                    })
                    .await
                    .is_err()
                {
                    return;
                }
                let _ = handle.data(c, bytes).await;
                let _ = handle.exit_status_request(c, 0).await;
                let _ = handle.eof(c).await;
                let _ = handle.close(c).await;
            });
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if let Ok(mode) = fs::read_to_string(self.root.join("docker-volume-mode"))
            && let Ok(command) = std::str::from_utf8(command)
            && command.starts_with("LC_ALL=C docker volume inspect --format ")
            && let Some((inspect, consumers)) = command.split_once('\n')
        {
            let Some(name) = ["edge_data", "spare_data", "nightly_store"]
                .into_iter()
                .find(|name| inspect.ends_with(&format!(" -- {name} || exit $?")))
            else {
                s.channel_failure(c)?;
                return Ok(());
            };
            if !consumers.starts_with(&format!("exec env LC_ALL=C docker container ls --all --no-trunc --filter 'volume={name}' --format "))
                || command.contains(".Labels") || command.contains("\"Options\"")
            {
                s.channel_failure(c)?;
                return Ok(());
            }
            writeln!(
                fs::OpenOptions::new()
                    .append(true)
                    .open(self.root.join("docker-volume-trace"))?,
                "{c} {name}"
            )?;
            let mut header: serde_json::Value =
                serde_json::from_slice(&fs::read(self.root.join("docker-volume"))?)?;
            if name == "spare_data" {
                header["name"] = name.into();
                header["mountpoint"] = "/var/lib/docker/volumes/spare_data/_data".into();
            }
            if name == "nightly_store" {
                header["name"] = name.into();
                header["driver"] = "fixture-nfs".into();
                header["scope"] = if mode == "scope-changed" {
                    "local"
                } else {
                    "global"
                }
                .into();
                header["mountpoint"] = "/var/lib/docker/plugins/nightly_store".into();
            }
            if mode == "replaced" {
                header["created"] = "2026-01-02T00:05:00Z".into();
            }
            let entries = fs::read_to_string(self.root.join("docker-volume-containers"))?;
            let rows = if matches!(name, "spare_data" | "nightly_store") {
                ""
            } else if mode == "detached" {
                entries.lines().next_back().unwrap_or("")
            } else {
                &entries
            };
            let bytes = format!("{header}\n{rows}\n").into_bytes();
            let release = self.root.join("docker-volume-release");
            s.channel_success(c)?;
            let handle = s.handle();
            tokio::spawn(async move {
                if mode == "hold"
                    && tokio::time::timeout(Duration::from_secs(10), async {
                        while !release.is_file() {
                            tokio::time::sleep(Duration::from_millis(20)).await;
                        }
                    })
                    .await
                    .is_err()
                {
                    return;
                }
                let _ = handle.data(c, bytes).await;
                let _ = handle.exit_status_request(c, 0).await;
                let _ = handle.eof(c).await;
                let _ = handle.close(c).await;
            });
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if let Ok(command) = std::str::from_utf8(command)
            && let Some((kind, _)) = [
                (
                    "networks",
                    "LC_ALL=C docker network ls --no-trunc --format ",
                ),
                ("volumes", "LC_ALL=C docker volume ls --format "),
                (
                    "images",
                    "LC_ALL=C docker image ls --no-trunc --digests --format ",
                ),
            ]
            .into_iter()
            .find(|(_, operation)| command.starts_with(operation))
            && let Ok(mode) = fs::read_to_string(self.root.join(format!("docker-{kind}-mode")))
        {
            let projected_fields = match kind {
                "images" => command.contains(".Digest") && command.contains(".Repository"),
                "volumes" => {
                    command.contains("com.docker.compose.project")
                        && command.contains("com.docker.compose.volume")
                }
                _ => command.contains("com.docker.compose.project"),
            };
            if !projected_fields || command.contains(".Labels") || command.contains(".Config") {
                s.channel_failure(c)?;
                return Ok(());
            }
            trace_live_log(&self.root, &format!("{kind}-list {c} {mode}"))?;
            let bytes = if mode == "invalid" {
                b"malformed Docker catalog\n".to_vec()
            } else {
                fs::read(self.root.join(format!("docker-{kind}-list")))?
            };
            let release = self.root.join(format!("docker-{kind}-release"));
            s.channel_success(c)?;
            let handle = s.handle();
            tokio::spawn(async move {
                if mode == "hold"
                    && tokio::time::timeout(Duration::from_secs(10), async {
                        while !release.is_file() {
                            tokio::time::sleep(Duration::from_millis(20)).await;
                        }
                    })
                    .await
                    .is_err()
                {
                    return;
                }
                let _ = handle.data(c, bytes).await;
                let _ = handle.exit_status_request(c, 0).await;
                let _ = handle.eof(c).await;
                let _ = handle.close(c).await;
            });
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if let Ok(mode) = fs::read_to_string(self.root.join("docker-network-mode"))
            && let Ok(command) = std::str::from_utf8(command)
            && command.starts_with("LC_ALL=C docker network inspect --format ")
        {
            let primary = fs::read_to_string(self.root.join("docker-network-id"))?;
            let spare = fs::read_to_string(self.root.join("docker-network-unused-id"))?;
            let Some((id, fixture)) = [
                (primary, "docker-network"),
                (spare, "docker-network-unused"),
            ]
            .into_iter()
            .find(|(id, _)| command.ends_with(&format!(" -- {id}")) && !command.contains("Labels")) else {
                s.channel_failure(c)?;
                return Ok(());
            };
            writeln!(
                fs::OpenOptions::new()
                    .append(true)
                    .open(self.root.join("docker-network-trace"))?,
                "{c} {id}"
            )?;
            let mut reply: serde_json::Value =
                serde_json::from_slice(&fs::read(self.root.join(fixture))?)?;
            if mode == "replaced" {
                reply["id"] = "an-unrelated-network".into();
                reply["driver"] = "unrelated-driver".into();
            }
            let bytes = serde_json::to_vec(&reply)?;
            let release = self.root.join("docker-network-release");
            s.channel_success(c)?;
            let handle = s.handle();
            tokio::spawn(async move {
                if mode == "hold"
                    && tokio::time::timeout(Duration::from_secs(10), async {
                        while !release.is_file() {
                            tokio::time::sleep(Duration::from_millis(20)).await;
                        }
                    })
                    .await
                    .is_err()
                {
                    return;
                }
                let _ = handle.data(c, bytes).await;
                let _ = handle.exit_status_request(c, 0).await;
                let _ = handle.eof(c).await;
                let _ = handle.close(c).await;
            });
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if let Ok(mode) = fs::read_to_string(self.root.join("docker-compose-resources-mode"))
            && let Ok(command) = std::str::from_utf8(command)
            && command.starts_with("LC_ALL=C docker container inspect --format ")
            && command.contains("\"network_ids\"")
        {
            let ids = fs::read_to_string(self.root.join("docker-compose-config-ids"))?;
            if !command.ends_with(&format!(
                " -- {}",
                ids.lines().collect::<Vec<_>>().join(" ")
            )) || command.contains("\"Source\"")
                || command.contains(".Env")
            {
                s.channel_failure(c)?;
                return Ok(());
            }
            trace_live_log(&self.root, &format!("compose-resources {c} {mode}"))?;
            let bytes = if mode == "invalid" {
                b"malformed project attachments\n".to_vec()
            } else {
                fs::read(self.root.join("docker-compose-resources"))?
            };
            let release = self.root.join("docker-compose-resources-release");
            s.channel_success(c)?;
            let handle = s.handle();
            tokio::spawn(async move {
                if mode == "hold"
                    && tokio::time::timeout(Duration::from_secs(10), async {
                        while !release.is_file() {
                            tokio::time::sleep(Duration::from_millis(20)).await;
                        }
                    })
                    .await
                    .is_err()
                {
                    return;
                }
                let _ = handle.data(c, bytes).await;
                let _ = handle.exit_status_request(c, 0).await;
                let _ = handle.eof(c).await;
                let _ = handle.close(c).await;
            });
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if let Ok(mode) = fs::read_to_string(self.root.join("docker-compose-dependencies-mode"))
            && let Ok(command) = std::str::from_utf8(command)
            && let Some((projection, argument_ids)) = command.split_once(" -- ")
            && let Some(format) = projection
                .strip_prefix("LC_ALL=C docker container inspect --format '")
                .and_then(|format| format.strip_suffix('\''))
            && format
                == include_str!("../src/ssh/health/docker/compose_dependencies.gotmpl")
                    .lines()
                    .map(str::trim)
                    .collect::<String>()
        {
            let ids = fs::read_to_string(self.root.join("docker-compose-config-ids"))?;
            if argument_ids != ids.lines().collect::<Vec<_>>().join(" ") {
                s.channel_failure(c)?;
                return Ok(());
            }
            trace_live_log(&self.root, &format!("compose-dependencies {c} {mode}"))?;
            let bytes = if mode == "invalid" {
                b"malformed dependency data\n".to_vec()
            } else {
                fs::read(self.root.join("docker-compose-dependencies"))?
            };
            let release = self.root.join("docker-compose-dependencies-release");
            s.channel_success(c)?;
            let handle = s.handle();
            tokio::spawn(async move {
                if mode == "hold"
                    && tokio::time::timeout(Duration::from_secs(10), async {
                        while !release.is_file() {
                            tokio::time::sleep(Duration::from_millis(20)).await;
                        }
                    })
                    .await
                    .is_err()
                {
                    return;
                }
                let _ = handle.data(c, bytes).await;
                let _ = handle.exit_status_request(c, 0).await;
                let _ = handle.eof(c).await;
                let _ = handle.close(c).await;
            });
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if let Ok(mode) = fs::read_to_string(self.root.join("docker-compose-config-mode"))
            && let Ok(command) = std::str::from_utf8(command)
            && let Some(operation) = if command
                == "LC_ALL=C docker container ls --all --no-trunc --filter 'label=com.docker.compose.project=edge-prod' --format '{{.ID}}'"
            {
                Some("list")
            } else if let Some((projection, _)) = command.split_once(" -- ")
                && let Some(format) = projection
                    .strip_prefix("LC_ALL=C docker container inspect --format '")
                    .and_then(|format| format.strip_suffix('\''))
                && format
                    == include_str!("../src/ssh/health/docker/compose_configuration.gotmpl")
                        .lines()
                        .map(str::trim)
                        .collect::<String>()
            {
                Some("inspect")
            } else {
                None
            }
        {
            let ids = fs::read_to_string(self.root.join("docker-compose-config-ids"))?;
            if operation == "inspect"
                && !command.ends_with(&format!(
                    " -- {}",
                    ids.lines().collect::<Vec<_>>().join(" ")
                ))
            {
                s.channel_failure(c)?;
                return Ok(());
            }
            writeln!(
                fs::OpenOptions::new()
                    .append(true)
                    .open(self.root.join("docker-compose-config-trace"))?,
                "{c} {operation} {mode}"
            )?;
            let bytes = if operation == "list" {
                ids.into_bytes()
            } else {
                fs::read(self.root.join(format!("docker-compose-config-{mode}")))?
            };
            let release = self.root.join("docker-compose-config-release");
            s.channel_success(c)?;
            let handle = s.handle();
            tokio::spawn(async move {
                if operation == "inspect"
                    && mode == "hold"
                    && tokio::time::timeout(Duration::from_secs(10), async {
                        while !release.is_file() {
                            tokio::time::sleep(Duration::from_millis(20)).await;
                        }
                    })
                    .await
                    .is_err()
                {
                    return;
                }
                let _ = handle.data(c, bytes).await;
                let _ = handle.exit_status_request(c, 0).await;
                let _ = handle.eof(c).await;
                let _ = handle.close(c).await;
            });
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if let Ok(mode) = fs::read_to_string(self.root.join("docker-inspect-mode"))
            && let Ok(command) = std::str::from_utf8(command)
            && command.starts_with("LC_ALL=C docker container inspect --format ")
        {
            let selected = fs::read_to_string(self.root.join("docker-id"))?;
            let (fixture, trace) = if command.ends_with(&format!(" -- {selected}")) {
                ("docker-inspect", "docker-trace")
            } else if fs::read_to_string(self.root.join("docker-peer-id"))
                .is_ok_and(|id| command.ends_with(&format!(" -- {id}")))
            {
                ("docker-peer-inspect", "docker-peer-trace")
            } else {
                s.channel_failure(c)?;
                return Ok(());
            };
            if command.contains("Env") {
                s.channel_failure(c)?;
                return Ok(());
            }
            writeln!(
                fs::OpenOptions::new()
                    .append(true)
                    .open(self.root.join(trace))?,
                "{c} {command}"
            )?;
            let mut reply: serde_json::Value =
                serde_json::from_slice(&fs::read(self.root.join(fixture))?)?;
            if fixture == "docker-inspect" && mode == "replaced" {
                reply["id"] = format!("{}2", "a".repeat(63)).into();
                reply["restarts"] = 999.into();
            } else if fixture == "docker-inspect" && mode == "running" {
                reply["status"] = "running".into();
            }
            s.channel_success(c)?;
            s.data(c, serde_json::to_vec(&reply)?)?;
            s.exit_status_request(c, 0)?;
            s.eof(c)?;
            s.close(c)?;
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if let Ok(mode) = fs::read_to_string(self.root.join("docker-mode"))
            && let Ok(command) = std::str::from_utf8(command)
            && command.starts_with("LC_ALL=C docker container ")
        {
            let list =
                command.starts_with("LC_ALL=C docker container ls --all --no-trunc --format ");
            let selected = fs::read_to_string(self.root.join("docker-id"))?;
            let logs = command
                == format!("LC_ALL=C docker container logs --timestamps --tail=200 -- {selected}");
            let mut trace = fs::OpenOptions::new()
                .append(true)
                .open(self.root.join("docker-trace"))?;
            writeln!(trace, "{c} {command}")?;
            if !list && !logs {
                s.channel_failure(c)?;
                return Ok(());
            }
            s.channel_success(c)?;
            let handle = s.handle();
            let release = self.root.join("docker-release");
            let response = if list {
                fs::read(self.root.join("docker-list"))?
            } else {
                Vec::new()
            };
            tokio::spawn(async move {
                if mode == "hold"
                    && tokio::time::timeout(Duration::from_secs(10), async {
                        while !release.is_file() {
                            tokio::time::sleep(Duration::from_millis(20)).await;
                        }
                    })
                    .await
                    .is_err()
                {
                    return;
                }
                let status = if list && mode == "list-missing" {
                    let _ = handle
                        .extended_data(c, 1, b"docker: command not found".to_vec())
                        .await;
                    127
                } else if list && mode == "list-denied" {
                    let _ = handle.extended_data(c, 1, b"permission denied while trying to connect to the Docker daemon socket".to_vec()).await;
                    1
                } else if list && mode == "list-unreachable" {
                    let _ = handle
                        .extended_data(c, 1, b"Cannot connect to the Docker daemon".to_vec())
                        .await;
                    1
                } else if list && mode == "list-empty" {
                    0
                } else if list {
                    let _ = handle.data(c, response).await;
                    0
                } else if mode == "daemon-denied" {
                    let _ = handle
                        .extended_data(c, 1, b"daemon permission denied".to_vec())
                        .await;
                    1
                } else {
                    let _ = handle
                        .data(
                            c,
                            b"2026-01-01T00:05:00.001020300Z first docker stdout\nlast docker "
                                .to_vec(),
                        )
                        .await;
                    let _ = handle
                        .extended_data(
                            c,
                            1,
                            b"2026-07-01T00:05:00.000000010Z middle docker stderr\n".to_vec(),
                        )
                        .await;
                    let _ = handle.data(c, b"stdout\n".to_vec()).await;
                    0
                };
                let _ = handle.exit_status_request(c, status).await;
                let _ = handle.eof(c).await;
                let _ = handle.close(c).await;
            });
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if command == b"LC_ALL=C TZ=UTC0 SYSTEMD_COLORS=0 SYSTEMD_URLIFY=0 journalctl --system --list-boots --no-pager --quiet --full --lines=64"
            && let Ok(mode) = fs::read_to_string(self.root.join("journal-boots-mode"))
        {
            writeln!(
                fs::OpenOptions::new().append(true).open(self.root.join("journal-boots-trace"))?,
                "{c} {mode}"
            )?;
            s.channel_success(c)?;
            if mode == "denied" {
                s.extended_data(c, 1, b"Permission denied reading the boot list\n".to_vec())?;
                s.exit_status_request(c, 1)?;
            } else {
                let output = if mode == "rotated" {
                    "journal-boots-rotated"
                } else {
                    "journal-boots-output"
                };
                s.data(c, fs::read(self.root.join(output))?)?;
                s.exit_status_request(c, 0)?;
            }
            s.eof(c)?;
            s.close(c)?;
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if let Ok(command) = std::str::from_utf8(command)
            && let Some(severity) = system_journal_fixture(
                &self.root,
                command,
                "LC_ALL=C SYSTEMD_COLORS=0 SYSTEMD_URLIFY=0 journalctl --no-pager --quiet --output=short-iso --lines=200 --system",
            )
            && let Ok(mode) = fs::read_to_string(self.root.join("system-journal-mode"))
        {
            writeln!(
                fs::OpenOptions::new()
                    .append(true)
                    .open(self.root.join("system-journal-trace"))?,
                "{c} {command}"
            )?;
            s.channel_success(c)?;
            if mode == "denied" {
                s.extended_data(
                    c,
                    1,
                    b"Failed to open system journals: Permission denied\n".to_vec(),
                )?;
                s.exit_status_request(c, 1)?;
            } else {
                s.data(
                    c,
                    fs::read(self.root.join(format!("system-journal{severity}-output")))?,
                )?;
                s.exit_status_request(c, 0)?;
            }
            s.eof(c)?;
            s.close(c)?;
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if command.starts_with(b"/bin/sh -c '# w11term-health-process-handle-path-v1")
            && let Ok(mode) = fs::read_to_string(self.root.join("process-handle-path-mode"))
        {
            if !command.ends_with(b" w11term-health-process-handle-path 42 7 3 '/work area/working-note.txt' '90a364b8-a5d7-405f-8d04-920a94650d99' '20' '23'") {
                s.channel_failure(c)?;
                return Ok(());
            }
            writeln!(
                fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(self.root.join("process-handle-path-trace"))?,
                "{c}"
            )?;
            s.channel_success(c)?;
            if mode == "stale" {
                s.extended_data(c, 1, b"The descriptor no longer resolves to the captured path in the SSH filesystem.\n".to_vec())?;
                s.exit_status_request(c, 1)?;
            } else {
                s.data(c, b"file\n".to_vec())?;
                s.exit_status_request(c, 0)?;
            }
            s.eof(c)?;
            s.close(c)?;
            return Ok(());
        }
        if process_recordings::reply(&self.root, command, c, s)? {
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if command.starts_with(b"/bin/sh -c '# w11term-health-process-io-v1")
            && command.ends_with(b" w11term-health-process-io 42 7 watch")
            && let Ok(response) = fs::read(self.root.join("process-storage-watch"))
        {
            writeln!(
                fs::OpenOptions::new()
                    .append(true)
                    .open(self.root.join("process-storage-watch-trace"))?,
                "{c}"
            )?;
            s.channel_success(c)?;
            let missed = self.root.join("skip-storage-watch");
            if missed.is_file() {
                fs::rename(missed, self.root.join("skipped-storage-watch"))?;
                return Ok(());
            }
            if response == b"changed" {
                s.extended_data(c, 1, b"This PID now belongs to a different process. Select a current process in SSH Health.\n".to_vec())?;
                s.exit_status_request(c, 1)?;
            } else {
                s.data(c, response)?;
                s.exit_status_request(c, 0)?;
            }
            s.eof(c)?;
            s.close(c)?;
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if command.starts_with(b"/bin/sh -c '# w11term-health-process-io-v1")
            && command.ends_with(b" w11term-health-process-io 42 7")
            && let Ok(mode) = fs::read_to_string(self.root.join("process-io-mode"))
        {
            s.channel_success(c)?;
            if mode == "denied" {
                s.extended_data(
                    c,
                    1,
                    b"Process I/O counters are unavailable to this SSH account.\n".to_vec(),
                )?;
                s.exit_status_request(c, 1)?;
            } else {
                let read = if mode == "rollback" { 100 } else { 8192 };
                s.data(c, format!(
                    "w11term-health-process-io-v1\nsample\tbefore\t17.5\nread_bytes\t4096\nwrite_bytes\t8192\n\
                     cancelled_write_bytes\t0\nrchar\t65536\nsyscr\t10\nsample-end\nsample\tafter\t18.5\n\
                     read_bytes\t{read}\nwrite_bytes\t24576\ncancelled_write_bytes\t32768\nrchar\t131072\nsyscr\t12\nsample-end\nend\n"
                ).into_bytes())?;
                s.exit_status_request(c, 0)?;
            }
            s.eof(c)?;
            s.close(c)?;
            return Ok(());
        }
        if let Some(started) = std::str::from_utf8(command)
            .ok()
            .filter(|cmd| cmd.starts_with("/bin/sh -c '# w11term-health-process-threads-v1"))
            .and_then(|cmd| cmd.rsplit_once(" w11term-health-process-threads 42 "))
            .and_then(|(_, args)| args.strip_suffix(" 256"))
            && let Ok(mode) = fs::read_to_string(self.root.join("process-threads-mode"))
        {
            writeln!(
                fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(self.root.join("health-trace"))?,
                "thread-probe {c}"
            )?;
            s.channel_success(c)?;
            if started != "7" {
                s.extended_data(
                    c,
                    1,
                    b"This PID now belongs to a different process. Select a current process in SSH Health.\n".to_vec(),
                )?;
                s.exit_status_request(c, 82)?;
                s.eof(c)?;
                s.close(c)?;
                return Ok(());
            }
            // TID 44 has increasing counters, but its new start time invalidates the delta.
            let body = concat!(
                "w11term-health-process-threads-v1\t100\nsample\tbefore\t17.50\n",
                "thread\t42\t7\t50\t4\tS\t3\tworker\nthread\t43\t8\t8\t12\tR\t2\thot worker\n",
                "thread\t44\t8\t4\t8\tS\t1\treused before\ncoverage\tcomplete\n",
                "sample\tafter\t18.50\nthread\t42\t7\t50\t4\tS\t3\tworker\n",
                "thread\t43\t8\t62\t18\tR\t2\thot worker\nthread\t44\t18\t30\t1\tS\t1\treused after\n",
                "coverage\tpartial\nend\n"
            );
            let body = if mode == "reused" {
                body.replace("thread\t43\t8\t", "thread\t43\t99\t")
                    .replace("43\t99\t62\t18", "43\t99\t18\t12")
            } else if mode == "cooled" {
                body.replace("18.50\nthread\t42\t7\t50", "18.50\nthread\t42\t7\t85")
                    .replace("43\t8\t62\t18", "43\t8\t13\t12")
            } else {
                body.to_owned()
            };
            s.data(c, body.into_bytes())?;
            s.exit_status_request(c, 0)?;
            s.eof(c)?;
            s.close(c)?;
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if command.starts_with(b"/bin/sh -c '# w11term-health-process-memory-v1")
            && command.ends_with(b" w11term-health-process-memory 42 7")
            && let Ok(mode) = fs::read_to_string(self.root.join("process-memory-mode"))
        {
            writeln!(
                fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(self.root.join("process-memory-trace"))?,
                "{mode}"
            )?;
            s.channel_success(c)?;
            if mode == "changed" {
                s.extended_data(c, 1, b"This PID now belongs to a different process. Select a current process in SSH Health.\n".to_vec())?;
                s.exit_status_request(c, 1)?;
            } else {
                let response = if mode == "full" {
                    concat!(
                        "w11term-health-process-memory-v1\nVmRSS\t4096\nRssAnon\t2048\nRssFile\t1024\n",
                        "RssShmem\t1024\nVmSwap\t0\nPss\t1536\nPss_Anon\t768\nPrivate_Dirty\t512\n",
                        "cgroup.path\tL3N5c3RlbS5zbGljZS90ZXN0LXdvcmtlci5zZXJ2aWNl\n",
                        "cgroup.memory.current\t15728640\ncgroup.memory.high\t16777216\ncgroup.memory.max\tmax\n",
                        "cgroup.memory.swap.current\t0\ncgroup.event.oom\t3\ncgroup.event.oom_kill\t0\n",
                        "cgroup.pressure.some\tavg10=1.25 avg60=0.50 avg300=0.10 total=1200\n",
                        "cgroup.pressure.full\tavg10=0.00 avg60=0.00 avg300=0.00 total=0\n",
                        "cgroup.stat.anon\t7340032\ncgroup.stat.file\t5242880\ncgroup.stat.kernel\t3145728\n",
                        "cgroup.stat.shmem\t2097152\ncgroup.stat.pgmajfault\t0\ncgroup.stat.pgsteal\t17\n",
                        "cgroup.parent\t1\ncgroup.parent.memory.current\t23068672\n",
                        "cgroup.parent.memory.max\t33554432\ncgroup.parent.memory.swap.current\t0\ncgroup.parent.memory.swap.max\t0\n",
                        "cgroup.parents\tmount-root\nend\n",
                    )
                } else {
                    "w11term-health-process-memory-v1\nVmRSS\t8192\nRssAnon\t4096\nVmSwap\t0\nend\n"
                };
                s.data(c, response.as_bytes().to_vec())?;
                s.exit_status_request(c, 0)?;
            }
            s.eof(c)?;
            s.close(c)?;
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if command.starts_with(b"/bin/sh -c '# w11term-health-process-handles-v5")
            && command.ends_with(b" w11term-health-process-handles 42 7 0 65536")
            && let Ok(count) = fs::read_to_string(self.root.join("descriptor-watch-count"))
        {
            writeln!(
                fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(self.root.join("descriptor-watch-trace"))?,
                "{c}"
            )?;
            s.channel_success(c)?;
            // Leave exactly one approved count channel idle. The next slot
            // must recover on the same connection without a user restart.
            let missed = self.root.join("skip-descriptor-count");
            if count.trim() == "7" && missed.is_file() {
                fs::rename(missed, self.root.join("skipped-descriptor-count"))?;
                return Ok(());
            }
            s.data(c, format!(
                "w11term-health-process-handles-v5\x0090a364b8-a5d7-405f-8d04-920a94650d99\x00{}\x00complete\x0064\x00unlimited\x00end\x00limited\x00none\x00\x00end\x00complete\x00",
                count.trim()
            ).into_bytes())?;
            s.exit_status_request(c, 0)?;
            s.eof(c)?;
            s.close(c)?;
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if command.starts_with(b"/bin/sh -c '# w11term-health-process-handles-v5")
            && command.ends_with(b" w11term-health-process-handles 42 7 256 65536")
            && let Ok(mode) = fs::read_to_string(self.root.join("process-handles-mode"))
        {
            writeln!(
                fs::OpenOptions::new()
                    .append(true)
                    .open(self.root.join("process-handles-trace"))?,
                "{c}"
            )?;
            s.channel_success(c)?;
            if mode == "changed" {
                s.extended_data(
                    c, 1,
                    b"This PID now belongs to a different process. Select a current process in SSH Health.\n".to_vec(),
                )?;
                s.exit_status_request(c, 1)?;
            } else {
                let response = fs::read(self.root.join("process-handles-output"))?;
                let gate = self.root.join("hold-process-handles-reply");
                if gate.is_file() {
                    let handle = s.handle();
                    tokio::spawn(async move {
                        if tokio::time::timeout(Duration::from_secs(10), async {
                            while gate.is_file() {
                                tokio::time::sleep(Duration::from_millis(20)).await;
                            }
                        })
                        .await
                        .is_err()
                        {
                            return;
                        }
                        let _ = handle.data(c, response).await;
                        let _ = handle.exit_status_request(c, 0).await;
                        let _ = handle.eof(c).await;
                        let _ = handle.close(c).await;
                    });
                    return Ok(());
                }
                s.data(c, response)?;
                s.exit_status_request(c, 0)?;
            }
            s.eof(c)?;
            s.close(c)?;
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if command.starts_with(b"/bin/sh -c '# w11term-health-process-executable-v1")
            && command.ends_with(b" w11term-health-process-executable 42 7")
            && let Ok(path) = fs::read(self.root.join("process-executable-target"))
        {
            s.channel_success(c)?;
            s.data(c, path)?;
            s.exit_status_request(c, 0)?;
            s.eof(c)?;
            s.close(c)?;
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if let Ok(command) = std::str::from_utf8(command)
            && command.starts_with("/bin/sh -c '# w11term-health-process-details-v2")
            && let Ok(mode) = fs::read_to_string(self.root.join("process-details-mode"))
        {
            let (parent, started) = match mode.as_str() {
                "parents" if command.ends_with(" w11term-health-process-details 124 15 16385") => {
                    ("222", "15")
                }
                "parents" if command.ends_with(" w11term-health-process-details 222 12 16385") => {
                    ("42", "12")
                }
                "parents" if command.ends_with(" w11term-health-process-details 42 7 16385") => {
                    ("0", "7")
                }
                _ if command.ends_with(" w11term-health-process-details 42 7 16385") => ("10", "7"),
                _ => {
                    s.channel_failure(c)?;
                    return Ok(());
                }
            };
            writeln!(
                fs::OpenOptions::new()
                    .append(true)
                    .open(self.root.join("health-trace"))?,
                "process-details {c}"
            )?;
            s.channel_success(c)?;
            let fields = [
                "w11term-health-process-details-v2",
                parent,
                "1000",
                "/usr/bin/worker",
                "/work area",
                if mode == "same-directory" { "1" } else { "0" },
                started,
                "1",
                "worker",
                "--label",
                "two words",
                "",
                "",
            ];
            let mut data = fields.join("\0").into_bytes();
            if matches!(mode.as_str(), "many-arguments" | "parents") {
                data.extend_from_slice(
                    b"four\0five\0six\0seven\0it's $literal\0line\nbreak\0\xff\0--config=/usr/bin/worker\0--log=/var/log/my worker.log\0",
                );
            }
            s.data(c, data)?;
            s.exit_status_request(c, 0)?;
            s.eof(c)?;
            s.close(c)?;
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if let Ok(command) = std::str::from_utf8(command)
            && command.starts_with("/bin/sh -c '# w11term-health-process-service-v1")
            && let Some((_, identity)) = command.rsplit_once(" w11term-health-process-service ")
            && let Ok(started) = fs::read_to_string(self.root.join("process-service-current-start"))
        {
            let mut trace = fs::OpenOptions::new()
                .append(true)
                .open(self.root.join("services-trace"))?;
            writeln!(trace, "process-service {c} {identity}")?;
            s.channel_success(c)?;
            if identity == format!("42 {}", started.trim()) {
                s.data(c, b"s \"worker@demo.service\"\n".to_vec())?;
                s.exit_status_request(c, 0)?;
            } else {
                s.extended_data(
                    c,
                    1,
                    b"This PID now belongs to a different process. Select a current process in SSH Health.\n".to_vec(),
                )?;
                s.exit_status_request(c, 1)?;
            }
            s.eof(c)?;
            s.close(c)?;
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if let Ok(mode) = fs::read_to_string(self.root.join("service-main-process-mode"))
            && let Ok(command) = std::str::from_utf8(command)
            && command.starts_with("/bin/sh -c '# w11term-health-service-main-process-v1")
        {
            if !command.ends_with(" w11term-health-service-main-process 42 'worker@canonical.service' 16385 0123456789abcdef0123456789abcdef") {
                s.channel_failure(c)?;
                return Ok(());
            }
            writeln!(
                fs::OpenOptions::new()
                    .append(true)
                    .open(self.root.join("services-trace"))?,
                "main-process {c}"
            )?;
            s.channel_success(c)?;
            if mode == "changed" {
                s.extended_data(
                    c,
                    1,
                    b"The service main process changed. Refresh its service details.\n".to_vec(),
                )?;
                s.exit_status_request(c, 1)?;
            } else {
                let fields = [
                    "w11term-health-process-details-v2",
                    "10",
                    "1000",
                    "/usr/bin/service-worker",
                    "/work area",
                    "1",
                    "7",
                    "1",
                    "service-worker",
                    "--label",
                    "two words",
                    "",
                ];
                s.data(c, fields.join("\0").into_bytes())?;
                s.exit_status_request(c, 0)?;
            }
            s.eof(c)?;
            s.close(c)?;
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if let Ok(mode) = fs::read_to_string(self.root.join("service-details-mode"))
            && let Ok(command) = std::str::from_utf8(command)
            && command.starts_with("/bin/sh -c '# w11term-health-service-details-v1")
        {
            let (kind, fixture) =
                if command.ends_with(" w11term-health-service-details 'cache.service'") {
                    ("related-details", "related-service-details-output")
                } else {
                    ("details", "service-details-output")
                };
            let alias_removed = self.root.join("service-enablement-alias-removed").is_file();
            let selected_worker = if alias_removed {
                "'worker@canonical.service'"
            } else {
                "'worker@demo.service'"
            };
            if (kind == "details"
                && !command.ends_with(&format!(
                    " w11term-health-service-details {selected_worker}"
                )))
                || !command.contains("TZ=UTC0")
                || command.contains("Environment")
            {
                s.channel_failure(c)?;
                return Ok(());
            }
            writeln!(
                fs::OpenOptions::new()
                    .append(true)
                    .open(self.root.join("services-trace"))?,
                "{kind} {c}"
            )?;
            let response = if mode == "different" {
                b"Id=other.service\nNames=other.service\n".to_vec()
            } else {
                fs::read(self.root.join(fixture))?
            };
            s.channel_success(c)?;
            s.data(c, response)?;
            s.exit_status_request(c, 0)?;
            s.eof(c)?;
            s.close(c)?;
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if command.starts_with(b"/bin/sh -c '# w11term-health-systemd-timers-v1")
            && (command.ends_with(b" w11term-health-systemd-timers")
                || command.ends_with(b" w11term-health-systemd-timers installed"))
            && let Ok(mode) = fs::read_to_string(self.root.join("systemd-timers-mode"))
        {
            let global = command.ends_with(b" installed");
            let mut trace = fs::OpenOptions::new()
                .append(true)
                .open(self.root.join("services-trace"))?;
            writeln!(trace, "timers {c}")?;
            writeln!(
                trace,
                "timer-scope {c} {}",
                if global { "installed" } else { "loaded" }
            )?;
            if mode == "reject" {
                s.channel_failure(c)?;
            } else {
                let mut output = fs::read(self.root.join("systemd-timers-output"))?;
                if global {
                    output.extend_from_slice(b"\n--w11term-installed-timers--\n");
                    if mode == "installed-denied" {
                        output.extend_from_slice(b"\n--w11term-installed-timers-unavailable--\n");
                    } else {
                        output.extend_from_slice(&fs::read(
                            self.root.join("systemd-timer-files-output"),
                        )?);
                        output.extend_from_slice(b"\n--w11term-installed-timers-end--\n");
                    }
                }
                s.channel_success(c)?;
                s.data(c, output)?;
                s.exit_status_request(c, 0)?;
                s.eof(c)?;
            }
            s.close(c)?;
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if let Ok(mode) = fs::read_to_string(self.root.join("timer-calendar-mode"))
            && let Ok(command) = std::str::from_utf8(command)
            && let Some(expression) = command.strip_prefix(
                "exec env -u TZ LC_ALL=C SYSTEMD_COLORS=0 SYSTEMD_URLIFY=0 systemd-analyze --no-pager --iterations=5 -- calendar "
            )
        {
            let body = match expression {
                "'Mon *-*-* 02:00:00 America/Los_Angeles'" => concat!(
                    "Next elapse: Mon 2026-03-02 02:00:00 PST\n",
                    "(in UTC): Mon 2026-03-02 10:00:00 UTC\n",
                    "Iter. #2: Mon 2026-03-09 02:00:00 PDT\n",
                    "(in UTC): Mon 2026-03-09 09:00:00 UTC\n",
                ),
                "'Sat *-*-* 04:00:00'" => "Next elapse: Sat 2026-03-07 04:00:00 UTC\n",
                _ => {
                    s.channel_failure(c)?;
                    return Ok(());
                }
            };
            writeln!(
                fs::OpenOptions::new().append(true).open(self.root.join("timer-calendar-trace"))?,
                "{c} {expression}"
            )?;
            if mode == "reject" {
                s.channel_failure(c)?;
            } else {
                s.channel_success(c)?;
                s.data(c, body.as_bytes().to_vec())?;
                s.exit_status_request(c, 0)?;
                s.eof(c)?;
            }
            s.close(c)?;
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if command.starts_with(b"/bin/sh -c '# w11term-health-systemd-timer-details-v1")
            && let Some(output) = [
                ("cache-refresh.timer", "systemd-timer-details-output"),
                (
                    "backup-inactive.timer",
                    "systemd-inactive-timer-details-output",
                ),
            ]
            .into_iter()
            .find_map(|(name, output)| {
                command
                    .ends_with(format!(" w11term-health-systemd-timer-details '{name}'").as_bytes())
                    .then_some(output)
            })
            && let Ok(mode) = fs::read_to_string(self.root.join("systemd-timer-details-mode"))
        {
            writeln!(
                fs::OpenOptions::new()
                    .append(true)
                    .open(self.root.join("services-trace"))?,
                "timer-details {c}"
            )?;
            if mode == "reject" {
                s.channel_failure(c)?;
            } else {
                s.channel_success(c)?;
                s.data(c, fs::read(self.root.join(output))?)?;
                s.exit_status_request(c, 0)?;
                s.eof(c)?;
            }
            s.close(c)?;
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if command == b"LC_ALL=C SYSTEMD_COLORS=0 SYSTEMD_URLIFY=0 journalctl --no-pager --quiet --output=short-iso --lines=200 --unit='cache.service'"
            && let Ok(body) = fs::read(self.root.join("timer-service-journal"))
        {
            writeln!(
                fs::OpenOptions::new().append(true).open(self.root.join("services-trace"))?,
                "timer-journal {c}"
            )?;
            s.channel_success(c)?;
            s.data(c, body)?;
            s.exit_status_request(c, 0)?;
            s.eof(c)?;
            s.close(c)?;
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if self.root.join("systemd-timer-details-mode").is_file()
            && let Ok(command) = std::str::from_utf8(command)
        {
            let prefix = "LC_ALL=C SYSTEMD_COLORS=0 SYSTEMD_URLIFY=0 journalctl --no-pager --quiet --output=short-iso --lines=200 --system --unit='cache-refresh.timer'";
            let record = match command.strip_prefix(prefix) {
                Some("") => Some("systemd[1]: Cache refresh timer waiting"),
                Some(" --priority=warning") => Some("systemd[1]: Cache refresh timer warning"),
                _ => None,
            };
            if let Some(record) = record {
                writeln!(
                    fs::OpenOptions::new()
                        .append(true)
                        .open(self.root.join("services-trace"))?,
                    "timer-unit-journal {c} {command}"
                )?;
                s.channel_success(c)?;
                s.data(
                    c,
                    format!("2026-07-01T00:05:01+0000 {record}\n").into_bytes(),
                )?;
                s.exit_status_request(c, 0)?;
                s.eof(c)?;
                s.close(c)?;
                return Ok(());
            }
        }
        #[cfg(feature = "ui-smoke")]
        if let Ok(body) = fs::read(self.root.join("service-dependencies-output"))
            && let Ok(command) = std::str::from_utf8(command)
            && command.starts_with("/bin/sh -c '# w11term-health-service-dependencies-v1")
            && command.ends_with(" w11term-health-service-dependencies 'worker@canonical.service'")
        {
            writeln!(
                fs::OpenOptions::new()
                    .append(true)
                    .open(self.root.join("services-trace"))?,
                "dependencies {c}"
            )?;
            s.channel_success(c)?;
            s.data(c, body)?;
            s.exit_status_request(c, 0)?;
            s.eof(c)?;
            s.close(c)?;
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if let Ok(body) = fs::read(self.root.join("service-runs-output"))
            && let Ok(command) = std::str::from_utf8(command)
            && command.starts_with("/bin/sh -c '# w11term-health-service-runs-v1")
            && command.ends_with(&format!(
                " w11term-health-service-runs '{}' 21 2049",
                fixture_invocation_unit(&self.root)
            ))
        {
            writeln!(
                fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(self.root.join("service-runs-trace"))?,
                "{c}"
            )?;
            s.channel_success(c)?;
            s.data(c, body)?;
            s.exit_status_request(c, 0)?;
            s.eof(c)?;
            s.close(c)?;
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if let Ok(command) = std::str::from_utf8(command)
            && let Some(arguments) = command.strip_prefix(
                "LC_ALL=C SYSTEMD_COLORS=0 SYSTEMD_URLIFY=0 journalctl --no-pager --quiet --output=short-iso --lines=200",
            )
            && let Some(severity) = invocation_fixture_severity(&self.root, arguments, OLDER_INVOCATION)
            && let Ok(body) = fs::read(self.root.join(format!("older-invocation{severity}-output")))
        {
            writeln!(
                fs::OpenOptions::new().append(true).open(self.root.join("services-trace"))?,
                "older-invocation {c}\n{command}"
            )?;
            s.channel_success(c)?;
            s.data(c, body)?;
            s.exit_status_request(c, 0)?;
            s.eof(c)?;
            s.close(c)?;
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if let Ok(command) = std::str::from_utf8(command)
            && let Some(arguments) = command.strip_prefix(
                "LC_ALL=C SYSTEMD_COLORS=0 SYSTEMD_URLIFY=0 journalctl --no-pager --quiet --output=short-iso --lines=200",
            )
            && let Some(severity) = invocation_fixture_severity(&self.root, arguments, CURRENT_INVOCATION)
            && let Ok(body) = fs::read(self.root.join(format!("invocation-journal{severity}-output")))
        {
            writeln!(
                fs::OpenOptions::new()
                    .append(true)
                    .open(self.root.join("services-trace"))?,
                "invocation-journal {c}\n{command}"
            )?;
            s.channel_success(c)?;
            s.data(c, body)?;
            s.exit_status_request(c, 0)?;
            s.eof(c)?;
            s.close(c)?;
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if let Ok(mode) = fs::read_to_string(self.root.join("services-mode"))
            && let Ok(command) = std::str::from_utf8(command)
            && (command.starts_with("/bin/sh -c '# w11term-systemd-services-v1")
                || command.starts_with("/bin/sh -c '# w11term-group-failed-services-v1")
                || command.starts_with("LC_ALL=C SYSTEMD_COLORS=0 SYSTEMD_URLIFY=0 journalctl "))
        {
            let journal = !command.starts_with("/bin/sh");
            let service_recent = "LC_ALL=C SYSTEMD_COLORS=0 SYSTEMD_URLIFY=0 journalctl --no-pager --quiet --output=short-iso --lines=200 --unit='worker@demo.service'";
            let severity = service_journal_severity(command, service_recent).unwrap_or_default();
            let pinned = self.root.join("pinned-service-output").is_file()
                && command == format!("{service_recent} --boot={PREVIOUS_JOURNAL_BOOT}");
            let kind = if command.starts_with("/bin/sh -c '# w11term-group-failed-services-v1") {
                "failed-services"
            } else if pinned {
                "pinned-service"
            } else if journal {
                "journal"
            } else {
                "services"
            };
            let mut trace = fs::OpenOptions::new()
                .append(true)
                .open(self.root.join("services-trace"))?;
            writeln!(trace, "{kind} {c}")?;
            if journal {
                writeln!(trace, "{command}")?;
            }
            if mode == "reject"
                || (journal
                    && !pinned
                    && severity.is_empty()
                    && !command.ends_with("--unit='worker@demo.service'"))
            {
                s.channel_failure(c)?;
                return Ok(());
            }
            s.channel_success(c)?;
            let handle = s.handle();
            let release = self.root.join("services-release");
            let response = fs::read(self.root.join(format!("{kind}{severity}-output")))?;
            tokio::spawn(async move {
                if mode == "hold"
                    && tokio::time::timeout(Duration::from_secs(10), async {
                        while !release.is_file() {
                            tokio::time::sleep(Duration::from_millis(20)).await;
                        }
                    })
                    .await
                    .is_err()
                {
                    return;
                }
                let _ = handle.data(c, response).await;
                let _ = handle.exit_status_request(c, 0).await;
                let _ = handle.eof(c).await;
                let _ = handle.close(c).await;
            });
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if command.starts_with(b"/bin/sh -c '# w11term-health-v1")
            && let Ok(mode) = fs::read_to_string(self.root.join("health-mode"))
        {
            let include_storage = command.ends_with(b" w11term-health processes-io");
            let include_processes =
                include_storage || command.ends_with(b" w11term-health processes");
            let mut trace = fs::OpenOptions::new()
                .append(true)
                .open(self.root.join("health-trace"))?;
            if include_storage {
                writeln!(trace, "process-io-probe {c}")?;
            } else if include_processes {
                writeln!(trace, "process-probe {c}")?;
            }
            writeln!(trace, "probe {c}")?;
            if mode == "reject" {
                s.channel_failure(c)?;
                return Ok(());
            }
            s.channel_success(c)?;
            let handle = s.handle();
            let response = if mode == "oversize" {
                let kib = if include_storage {
                    1024
                } else if include_processes {
                    768
                } else {
                    256
                };
                vec![b'x'; kib * 1024 + 1]
            } else {
                let sample = if mode == "sequence" {
                    // A Windows ReplaceFile can briefly hide the old path.
                    // Only read completed samples, which never change in place.
                    let entries = fs::read_dir(self.root.join("health-samples"))?
                        .collect::<std::io::Result<Vec<_>>>()?;
                    entries
                        .into_iter()
                        .map(|entry| entry.path())
                        .filter(|path| path.extension().is_some_and(|ext| ext == "ready"))
                        .max()
                        .ok_or_else(|| anyhow::anyhow!("No completed Health sample"))?
                } else {
                    self.root.join("health-sample")
                };
                let mut response = fs::read(sample)?;
                if include_processes {
                    anyhow::ensure!(response.ends_with(b"end\n"));
                    response.truncate(response.len() - b"end\n".len());
                    if include_storage {
                        response.extend(fs::read(self.root.join("health-io-sample"))?);
                    } else if self.root.join("advance-process-samples").is_file() {
                        self.process_step += 1;
                        response.extend(
                            native_gui::process_browser_sample(self.process_step).as_bytes(),
                        );
                    } else {
                        response.extend(fs::read(self.root.join("health-process-sample"))?);
                    }
                    response.extend_from_slice(b"end\n");
                }
                response
            };
            let release = self.root.join("health-release");
            if mode == "hold" {
                fs::write(self.root.join("health-ready"), [])?;
            } else if mode == "oom-record" {
                fs::write(self.root.join("oom-record-sampled"), [])?;
            }
            tokio::spawn(async move {
                if mode == "hold"
                    && tokio::time::timeout(Duration::from_secs(12), async {
                        while !release.is_file() {
                            tokio::time::sleep(Duration::from_millis(20)).await;
                        }
                    })
                    .await
                    .is_err()
                {
                    return;
                }
                let _ = handle.data(c, response).await;
                let _ = handle.exit_status_request(c, 0).await;
                let _ = handle.eof(c).await;
                let _ = handle.close(c).await;
            });
            return Ok(());
        }
        if let Some((_, tools)) = std::str::from_utf8(command)
            .ok()
            .filter(|command| command.starts_with("/bin/bash -c '# w11term-diagnostic-tools-v1"))
            .and_then(|command| command.rsplit_once("' w11term-diagnostic-tools "))
        {
            let missing =
                fs::read_to_string(self.root.join("missing-diagnostic-tool")).unwrap_or_default();
            let distro = fixture_distro(&self.root);
            let mut response = format!("w11term-diagnostic-tools-v1\t{distro}\tapt-get\t0\n");
            for name in tools.split_whitespace() {
                let present = u8::from(!missing.split_whitespace().any(|tool| name == tool));
                response.push_str(&format!("{name}\t{present}\n"));
            }
            fs::write(self.root.join("diagnostic-tool-inspection"), tools)?;
            s.channel_success(c)?;
            s.data(c, response.into_bytes())?;
            s.exit_status_request(c, 0)?;
            s.eof(c)?;
            s.close(c)?;
            return Ok(());
        }
        if let Some((_, args)) = std::str::from_utf8(command)
            .ok()
            .filter(|command| command.starts_with("/bin/bash -c '# w11term-packet-capture-v1"))
            .and_then(|command| command.rsplit_once("' w11term-packet-capture "))
        {
            s.channel_success(c)?;
            if args == "interfaces" {
                s.data(c, capture_probe_response(&self.root, "tcpdump", "1.any (Pseudo-device) [Up, Running]\n2.eth0 [Up, Running, Connected]\n3.lo [Up, Running, Loopback]\nroute eth0\n"))?;
                s.exit_status_request(c, 0)?;
                s.eof(c)?;
                s.close(c)?;
            } else if args.starts_with("inspect ") {
                let trace = self.root.join("pcap-review-trace");
                if trace.is_file() {
                    writeln!(fs::OpenOptions::new().append(true).open(trace)?, "{args}")?;
                }
                s.data(
                    c,
                    capture_probe_response(
                        &self.root,
                        "tcpdump",
                        "w11term-packet-plan-v1\ttmpfs\t12:34\t/dev/shm\n",
                    ),
                )?;
                s.exit_status_request(c, 0)?;
                s.eof(c)?;
                s.close(c)?;
            } else {
                let ring = args.rsplit_once(" w11term-ring-v1 ");
                // The quoted job precedes optional unquoted namespace and
                // interface-index tags. The ring worker is itself quoted.
                let job = ring
                    .map_or(args, |(prefix, _)| prefix)
                    .split_ascii_whitespace()
                    .rev()
                    .find_map(|word| word.strip_prefix('\'')?.strip_suffix('\''))
                    .unwrap();
                anyhow::ensure!(
                    job.len() == 32 && job.bytes().all(|byte| byte.is_ascii_hexdigit())
                );
                fs::write(self.root.join("pcap-started"), args)?;
                let remote = self
                    .root
                    .join("dev")
                    .join("shm")
                    .join(format!("w11term-pcap-{job}"));
                fs::create_dir_all(&remote)?;
                if ring.is_some() {
                    for slot in 0..2 {
                        fs::write(
                            remote.join(format!("segment-{slot}.pcap")),
                            packet_ring_segment(slot),
                        )?;
                    }
                } else if self.root.join("pcap-source").is_file() {
                    fs::copy(self.root.join("pcap-source"), remote.join("capture.pcap"))?;
                } else {
                    fs::write(remote.join("capture.pcap"), PCAP_FIXTURE)?;
                }
                fs::write(
                    self.root.join(format!("pcap-ack-{c}")),
                    remote.to_str().unwrap(),
                )?;
                if !self.root.join("pcap-wait-for-stop").is_file() {
                    packet_capture_ready(
                        s,
                        c,
                        "packets",
                        self.root.join("pcap-bad-digest").is_file(),
                        &remote,
                    )?;
                }
            }
            return Ok(());
        }
        if let Some((_, args)) = std::str::from_utf8(command)
            .ok()
            .filter(|command| command.starts_with("/bin/bash -c '# w11term-syscall-capture-v1"))
            .and_then(|command| command.rsplit_once("' w11term-syscall-capture "))
        {
            s.channel_success(c)?;
            let inspect_thread = args.starts_with("inspect-thread ");
            if inspect_thread || args.starts_with("capture-thread ") {
                let fields = args.split_ascii_whitespace().collect::<Vec<_>>();
                anyhow::ensure!(fields.len() == 12 && fields[6] == "'42'" && fields[11] == "'43'");
                if inspect_thread {
                    anyhow::ensure!(fields[7..11] == ["''"; 4]);
                } else {
                    anyhow::ensure!(
                        fields[9] == format!("'{}'", syscall_thread_identity(&self.root))
                    );
                }
            }
            if inspect_thread || args.starts_with("inspect ") || args.starts_with("inspect-pid ") {
                let identity = if inspect_thread {
                    fs::read_to_string(self.root.join("syscall-thread-identity"))
                        .unwrap_or_else(|_| syscall_thread_identity(&self.root))
                } else if args.starts_with("inspect-pid ") {
                    let ticks = fs::read_to_string(self.root.join("profile-start-ticks"))
                        .ok()
                        .and_then(|value| value.parse::<u64>().ok())
                        .unwrap_or(800);
                    format!("{ticks}:fixture-identity")
                } else {
                    "fixture-identity".to_string()
                };
                s.data(
                    c,
                    capture_probe_response(
                        &self.root,
                        "strace",
                        format!("w11term-syscall-plan-v1\t/home/test\t/bin/sh\t{identity}\n"),
                    ),
                )?;
                s.exit_status_request(c, 0)?;
                s.eof(c)?;
                s.close(c)?;
            } else {
                let job = args
                    .split_ascii_whitespace()
                    .nth(10)
                    .unwrap()
                    .trim_matches('\'');
                anyhow::ensure!(
                    job.len() == 32 && job.bytes().all(|byte| byte.is_ascii_hexdigit())
                );
                let remote = self.root.join("tmp").join(format!("w11term-strace-{job}"));
                fs::create_dir_all(&remote)?;
                let trace = if args.starts_with("capture-thread ") {
                    thread_syscall_fixture()
                } else {
                    SYSCALL_FIXTURE
                };
                fs::write(remote.join("trace.strace"), trace)?;
                fs::write(
                    self.root.join(format!("syscall-ack-{c}")),
                    remote.to_str().unwrap(),
                )?;
                fs::write(self.root.join("syscall-started"), args)?;
            }
            return Ok(());
        }
        if command.starts_with(b"/bin/sh -c '# w11term-linux-triage-v1")
            && let Ok(report) = fs::read(self.root.join("triage-response"))
        {
            fs::write(self.root.join("triage-command"), command)?;
            s.channel_success(c)?;
            if self.root.join("triage-wait-for-stop").is_file() {
                fs::write(self.root.join(format!("triage-stop-{c}")), report)?;
                s.data(
                    c,
                    concat!(
                        "w11term-triage-progress\tuptime\n",
                        "w11term-triage-progress\tdmesg\n",
                        "w11term-triage-progress\tvmstat\n",
                    )
                    .as_bytes()
                    .to_vec(),
                )?;
                return Ok(());
            }
            s.data(c, report)?;
            s.exit_status_request(c, 0)?;
            s.eof(c)?;
            s.close(c)?;
            return Ok(());
        }
        if let Ok(command) = std::str::from_utf8(command)
            && command.starts_with("/bin/sh -c '# w11term-cpu-profile-v1")
            && command.contains("w11term-cpu-launch-v2")
        {
            use base64::{Engine as _, engine::general_purpose::STANDARD};
            let directory = "/tmp/work space";
            let program = "/tmp/work space/cpu worker";
            let identity = fs::read_to_string(self.root.join("profile-launch-identity"))
                .unwrap_or_else(|_| "fixture-executable-identity".into());
            let mut reply = format!(
                "w11term-cpu-launch-v2\t{}\t{}\t{}\n",
                STANDARD.encode(directory),
                STANDARD.encode(program),
                STANDARD.encode(&identity),
            );
            let argv = r#"'one arg' 'it'\''s $literal' '' '--child'"#;
            let matches_target = |resolved_dir: &str, resolved_program: &str, resolved_id: &str| {
                [73, 79].into_iter().any(|frequency| {
                    command.ends_with(&format!(
                        " 2 {frequency} fp 32768 4096 '{directory}' './cpu worker' '{resolved_dir}' '{resolved_program}' '{resolved_id}' {argv}"
                    ))
                })
            };
            fs::write(self.root.join("profile-launch-wire"), command)?;
            s.channel_success(c)?;
            if matches_target(directory, program, &identity) {
                fs::write(self.root.join("profile-launched"), [])?;
                let raw = command.contains(" 74 launch-raw ");
                let outcome = if self.root.join("profile-wait-for-stop").is_file() {
                    "stopped\n"
                } else {
                    "timeout\n"
                };
                reply.push_str(outcome);
                reply.push_str(concat!(
                    "42 20.0: cpu-clock:u: ab main (/tmp/work space/cpu worker)\n",
                    "43 20.1: cpu-clock:u: ac child (/tmp/work space/cpu worker)\n",
                    "\nw11term-cpu-profile-end\n",
                ));
                if hold_profile_for_stop(&self.root, c, raw, reply.as_bytes())? {
                    return Ok(());
                }
                if raw {
                    s.data(c, perf_data_header().into_bytes())?;
                    s.data(c, PERF_DATA_FIXTURE.to_vec())?;
                }
            } else if !matches_target("", "", "") {
                let tail = command.chars().rev().take(200).collect::<Vec<_>>();
                let tail: String = tail.into_iter().rev().collect();
                s.extended_data(
                    c,
                    1,
                    format!("Unexpected reviewed command suffix: {tail}").into_bytes(),
                )?;
                s.exit_status_request(c, 2)?;
                s.eof(c)?;
                s.close(c)?;
                return Ok(());
            }
            s.data(c, reply.into_bytes())?;
            s.exit_status_request(c, 0)?;
            s.eof(c)?;
            s.close(c)?;
            return Ok(());
        }
        if let Some((_, args)) = std::str::from_utf8(command)
            .ok()
            .filter(|command| command.starts_with("/bin/sh -c '# w11term-cpu-profile-v1"))
            .and_then(|command| command.rsplit_once("' "))
        {
            let args: Vec<_> = args.split_ascii_whitespace().collect();
            s.channel_success(c)?;
            match args.as_slice() {
                [
                    "12",
                    "inspect",
                    "42",
                    "0",
                    "2",
                    "99",
                    "fp",
                    "32768",
                    "4096",
                    "43",
                    "-",
                ] => {
                    let (process, thread) = process_thread_ticks(&self.root);
                    s.data(
                        c,
                        format!("w11term-cpu-thread-v1\t{process}\td29ya2Vy\t43\t{thread}\n")
                            .into_bytes(),
                    )?;
                    s.exit_status_request(c, 0)?;
                }
                [
                    "14",
                    "capture",
                    "42",
                    "7",
                    "2",
                    "99",
                    "fp",
                    "32768",
                    "4096",
                    "43",
                    "8",
                ] => {
                    if process_thread_ticks(&self.root) != (7, 8) {
                        s.extended_data(c, 1, b"The target thread changed.\n".to_vec())?;
                        s.exit_status_request(c, 2)?;
                    } else {
                        fs::write(self.root.join("thread-profile-captured"), [])?;
                        let response = self.root.join("thread-profile-response");
                        s.data(
                            c,
                            if response.is_file() {
                                fs::read(response)?
                            } else {
                                concat!(
                                    "w11term-cpu-thread-v1\t7\td29ya2Vy\t43\t8\n",
                                    " 43 22.01: cpu-clock:u: ab thread_hot (worker)\n\n",
                                    "w11term-cpu-profile-end\n",
                                )
                                .as_bytes()
                                .to_vec()
                            },
                        )?;
                        s.exit_status_request(c, 0)?;
                    }
                }
                ["12", "inspect", "42", "0", "2", "99", "fp", "32768", "4096"]
                    if self.root.join("profile-denied").exists() =>
                {
                    s.extended_data(
                        c,
                        1,
                        b"The host denied perf recording for this SSH account. Ask the host administrator about CPU sampling access, then review again.\n".to_vec(),
                    )?;
                    s.exit_status_request(c, 2)?;
                }
                ["12", "inspect", "42", "0", "2", "99", "fp", "32768", "4096"] => {
                    let ticks = fs::read_to_string(self.root.join("profile-start-ticks"))
                        .ok()
                        .and_then(|value| value.parse::<u64>().ok())
                        .unwrap_or(800);
                    s.data(
                        c,
                        capture_probe_response(
                            &self.root,
                            "perf",
                            format!("w11term-cpu-profile-v1\t{ticks}\td29ya2Vy\n"),
                        ),
                    )?;
                    s.exit_status_request(c, 0)?;
                }
                [
                    "14" | "74",
                    "capture" | "capture-raw",
                    "42",
                    "800",
                    "2",
                    "99",
                    "fp",
                    "32768",
                    "4096",
                ] => {
                    let response = fs::read(self.root.join("profile-response"))?;
                    fs::write(self.root.join("profile-captured"), [])?;
                    if hold_profile_for_stop(&self.root, c, args[1] == "capture-raw", &response)? {
                        return Ok(());
                    }
                    if args[1] == "capture-raw" {
                        s.data(c, perf_data_header().into_bytes())?;
                        for chunk in PERF_DATA_FIXTURE.chunks(7) {
                            s.data(c, chunk.to_vec())?;
                        }
                    }
                    s.data(c, response)?;
                    s.extended_data(c, 1, b"Processed 3 events and lost 1 chunks!\n".to_vec())?;
                    s.exit_status_request(c, 0)?;
                }
                _ => {
                    s.extended_data(c, 1, b"The target PID was reused.\n".to_vec())?;
                    s.exit_status_request(c, 2)?;
                }
            }
            s.eof(c)?;
            s.close(c)?;
            return Ok(());
        }
        if let Some(args) = std::str::from_utf8(command).ok().and_then(|command| {
            command
                .split_once("' w11term-tools-sha256 ")
                .map(|(_, args)| args)
        }) {
            let Some(report) = utilities::tool_digest_report(&self.root, args)? else {
                s.channel_failure(c)?;
                return Ok(());
            };
            s.channel_success(c)?;
            s.data(c, report.into_bytes())?;
            s.exit_status_request(c, 0)?;
            s.eof(c)?;
            s.close(c)?;
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if command.starts_with(b"/bin/sh -c ': w11term-login-shell-v1; ")
            && command.ends_with(b"' w11term-login-shell")
            && let Ok(response) = fs::read(self.root.join("login-shell-response"))
        {
            s.channel_success(c)?;
            let gate = self.root.join("hold-login-shell");
            let held = gate.is_file();
            if held {
                fs::write(self.root.join("login-shell-held"), [])?;
                // Keep this below the shell check's four-second deadline.
                tokio::time::timeout(Duration::from_secs(3), async {
                    while gate.is_file() {
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                })
                .await?;
            }
            s.data(c, response)?;
            s.exit_status_request(c, 0)?;
            s.eof(c)?;
            s.close(c)?;
            if held {
                fs::write(self.root.join("login-shell-replied"), [])?;
            }
            return Ok(());
        }
        if command.starts_with(b"/bin/sh -c 'exec 9<")
            && self.root.join("utility-probe-response").is_file()
        {
            s.channel_success(c)?;
            if self.root.join("hold-utility-lock").is_file() {
                s.exit_status_request(c, 3)?;
                s.eof(c)?;
                s.close(c)?;
            } else {
                s.data(c, b"w11term-tools-locked-v1\n".as_slice())?;
            }
            return Ok(());
        }
        if command.starts_with(b"/bin/sh -c 'printf")
            && let Ok(report) = fs::read(self.root.join("utility-probe-response"))
        {
            fs::write(self.root.join("utility-probe-command"), command)?;
            #[cfg(feature = "ui-smoke")]
            {
                let gate = self.root.join("hold-utility-probe");
                if gate.is_file() {
                    fs::write(self.root.join("utility-probe-held"), [])?;
                    // Bound the hold below the tool probe's eight-second deadline.
                    tokio::time::timeout(Duration::from_secs(7), async {
                        while gate.is_file() {
                            tokio::time::sleep(Duration::from_millis(10)).await;
                        }
                    })
                    .await?;
                }
            }
            s.channel_success(c)?;
            s.data(c, report)?;
            s.exit_status_request(c, 0)?;
            s.eof(c)?;
            s.close(c)?;
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if command.starts_with(b"/bin/sh -c '# PID ")
            || command.starts_with(b"/bin/sh -c '# Interface ")
            || command.starts_with(b"/bin/sh -c '# Block device ")
            || command.starts_with(b"/bin/sh -c '# Docker container ")
            || command.starts_with(b"systemctl --system --no-pager show ")
            || command.starts_with(b"journalctl --system --no-pager -n 60 ")
        {
            return self.inspected_scratchpad_exec(c, command, s);
        }
        #[cfg(feature = "ui-smoke")]
        if self.root.join("scratchpad-exec").is_file() {
            if self.root.join("scratchpad-recheck").is_file() {
                anyhow::ensure!(self.root.join("approve-recheck").is_file());
                anyhow::ensure!(command.ends_with(b"-c 'top -b -n 1 -w 120'"));
                writeln!(
                    fs::OpenOptions::new()
                        .append(true)
                        .open(self.root.join("scratchpad-exec"))?,
                    "{}",
                    std::str::from_utf8(command)?
                )?;
                let fresh = "reading from top\n".repeat(16_000)
                    + "omitted sample line\n"
                    + &"later sample\n".repeat(200)
                    + "end of fresh reading";
                s.channel_success(c)?;
                s.data(c, fresh.into_bytes())?;
                s.exit_status_request(c, 0)?;
                s.eof(c)?;
                s.close(c)?;
                return Ok(());
            }
            if self.root.join("scratchpad-parallel").is_file() {
                return self.parallel_scratchpad_exec(c, command, s);
            }
            let (approval, output, status) = match command {
                b"grep '^cpu' /proc/stat && sleep 2 && grep '^cpu' /proc/stat" => (
                    "approve-counters",
                    concat!(
                        "cpu  13322 0 300 5000 0 0 0 0 0 0\n",
                        "cpu0 9001 0 100 2000 0 0 0 0 0 0\n",
                        "cpu1 4321 0 200 3000 0 0 0 0 0 0\n",
                        "cpu  13522 0 300 5200 0 0 0 0 0 0\n",
                        "cpu0 9001 0 100 2200 0 0 0 0 0 0\n",
                        "cpu1 4521 0 200 3000 0 0 0 0 0 0\n",
                    ),
                    0,
                ),
                cmd if cmd == w11term::ssh::triage_intervals::MEMORY.as_bytes() => (
                    "approve-paging",
                    concat!(
                        "pgpgin 10\npgpgout 20\npswpin 30\npswpout 40\npgmajfault 50\n",
                        "pgpgin 15\npgpgout 28\npswpin 37\npswpout 46\npgmajfault 59\n",
                    ),
                    0,
                ),
                b"cat /proc/meminfo" => (
                    "approve-meminfo",
                    "MemTotal: 8192 kB\nMemFree: 1024 kB\nMemAvailable: 6144 kB\nSwapTotal: 0 kB\nSwapFree: 0 kB\n",
                    0,
                ),
                b"cat /proc/loadavg" => ("approve-loadavg", "1.25 0.50 0.20 2/50 123\n", 0),
                cmd if cmd.starts_with(b"/bin/sh -c '# Pressure interval\n") => (
                    "approve-pressure",
                    concat!(
                        "uptime=100.25\n",
                        "resource=cpu\n",
                        "some avg10=1.25 avg60=0.75 avg300=0.50 total=810151\n",
                        "full avg10=0.00 avg60=0.00 avg300=0.00 total=0\n",
                        "resource=memory\n",
                        "some avg10=0.09 avg60=0.10 avg300=0.11 total=230412\n",
                        "full avg10=0.04 avg60=0.03 avg300=0.00 total=100124\n",
                        "resource=io\n",
                        "some avg10=1.21 avg60=1.00 avg300=0.99 total=2109876\n",
                        "full avg10=0.21 avg60=0.30 avg300=0.40 total=500123\n",
                        "uptime=102.50\n",
                        "resource=cpu\n",
                        "some avg10=1.25 avg60=0.75 avg300=0.50 total=822496\n",
                        "full avg10=0.00 avg60=0.00 avg300=0.00 total=0\n",
                        "resource=memory\n",
                        "some avg10=0.09 avg60=0.10 avg300=0.11 total=234512\n",
                        "full avg10=0.04 avg60=0.03 avg300=0.00 total=100124\n",
                        "resource=io\n",
                        "some avg10=1.21 avg60=1.00 avg300=0.99 total=2114876\n",
                        "full avg10=0.21 avg60=0.30 avg300=0.40 total=501110\n",
                    ),
                    0,
                ),
                b"cat /proc/pressure/cpu\ncat /proc/pressure/memory\ncat /proc/pressure/io" => (
                    "approve-pressure",
                    concat!(
                        "some avg10=1.25 avg60=0.75 avg300=0.50 total=810151\n",
                        "full avg10=0.00 avg60=0.00 avg300=0.00 total=0\n",
                        "some avg10=0.09 avg60=0.10 avg300=0.11 total=230412\n",
                        "full avg10=0.04 avg60=0.03 avg300=0.00 total=100124\n",
                        "some avg10=1.21 avg60=1.00 avg300=0.99 total=2109876\n",
                        "full avg10=0.21 avg60=0.30 avg300=0.40 total=500123\n",
                    ),
                    0,
                ),
                b"vmstat 1 5" => ("sample-run", "vmstat-private\x1b[0m", 0),
                b"mpstat 1 5" => ("partial-run", "mpstat-private\x1b[0m", 0),
                b"uptime -p" | Self::FOLDER_UPTIME => ("first-run", "uptime-result\n", 0),
                b"df -h" => ("second-run", "disk-result\n", 7),
                _ => {
                    s.channel_failure(c)?;
                    return Ok(());
                }
            };
            if !self.root.join(approval).is_file() {
                s.channel_failure(c)?;
                return Ok(());
            }
            writeln!(
                fs::OpenOptions::new()
                    .append(true)
                    .open(self.root.join("scratchpad-exec"))?,
                "{}",
                std::str::from_utf8(command)?
            )?;
            s.channel_success(c)?;
            s.data(c, output.as_bytes().to_vec())?;
            if matches!(command, b"vmstat 1 5" | b"mpstat 1 5") {
                // The client closes stdin immediately. Hold stdout open and
                // let the UI witness each stage before the next one arrives.
                self.keep_after_eof.insert(c);
                let peer = s.handle();
                let root = self.root.clone();
                let warning = if command == b"mpstat 1 5" {
                    "partial-private\u{202e}x"
                } else {
                    "warning-private\u{202e}x"
                };
                tokio::spawn(async move {
                    let mut poll = tokio::time::interval(Duration::from_millis(20));
                    let gate = |step: &str| root.join(format!("{approval}-{step}"));
                    let stages = async {
                        while !gate("release-stderr").is_file() {
                            poll.tick().await;
                        }
                        if peer
                            .extended_data(c, 1, warning.as_bytes().to_vec())
                            .await
                            .is_err()
                        {
                            return;
                        }
                        while !gate("release-late").is_file() {
                            poll.tick().await;
                        }
                        // Neither a stopped nor a partially kept check can
                        // accept more bytes or a late success status.
                        let _ = peer.data(c, b"late-private".to_vec()).await;
                        let _ = peer.exit_status_request(c, 0).await;
                        let _ = peer.close(c).await;
                        let _ = fs::write(gate("late-attempted"), []);
                    };
                    let _ = tokio::time::timeout(Duration::from_secs(60), stages).await;
                });
                return Ok(());
            }
            if status != 0 {
                s.extended_data(c, 1, b"disk-warning\n".to_vec())?;
            }
            s.exit_status_request(c, status)?;
            s.eof(c)?;
            s.close(c)?;
            return Ok(());
        }
        let trace = self.root.join("workspace-exec.bin");
        if !trace.exists() {
            s.channel_failure(c)?;
            return Ok(());
        }
        fs::OpenOptions::new()
            .append(true)
            .open(trace)?
            .write_all(command)?;
        let drop_once = self.root.join("drop-before-exec-reply");
        if drop_once.exists() {
            fs::remove_file(drop_once)?;
            s.disconnect(
                russh::Disconnect::ByApplication,
                "fixture lost link before exec reply",
                "en",
            )?;
            return Ok(());
        }
        s.channel_success(c)?;
        s.data(c, b"workspace-command-started\r\n".as_slice())?;
        Ok(())
    }
    async fn shell_request(&mut self, c: ChannelId, s: &mut server::Session) -> anyhow::Result<()> {
        #[cfg(feature = "ui-smoke")]
        {
            if self.root.join("withhold-shell-reply").is_file() {
                fs::write(self.root.join("shell-reply-withheld"), [])?;
                return Ok(());
            }
            let gate = self.root.join("hold-shell-request");
            while gate.is_file() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            if self.root.join("reject-shell-request").is_file() {
                s.channel_failure(c)?;
                return Ok(());
            }
            if self.root.join("drop-shell-before-ready").is_file() {
                s.disconnect(
                    russh::Disconnect::ByApplication,
                    "fixture drops login before the shell is ready",
                    "en",
                )?;
                return Ok(());
            }
        }
        s.channel_success(c)?;
        if let Some(wire) = &self.wire {
            let _ = wire.send(in_band_resize::Wire::Shell(c, s.handle()));
        }
        if let Ok(probe) = fs::read_to_string(self.root.join("dotfiles-shell-probe")) {
            let (shell, extension, startups): (_, _, &[_]) = if probe == "fish" {
                ("fish", "fish", &[".config/fish/config.fish"])
            } else {
                ("bash", "sh", &[".bashrc", ".profile"])
            };
            let managed = self.root.join(".config/w11term/dotfiles");
            let active =
                fs::read_to_string(managed.join(format!("{shell}-current"))).unwrap_or_default();
            let value = active.lines().next().unwrap_or("absent");
            let ready = if value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                // Check the files at the instant of the SSH shell request.
                let bundle = managed.join(format!("{shell}-{value}"));
                bundle.join(format!("prompt.{extension}")).is_file()
                    && bundle.join(format!("environment.{extension}")).is_file()
                    && startups.iter().all(|path| self.root.join(path).is_file())
            } else {
                value == "disabled"
            };
            s.data(
                c,
                format!(
                    "dotfiles-at-shell:{}\r\n",
                    if ready { value } else { "absent" }
                )
                .into_bytes(),
            )?;
        }
        if let Ok(probe) = fs::read_to_string(self.root.join("utility-shell-probe")) {
            let store = self.root.join(".local/share/w11term/tools/portable");
            let selector = fs::read_to_string(store.join("current")).unwrap_or_default();
            let target = selector.lines().nth(1).unwrap_or_default();
            let id = target.rsplit('/').next().filter(|id| id.len() == 64);
            let id = id
                .filter(|id| {
                    store.join("versions").join(id).join("rg").is_file()
                        && self.root.join(".local/bin/rg").is_file()
                })
                .unwrap_or("absent");
            let startup = if probe == "fish" {
                ".config/fish/config.fish"
            } else {
                ".bashrc"
            };
            let path = fs::read_to_string(self.root.join(startup))
                .unwrap_or_default()
                .contains("w11term tool PATH");
            s.data(c, format!("tools-at-shell:{id}:{path}\r\n").into_bytes())?;
        }
        s.data(c, b"ready\r\n".as_slice())?;
        #[cfg(feature = "ui-smoke")]
        if self.root.join("copy-history.vt").is_file() {
            s.data(c, fs::read(self.root.join("copy-history.vt"))?)?;
        }
        #[cfg(feature = "ui-smoke")]
        // The setup fixture can step through prompt, command start and
        // completion independently. Other fixtures only arm the first gate.
        for suffix in ["", "-start", "-finish"] {
            let gate = self.root.join(format!("hold-shell-output{suffix}"));
            if !gate.is_file() {
                break;
            }
            let output = self.root.join(format!("deferred-output{suffix}.vt"));
            // Reserve prewritten output for this shell. A fixture that needs
            // the measured PTY can instead write the data before releasing it.
            let prepared = match fs::read(&output) {
                Ok(bytes) => Some(bytes),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                Err(error) => return Err(error.into()),
            };
            let peer = s.handle();
            tokio::spawn(async move {
                while gate.is_file() {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
                let bytes = match prepared {
                    Some(bytes) => bytes,
                    None => fs::read(output)
                        .expect("write deferred fixture output before releasing its gate"),
                };
                let _ = peer.data(c, bytes).await;
            });
        }
        #[cfg(feature = "ui-smoke")]
        {
            // Let a read-only, background pane lose its connection from the server side.
            let gate = self.root.join("keep-first-connection");
            if gate.is_file() {
                let peer = s.handle();
                tokio::spawn(async move {
                    while gate.is_file() {
                        tokio::time::sleep(Duration::from_millis(25)).await;
                    }
                    let _ = peer
                        .disconnect(
                            russh::Disconnect::ByApplication,
                            "fixture reconnect".into(),
                            "en".into(),
                        )
                        .await;
                });
            }
        }
        if self.root.join("shell directory").is_dir() {
            s.data(c, b"\x1b]133;A\x07$ \x1b]133;B\x07first\r\n\x1b]133;C\x07first result\r\n\x1b]133;D;0\x07".as_slice())?;
            s.data(
                c,
                b"\x1b]133;A\x07$ \x1b]133;B\x07status\r\n\x1b]133;C\x07".as_slice(),
            )?;
            s.data(
                c,
                b"\x1b[35mfixture status\x1b[0m\r\n\x1b]133;D;7\x07".as_slice(),
            )?;
            let earlier_build = self.root.join("shell directory/src/chart.PNG").is_file();
            if earlier_build {
                // The first actionable hint must remain src/trace.rs. Neither
                // a hidden label nor a path with a hidden suffix owns a key.
                s.data(
                    c,
                    b"\x1b[8msecret.log\x1b[28m src/other.rs\x1b[8m.bak\x1b[28m\r\n".as_slice(),
                )?;
                // Both Ctrl+click and keyboard hints must keep using the build
                // directory even after the shell has moved somewhere else.
                s.data(c, b"\x1b]7;file://127.0.0.1/shell%20directory\x07\x1b]133;A\x07$ \x1b]133;B\x07build\r\n\x1b]133;C\x07".as_slice())?;
            }
            s.data(
                c,
                b"src/trace.rs:11:1\r\n\x1b]7;file://127.0.0.1/shell%20directory\x1b\\".as_slice(),
            )?;
            if earlier_build {
                s.data(c, b"src/chart.PNG\r\n".as_slice())?;
            }
            if self
                .root
                .join("shell directory/src/task runner.py")
                .is_file()
            {
                s.data(
                    c,
                    b"  File \"src/task runner.py\", line 4, in check\r\n".as_slice(),
                )?;
            }
            if earlier_build {
                s.data(
                    c,
                    b"\x1b]133;D;1\x07\x1b]7;file://127.0.0.1/shell%20directory/src\x07build complete\r\n"
                        .as_slice(),
                )?;
            }
        }
        Ok(())
    }
    async fn data(
        &mut self,
        c: ChannelId,
        data: &[u8],
        s: &mut server::Session,
    ) -> anyhow::Result<()> {
        #[cfg(feature = "ui-smoke")]
        if self.root.join(format!("docker-shell-{c}")).is_file() {
            match data {
                b"container-probe\r" => s.data(c, b"container-shell-reply\r\n".as_slice())?,
                b"exit\r" => {
                    trace_live_log(&self.root, &format!("container-shell-exit {c}"))?;
                    s.data(c, b"container-shell-ended\r\n".as_slice())?;
                    s.exit_status_request(c, 0)?;
                    s.eof(c)?;
                    s.close(c)?;
                }
                _ => (),
            }
            return Ok(());
        }
        #[cfg(feature = "ui-smoke")]
        if let Ok(mode) =
            fs::read_to_string(self.root.join(format!("docker-filesystem-request-{c}")))
        {
            fs::remove_file(self.root.join(format!("docker-filesystem-request-{c}")))?;
            let id = fs::read_to_string(self.root.join("docker-id"))?;
            let request = format!(
                "GET /containers/{id}/changes HTTP/1.0\r\nHost: docker\r\nConnection: close\r\n\r\n"
            );
            if data != request.as_bytes() {
                s.exit_status_request(c, 1)?;
                s.eof(c)?;
                s.close(c)?;
                return Ok(());
            }
            trace_live_log(&self.root, &format!("filesystem-changes {c} {mode} {id}"))?;
            let body = if mode == "hold" {
                fs::read(self.root.join("docker-filesystem-changes"))?
            } else {
                b"[]".to_vec()
            };
            let mut response = format!(
                "HTTP/1.0 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
                body.len(),
            )
            .into_bytes();
            response.extend(body);
            let release = self.root.join("docker-filesystem-release");
            let handle = s.handle();
            tokio::spawn(async move {
                if mode == "hold"
                    && tokio::time::timeout(Duration::from_secs(10), async {
                        while !release.is_file() {
                            tokio::time::sleep(Duration::from_millis(20)).await;
                        }
                    })
                    .await
                    .is_err()
                {
                    return;
                }
                let _ = handle.data(c, response).await;
                if mode == "replaced" {
                    let _ = handle
                        .extended_data(
                            c,
                            1,
                            b"Docker no longer reports the selected container ID\n".to_vec(),
                        )
                        .await;
                }
                let _ = handle
                    .exit_status_request(c, u32::from(mode == "replaced"))
                    .await;
                let _ = handle.eof(c).await;
                let _ = handle.close(c).await;
            });
            return Ok(());
        }
        if data == b"stop\n" {
            let profile = self.root.join(format!("profile-stop-{c}"));
            if let Ok(report) = fs::read(&profile) {
                fs::remove_file(profile)?;
                s.data(c, report)?;
                s.extended_data(c, 1, b"Processed 3 events and lost 1 chunks!\n".to_vec())?;
                s.exit_status_request(c, 0)?;
                s.eof(c)?;
                s.close(c)?;
                return Ok(());
            }
            let triage = self.root.join(format!("triage-stop-{c}"));
            if let Ok(report) = fs::read(&triage) {
                fs::remove_file(triage)?;
                s.data(c, report)?;
                s.exit_status_request(c, 0)?;
                s.eof(c)?;
                s.close(c)?;
                return Ok(());
            }
        }
        let capture_marker = self.root.join(format!("pcap-ack-{c}"));
        if data == b"stop\n"
            && self.root.join("pcap-wait-for-stop").is_file()
            && let Ok(remote) = fs::read_to_string(&capture_marker)
        {
            fs::write(self.root.join("pcap-stopped"), [])?;
            packet_capture_ready(s, c, "stopped", false, Path::new(&remote))?;
            return Ok(());
        }
        if data == b"verified\n"
            && let Ok(remote) = fs::read_to_string(&capture_marker)
        {
            let remote = PathBuf::from(remote);
            if remote.join("segment-0.pcap").is_file() {
                fs::remove_file(remote.join("segment-0.pcap"))?;
                fs::remove_file(remote.join("segment-1.pcap"))?;
            } else {
                fs::remove_file(remote.join("capture.pcap"))?;
            }
            fs::remove_dir(remote)?;
            fs::remove_file(capture_marker)?;
            fs::write(self.root.join("pcap-verified"), [])?;
            s.data(c, b"w11term-packet-complete-v1\n".to_vec())?;
            s.exit_status_request(c, 0)?;
            s.eof(c)?;
            s.close(c)?;
            return Ok(());
        }
        let syscall_marker = self.root.join(format!("syscall-ack-{c}"));
        if let Ok(remote) = fs::read_to_string(&syscall_marker) {
            if data == b"stop\n" {
                use sha2::{Digest, Sha256};
                let trace = fs::read(Path::new(&remote).join("trace.strace"))?;
                let hash: String = Sha256::digest(&trace)
                    .iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect();
                s.data(
                    c,
                    format!(
                        "w11term-syscall-ready-v1\tstopped\t-\t{}\t{hash}\n",
                        trace.len()
                    )
                    .into_bytes(),
                )?;
            } else if data == b"verified\n" {
                let remote = PathBuf::from(remote);
                fs::remove_file(remote.join("trace.strace"))?;
                fs::remove_dir(remote)?;
                fs::remove_file(syscall_marker)?;
                fs::write(self.root.join("syscall-verified"), [])?;
                s.data(c, b"w11term-syscall-complete-v1\n".to_vec())?;
                s.exit_status_request(c, 0)?;
                s.eof(c)?;
                s.close(c)?;
            }
            return Ok(());
        }
        if self.channels.contains_key(&c) {
            if let Some(wire) = &self.wire {
                let _ = wire.send(in_band_resize::Wire::Input(c, data.to_vec()));
                return Ok(());
            }
            #[cfg(feature = "ui-smoke")]
            if self.root.join("split-inputs").is_dir() {
                fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(self.root.join("split-inputs").join(c.to_string()))?
                    .write_all(data)?;
                if self.root.join("notification-fixture").is_file() {
                    if let Some(outbound) = data.strip_prefix(b"notification-fixture:") {
                        s.data(c, outbound.to_vec())?;
                        return Ok(());
                    }
                    if data.starts_with(b"\x1b]99;") {
                        // Record real terminal replies without reflecting them back as requests.
                        return Ok(());
                    }
                }
                let report: Option<&[u8]> = match data {
                    b"report-history" => Some(concat!(
                        "\x1b]133;A\x07$ \x1b]133;B\x07no-folder\r\n\x1b]133;C\x07\x1b]133;D;0\x07",
                        "\x1b]7;file://127.0.0.1/srv/Build%27s%20Folder%3B%23\x07",
                        "\x1b]133;A\x07$ \x1b]133;B\x07build-release\r\n\x1b]133;C\x07result\r\n",
                        "\x1b]7;file:///srv/later\x07\x1b]133;D;1\x07",
                        "\x1b]7;file://other.invalid/srv/invalid\x07",
                        "\x1b]133;A\x07$ \x1b]133;B\x07other-host\r\n\x1b]133;C\x07result\r\n\x1b]133;D;0\x07",
                        "history-reported\r\n"
                    ).as_bytes()),
                    b"report-foreign" => Some(b"\x1b]7;file://unrelated.invalid/srv/foreign\x1b\\\r\nforeign-reported\r\n"),
                    b"report-current" => Some(b"\x1b]7;file://127.0.0.1/srv/Pilot%27s%20Work\x1b\\\r\ncurrent-reported\r\n"),
                    b"report-current-again" => Some(b"\x1b]7;file://127.0.0.1/srv/Pilot%27s%20Work\x1b\\\r\ncurrent-confirmed\r\n"),
                    b"nested-host" => Some(b"\x1b]1337;RemoteHost=test@nested.invalid\x07nested-host-seen\r\n"),
                    b"nested-dir" => Some(b"\x1b]1337;CurrentDir=/tmp/nested-only\x07nested-dir-seen\r\n"),
                    b"other-login" => Some(b"\x1b]1337;RemoteHost=other@127.0.0.1\x07\x1b]1337;CurrentDir=/home/other\x07other-login-seen\r\n"),
                    b"login-host" => Some(b"\x1b]1337;RemoteHost=test@127.0.0.1\x1b\\login-host-seen\r\n"),
                    b"literal-dir" => Some("\x1b]1337;CurrentDir=/srv/Pilot's 100%2F;#雪\x1b\\literal-dir-seen\r\n".as_bytes()),
                    _ => None,
                };
                if let Some(report) = report {
                    s.data(c, report)?;
                    return Ok(());
                }
            }
            #[cfg(feature = "ui-smoke")]
            if self.root.join("keyboard-input.bin").exists() {
                fs::OpenOptions::new()
                    .append(true)
                    .open(self.root.join("keyboard-input.bin"))?
                    .write_all(data)?;
            }
            #[cfg(feature = "ui-smoke")]
            if data == b"\r" && self.root.join("reviewed-command-result.vt").is_file() {
                s.data(c, fs::read(self.root.join("reviewed-command-result.vt"))?)?;
                return Ok(());
            }
            #[cfg(feature = "ui-smoke")]
            if data == b"\x04" && self.root.join("exit-on-eot").is_file() {
                s.exit_status_request(c, 23)?;
                s.eof(c)?;
                s.close(c)?;
                return Ok(());
            }
            #[cfg(feature = "ui-smoke")]
            if data == b"\x04" && self.root.join("disconnect-on-eot").is_file() {
                s.disconnect(
                    russh::Disconnect::ByApplication,
                    "test connection loss",
                    "en",
                )?;
                return Ok(());
            }
            s.data(c, data.to_vec())?;
        }
        Ok(())
    }
    async fn channel_eof(&mut self, c: ChannelId, s: &mut server::Session) -> anyhow::Result<()> {
        // TCP forwards and streaming execs can produce output after input EOF.
        if !self.keep_after_eof.contains(&c) {
            s.close(c)?;
        }
        Ok(())
    }
    async fn channel_close(&mut self, c: ChannelId, _: &mut server::Session) -> anyhow::Result<()> {
        trace_session_channel(&self.root, "close", c)?;
        #[cfg(feature = "ui-smoke")]
        if self.root.join("live-log-trace").is_file() {
            trace_live_log(&self.root, &format!("close {c}"))?;
        }
        #[cfg(feature = "ui-smoke")]
        if self.root.join("health-trace").is_file() {
            writeln!(
                fs::OpenOptions::new()
                    .append(true)
                    .open(self.root.join("health-trace"))?,
                "close {c}"
            )?;
        }
        self.keep_after_eof.remove(&c);
        Ok(())
    }
    #[cfg(feature = "ui-smoke")]
    async fn signal(
        &mut self,
        c: ChannelId,
        signal: russh::Sig,
        _: &mut server::Session,
    ) -> anyhow::Result<()> {
        if matches!(signal, russh::Sig::TERM) && self.root.join("live-log-trace").is_file() {
            trace_live_log(&self.root, &format!("term {c}"))?;
        }
        Ok(())
    }
    async fn subsystem_request(
        &mut self,
        c: ChannelId,
        name: &str,
        s: &mut server::Session,
    ) -> anyhow::Result<()> {
        if self.reject || name != "sftp" {
            s.channel_failure(c)?;
            return Ok(());
        }
        s.channel_success(c)?;
        let channel = self.channels.remove(&c).unwrap();
        let peer = Files {
            root: self.root.clone(),
            ssh: s.handle(),
            handles: HashMap::new(),
            posix: None,
            posix_entries: self.posix_entries.clone(),
            next: 0,
        };
        tokio::spawn(async move {
            russh_sftp::server::run(channel.into_stream(), peer).await;
        });
        Ok(())
    }
}
enum Opened {
    File(fs::File),
    Dir(Vec<russh_sftp::protocol::File>),
}
struct Files {
    root: PathBuf,
    ssh: server::Handle,
    handles: HashMap<String, Opened>,
    posix: Option<text_save::PosixMetadata>,
    posix_entries: text_save::PosixEntries,
    next: u64,
}
fn status(id: u32) -> Status {
    Status {
        id,
        status_code: StatusCode::Ok,
        error_message: String::new(),
        language_tag: String::new(),
    }
}
fn io(e: std::io::Error) -> StatusCode {
    if e.kind() == std::io::ErrorKind::NotFound {
        StatusCode::NoSuchFile
    } else {
        StatusCode::Failure
    }
}
fn entry_attrs(path: &std::path::Path) -> Result<FileAttributes, StatusCode> {
    let metadata = fs::symlink_metadata(path).map_err(io)?;
    let mut attrs = FileAttributes::from(&metadata);
    // russh-sftp's Windows Metadata conversion treats non-directories as regular files.
    if metadata.file_type().is_symlink() {
        attrs.permissions =
            Some((attrs.permissions.unwrap_or_default() & !0o170000) | FileMode::LNK.bits());
    }
    Ok(attrs)
}
impl Files {
    fn trace_transfer(&self, request: impl std::fmt::Display) -> Result<(), StatusCode> {
        let path = self.root.join("transfer-trace");
        if path.is_file() {
            let mut log = fs::OpenOptions::new().append(true).open(path).map_err(io)?;
            writeln!(log, "{request}").map_err(io)?;
        }
        Ok(())
    }

    async fn hold_response(&self, marker: &str) {
        let gate = self.root.join(marker);
        while gate.is_file() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    #[cfg(feature = "ui-smoke")]
    fn trace_listing(&self, request: &str) -> Result<(), StatusCode> {
        let path = self.root.join("listing-trace");
        if path.is_file() {
            let mut trace = fs::OpenOptions::new().append(true).open(path).map_err(io)?;
            writeln!(trace, "{request}").map_err(io)?;
        }
        Ok(())
    }

    fn path(&self, path: &str) -> PathBuf {
        assert!(!path.contains("..") && !path.contains(':'));
        self.root.join(path.trim_start_matches('/'))
    }
    fn add(&mut self, id: u32, h: Opened) -> Handle {
        self.next += 1;
        let handle = self.next.to_string();
        self.handles.insert(handle.clone(), h);
        Handle { id, handle }
    }
    fn file(&mut self, h: &str) -> Result<&mut fs::File, StatusCode> {
        match self.handles.get_mut(h) {
            Some(Opened::File(f)) => Ok(f),
            _ => Err(StatusCode::Failure),
        }
    }

    async fn remove_entry(
        &self,
        id: u32,
        path: String,
        directory: bool,
    ) -> Result<Status, StatusCode> {
        if fs::read_to_string(self.root.join("refuse-delete-path"))
            .is_ok_and(|blocked| blocked == path)
        {
            return Err(StatusCode::PermissionDenied);
        }
        let trace = self.root.join("delete-trace.jsonl");
        if trace.is_file() {
            let mut log = fs::OpenOptions::new()
                .append(true)
                .open(trace)
                .map_err(io)?;
            let opcode = if directory { "RMDIR" } else { "REMOVE" };
            writeln!(log, "{}", json!([opcode, path])).map_err(io)?;
        }
        let path = self.path(&path);
        let kind = fs::symlink_metadata(&path).map_err(io)?.file_type();
        if directory {
            if !kind.is_dir() {
                return Err(StatusCode::Failure);
            }
            fs::remove_dir(path).map_err(io)?;
        } else if std::os::windows::fs::FileTypeExt::is_symlink_dir(&kind) {
            // Windows unlinks a directory junction using RemoveDirectory. Its
            // SFTP representation is a symlink and requires SSH_FXP_REMOVE.
            fs::remove_dir(path).map_err(io)?;
        } else {
            fs::remove_file(path).map_err(io)?;
        }
        self.hold_response("hold-delete-reply").await;
        if self.root.join("disconnect-after-delete").is_file() {
            let _ = self
                .ssh
                .disconnect(
                    russh::Disconnect::ByApplication,
                    "fixture lost delete acknowledgement".into(),
                    "en".into(),
                )
                .await;
            return Err(StatusCode::ConnectionLost);
        }
        Ok(status(id))
    }
}
impl russh_sftp::server::Handler for Files {
    type Error = StatusCode;
    async fn init(&mut self, _: u32, _: HashMap<String, String>) -> Result<Version, StatusCode> {
        let mut version = Version::new();
        if let Ok(value) = fs::read_to_string(self.root.join("posix-rename-version")) {
            version
                .extensions
                .insert("posix-rename@openssh.com".into(), value);
            self.posix = Some(text_save::PosixMetadata::new(self.posix_entries.clone()));
        }
        if self.root.join("small-reads").exists() {
            version
                .extensions
                .insert("limits@openssh.com".into(), "1".into());
        }
        if self.root.join("fixture-copy-data").is_file() {
            version.extensions.insert("copy-data".into(), "1".into());
        }
        if let Ok(request) = fs::read_to_string(self.root.join("fixture-permissions")) {
            self.posix
                .get_or_insert_with(|| text_save::PosixMetadata::new(self.posix_entries.clone()));
            if request == "lsetstat" {
                version
                    .extensions
                    .insert("lsetstat@openssh.com".into(), "1".into());
            }
        }
        if self.root.join("fixture-space.json").is_file() {
            version
                .extensions
                .insert("statvfs@openssh.com".into(), "2".into());
        }
        Ok(version)
    }
    async fn extended(
        &mut self,
        id: u32,
        request: String,
        data: Vec<u8>,
    ) -> Result<Packet, StatusCode> {
        if request == "posix-rename@openssh.com" && self.posix.is_some() {
            return self.posix_rename(id, data);
        }
        if request == "lsetstat@openssh.com" {
            let mut payload = data.into();
            let (path, attrs): (String, FileAttributes) =
                russh_sftp::de::from_bytes(&mut payload).map_err(|_| StatusCode::BadMessage)?;
            if !payload.is_empty() {
                return Err(StatusCode::BadMessage);
            }
            self.set_permissions("LSETSTAT", path, &attrs)?;
            return Ok(Packet::Status(status(id)));
        }
        if request == "statvfs@openssh.com" {
            return self.fixture_statvfs(id, data);
        }
        if request == "copy-data" && self.root.join("fixture-copy-data").is_file() {
            self.trace_transfer("COPY-DATA")?;
            if self.root.join("reject-copy-data").is_file() {
                return Err(StatusCode::OpUnsupported);
            }
            let mut payload = data.into();
            let (from, offset, length, to, target): (String, u64, u64, String, u64) =
                russh_sftp::de::from_bytes(&mut payload).map_err(|_| StatusCode::BadMessage)?;
            if !payload.is_empty() || from == to || length == 0 || length > 4 * 1024 * 1024 {
                return Err(StatusCode::BadMessage);
            }
            let mut bytes = Vec::new();
            let source = self.file(&from)?;
            source.seek(SeekFrom::Start(offset)).map_err(io)?;
            source.take(length).read_to_end(&mut bytes).map_err(io)?;
            if bytes.len() as u64 != length {
                return Err(StatusCode::Failure);
            }
            if self.root.join("short-copy-data").is_file() {
                bytes.pop();
            }
            let output = self.file(&to)?;
            output.seek(SeekFrom::Start(target)).map_err(io)?;
            output.write_all(&bytes).map_err(io)?;
            return Ok(Packet::Status(status(id)));
        }
        if request != "limits@openssh.com" || !self.root.join("small-reads").exists() {
            return Err(StatusCode::OpUnsupported);
        }
        let data = [65536u64, 512, 32768, 128]
            .into_iter()
            .flat_map(u64::to_be_bytes)
            .collect();
        Ok(Packet::ExtendedReply(ExtendedReply { id, data }))
    }
    fn unimplemented(&self) -> StatusCode {
        StatusCode::OpUnsupported
    }
    async fn open(
        &mut self,
        id: u32,
        path: String,
        flags: OpenFlags,
        attrs: FileAttributes,
    ) -> Result<Handle, StatusCode> {
        self.trace_transfer(format_args!("OPEN {path}"))?;
        if fs::read_to_string(self.root.join("race-upload-path"))
            .ok()
            .as_deref()
            == Some(&path)
        {
            fs::File::create_new(self.path(&path))
                .and_then(|mut f| f.write_all(b"racing entry"))
                .map_err(io)?;
        }
        let file = fs::OpenOptions::from(flags)
            .open(self.path(&path))
            .map_err(io)?;
        let handle = self.add(id, Opened::File(file));
        if let Some(posix) = &mut self.posix {
            posix.opened(&handle.handle, path, flags, attrs);
        }
        Ok(handle)
    }
    async fn close(&mut self, id: u32, h: String) -> Result<Status, StatusCode> {
        #[cfg(feature = "ui-smoke")]
        if self.root.join("trace-directory-close").exists()
            && matches!(self.handles.get(&h), Some(Opened::Dir(_)))
        {
            self.trace_listing("CLOSE DIR")?;
        }
        if matches!(self.handles.get(&h), Some(Opened::File(_))) {
            self.trace_transfer("CLOSE")?;
            self.hold_response("hold-transfer-close").await;
        }
        self.handles.remove(&h).ok_or(StatusCode::Failure)?;
        if let Some(posix) = &mut self.posix {
            posix.closed(&h);
        }
        Ok(status(id))
    }
    async fn read(
        &mut self,
        id: u32,
        h: String,
        offset: u64,
        len: u32,
    ) -> Result<Data, StatusCode> {
        self.trace_transfer(format_args!("READ {offset}"))?;
        if offset > 0 {
            self.hold_response("hold-transfer-read").await;
            if self.root.join("disconnect-tree-read").is_file() {
                let _ = self
                    .ssh
                    .disconnect(
                        russh::Disconnect::ByApplication,
                        "fixture closed SFTP".into(),
                        "en".into(),
                    )
                    .await;
                return Err(StatusCode::ConnectionLost);
            }
            if self.root.join("tree-early-eof").is_file() {
                return Err(StatusCode::Eof);
            }
        }
        if self.root.join("small-reads").exists() && len > 512 {
            return Err(StatusCode::Failure);
        }
        fs::write(self.root.join("read-entered"), []).map_err(io)?;
        while offset > 0 && self.root.join("hold-next-chunk").exists() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        // Concurrency scenarios need a busy SFTP channel. Packet-boundary
        // tests drive many sequential reads and do not need artificial latency.
        if !self.root.join("no-read-delay").is_file() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        if self.root.join("pause-reads").exists() {
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
        let oversized = self.root.join("oversized-reads").exists();
        let file = self.file(&h)?;
        file.seek(SeekFrom::Start(offset)).map_err(io)?;
        let mut data = vec![0; len as usize + usize::from(oversized)];
        let n = file.read(&mut data).map_err(io)?;
        if n == 0 {
            return Err(StatusCode::Eof);
        }
        data.truncate(n);
        Ok(Data { id, data })
    }
    async fn write(
        &mut self,
        id: u32,
        h: String,
        offset: u64,
        data: Vec<u8>,
    ) -> Result<Status, StatusCode> {
        self.trace_transfer(format_args!("WRITE {offset}"))?;
        if offset > 0 {
            self.hold_response("hold-transfer-write").await;
        }
        if offset > 0 && self.root.join("disconnect-next-write").exists() {
            let _ = self
                .ssh
                .disconnect(
                    russh::Disconnect::ByApplication,
                    "test connection loss".into(),
                    "en".into(),
                )
                .await;
            return Err(StatusCode::ConnectionLost);
        }
        if offset > 0 && self.root.join("fail-next-write").exists() {
            return Err(StatusCode::Failure);
        }
        let f = self.file(&h)?;
        f.seek(SeekFrom::Start(offset)).map_err(io)?;
        f.write_all(&data).map_err(io)?;
        Ok(status(id))
    }
    async fn stat(&mut self, id: u32, path: String) -> Result<Attrs, StatusCode> {
        self.trace_properties("STAT", &path)?;
        Ok(Attrs {
            id,
            attrs: (&fs::metadata(self.path(&path)).map_err(io)?).into(),
        })
    }
    async fn lstat(&mut self, id: u32, path: String) -> Result<Attrs, StatusCode> {
        self.trace_properties("LSTAT", &path)?;
        if fs::read_to_string(self.root.join("deny-rename-check"))
            .is_ok_and(|target| target.is_empty() || target == path)
        {
            return Err(StatusCode::PermissionDenied);
        }
        if fs::read_to_string(self.root.join("disconnect-on-lstat"))
            .is_ok_and(|target| target.is_empty() || target == path)
        {
            let _ = self
                .ssh
                .disconnect(
                    russh::Disconnect::ByApplication,
                    "fixture interrupted LSTAT".into(),
                    "en".into(),
                )
                .await;
            return Err(StatusCode::ConnectionLost);
        }
        let mut attrs = entry_attrs(&self.path(&path))?;
        if self.root.join("utility-probe-response").is_file()
            && self.utility_fixture_link(&path).is_some()
        {
            attrs.permissions = Some(0o120777);
        }
        if let Some(posix) = &self.posix {
            posix.stat(&path, &mut attrs);
        }
        if self.root.join("tree-unknown-size").is_file() {
            attrs.size = None;
        }
        if self.root.join("tree-unknown-mtime").is_file() {
            attrs.atime = None;
            attrs.mtime = None;
        }
        if path == "/tree/socket" {
            attrs.permissions = Some(0o140600);
        }
        if fs::read_to_string(self.root.join("folder-list-file-became-link"))
            .is_ok_and(|target| target == path)
        {
            attrs.permissions = Some(0o120777);
        }
        if self.root.join("omit-lstat-permissions").is_file() {
            attrs.permissions = None;
        }
        if let Ok(name) = fs::read_to_string(self.root.join("properties-omit-attrs"))
            && path.rsplit('/').next() == Some(name.as_str())
        {
            attrs = FileAttributes::empty();
        }
        Ok(Attrs { id, attrs })
    }
    async fn readlink(&mut self, id: u32, path: String) -> Result<Name, StatusCode> {
        if self.root.join("utility-probe-response").is_file()
            && let Some(target) = self.utility_fixture_link(&path)
        {
            return Ok(Name {
                id,
                files: vec![russh_sftp::protocol::File::dummy(target)],
            });
        }
        self.properties_readlink(id, &path)
    }
    async fn symlink(
        &mut self,
        id: u32,
        target: String,
        link: String,
    ) -> Result<Status, StatusCode> {
        if !self.root.join("utility-probe-response").is_file() {
            return Err(StatusCode::OpUnsupported);
        }
        let path = self.path(&link);
        if self.root.join("race-tool-launcher").is_file() && link.ends_with("/bin/rg") {
            fs::File::create_new(&path)
                .and_then(|mut file| file.write_all(b"my racing command"))
                .map_err(io)?;
        }
        fs::File::create_new(path)
            .and_then(|mut file| writeln!(file, "fixture-tool-symlink\n{target}"))
            .map_err(io)?;
        Ok(status(id))
    }
    async fn fstat(&mut self, id: u32, h: String) -> Result<Attrs, StatusCode> {
        if self.root.join("no-fstat").exists() {
            return Err(StatusCode::OpUnsupported);
        }
        let mut attrs = FileAttributes::from(&self.file(&h)?.metadata().map_err(io)?);
        if let Some(posix) = &self.posix {
            posix.fstat(&h, &mut attrs)?;
        }
        if self.root.join("tree-unknown-size").is_file() {
            attrs.size = None;
            attrs.permissions = Some(0o600);
        }
        if self.root.join("fstat-nonregular").is_file() {
            attrs.permissions = Some(0o140600);
        }
        Ok(Attrs { id, attrs })
    }
    async fn setstat(
        &mut self,
        id: u32,
        path: String,
        attrs: FileAttributes,
    ) -> Result<Status, StatusCode> {
        if self.root.join("utility-probe-response").is_file()
            && let Some(mode) = attrs.permissions
            && let Some(posix) = &mut self.posix
        {
            posix.set_permissions(path, mode);
            return Ok(status(id));
        }
        if attrs.permissions.is_some() && self.root.join("fixture-permissions").is_file() {
            self.set_permissions("SETSTAT", path, &attrs)?;
            return Ok(status(id));
        }
        self.trace_properties("SETSTAT", &path)?;
        if let Some(size) = attrs.size {
            fs::OpenOptions::new()
                .write(true)
                .open(self.path(&path))
                .map_err(io)?
                .set_len(size)
                .map_err(io)?;
        }
        Ok(status(id))
    }
    async fn fsetstat(
        &mut self,
        id: u32,
        h: String,
        attrs: FileAttributes,
    ) -> Result<Status, StatusCode> {
        self.trace_properties("FSETSTAT", &h)?;
        if let Some(posix) = &mut self.posix {
            if self.root.join("deny-editor-fsetstat").is_file() {
                return Err(StatusCode::PermissionDenied);
            }
            posix.fsetstat(&h, &attrs)?;
        }
        if let Some(size) = attrs.size {
            self.file(&h)?.set_len(size).map_err(io)?;
        }
        if let (Some(atime), Some(mtime)) = (attrs.atime, attrs.mtime) {
            if self.root.join("deny-upload-times").is_file() {
                return Err(StatusCode::PermissionDenied);
            }
            let times = fs::FileTimes::new()
                .set_accessed(std::time::UNIX_EPOCH + Duration::from_secs(u64::from(atime)))
                .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(u64::from(mtime)));
            let file = self.file(&h)?;
            file.set_times(times).map_err(io)?;
            // Observe the applied attributes on the open SFTP handle. A local
            // reader can advance the last-access time as soon as it closes.
            if self.root.join("transfer-trace").is_file() {
                let attrs = self.file(&h)?.metadata().map_err(io)?;
                let applied = attrs.accessed().map_err(io)?
                    == std::time::UNIX_EPOCH + Duration::from_secs(u64::from(atime))
                    && attrs.modified().map_err(io)?
                        == std::time::UNIX_EPOCH + Duration::from_secs(u64::from(mtime));
                self.trace_transfer(format_args!("FSETSTAT {atime} {mtime} applied={applied}"))?;
            }
        }
        Ok(status(id))
    }
    async fn opendir(&mut self, id: u32, path: String) -> Result<Handle, StatusCode> {
        #[cfg(feature = "ui-smoke")]
        {
            self.trace_listing(&format!("OPENDIR {path}"))?;
            if fs::read_to_string(self.root.join("hold-opendir"))
                .ok()
                .as_deref()
                == Some(&path)
            {
                fs::write(self.root.join("opendir-paused"), &path).map_err(io)?;
                self.hold_response("hold-opendir").await;
            }
        }
        let omit_mode = fs::read_to_string(self.root.join("omit-listed-mode")).ok();
        let omit_size = fs::read_to_string(self.root.join("omit-listed-size")).ok();
        let omit_mtime = fs::read_to_string(self.root.join("omit-listed-mtime")).ok();
        let stale_mtime = fs::read_to_string(self.root.join("stale-listed-mtime")).ok();
        if path == "/tree"
            && let Ok(names) = fs::read_to_string(self.root.join("tree-test-names"))
        {
            return Ok(self.add(
                id,
                Opened::Dir(
                    names
                        .lines()
                        .map(|s| russh_sftp::protocol::File::new(s, FileAttributes::empty()))
                        .collect(),
                ),
            ));
        }
        let entries = fs::read_dir(self.path(&path))
            .map_err(io)?
            .map(|e| {
                let e = e.map_err(io)?;
                let name = e.file_name();
                let name = name.to_string_lossy();
                let mut attrs = entry_attrs(&e.path())?;
                if omit_size
                    .as_deref()
                    .is_some_and(|names| names.lines().any(|entry| entry == name))
                    || self.root.join("tree-unknown-size").is_file()
                {
                    attrs.size = None;
                }
                if Some(name.as_ref()) == omit_mtime.as_deref()
                    || self.root.join("tree-unknown-mtime").is_file()
                {
                    attrs.atime = None;
                    attrs.mtime = None;
                } else if Some(name.as_ref()) == stale_mtime.as_deref() {
                    attrs.atime = Some(1);
                    attrs.mtime = Some(1);
                }
                if Some(name.as_ref()) == omit_mode.as_deref() || name == "socket" {
                    attrs.permissions = None;
                }
                Ok(russh_sftp::protocol::File::new(name, attrs))
            })
            .collect::<Result<_, StatusCode>>()?;
        Ok(self.add(id, Opened::Dir(entries)))
    }
    async fn readdir(&mut self, id: u32, h: String) -> Result<Name, StatusCode> {
        if self.root.join("empty-tree-page").is_file() {
            return Ok(Name {
                id,
                files: Vec::new(),
            });
        }
        #[cfg(feature = "ui-smoke")]
        self.trace_listing("READDIR")?;
        #[cfg(feature = "ui-smoke")]
        if self.root.join("slow-search-page").is_file() {
            tokio::time::sleep(Duration::from_millis(35)).await;
        }
        match self.handles.get_mut(&h) {
            Some(Opened::Dir(entries)) if !entries.is_empty() => Ok(Name {
                id,
                files: entries.drain(..1).collect(),
            }),
            Some(Opened::Dir(_)) => Err(StatusCode::Eof),
            _ => Err(StatusCode::Failure),
        }
    }
    async fn mkdir(
        &mut self,
        id: u32,
        path: String,
        attrs: FileAttributes,
    ) -> Result<Status, StatusCode> {
        if self.root.join("trace-copy-folders").is_file() {
            self.trace_transfer(format_args!(
                "MKDIR {:o} {path}",
                attrs.permissions.unwrap_or_default()
            ))?;
            self.hold_response("hold-copy-mkdir").await;
        }
        #[cfg(feature = "ui-smoke")]
        if self.root.join("mkdir-trace").exists() {
            let mut trace = fs::OpenOptions::new()
                .append(true)
                .open(self.root.join("mkdir-trace"))
                .map_err(io)?;
            writeln!(trace, "{path}").map_err(io)?;
        }
        fs::create_dir(self.path(&path)).map_err(io)?;
        Ok(status(id))
    }
    async fn rmdir(&mut self, id: u32, path: String) -> Result<Status, StatusCode> {
        self.remove_entry(id, path, true).await
    }
    async fn remove(&mut self, id: u32, path: String) -> Result<Status, StatusCode> {
        self.remove_entry(id, path, false).await
    }
    async fn rename(&mut self, id: u32, from: String, to: String) -> Result<Status, StatusCode> {
        let trace = self.root.join("rename-trace.jsonl");
        if trace.is_file() {
            let mut file = fs::OpenOptions::new()
                .append(true)
                .open(trace)
                .map_err(io)?;
            writeln!(file, "{}", json!([from, to])).map_err(io)?;
        }
        let destination = self.path(&to);
        if self.root.join("race-next-rename").exists() {
            fs::File::create_new(&destination)
                .map_err(io)?
                .write_all(b"racing entry")
                .map_err(io)?;
            fs::remove_file(self.root.join("race-next-rename")).map_err(io)?;
        }
        // MoveFileW enforces one no-replace operation, including for directories
        // and reparse points. std::fs::rename would replace a racing entry.
        use windows::{Win32::Storage::FileSystem::MoveFileW, core::HSTRING};
        unsafe {
            MoveFileW(
                &HSTRING::from(self.path(&from).as_os_str()),
                &HSTRING::from(destination.as_os_str()),
            )
        }
        .map_err(|_| StatusCode::Failure)?;
        if let Some(posix) = &mut self.posix {
            posix.renamed(&from, &to);
        }
        self.hold_response("hold-rename-reply").await;
        if from
            .rsplit('/')
            .next()
            .is_some_and(|name| name.starts_with(".w11term-stage-"))
        {
            self.hold_response("hold-tool-release-rename-reply").await;
        }
        if self.root.join("disconnect-after-rename").exists() {
            let _ = self
                .ssh
                .disconnect(
                    russh::Disconnect::ByApplication,
                    "fixture lost RENAME reply".into(),
                    "en".into(),
                )
                .await;
            return Err(StatusCode::ConnectionLost);
        }
        Ok(status(id))
    }
    async fn realpath(&mut self, id: u32, path: String) -> Result<Name, StatusCode> {
        // The Files Up action asks the server to resolve a canonical folder
        // followed by one parent component. Keep ".." out of local paths.
        if let Some(directory) = path.strip_suffix("/..")
            && directory.starts_with('/')
            && directory
                .split('/')
                .skip(1)
                .all(|part| !matches!(part, "" | "." | ".."))
            && let Some((parent, _)) = directory.rsplit_once('/')
        {
            let parent = if parent.is_empty() { "/" } else { parent };
            return Ok(Name {
                id,
                files: vec![russh_sftp::protocol::File::dummy(parent)],
            });
        }
        if let Some((_, resolved)) = self.fixture_link(&path) {
            return Ok(Name {
                id,
                files: vec![russh_sftp::protocol::File::dummy(resolved)],
            });
        }
        if path == "/tree/data" && self.root.join("tree-redirect").is_file() {
            return Ok(Name {
                id,
                files: vec![russh_sftp::protocol::File::dummy("/elsewhere")],
            });
        }
        Ok(Name {
            id,
            files: vec![russh_sftp::protocol::File::dummy(if path == "." {
                "/".into()
            } else if path == "alias" && self.root.join("canonical-parent").is_dir() {
                "/canonical-parent".into()
            } else {
                path
            })],
        })
    }
}

type FixtureServer = (
    Source,
    tempfile::TempDir,
    Arc<AtomicUsize>,
    tokio::task::JoinHandle<()>,
);
async fn fixture_server(reject: bool) -> FixtureServer {
    fixture_connections(reject, 1).await
}
async fn fixture_connections(reject: bool, connections: usize) -> FixtureServer {
    fixture_counting_accepts(reject, connections, Arc::default()).await
}
async fn fixture_counting_accepts(
    reject: bool,
    connections: usize,
    accepted: Arc<AtomicUsize>,
) -> FixtureServer {
    fixture_with_wire(reject, connections, accepted, None).await
}

async fn fixture_with_wire(
    reject: bool,
    connections: usize,
    accepted: Arc<AtomicUsize>,
    wire: Option<tokio::sync::mpsc::UnboundedSender<in_band_resize::Wire>>,
) -> FixtureServer {
    use russh::keys::{Algorithm, HashAlg, PrivateKey};
    let root = tempfile::tempdir().unwrap();
    let key = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).unwrap();
    let pin = key.public_key().fingerprint(HashAlg::Sha256).to_string();
    let config = Arc::new(server::Config {
        keys: vec![key],
        auth_rejection_time: Duration::ZERO,
        ..Default::default()
    });
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let port = listener.local_addr().unwrap().port();
    let opens = Arc::new(AtomicUsize::new(0));
    let root_path = root.path().to_owned();
    let opens_for_server = opens.clone();
    let server = tokio::spawn(async move {
        let mut peers = tokio::task::JoinSet::new();
        let posix_entries = text_save::PosixEntries::default();
        for _ in 0..connections {
            let (stream, _) = listener.accept().await.unwrap();
            accepted.fetch_add(1, Ordering::Relaxed);
            let peer = Peer {
                wire: wire.clone(),
                channels: HashMap::new(),
                keep_after_eof: HashSet::new(),
                #[cfg(feature = "ui-smoke")]
                scratchpad_checks: [None; 3],
                #[cfg(feature = "ui-smoke")]
                process_step: 0,
                #[cfg(feature = "ui-smoke")]
                withheld_session_open: None,
                root: root_path.clone(),
                opens: opens_for_server.clone(),
                posix_entries: posix_entries.clone(),
                reject,
            };
            let config = config.clone();
            peers.spawn(async move {
                let _ = server::run_stream(config, stream, peer)
                    .await
                    .unwrap()
                    .await;
            });
        }
        while let Some(done) = peers.join_next().await {
            done.unwrap();
        }
    });
    let source = Source::Ssh(SshOptions {
        command_notifications: Default::default(),
        long_command_seconds: Default::default(),
        scrollback_lines: Default::default(),
        color_scheme: Default::default(),
        connect_timeout_seconds: None,
        keepalive: Default::default(),
        font_size: None,
        tab_color: Default::default(),
        terminal_type: Default::default(),
        host: "127.0.0.1".into(),
        user: "test".into(),
        port,
        authentication: Authentication::None,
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
    });
    (source, root, opens, server)
}

async fn fixture(
    reject: bool,
) -> (
    Session,
    Source,
    tempfile::TempDir,
    Arc<AtomicUsize>,
    tokio::task::JoinHandle<()>,
) {
    let (source, root, opens, server) = fixture_server(reject).await;
    let session = Session::start(source.clone());
    tokio::time::timeout(Duration::from_secs(5), async {
        while session.frames.load().connection_generation == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("SSH fixture did not connect");
    (session, source, root, opens, server)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ssh_keepalives_detect_a_silent_tcp_peer_at_the_profile_threshold() {
    use tokio::{
        net::{TcpListener, TcpStream},
        sync::watch,
    };
    use w11term::events::SshConnectionPhase;
    let (Source::Ssh(options), _root, _opens, server) = fixture_connections(false, 3).await else {
        unreachable!()
    };
    let (stall, gate) = watch::channel(false);
    let mut relays = tokio::task::JoinSet::new();
    let mut panes = Vec::new();
    for (interval, unanswered) in [(1, 1), (1, 4), (0, 1)] {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let mut profile = options.clone();
        profile.port = listener.local_addr().unwrap().port();
        profile.keepalive.interval_seconds = interval;
        profile.keepalive.max_unanswered = unanswered.try_into().unwrap();
        let server_port = options.port;
        let mut gate = gate.clone();
        relays.spawn(async move {
            let (mut client, _) = listener.accept().await.unwrap();
            let mut peer = TcpStream::connect(("127.0.0.1", server_port))
                .await
                .unwrap();
            tokio::select! {
                result = tokio::io::copy_bidirectional(&mut client, &mut peer) => {
                    panic!("fixture link closed before stalling: {result:?}");
                }
                result = gate.changed() => result.unwrap(),
            }
            // Keep both sockets open, including the listening socket, while no
            // more bytes flow. A clean close would exercise a different path.
            std::future::pending::<()>().await;
        });
        panes.push(Session::start(Source::Ssh(profile)));
    }
    let [fast, slow, disabled] = panes.as_slice() else {
        unreachable!()
    };
    let reconnecting = |pane: &Session| {
        matches!(
            pane.events.ssh_connection_phase(),
            Some(SshConnectionPhase::Reconnecting { .. })
        )
    };
    tokio::time::timeout(Duration::from_secs(8), async {
        while [fast, slow, disabled]
            .iter()
            .any(|pane| pane.ssh_connection_generation().is_none())
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("all three SSH panes should authenticate");
    stall.send(true).unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while !reconnecting(fast) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("one unanswered keepalive should trigger a reconnect");
    assert!(
        slow.ssh_connection_generation().is_some(),
        "a larger limit should keep its original link longer"
    );
    tokio::time::timeout(Duration::from_secs(7), async {
        while !reconnecting(slow) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the larger unanswered limit should eventually trigger a reconnect");
    assert!(
        disabled.ssh_connection_generation().is_some(),
        "disabled keepalives should leave the silent connection open"
    );
    relays.abort_all();
    server.abort();
}

#[cfg(feature = "ui-smoke")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn reconnect_window_expires_during_shell_setup_and_preserves_manual_restart() {
    use in_band_resize::Wire;
    use w11term::events::SshConnectionPhase;

    let (wire, mut messages) = tokio::sync::mpsc::unbounded_channel();
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(mut options), root, _, server) =
        fixture_with_wire(false, 3, accepted.clone(), Some(wire)).await
    else {
        unreachable!()
    };
    options.player.reconnect_window_seconds = 3.try_into().unwrap();
    let pane = Session::start(Source::Ssh(options));
    let Wire::Shell(_, first) = tokio::time::timeout(Duration::from_secs(5), messages.recv())
        .await
        .unwrap()
        .unwrap()
    else {
        panic!("first connection did not reach the shell");
    };
    let first_generation = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(generation) = pane.ssh_connection_generation() {
                break generation;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let gate = root.path().join("withhold-shell-reply");
    fs::write(&gate, []).unwrap();
    first
        .disconnect(
            russh::Disconnect::ByApplication,
            "retry fixture disconnect".into(),
            "en".into(),
        )
        .await
        .unwrap();

    let restart = tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            if let Some(token) = pane.events.restart_token() {
                break token;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the configured retry deadline should expire during remote shell setup");
    assert!(root.path().join("shell-reply-withheld").is_file());
    assert_eq!(accepted.load(Ordering::Relaxed), 2);
    assert!(matches!(
        pane.events.ssh_connection_phase(),
        Some(SshConnectionPhase::Failed(reason)) if reason.contains("after 3 seconds")
    ));
    let retry = pane
        .events
        .since(0)
        .events
        .into_iter()
        .find(|event| event.kind == "reconnecting")
        .unwrap();
    assert_eq!(retry.data["delay_seconds"], 1);
    assert_eq!(retry.data["retry_remaining_seconds"], 3);
    assert_eq!(retry.data["will_retry"], true);

    fs::remove_file(gate).unwrap();
    pane.restart_exited(restart).unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while pane
            .ssh_connection_generation()
            .is_none_or(|generation| generation <= first_generation)
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("manual restart should have a fresh retry window");
    assert_eq!(accepted.load(Ordering::Relaxed), 3);
    server.abort();
}

#[tokio::test]
async fn reconnect_window_can_expire_before_the_next_login() {
    reconnect_window_with_closing_peer(false).await;
}

#[tokio::test]
async fn retry_now_keeps_the_original_reconnect_window() {
    reconnect_window_with_closing_peer(true).await;
}

async fn reconnect_window_with_closing_peer(retry_early: bool) {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let port = listener.local_addr().unwrap().port();
    let accepted = Arc::new(AtomicUsize::new(0));
    let counter = accepted.clone();
    let server = tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            counter.fetch_add(1, Ordering::Relaxed);
            drop(socket);
        }
    });
    let options = serde_json::from_value(json!({
        "host": "127.0.0.1",
        "user": "fixture",
        "port": port,
        "auth": "none",
        "player": {"reconnect_window_seconds": 1},
    }))
    .unwrap();
    let pane = Session::start(Source::Ssh(options));
    if retry_early {
        let token = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if let Some(token) = pane.events.pending_ssh_retry() {
                    break token;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the remaining retry window should allow a manual attempt");
        assert!(pane.events.retry_ssh_now(token));
    }
    tokio::time::timeout(Duration::from_secs(6), async {
        while pane.events.restart_token().is_none() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    let journal = pane.events.since(0);
    let mut waits = journal
        .events
        .iter()
        .filter(|event| event.kind == "reconnecting");
    let wait = waits.next().unwrap();
    assert_eq!(wait.data["delay_seconds"], 1);
    assert_eq!(wait.data["retry_remaining_seconds"], 1);
    assert_eq!(wait.data["will_retry"], false);
    if retry_early {
        let second = waits.next().unwrap();
        assert_eq!(second.data["attempt"], 2);
        assert_eq!(second.data["retry_remaining_seconds"], 1);
        assert_eq!(second.data["will_retry"], false);
        assert!(
            journal
                .events
                .iter()
                .any(|event| { event.kind == "ssh-retry-wait" && event.data["requested"] == true })
        );
    }
    assert!(waits.next().is_none());
    assert!(pane.events.pending_ssh_retry().is_none());
    assert_eq!(
        accepted.load(Ordering::Relaxed),
        1 + usize::from(retry_early)
    );
    server.abort();
}

fn directory_junction(root: &std::path::Path, name: &str, target: &str) {
    // A directory junction is a link on NTFS and needs no symbolic-link privilege.
    let output = std::process::Command::new("cmd.exe")
        .args(["/d", "/c", "mklink", "/j", name, target])
        .current_dir(root)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        fs::symlink_metadata(root.join(name))
            .unwrap()
            .file_type()
            .is_symlink()
    );
}

fn mutation_trace(root: &std::path::Path, log: &str) -> Vec<[String; 2]> {
    fs::read_to_string(root.join(log))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

async fn guarded_job(
    pane: &Session,
    generation: Option<u64>,
    operation: w11term::sftp::Operation,
) -> Result<Value, String> {
    let (reply, response) = tokio::sync::oneshot::channel();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
    pane.input
        .send(Command::Sftp(w11term::sftp::Job {
            expected_generation: generation,
            operation,
            deadline,
            reply,
            progress: None,
            cancel: None,
        }))
        .unwrap();
    tokio::time::timeout_at(deadline + Duration::from_secs(1), response)
        .await
        .unwrap()
        .unwrap()
}

#[path = "sftp/cancellation.rs"]
mod cancellation;
#[path = "sftp/checksum.rs"]
mod checksum;
#[path = "sftp/compose_follow_startup.rs"]
mod compose_follow_startup;
#[path = "sftp/docker_bounded_logs.rs"]
mod docker_bounded_logs;
#[path = "sftp/dotfiles.rs"]
mod dotfiles;
#[path = "sftp/download_folder.rs"]
mod download_folder;
#[path = "sftp/filesystem_space.rs"]
mod filesystem_space;
#[path = "sftp/find.rs"]
mod find;
#[path = "sftp/folder_contents.rs"]
mod folder_contents;
#[path = "sftp/in_band_resize.rs"]
mod in_band_resize;
#[cfg(feature = "ui-smoke")]
#[path = "sftp/keypad.rs"]
mod keypad;
#[path = "sftp/kitty_text_width.rs"]
mod kitty_text_width;
#[path = "sftp/local_forward.rs"]
mod local_forward;
#[cfg(feature = "ui-smoke")]
#[path = "sftp/native_gui.rs"]
mod native_gui;
#[path = "sftp/process_recordings.rs"]
mod process_recordings;
#[path = "sftp/properties.rs"]
mod properties;
#[path = "sftp/recent_journal.rs"]
mod recent_journal;
#[path = "sftp/remote_copy.rs"]
mod remote_copy;
#[path = "sftp/remove.rs"]
mod remove;
#[path = "sftp/rename.rs"]
mod rename;
#[cfg(feature = "ui-smoke")]
#[path = "sftp/tab_windows.rs"]
mod tab_windows;
#[path = "sftp/text_preview.rs"]
mod text_preview;
#[path = "sftp/text_save.rs"]
mod text_save;
#[path = "sftp/upload_folder.rs"]
mod upload_folder;
#[path = "sftp/utilities.rs"]
mod utilities;
#[path = "sftp/xterm_other_keys.rs"]
mod xterm_other_keys;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn folder_creation_checks_the_ssh_generation_before_opening_sftp() {
    let (pane, _, remote, opens, server) = fixture(false).await;
    let generation = pane.frames.load().connection_generation;
    let baseline = opens.load(Ordering::Relaxed);
    for expected in [generation + 1, generation] {
        let (reply, result) = tokio::sync::oneshot::channel();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        pane.input
            .send(Command::Sftp(w11term::sftp::Job {
                operation: w11term::sftp::Operation::Mkdir {
                    path: "/approved".into(),
                    attrs: Default::default(),
                },
                expected_generation: Some(expected),
                deadline,
                reply,
                progress: None,
                cancel: None,
            }))
            .unwrap();
        let result = tokio::time::timeout_at(deadline, result)
            .await
            .unwrap()
            .unwrap();
        if expected != generation {
            assert!(result.unwrap_err().contains("operation was not started"));
            assert!(!remote.path().join("approved").exists());
            assert_eq!(opens.load(Ordering::Relaxed), baseline);
        } else {
            result.unwrap();
            assert!(remote.path().join("approved").is_dir());
            assert_eq!(opens.load(Ordering::Relaxed), baseline + 1);
        }
    }
    drop(pane);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn lost_workspace_exec_reply_does_not_dispatch_command_again() {
    let (Source::Ssh(mut ssh), remote, opens, server) = fixture_connections(false, 2).await else {
        unreachable!()
    };
    ssh.player.reconnect = true;
    let trace = remote.path().join("workspace-exec.bin");
    fs::write(&trace, []).unwrap();
    fs::write(remote.path().join("drop-before-exec-reply"), []).unwrap();
    let command = "make deploy";
    let startup = w11term::workspace::SshStartup::new(&ssh, String::new(), command.into()).unwrap();
    let session = Session::start_workspace_ssh(ssh, Default::default(), false, startup);
    let exit = registry(&session)
        .execute(
            Request::WaitPaneExit {
                pane: 1,
                after_exit_token: 0,
                timeout_seconds: 10,
            },
            Arc::new(|_, _, _| unreachable!()),
        )
        .await
        .unwrap();
    assert_eq!(exit["pane"], 1);
    assert_eq!(exit["exit_token"], 1);
    assert_eq!(exit["restart_token"], Value::Null);
    assert!(exit["ssh_connection"].is_object(), "{exit}");
    let frame = session.frames.load();
    assert!(
        frame.status.contains("Workspace command interrupted"),
        "exit wait returned before the final screen: {:?}",
        frame.status
    );
    assert_eq!(opens.load(Ordering::Relaxed), 1);
    assert_eq!(fs::read(trace).unwrap(), command.as_bytes());
    drop(session);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn directory_only_workspace_reconnects_to_an_interactive_shell() {
    assert_directory_reconnect(true).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn profile_starting_directory_reconnects_to_an_interactive_shell() {
    assert_directory_reconnect(false).await;
}

async fn assert_directory_reconnect(workspace_override: bool) {
    use w11term::folder_grants::FolderScope;
    use w11term::sftp::{Job, Operation};
    let (Source::Ssh(mut ssh), remote, opens, server) = fixture_connections(false, 2).await else {
        unreachable!()
    };
    ssh.player.reconnect = true;
    let trace = remote.path().join("workspace-exec.bin");
    fs::write(&trace, []).unwrap();
    fs::write(remote.path().join("drop-before-exec-reply"), []).unwrap();
    ssh.remote_starting_directory = "/srv/Team's $literal work ".into();
    let directory = if workspace_override {
        "/work"
    } else {
        &ssh.remote_starting_directory
    };
    let startup =
        w11term::workspace::SshStartup::new(&ssh, directory.into(), String::new()).unwrap();
    let local = tempfile::tempdir().unwrap();
    let catalog = local.path().join("profiles.json");
    fs::write(
        &catalog,
        serde_json::to_vec(&json!({"profiles":{"guest":ssh}})).unwrap(),
    )
    .unwrap();
    let expected_exec = startup.exec_request();
    let session = if workspace_override {
        Session::start_workspace_ssh(ssh, Default::default(), false, startup)
    } else {
        Session::start(Source::Ssh(ssh))
    };
    tokio::time::timeout(Duration::from_secs(10), async {
        while session.frames.load().connection_generation != 2 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("directory-only shell should reconnect after the first exec loses its reply");
    assert_eq!(opens.load(Ordering::Relaxed), 2);
    assert_eq!(fs::read_to_string(trace).unwrap(), expected_exec.repeat(2));
    // The first connection failed before publishing a usable shell. Folder
    // actions and SFTP must still identify the same second SSH generation.
    let shares = session.profile_folders(FolderScope::new(
        catalog,
        "guest".into(),
        local.path().into(),
    ));
    let authority = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(auth) = shares.authority() {
                break auth;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(authority.connection_generation(), 2);
    let mount = remote.path().join("mounted");
    fs::create_dir(&mount).unwrap();
    fs::write(mount.join("from-windows"), []).unwrap();
    for (expected_generation, path, error) in [
        (Some(1), "/mounted", Some("SSH connection changed")),
        (None, "/mounted", Some("Missing SSH connection")),
        (Some(2), ".", Some("different path")),
        (Some(2), "/mounted", None),
    ] {
        let (reply, response) = tokio::sync::oneshot::channel();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        session
            .input
            .send(Command::Sftp(Job {
                expected_generation,
                operation: Operation::ListMountedFolder { path: path.into() },
                deadline,
                reply,
                progress: None,
                cancel: None,
            }))
            .unwrap();
        let result = tokio::time::timeout_at(deadline, response)
            .await
            .unwrap()
            .unwrap();
        if let Some(message) = error {
            assert!(result.unwrap_err().contains(message));
        } else {
            assert_eq!(result.unwrap()["entries"][0]["filename"], "from-windows");
        }
    }
    drop(shares);
    drop(session);
    server.abort();
}

async fn request(op: Value) -> control::Reply {
    let request: Request =
        serde_json::from_value(json!({"verb":"sftp","pane":1,"timeout_seconds":10,"operation":op}))
            .unwrap();
    control::call(Some(std::process::id()), &request)
        .await
        .unwrap()
}
async fn ok(op: Value) -> Value {
    let r = request(op).await;
    assert!(r.ok, "{r:?}");
    r.result.unwrap()["sftp"].clone()
}
fn registry(session: &Session) -> Registry {
    let r = Registry::default();
    r.replace([Pane {
        id: 1,
        tab_id: 4,
        tab_title: None,
        pane_name: None,
        label: "test".into(),
        active: false,
        visible: false,
        read_only: false,
        capture: None,
        input: session.input.clone(),
    }]);
    r
}

const TRIAGE_RESPONSE: &str = concat!(
    "w11term-linux-triage-v1\t1000\t2000\t124\n",
    "uptime\t1000\t1010\t0\tdXB0aW1lCg==\t\n",
    "dmesg\t1000\t1010\t1\t\tT3BlcmF0aW9uIG5vdCBwZXJtaXR0ZWQ=\n",
    "vmstat\t1000\t2000\t0\tciBiIHNpIHNvIHVzIHN5IGlkIHdhIHN0CjIzIDEgMCAwIDk1IDQgMSAwIDAKMyAwIDAgOCA0MCAxMiA0NiAxIDEK\t\n",
    "mpstat\t1000\t1010\t127\t\t\n",
    "pidstat\t1000\t2000\t0\t\t\n",
    "iostat\t1000\t2000\t0\t\t\n",
    "free\t1000\t1010\t0\t\t\n",
    "sar-dev\t1000\t2000\t0\t\t\n",
    "sar-tcp\t1000\t-\t-\t\t\n",
    "top\t1000\t1010\t0\t\t\n",
    "end\n"
);

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn packet_capture_verifies_review_and_sftp_bytes_before_acknowledging_cleanup() {
    let (pane, _, remote, _, server) = fixture(false).await;
    let local = tempfile::tempdir().unwrap();
    let registry = registry(&pane);
    let callback: control::CapturePng = Arc::new(|_, _, _| unreachable!("no screenshot"));
    let options = control::PacketCaptureOptions {
        interface: "lo".into(),
        filter: "udp and port 4096".into(),
        snap_length: 192,
        seconds: 5,
        max_mib: 1,
        packet_limit: Some(1),
        rotate_files: None,
        scratch_directory: "/dev/shm".into(),
        require_tmpfs: true,
    };
    let preview = registry
        .execute(
            Request::PreviewPacketCapture {
                pane: 1,
                options: options.clone(),
            },
            callback.clone(),
        )
        .await
        .unwrap();
    let plan = &preview["plan"];
    assert_eq!(plan["scratch_filesystem"], "tmpfs");
    assert_eq!(
        plan["tcpdump_arguments"]
            .as_array()
            .unwrap()
            .last()
            .unwrap(),
        "udp and port 4096"
    );
    let generation = plan["connection_generation"]
        .as_u64()
        .unwrap()
        .try_into()
        .unwrap();
    let request = |name: &str, options, job_id, report: Option<&str>| Request::CapturePackets {
        pane: 1,
        options,
        connection_generation: generation,
        review_id: plan["review_id"].as_str().unwrap().into(),
        job_id,
        output_file: local.path().join(name),
        report_file: report.map(|name| local.path().join(name)),
    };
    let scratch = remote.path().join("dev/shm");
    let mut changed = options.clone();
    changed.seconds += 1;
    let error = registry
        .execute(request("stale.pcap", changed, None, None), callback.clone())
        .await
        .unwrap_err();
    assert!(format!("{error:#}").contains("Review again"));
    assert!(!scratch.exists());

    let existing = local.path().join("existing.json");
    fs::write(&existing, b"previous report").unwrap();
    for (destination, expected) in [
        ("existing.json", "destination already exists"),
        ("blocked.pcap", "separate capture and report files"),
    ] {
        let error = registry
            .execute(
                request("blocked.pcap", options.clone(), None, Some(destination)),
                callback.clone(),
            )
            .await
            .unwrap_err();
        assert!(format!("{error:#}").contains(expected));
        assert!(!local.path().join("blocked.pcap").exists());
        assert!(!scratch.exists());
    }
    assert_eq!(fs::read(existing).unwrap(), b"previous report");

    fs::write(remote.path().join("pcap-bad-digest"), []).unwrap();
    let error = registry
        .execute(
            request("corrupt.pcap", options.clone(), None, Some("corrupt.json")),
            callback.clone(),
        )
        .await
        .unwrap_err();
    assert!(format!("{error:#}").contains("SHA-256 digest"));
    assert!(!remote.path().join("pcap-verified").exists());
    assert!(!local.path().join("corrupt.pcap").exists());
    assert!(!local.path().join("corrupt.json").exists());
    fs::remove_file(remote.path().join("pcap-bad-digest")).unwrap();

    let result = registry
        .execute(
            request(
                "reviewed capture.pcap",
                options.clone(),
                None,
                Some("capture report.json"),
            ),
            callback.clone(),
        )
        .await
        .unwrap();
    let capture = &result["capture"];
    assert_eq!(capture["bytes"], PCAP_FIXTURE.len());
    assert_eq!(capture["packets"], 1);
    assert_eq!(capture["received_by_filter"], 2);
    assert_eq!(capture["dropped_by_kernel"], 0);
    assert_eq!(capture["stop_reason"], "packet-limit");
    let report_path = local.path().join("capture report.json");
    assert_eq!(result["report_path"], json!(report_path));
    let report: Value = serde_json::from_slice(&fs::read(report_path).unwrap()).unwrap();
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["file_name"], "reviewed capture.pcap");
    for field in [
        "bytes",
        "sha256",
        "packets",
        "stop_reason",
        "dropped_by_kernel",
        "received_by_filter",
    ] {
        assert_eq!(report[field], capture[field], "{field}");
    }
    for field in [
        "host",
        "user",
        "port",
        "host_key_fingerprint",
        "options",
        "scratch_directory",
        "scratch_filesystem",
        "effective_packet_limit",
        "tcpdump_arguments",
    ] {
        assert_eq!(report["reviewed"][field], plan[field], "{field}");
    }
    assert!(report.get("path").is_none());
    assert!(report["reviewed"].get("review_id").is_none());
    assert!(remote.path().join("pcap-verified").exists());
    assert_eq!(
        fs::read(local.path().join("reviewed capture.pcap")).unwrap(),
        PCAP_FIXTURE
    );
    let job = "0123456789abcdef0123456789abcdef";
    let started = remote.path().join("pcap-started");
    fs::remove_file(&started).unwrap();
    fs::remove_file(remote.path().join("pcap-verified")).unwrap();
    fs::write(remote.path().join("pcap-wait-for-stop"), []).unwrap();
    let stop = |job_id: &str| Request::StopPacketCapture {
        pane: 1,
        connection_generation: generation,
        job_id: job_id.into(),
    };
    let capture = registry.execute(
        request(
            "stopped.pcap",
            options,
            Some(job.into()),
            Some("raced report.json"),
        ),
        callback.clone(),
    );
    let requested = async {
        while !started.is_file() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        fs::write(
            local.path().join("raced report.json"),
            b"created during capture",
        )
        .unwrap();
        let error = registry
            .execute(stop("00000000000000000000000000000000"), callback.clone())
            .await
            .unwrap_err();
        assert!(
            error
                .to_string()
                .contains("No matching running packet capture")
        );
        assert!(!remote.path().join("pcap-stopped").exists());
        registry.execute(stop(job), callback.clone()).await.unwrap()
    };
    let (capture, requested) = tokio::time::timeout(Duration::from_secs(8), async {
        tokio::join!(capture, requested)
    })
    .await
    .unwrap();
    assert_eq!(requested["stop_requested"], true);
    let stopped = capture.unwrap();
    assert_eq!(stopped["job_id"], job);
    assert_eq!(stopped["capture"]["stop_reason"], "stopped");
    assert_eq!(stopped["capture"]["packets"], 1);
    assert!(stopped.get("report_path").is_none());
    assert!(
        stopped["report_error"]
            .as_str()
            .unwrap()
            .contains("Saving new packet capture report")
    );
    assert_eq!(
        fs::read(local.path().join("raced report.json")).unwrap(),
        b"created during capture"
    );
    assert_eq!(
        fs::read(local.path().join("stopped.pcap")).unwrap(),
        PCAP_FIXTURE
    );
    assert!(remote.path().join("pcap-verified").exists());
    assert!(registry.execute(stop(job), callback.clone()).await.is_err());
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ssh_process_threads_checks_the_connection_and_both_task_lifetimes() {
    let (pane, _, remote, opens, server) = fixture(false).await;
    fs::write(remote.path().join("process-threads-mode"), "sample").unwrap();
    let generation = pane.health_connection_generation().unwrap();
    let registry = registry(&pane);
    let callback: control::CapturePng = Arc::new(|_, _, _| unreachable!("no screenshot"));
    let list = |generation: u64, process_start_ticks| {
        Box::pin(registry.execute(
            Request::SshProcessThreads {
                pane: 1,
                process_pid: 42.try_into().unwrap(),
                process_start_ticks,
                connection_generation: generation.try_into().unwrap(),
            },
            callback.clone(),
        ))
    };
    let baseline = opens.load(Ordering::Relaxed);
    let stale = list(generation + 1, 7).await.unwrap_err();
    assert!(format!("{stale:#}").contains("authenticated SSH connection"));
    assert_eq!(opens.load(Ordering::Relaxed), baseline);

    let report = list(generation, 7).await.unwrap();
    assert_eq!(report["pane"], 1);
    assert_eq!(report["connection_generation"], generation);
    assert_eq!(report["process_pid"], 42);
    assert_eq!(report["process_start_ticks"], 7);
    assert_eq!(report["interval_ms"], 1000);
    assert_eq!(report["partial"], true);
    assert_eq!(
        report["threads"],
        json!([
            {"tid": 43, "thread_start_ticks": 8, "name": "hot worker", "state": "R",
             "cpu_tenths_percent": 600, "last_cpu": 2},
            {"tid": 42, "thread_start_ticks": 7, "name": "worker", "state": "S",
             "cpu_tenths_percent": 0, "last_cpu": 3},
            {"tid": 44, "thread_start_ticks": 18, "name": "reused after", "state": "S",
             "cpu_tenths_percent": null, "last_cpu": 1}
        ])
    );
    let reused = list(generation, 99).await.unwrap_err();
    assert!(format!("{reused:#}").contains("PID now belongs to a different process"));
    assert_eq!(opens.load(Ordering::Relaxed), baseline + 2);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn syscall_preview_verifies_the_sampled_connection_process_and_thread() {
    let (pane, _, remote, opens, server) = fixture(false).await;
    let generation = pane.health_connection_generation().unwrap();
    let process_ticks = remote.path().join("profile-start-ticks");
    let thread_ticks = remote.path().join("thread-start-ticks");
    fs::write(&process_ticks, "7").unwrap();
    fs::write(&thread_ticks, "8").unwrap();
    let registry = registry(&pane);
    let callback: control::CapturePng = Arc::new(|_, _, _| unreachable!("no screenshot"));
    let review = |target_tid, selection| {
        Box::pin(registry.execute(
            Request::PreviewSyscallCapture {
                pane: 1,
                options: control::SyscallOptions {
                    target_pid: Some(42),
                    target_tid,
                    program: String::new(),
                    arguments: Vec::new(),
                    directory: String::new(),
                    seconds: 7,
                    max_mib: 1,
                    string_size: 128,
                    filter: control::SyscallFilter::Files,
                },
                selection,
            },
            callback.clone(),
        ))
    };
    let process = control::SyscallSelection {
        connection_generation: generation.try_into().unwrap(),
        process_start_ticks: 7,
        thread_start_ticks: None,
    };
    let thread = control::SyscallSelection {
        thread_start_ticks: Some(8),
        ..process
    };
    let stale = control::SyscallSelection {
        connection_generation: (generation + 1).try_into().unwrap(),
        ..thread
    };
    let baseline = opens.load(Ordering::Relaxed);
    let error = review(Some(43), Some(stale)).await.unwrap_err();
    assert!(format!("{error:#}").contains("no matching authenticated connection"));
    for (tid, selection) in [(Some(43), process), (None, thread)] {
        let error = review(tid, Some(selection)).await.unwrap_err();
        assert!(format!("{error:#}").contains("both --attach-tid and --thread-start-ticks"));
    }
    assert_eq!(opens.load(Ordering::Relaxed), baseline);

    // A matching sample guards selection without changing the capture approval.
    let targets = [(None, process), (Some(43), thread)];
    for (tid, selection) in targets {
        let plain = review(tid, None).await.unwrap();
        let guarded = review(tid, Some(selection)).await.unwrap();
        let id = plain["plan"]["review_id"].as_str().unwrap();
        assert_eq!(guarded["plan"]["review_id"], id);
        assert_eq!(guarded["plan"]["connection_generation"], generation);
        assert_eq!(guarded["plan"]["options"]["target_pid"], 42);
        assert_eq!(guarded["plan"]["options"]["target_tid"], json!(tid));
    }
    fs::write(&thread_ticks, "99").unwrap();
    let error = review(Some(43), Some(thread)).await.unwrap_err();
    assert!(format!("{error:#}").contains("The sampled thread has changed"));
    fs::write(thread_ticks, "8").unwrap();
    fs::write(process_ticks, "8").unwrap();
    for (tid, selection) in targets {
        let error = review(tid, Some(selection)).await.unwrap_err();
        assert!(format!("{error:#}").contains("The sampled process has changed"));
    }
    assert!(!remote.path().join("syscall-started").exists());
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn syscall_capture_requires_review_and_stops_only_the_matching_job() {
    Box::pin(exercise_syscall_capture(None, None)).await;
    Box::pin(exercise_syscall_capture(Some(42), None)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn syscall_capture_attaches_only_to_the_reviewed_thread() {
    Box::pin(exercise_syscall_capture(Some(42), Some(43))).await;
}

async fn exercise_syscall_capture(target_pid: Option<u32>, target_tid: Option<u32>) {
    let (pane, _, remote, _, server) = fixture(false).await;
    let local = tempfile::tempdir().unwrap();
    let registry = registry(&pane);
    let callback: control::CapturePng = Arc::new(|_, _, _| unreachable!("no screenshot"));
    let mut options = control::SyscallOptions {
        target_pid,
        target_tid,
        program: "/bin/sh".into(),
        arguments: vec!["-c".into(), "printf '%s' '$literal'".into()],
        directory: "/home/test".into(),
        seconds: 30,
        max_mib: 1,
        string_size: 128,
        filter: control::SyscallFilter::Files,
    };
    if target_pid.is_some() {
        options.program.clear();
        options.arguments.clear();
        options.directory.clear();
        options.seconds = 7;
    } else {
        let settings = local.path().join("syscall settings.json");
        fs::write(&settings, options.settings_json().unwrap()).unwrap();
        options = control::SyscallOptions::load_settings(&settings).unwrap();
    }
    let review = |options| {
        registry.execute(
            Request::PreviewSyscallCapture {
                pane: 1,
                options,
                selection: None,
            },
            callback.clone(),
        )
    };
    if target_tid.is_some() {
        let mut orphan = options.clone();
        orphan.target_pid = None;
        assert!(review(orphan).await.is_err());
        let path = remote.path().join("syscall-thread-identity");
        for identity in [
            "",
            "7:fixture-identity",
            "7:thread:44:8:fixture-identity",
            "7:thread:43::fixture-identity",
        ] {
            fs::write(&path, identity).unwrap();
            assert!(review(options.clone()).await.is_err(), "{identity}");
        }
        fs::remove_file(path).unwrap();
        // Keep the parent identity identical for the wrong-scope check below.
        fs::write(remote.path().join("profile-start-ticks"), "7").unwrap();
    }
    let preview = review(options.clone()).await.unwrap();
    let plan = &preview["plan"];
    if let Some(pid) = target_pid {
        let argv = plan["strace_arguments"].as_array().unwrap();
        let target = target_tid.unwrap_or(pid).to_string();
        assert_eq!(&argv[argv.len() - 2..], &[json!("-p"), json!(target)]);
        assert_eq!(argv.contains(&json!("-f")), target_tid.is_none());
        assert!(!argv.contains(&json!("--kill-on-exit")));
        if let Some(tid) = target_tid {
            assert_eq!(plan["options"]["target_pid"], pid);
            assert_eq!(plan["options"]["target_tid"], tid);
            assert_eq!(plan["process_start_ticks"], 7);
            assert_eq!(plan["thread_start_ticks"], 8);
        }
    } else {
        assert_eq!(
            plan["strace_arguments"].as_array().unwrap().last().unwrap(),
            "printf '%s' '$literal'"
        );
    }
    let generation = plan["connection_generation"]
        .as_u64()
        .unwrap()
        .try_into()
        .unwrap();
    let job = "1234567890abcdef1234567890abcdef";
    let output_file = local.path().join("raw.strace");
    let report_file = local.path().join("syscall report.json");
    let request = |options, report: &Path| Request::CaptureSyscalls {
        pane: 1,
        options,
        connection_generation: generation,
        review_id: plan["review_id"].as_str().unwrap().into(),
        job_id: job.into(),
        output_file: output_file.clone(),
        report_file: Some(report.to_owned()),
    };
    let error = registry
        .execute(request(options.clone(), &output_file), callback.clone())
        .await
        .unwrap_err();
    assert!(format!("{error:#}").contains("Choose separate capture and report files"));
    fs::write(&report_file, b"previous report").unwrap();
    let error = registry
        .execute(request(options.clone(), &report_file), callback.clone())
        .await
        .unwrap_err();
    assert!(format!("{error:#}").contains("already exists"));
    assert_eq!(fs::read(&report_file).unwrap(), b"previous report");
    fs::remove_file(&report_file).unwrap();
    let mut edited = options.clone();
    let changed = if target_tid.is_some() {
        // A review of a single thread cannot authorize a process-wide attach.
        edited.target_tid = None;
        edited
    } else if target_pid.is_some() {
        edited.target_pid = Some(43);
        edited
    } else {
        let settings = local.path().join("syscall settings.json");
        edited.arguments.push("changed".into());
        fs::write(&settings, edited.settings_json().unwrap()).unwrap();
        control::SyscallOptions::load_settings(&settings).unwrap()
    };
    let error = registry
        .execute(request(changed, &report_file), callback.clone())
        .await
        .unwrap_err();
    assert!(format!("{error:#}").contains("Review again"));
    let started = remote.path().join("syscall-started");
    if target_tid.is_some() {
        for (file, original) in [("thread-start-ticks", "8"), ("profile-start-ticks", "7")] {
            let path = remote.path().join(file);
            fs::write(&path, "99").unwrap();
            let error = registry
                .execute(request(options.clone(), &report_file), callback.clone())
                .await
                .unwrap_err();
            assert!(
                format!("{error:#}").contains("Review again"),
                "{file}: {error:#}"
            );
            fs::write(path, original).unwrap();
        }
        assert!(!output_file.exists() && !report_file.exists());
    }
    assert!(!started.exists());
    let stop = |job_id: &str| Request::StopSyscallCapture {
        pane: 1,
        connection_generation: generation,
        job_id: job_id.into(),
    };
    let capture = Box::pin(registry.execute(request(options, &report_file), callback.clone()));
    let stop = async {
        while !started.exists() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let error = registry
            .execute(stop("00000000000000000000000000000000"), callback.clone())
            .await
            .unwrap_err();
        assert!(format!("{error:#}").contains("No matching running syscall capture"));
        registry.execute(stop(job), callback.clone()).await.unwrap()
    };
    let (capture, stopped) = tokio::time::timeout(Duration::from_secs(8), async {
        tokio::join!(capture, stop)
    })
    .await
    .unwrap();
    assert_eq!(stopped["stop_requested"], true);
    let capture = capture.unwrap();
    assert_eq!(capture["capture"]["stop_reason"], "stopped");
    let expected = if target_tid.is_some() {
        thread_syscall_fixture()
    } else {
        SYSCALL_FIXTURE
    };
    assert_eq!(fs::read(&output_file).unwrap(), expected);
    assert_eq!(capture["capture"]["bytes"], expected.len());
    assert_eq!(capture["report_path"], json!(report_file));
    assert!(capture.get("report_error").is_none());
    let report = w11term::ssh::verify_syscall_capture_report(&output_file, &report_file).unwrap();
    assert_eq!(report.bytes, expected.len() as u64);
    assert_eq!(
        report.sha256,
        capture["capture"]["sha256"].as_str().unwrap()
    );
    assert_eq!(report.stop_reason, "stopped");
    assert_eq!(report.file_name, "raw.strace");
    assert_eq!(report.command_exit_status, None);
    assert_eq!(report.reviewed.program, "/bin/sh");
    assert_eq!(report.reviewed.directory, "/home/test");
    assert_eq!(
        serde_json::to_value(&report.reviewed.strace_arguments).unwrap(),
        plan["strace_arguments"]
    );
    assert_eq!(
        serde_json::to_value(&report.reviewed.options).unwrap(),
        plan["options"]
    );
    let saved: Value = serde_json::from_slice(&fs::read(report_file).unwrap()).unwrap();
    for field in ["host", "user", "port", "host_key_fingerprint"] {
        assert_eq!(saved["reviewed"][field], plan[field], "{field}");
    }
    for field in ["review_id", "connection_generation", "identity", "job_id"] {
        assert!(saved["reviewed"].get(field).is_none(), "{saved}");
    }
    assert!(remote.path().join("syscall-verified").exists());
    if let Some(tid) = target_tid {
        let args = fs::read_to_string(started).unwrap();
        assert!(args.starts_with("capture-thread 7 "), "{args}");
        assert!(args.ends_with(&format!("'{job}' '{tid}'")), "{args}");
        assert_eq!(saved["reviewed"]["process_start_ticks"], 7);
        assert_eq!(saved["reviewed"]["thread_start_ticks"], 8);
        assert_eq!(saved["reviewed"]["options"]["target_tid"], tid);
    } else if target_pid.is_some() {
        assert!(
            fs::read_to_string(started)
                .unwrap()
                .starts_with("capture-pid 7 ")
        );
        assert_eq!(report.reviewed.options.target_pid, Some(42));
    }
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scripted_cpu_captures_load_settings_and_revalidate_the_review() {
    use w11term::ssh::CpuCaptureSettings;

    let _pipe = CONTROL_PIPE_FIXTURE.lock().await;
    let (pane, _, remote, _, server) = fixture(false).await;
    let local = tempfile::tempdir().unwrap();
    let discovery = tempfile::tempdir().unwrap();
    let _control = control::Server::start_in_directory(
        registry(&pane),
        |_, _, _| anyhow::bail!("unused"),
        discovery.path().into(),
    )
    .unwrap();
    let invoke = |verb: &'static str, arguments: Vec<String>| {
        let local = local.path().to_owned();
        tokio::task::spawn_blocking(move || {
            let output = std::process::Command::new(env!("CARGO_BIN_EXE_w11term-cli"))
                .current_dir(local)
                .args([
                    "--pid",
                    &std::process::id().to_string(),
                    verb,
                    "--pane",
                    "1",
                ])
                .args(arguments)
                .output()
                .unwrap();
            let reply: control::Reply =
                serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
                    panic!("Decoding {verb} reply: {error}. {output:?}");
                });
            assert_eq!(output.status.success(), reply.ok, "{output:?}");
            reply
        })
    };
    let options = |frequency: &str| {
        [
            "--program",
            "./cpu worker",
            "--directory",
            "/tmp/work space",
            "--seconds",
            "2",
            "--frequency",
            frequency,
            "--arg",
            "one arg",
            "--arg",
            "it's $literal",
            "--arg",
            "",
            "--arg",
            "--child",
        ]
        .map(str::to_owned)
        .to_vec()
    };
    let preview = invoke("preview-cpu-command", options("73")).await.unwrap();
    assert!(preview.ok, "{:?}", preview.error);
    let plan = &preview.result.unwrap()["plan"];
    assert_eq!(plan["program"], "/tmp/work space/cpu worker");
    assert_eq!(
        plan["options"]["arguments"],
        json!(["one arg", "it's $literal", "", "--child"])
    );
    assert!(plan.get("identity").is_none());
    let command_settings = "command settings.json";
    CpuCaptureSettings::Command(serde_json::from_value(plan["options"].clone()).unwrap())
        .save_settings(&local.path().join(command_settings))
        .unwrap();
    let saved_inputs = || {
        ["--settings-file", command_settings]
            .map(str::to_owned)
            .to_vec()
    };
    let saved_plan = invoke("preview-cpu-command", saved_inputs()).await.unwrap();
    assert!(saved_plan.ok, "{:?}", saved_plan.error);
    assert_eq!(&saved_plan.result.unwrap()["plan"], plan);
    let generation = plan["connection_generation"].as_u64().unwrap().to_string();
    let review_id = plan["review_id"].as_str().unwrap();
    let job = "1234567890abcdef1234567890abcdef";
    let bound = |job| {
        [
            "--connection-generation",
            generation.as_str(),
            "--job-id",
            job,
        ]
        .map(str::to_owned)
    };
    let capture = |mut args: Vec<String>, report| {
        args.extend(bound(job));
        args.extend(
            [
                "--review-id",
                review_id,
                "--output-file",
                "command stacks.folded",
                "--perf-data",
                "command raw.perf.data",
                "--report-file",
                report,
            ]
            .map(str::to_owned),
        );
        invoke("capture-cpu-command", args)
    };
    let marker = remote.path().join("profile-launched");
    assert!(!marker.exists(), "preview ran the workload");
    let duplicate = capture(saved_inputs(), "COMMAND RAW.PERF.DATA")
        .await
        .unwrap();
    assert!(!duplicate.ok);
    assert!(duplicate.error.unwrap().contains("different destinations"));
    let edited = capture(options("79"), "command report.json").await.unwrap();
    assert!(!edited.ok);
    assert!(edited.error.unwrap().contains("Review the command again"));
    let identity = remote.path().join("profile-launch-identity");
    fs::write(&identity, "replacement-executable").unwrap();
    let replaced = capture(saved_inputs(), "command report.json")
        .await
        .unwrap();
    assert!(!replaced.ok);
    assert!(replaced.error.unwrap().contains("Review the command again"));
    assert!(!marker.exists(), "an invalid review ran the workload");
    fs::remove_file(identity).unwrap();
    fs::write(remote.path().join("profile-wait-for-stop"), []).unwrap();

    let running = capture(saved_inputs(), "command report.json");
    let stopping = async {
        while !marker.exists() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let wrong = invoke(
            "stop-cpu-command",
            bound("00000000000000000000000000000000").to_vec(),
        )
        .await
        .unwrap();
        assert!(!wrong.ok);
        assert!(
            wrong
                .error
                .unwrap()
                .contains("No matching running CPU command capture")
        );
        let stop = invoke("stop-cpu-command", bound(job).to_vec())
            .await
            .unwrap();
        assert!(stop.ok, "{:?}", stop.error);
        assert_eq!(stop.result.unwrap()["stop_requested"], true);
    };
    let (recorded, ()) = tokio::time::timeout(Duration::from_secs(12), async {
        tokio::join!(running, stopping)
    })
    .await
    .expect("CLI CPU capture and stop timed out");
    let recorded = recorded.unwrap();
    assert!(recorded.ok, "{:?}", recorded.error);
    let result = recorded.result.unwrap();
    assert_eq!(result["job_id"], job);
    assert_eq!(result["summary"]["workload"]["status"], "stopped");
    let folded = local.path().join("command stacks.folded");
    let raw = local.path().join("command raw.perf.data");
    let report = local.path().join("command report.json");
    assert_eq!(result["report_path"], json!(report));
    assert_eq!(
        fs::read_to_string(&folded).unwrap(),
        "cpu worker;child 1\ncpu worker;main 1\n"
    );
    assert_eq!(fs::read(&raw).unwrap(), PERF_DATA_FIXTURE);
    let proof = w11term::ssh::verify_cpu_profile_report(&folded, &report, Some(&raw)).unwrap();
    let w11term::ssh::CpuProfileReportTarget::Command {
        program, options, ..
    } = proof.reviewed.target
    else {
        panic!("expected command provenance");
    };
    assert_eq!(program, "/tmp/work space/cpu worker");
    assert_eq!(options.frequency, 73);
    assert_eq!(
        options.arguments,
        ["one arg", "it's $literal", "", "--child"]
    );
    let export_dir = local.path().to_owned();
    let extracted = tokio::task::spawn_blocking(move || {
        std::process::Command::new(env!("CARGO_BIN_EXE_w11term-cli"))
            .current_dir(export_dir)
            .args([
                "verify-cpu-profile-report",
                "command stacks.folded",
                "command report.json",
                "--perf-data",
                "command raw.perf.data",
                "--save-settings",
                "settings from verified command.json",
            ])
            .output()
            .unwrap()
    })
    .await
    .unwrap();
    assert!(extracted.status.success(), "{extracted:?}");
    assert_eq!(
        fs::read(local.path().join("settings from verified command.json")).unwrap(),
        fs::read(local.path().join(command_settings)).unwrap(),
    );
    assert!(
        !invoke("stop-cpu-command", bound(job).to_vec())
            .await
            .unwrap()
            .ok
    );
    fs::write(
        remote.path().join("profile-response"),
        "w11term-cpu-profile-v1\t800\td29ya2Vy\nw11term-cpu-profile-stopped-v1\n 42 22.01: cpu-clock:u: ab hot_loop (worker)\n\nw11term-cpu-profile-end\n",
    ).unwrap();
    let process_settings = "process settings.json";
    CpuCaptureSettings::Process {
        seconds: 2,
        frequency: 99,
        call_graph: control::CpuCallGraph::Fp,
    }
    .save_settings(&local.path().join(process_settings))
    .unwrap();
    let pid_inputs = ["--target-pid", "42", "--settings-file", process_settings].map(str::to_owned);
    let preview = invoke("preview-cpu-profile", pid_inputs.to_vec())
        .await
        .unwrap();
    assert!(preview.ok, "{:?}", preview.error);
    let preview = &preview.result.unwrap()["plan"];
    assert_eq!(preview["options"]["seconds"], 2);
    assert_eq!(preview["options"]["target_pid"], 42);
    assert_eq!(
        preview["connection_generation"],
        plan["connection_generation"]
    );
    let mut args = pid_inputs.to_vec();
    args.extend(bound(job));
    args.extend([
        "--process-start-ticks".into(),
        preview["process_start_ticks"].as_u64().unwrap().to_string(),
        "--output-file".into(),
        "process stacks.folded".into(),
        "--perf-data".into(),
        "process raw.perf.data".into(),
        "--report-file".into(),
        "process report.json".into(),
    ]);
    let marker = remote.path().join("profile-captured");
    let running = invoke("capture-cpu-profile", args);
    let stopping = async {
        while !marker.exists() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let wrong_kind = invoke("stop-cpu-command", bound(job).to_vec())
            .await
            .unwrap();
        assert!(!wrong_kind.ok);
        let wrong_job = invoke(
            "stop-cpu-profile",
            bound("00000000000000000000000000000000").to_vec(),
        )
        .await
        .unwrap();
        assert!(!wrong_job.ok);
        assert!(
            wrong_job
                .error
                .unwrap()
                .contains("No matching running CPU profile capture")
        );
        let stop = invoke("stop-cpu-profile", bound(job).to_vec())
            .await
            .unwrap();
        assert!(stop.ok, "{:?}", stop.error);
        assert_eq!(stop.result.unwrap()["stop_requested"], true);
    };
    let (capture, ()) = tokio::time::timeout(Duration::from_secs(12), async {
        tokio::join!(running, stopping)
    })
    .await
    .expect("CLI PID capture and stop timed out");
    let capture = capture.unwrap();
    assert!(capture.ok, "{:?}", capture.error);
    let result = capture.result.unwrap();
    assert_eq!(result["job_id"], job);
    assert_eq!(result["summary"]["stopped_by_user"], true);
    let folded = local.path().join("process stacks.folded");
    let raw = local.path().join("process raw.perf.data");
    let report = local.path().join("process report.json");
    assert_eq!(result["report_path"], json!(report));
    assert_eq!(fs::read_to_string(&folded).unwrap(), "worker;hot_loop 1\n");
    assert_eq!(fs::read(&raw).unwrap(), PERF_DATA_FIXTURE);
    w11term::ssh::verify_cpu_profile_report(&folded, &report, Some(&raw)).unwrap();
    assert!(
        !invoke("stop-cpu-profile", bound(job).to_vec())
            .await
            .unwrap()
            .ok
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cpu_profile_raw_export_keeps_valid_recording_when_folding_fails() {
    let (pane, _, remote, opens, server) = fixture(false).await;
    let local = tempfile::tempdir().unwrap();
    let profile = remote.path().join("profile-response");
    let capture: control::CapturePng = Arc::new(|_, _, _| unreachable!("no screen capture"));
    let registry = registry(&pane);
    let options = control::CpuProfileOptions {
        target_pid: 42.try_into().unwrap(),
        target_tid: None,
        thread_start_ticks: None,
        seconds: 2,
        frequency: 99,
        call_graph: control::CpuCallGraph::Fp,
    };
    let preview = registry
        .execute(
            Request::PreviewCpuProfile { pane: 1, options },
            capture.clone(),
        )
        .await
        .unwrap();
    let plan = &preview["plan"];
    let request = |name: &str, perf_data_file, report_file| Request::CaptureCpuProfile {
        pane: 1,
        options,
        connection_generation: plan["connection_generation"]
            .as_u64()
            .unwrap()
            .try_into()
            .unwrap(),
        process_start_ticks: plan["process_start_ticks"].as_u64().unwrap(),
        job_id: None,
        output_file: local.path().join(name),
        perf_data_file: Some(perf_data_file),
        report_file,
    };
    let before = opens.load(Ordering::SeqCst);
    let same = registry
        .execute(
            request("run.folded", local.path().join("RUN.FOLDED"), None),
            capture.clone(),
        )
        .await
        .unwrap_err();
    assert!(format!("{same:#}").contains("different destinations"));
    assert_eq!(opens.load(Ordering::SeqCst), before);
    let same_report = registry
        .execute(
            request(
                "run.folded",
                local.path().join("run.perf.data"),
                Some(local.path().join("RUN.PERF.DATA")),
            ),
            capture.clone(),
        )
        .await
        .unwrap_err();
    assert!(format!("{same_report:#}").contains("different destinations"));
    assert_eq!(opens.load(Ordering::SeqCst), before);

    let deep_sample = format!(
        "42 22.01: cpu-clock:u:\n{}",
        " ab recursive (worker)\n".repeat(513)
    );
    for (stem, stacks, reason) in [
        ("empty", "", "perf recorded no CPU samples"),
        (
            "deep",
            deep_sample.as_str(),
            "CPU sample exceeds the stack depth limit",
        ),
    ] {
        let preserved = local.path().join(format!("{stem}.perf.data"));
        let incomplete_report = local.path().join(format!("{stem}.json"));
        let folded_name = format!("{stem}.folded");
        fs::write(
            &profile,
            format!("w11term-cpu-profile-v1\t800\td29ya2Vy\n{stacks}\nw11term-cpu-profile-end\n"),
        )
        .unwrap();
        let error = registry
            .execute(
                request(
                    &folded_name,
                    preserved.clone(),
                    Some(incomplete_report.clone()),
                ),
                capture.clone(),
            )
            .await
            .unwrap_err();
        let diagnostic = format!("{error:#}");
        assert!(
            diagnostic.contains("Raw perf recording saved"),
            "{diagnostic}"
        );
        assert!(diagnostic.contains(reason), "{diagnostic}");
        assert!(!local.path().join(&folded_name).exists());
        assert!(!incomplete_report.exists());
        assert_eq!(fs::read(preserved).unwrap(), PERF_DATA_FIXTURE);
    }

    let raw = local.path().join("run.perf.data");
    let report = local.path().join("run report.json");
    let folded = local.path().join("run.folded");
    fs::write(&profile, "w11term-cpu-profile-v1\t800\td29ya2Vy\n 42 22.01: cpu-clock:u: ab hot_loop (worker)\n\nw11term-cpu-profile-end\n").unwrap();
    let captured = registry
        .execute(
            request("run.folded", raw.clone(), Some(report.clone())),
            capture.clone(),
        )
        .await
        .unwrap();
    assert_eq!(captured["summary"]["perf_data"]["path"], json!(raw));
    assert_eq!(
        captured["summary"]["perf_data"]["bytes"],
        PERF_DATA_FIXTURE.len()
    );
    assert_eq!(fs::read(&raw).unwrap(), PERF_DATA_FIXTURE);
    assert_eq!(fs::read_to_string(&folded).unwrap(), "worker;hot_loop 1\n");
    assert_eq!(captured["report_path"], json!(report));
    let provenance = w11term::ssh::verify_cpu_profile_report(&folded, &report, Some(&raw)).unwrap();
    let provenance = serde_json::to_value(provenance).unwrap();
    assert_eq!(provenance["reviewed"]["host"], plan["host"]);
    assert_eq!(
        provenance["reviewed"]["host_key_fingerprint"],
        plan["host_key_fingerprint"]
    );
    assert_eq!(
        provenance["reviewed"]["target"]["process_name"],
        plan["process_name"]
    );
    assert_eq!(provenance["reviewed"]["raw_perf_data_requested"], true);
    let before = opens.load(Ordering::SeqCst);
    let saved_report = fs::read(&report).unwrap();
    assert!(
        registry
            .execute(
                request(
                    "new.folded",
                    local.path().join("new.perf.data"),
                    Some(report.clone())
                ),
                capture.clone(),
            )
            .await
            .is_err()
    );
    assert_eq!(fs::read(report).unwrap(), saved_report);
    assert!(
        registry
            .execute(request("new.folded", raw.clone(), None), capture)
            .await
            .is_err()
    );
    assert_eq!(opens.load(Ordering::SeqCst), before);
    assert_eq!(fs::read(raw).unwrap(), PERF_DATA_FIXTURE);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cpu_profile_thread_requires_the_reviewed_identity_and_rejects_sibling_stacks() {
    let (pane, _, remote, opens, server) = fixture(false).await;
    let local = tempfile::tempdir().unwrap();
    let folded = local.path().join("worker.folded");
    let report = local.path().join("worker.json");
    let registry = registry(&pane);
    let capture: control::CapturePng = Arc::new(|_, _, _| unreachable!("no screen capture"));
    let options = control::CpuProfileOptions {
        target_pid: 42.try_into().unwrap(),
        target_tid: Some(43.try_into().unwrap()),
        thread_start_ticks: None,
        seconds: 2,
        frequency: 99,
        call_graph: control::CpuCallGraph::Fp,
    };
    let preview = registry
        .execute(
            Request::PreviewCpuProfile { pane: 1, options },
            capture.clone(),
        )
        .await
        .unwrap();
    let plan = &preview["plan"];
    assert_eq!(plan["process_start_ticks"], 7);
    assert_eq!(plan["options"]["target_tid"], 43);
    assert_eq!(plan["options"]["thread_start_ticks"], 8);
    let request = |options| Request::CaptureCpuProfile {
        pane: 1,
        options,
        connection_generation: plan["connection_generation"]
            .as_u64()
            .unwrap()
            .try_into()
            .unwrap(),
        process_start_ticks: 7,
        job_id: None,
        output_file: folded.clone(),
        perf_data_file: None,
        report_file: Some(report.clone()),
    };
    let prior = opens.load(Ordering::SeqCst);
    let error = registry
        .execute(request(options), capture.clone())
        .await
        .unwrap_err();
    assert!(format!("{error:#}").contains("start ticks"));
    assert_eq!(opens.load(Ordering::SeqCst), prior);
    let reviewed: control::CpuProfileOptions =
        serde_json::from_value(plan["options"].clone()).unwrap();
    let ticks = remote.path().join("thread-start-ticks");
    fs::write(&ticks, "9").unwrap();
    let error = registry
        .execute(request(reviewed), capture.clone())
        .await
        .unwrap_err();
    assert!(format!("{error:#}").contains("target thread changed"));
    assert!(!remote.path().join("thread-profile-captured").exists());
    fs::write(&ticks, "8").unwrap();

    // A peer can return the right PID but a different TID in either header.
    // Even without a blank line between samples, 44 is not a frame address.
    let response = remote.path().join("thread-profile-response");
    for (tid, started, extra) in [
        (44, 8, ""),
        (43, 9, ""),
        (43, 8, " 44 22.02: cpu-clock:u: cd sibling (worker)\n"),
    ] {
        fs::write(&response, format!(
            "w11term-cpu-thread-v1\t7\td29ya2Vy\t{tid}\t{started}\n 43 22.01: cpu-clock:u:\n\tab thread_hot (worker)\n{extra}\nw11term-cpu-profile-end\n"
        )).unwrap();
        assert!(
            registry
                .execute(request(reviewed), capture.clone())
                .await
                .is_err()
        );
        assert!(!folded.exists() && !report.exists());
    }
    fs::remove_file(response).unwrap();
    registry.execute(request(reviewed), capture).await.unwrap();
    assert_eq!(
        fs::read_to_string(&folded).unwrap(),
        "worker [TID 43];thread_hot 1\n"
    );
    let saved: Value = serde_json::from_slice(&fs::read(report).unwrap()).unwrap();
    assert_eq!(saved["reviewed"]["target"]["options"], plan["options"]);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cpu_profile_reuses_the_verified_ssh_transport_and_saves_only_complete_stacks() {
    let (pane, _, remote, opens, server) = fixture(false).await;
    let local = tempfile::tempdir().unwrap();
    let destination = local.path().join("profile.folded");
    let profile_response = remote.path().join("profile-response");
    let capture: control::CapturePng = Arc::new(|_, _, _| unreachable!("no screen capture"));
    let registry = registry(&pane);
    let options = control::CpuProfileOptions {
        target_pid: 42.try_into().unwrap(),
        target_tid: None,
        thread_start_ticks: None,
        seconds: 2,
        frequency: 99,
        call_graph: control::CpuCallGraph::Fp,
    };
    let preview = registry
        .execute(
            Request::PreviewCpuProfile { pane: 1, options },
            capture.clone(),
        )
        .await
        .unwrap();
    let plan = &preview["plan"];
    assert_eq!(plan["host"], "127.0.0.1");
    assert_eq!(plan["process_name"], "worker");
    assert_eq!(plan["event"], "cpu-clock:u");
    let generation = plan["connection_generation"].as_u64().unwrap();
    let ticks = plan["process_start_ticks"].as_u64().unwrap();
    let request = |generation: u64, process_start_ticks| Request::CaptureCpuProfile {
        pane: 1,
        options,
        connection_generation: generation.try_into().unwrap(),
        process_start_ticks,
        job_id: None,
        output_file: destination.clone(),
        perf_data_file: None,
        report_file: None,
    };
    let prior = opens.load(Ordering::SeqCst);
    assert!(
        registry
            .execute(request(generation + 1, ticks), capture.clone())
            .await
            .is_err()
    );
    assert_eq!(opens.load(Ordering::SeqCst), prior);
    let error = registry
        .execute(request(generation, ticks + 1), capture.clone())
        .await
        .unwrap_err();
    assert!(format!("{error:#}").contains("target PID was reused"));
    let partial = concat!(
        "w11term-cpu-profile-v1\t800\td29ya2Vy\n",
        " 42 22.01: cpu-clock:u:\n",
        "\t   deadbeef hot_loop (/tmp/worker)\n",
        "\t   12ab34cd main (/tmp/worker)\n\n",
    );
    fs::write(&profile_response, partial).unwrap();
    assert!(
        registry
            .execute(request(generation, ticks), capture.clone())
            .await
            .is_err()
    );
    assert!(!destination.exists());
    fs::write(
        &profile_response,
        format!("{partial}\nw11term-cpu-profile-end\n"),
    )
    .unwrap();
    let result = registry
        .execute(request(generation, ticks), capture.clone())
        .await
        .unwrap();
    assert_eq!(result["profile_path"], json!(destination));
    assert_eq!(result["summary"]["samples"], 1);
    assert_eq!(
        result["summary"]["diagnostics"][0],
        "Processed 3 events and lost 1 chunks!"
    );
    let saved = fs::read_to_string(&destination).unwrap();
    assert_eq!(saved, "worker;main;hot_loop 1\n");
    let prior = opens.load(Ordering::SeqCst);
    assert!(
        registry
            .execute(request(generation, ticks), capture)
            .await
            .is_err()
    );
    assert_eq!(opens.load(Ordering::SeqCst), prior);
    assert_eq!(fs::read_to_string(&destination).unwrap(), saved);
    drop(pane);
    server.abort();
}

#[tokio::test]
async fn docker_log_snapshots_preserve_ssh_stream_lines_and_failure_diagnostics() {
    use w11term::ssh::health::{ContainerId, LogRange};

    let (pane, _, remote, _, server) = fixture(false).await;
    let id = ContainerId::parse("a".repeat(64)).unwrap();
    fs::write(remote.path().join("docker-log-streams-id"), id.full()).unwrap();
    let generation = pane.health_connection_generation().unwrap();
    let history = pane.health_target(generation).unwrap();
    let recent = pane.health_target(generation).unwrap();
    let (output, error) = tokio::task::spawn_blocking(move || {
        let range = LogRange::new(
            "2026-01-01T00:05:00Z".parse().unwrap(),
            "2026-01-01T00:10:00Z".parse().unwrap(),
        )
        .unwrap();
        let (_keep_reading, mut cancel) = tokio::sync::oneshot::channel();
        let mut file = history
            .container_log_range_blocking(id.clone(), range, &mut cancel)
            .unwrap();
        file.rewind().unwrap();
        let mut output = String::new();
        file.read_to_string(&mut output).unwrap();

        let (_keep_reading, cancel) = tokio::sync::oneshot::channel();
        let error = recent.container_logs_blocking(id, cancel).unwrap_err();
        (output, error)
    })
    .await
    .unwrap();
    assert_eq!(
        output,
        "first stdout line\nmiddle stderr line\nlast stdout line\nstdout tail\nstderr tail"
    );
    let error = error.to_string();
    assert!(
        error.contains("fixture Docker permission denied"),
        "{error}"
    );
    assert!(!error.contains("unrelated stdout"), "{error}");
    drop(pane);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn canceled_ssh_health_open_closes_a_late_channel_without_running_a_command() {
    use tokio::{
        sync::oneshot,
        time::{sleep, timeout},
    };
    use w11term::ssh::health::ContainerId;

    let limit = Duration::from_secs(5);
    let (pane, _, remote, opens, server) = fixture(false).await;
    let generation = pane.health_connection_generation().unwrap();
    assert_eq!(opens.load(Ordering::Relaxed), 1);
    let trace = remote.path().join("session-channel-trace");
    fs::write(&trace, []).unwrap();
    let gate = tempfile::Builder::new()
        .prefix("hold-session-open")
        .rand_bytes(0)
        .tempfile_in(remote.path())
        .unwrap();
    let target = pane.health_target(generation).unwrap();
    let (cancel, canceled) = oneshot::channel();
    let logs = tokio::task::spawn_blocking(move || {
        let id = ContainerId::parse("a".repeat(64)).unwrap();
        target.container_logs_blocking(id, canceled)
    });

    let channel = timeout(limit, async {
        loop {
            let events = fs::read_to_string(&trace).unwrap();
            if let Some(id) = events
                .split_inclusive('\n')
                .find_map(|line| line.strip_prefix("open ")?.strip_suffix('\n'))
            {
                break id.to_owned();
            }
            sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the SSH server should receive the second channel open");
    cancel.send(()).unwrap();
    let error = timeout(limit, logs)
        .await
        .expect("Health should return without the SSH channel confirmation")
        .unwrap()
        .unwrap_err();
    assert!(error.to_string().contains("was canceled"), "{error:#}");
    let open = format!("open {channel}");
    assert_eq!(fs::read_to_string(&trace).unwrap().trim_end(), open);
    gate.close().unwrap();

    let accepted = format!("accepted {channel}");
    let closed = format!("close {channel}");
    let events = timeout(limit, async {
        loop {
            let events = fs::read_to_string(&trace).unwrap();
            if events.lines().any(|line| line == closed) {
                break events;
            }
            sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the client should close the channel after the late confirmation");
    assert_eq!(
        events.lines().collect::<Vec<_>>(),
        [open.as_str(), accepted.as_str(), closed.as_str()],
        "the abandoned Health channel should never send an exec request"
    );

    let marker = "shell-after-canceled-health";
    let (reply, response) = oneshot::channel();
    pane.input
        .send(Command::Raw(marker.as_bytes().to_vec(), reply))
        .unwrap();
    timeout(limit, response).await.unwrap().unwrap().unwrap();
    registry(&pane)
        .execute(
            Request::WaitForText {
                pane: 1,
                pattern: marker.into(),
                regex: false,
                connection_generation: Some(generation.try_into().unwrap()),
                after_frame: None,
                screenshot_path: None,
                timeout_seconds: limit.as_secs(),
            },
            Arc::new(|_, _, _| anyhow::bail!("unused")),
        )
        .await
        .expect("the original shell should still receive its echo");
    assert_eq!(opens.load(Ordering::Relaxed), 2);
    drop(pane);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn linux_triage_saves_a_generation_bound_report_without_touching_the_shell() {
    let (pane, _, remote, opens, server) = fixture(false).await;
    let output = tempfile::tempdir().unwrap();
    let destination = output.path().join("triage.json");
    let capture: control::CapturePng = Arc::new(|_, _, _| unreachable!("triage uses no capture"));
    let registry = registry(&pane);
    let preview = registry
        .execute(
            Request::LinuxTriage {
                pane: 1,
                stream_kib: Some(64),
                connection_generation: None,
                output_file: None,
            },
            capture.clone(),
        )
        .await
        .unwrap();
    assert_eq!(preview["plan"]["probes"].as_array().unwrap().len(), 10);
    assert_eq!(preview["plan"]["max_bytes_per_stream"], 65536);
    assert_eq!(preview["plan"]["host"], "127.0.0.1");
    let generation = preview["plan"]["connection_generation"].as_u64().unwrap();
    assert!(!remote.path().join("triage-command").exists());
    let request = |generation| Request::LinuxTriage {
        pane: 1,
        stream_kib: Some(64),
        connection_generation: std::num::NonZeroU64::new(generation),
        output_file: Some(destination.clone()),
    };
    let mut invalid = request(generation);
    if let Request::LinuxTriage { stream_kib, .. } = &mut invalid {
        *stream_kib = Some(257);
    }
    assert!(registry.execute(invalid, capture.clone()).await.is_err());
    assert!(!remote.path().join("triage-command").exists());
    assert!(
        registry
            .execute(request(generation + 1), capture.clone())
            .await
            .is_err()
    );
    assert!(!destination.exists());
    fs::write(remote.path().join("triage-response"), TRIAGE_RESPONSE).unwrap();
    let result = registry
        .execute(request(generation), capture.clone())
        .await
        .unwrap();
    assert_eq!(result["report_path"], json!(destination));
    let bytes = fs::read(&destination).unwrap();
    let reopened = w11term::ssh::TriageReport::load(&destination).unwrap();
    assert!(
        fs::read_to_string(remote.path().join("triage-command"))
            .unwrap()
            .ends_with(" 64")
    );
    assert_eq!(reopened.target.max_bytes_per_stream, 65536);
    let cpu = reopened
        .findings
        .iter()
        .find(|finding| finding.label == "Peak CPU busy")
        .unwrap();
    assert_eq!(cpu.value, "52% user + system");
    assert_eq!(cpu.stdout_line, Some(3));
    assert_eq!(
        reopened.collection.samples[1].stderr.text,
        "Operation not permitted"
    );
    let bad = output.path().join("incomplete.json");
    let mut incomplete: Value = serde_json::from_slice(&bytes).unwrap();
    incomplete["collection"]["samples"]
        .as_array_mut()
        .unwrap()
        .pop();
    fs::write(&bad, serde_json::to_vec(&incomplete).unwrap()).unwrap();
    assert!(w11term::ssh::TriageReport::load(&bad).is_err());
    let report: Value = serde_json::from_slice(&bytes).unwrap();
    assert!(
        report["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|finding| { finding["label"] == "Peak CPU busy" && finding["stdout_line"] == 3 })
    );
    let samples = &report["collection"]["samples"];
    assert_eq!(report["target"], preview["plan"]);
    assert_eq!(samples[0]["stdout"]["text"], "uptime\n");
    assert_eq!(samples[1]["status"], "permission-denied");
    assert_eq!(samples[3]["status"], "missing");
    assert_eq!(samples[8]["status"], "timed-out");
    assert_eq!(
        opens.load(Ordering::Relaxed),
        2,
        "one shell and one exec channel"
    );
    assert!(
        registry
            .execute(request(generation), capture)
            .await
            .is_err()
    );
    assert_eq!(fs::read(&destination).unwrap(), bytes);
    assert_eq!(opens.load(Ordering::Relaxed), 2);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn split_panes_have_independent_sftp_handles_on_one_tcp_connection() {
    use w11term::sftp::{Job, Operation};

    async fn request(pane: &Session, operation: Operation) -> Result<Value, String> {
        let (reply, response) = tokio::sync::oneshot::channel();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        pane.input
            .send(Command::Sftp(Job {
                expected_generation: None,
                operation,
                deadline,
                reply,
                progress: None,
                cancel: None,
            }))
            .unwrap();
        tokio::time::timeout_at(deadline, response)
            .await
            .unwrap()
            .unwrap()
    }

    // The fixture accepts exactly one TCP connection.
    let (original, source, root, opens, server) = fixture(false).await;
    let Source::Ssh(mut incompatible) = source.clone() else {
        unreachable!()
    };
    {
        let link = original.ssh_connection().unwrap();
        assert!(link.matches(&incompatible, None));
        incompatible.keepalive.interval_seconds += 1;
        assert!(!link.matches(&incompatible, None));
    }
    fs::write(root.path().join("from-second-pane"), b"").unwrap();
    let child = Session::start_configured_with_connection(
        source,
        Default::default(),
        false,
        original.ssh_connection(),
    );
    tokio::time::timeout(Duration::from_secs(5), async {
        while child.ssh_connection().is_none() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("second pane must use the fixture's single connection");
    let remote = request(&child, Operation::Opendir { path: "/".into() })
        .await
        .unwrap();
    let handle = remote["handle"].as_u64().unwrap();
    assert_eq!(
        request(&original, Operation::Info).await.unwrap()["open_handles"],
        0
    );
    assert!(
        request(&original, Operation::Readdir { handle })
            .await
            .is_err()
    );
    assert_eq!(
        opens.load(Ordering::Relaxed),
        4,
        "two shell and two SFTP channels"
    );
    drop(original);
    let result = request(&child, Operation::Readdir { handle })
        .await
        .unwrap();
    assert_eq!(result["entries"][0]["filename"], "from-second-pane");
    request(&child, Operation::Close { handle }).await.unwrap();
    drop(child);
    tokio::time::timeout(Duration::from_secs(5), server)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn disconnecting_one_shell_keeps_its_shared_ssh_transport_available() {
    async fn disconnect(pane: &Session, connection: u64) -> Result<(), String> {
        let (reply, response) = tokio::sync::oneshot::channel();
        pane.input
            .send(Command::DisconnectSshShell { connection, reply })
            .unwrap();
        tokio::time::timeout(Duration::from_secs(5), response)
            .await
            .unwrap()
            .unwrap()
    }

    let (original, source, _root, opens, server) = fixture(false).await;
    let generation = original.frames.load().connection_generation;
    let child = Session::start_configured_with_connection(
        source,
        Default::default(),
        false,
        original.ssh_connection(),
    );
    let child_generation = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(generation) = child.events.shell_generation() {
                break generation;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("second shell must use the fixture's single TCP connection");
    assert!(disconnect(&original, generation + 1).await.is_err());
    assert_eq!(original.ssh_connection_generation(), Some(generation));
    disconnect(&original, generation).await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while original.events.restart_token().is_none() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("a deliberate disconnect must make the same pane restartable");
    assert!(original.ssh_connection().is_none());
    assert_eq!(child.ssh_connection_generation(), Some(child_generation));
    let (reply, response) = tokio::sync::oneshot::channel();
    child
        .input
        .send(Command::Raw(b"shared-shell-still-live".to_vec(), reply))
        .unwrap();
    tokio::time::timeout(Duration::from_secs(5), response)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while !child
            .frames
            .load()
            .rows
            .iter()
            .any(|line| line.as_str().contains("shared-shell-still-live"))
        {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the sibling shell must still receive its echo");
    assert_eq!(opens.load(Ordering::Relaxed), 2, "one channel per shell");
    drop(original);
    drop(child);
    tokio::time::timeout(Duration::from_secs(5), server)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn queued_group_connection_can_be_stopped_before_using_a_launch_slot() {
    use w11term::events::SshConnectionPhase;

    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), _root, opens, server) =
        fixture_counting_accepts(false, 1, accepted.clone()).await
    else {
        unreachable!()
    };
    let gate = Arc::new(tokio::sync::Semaphore::new(1));
    let slot = gate.clone().try_acquire_owned().unwrap();
    let start = || {
        Session::start_group_ssh(
            ssh.clone(),
            wezterm_term::TerminalSize::default(),
            false,
            gate.clone(),
        )
    };
    let stopped = start();
    let waiting = start();
    let attempt = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(attempt) = stopped.events.pending_ssh_attempt()
                && waiting.events.pending_ssh_attempt().is_some()
            {
                break attempt;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(
        stopped.events.ssh_connection_phase(),
        Some(SshConnectionPhase::Queued)
    );
    assert_eq!(
        waiting.events.ssh_connection_phase(),
        Some(SshConnectionPhase::Queued)
    );
    assert_eq!(accepted.load(Ordering::Relaxed), 0);
    assert!(stopped.events.cancel_ssh_attempt(attempt));
    tokio::time::timeout(Duration::from_secs(5), async {
        while stopped.events.restart_token().is_none() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(
        stopped.events.ssh_connection_phase(),
        Some(SshConnectionPhase::Stopped)
    );
    drop(slot);
    tokio::time::timeout(Duration::from_secs(5), async {
        while waiting.events.ssh_connection_phase() != Some(SshConnectionPhase::Connected) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(opens.load(Ordering::Relaxed), 1);
    assert_eq!(accepted.load(Ordering::Relaxed), 1);
    assert_eq!(gate.available_permits(), 1);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[cfg(feature = "ui-smoke")]
async fn ssh_shell_setup_times_out_and_releases_the_group_login_slot() {
    use w11term::{events::SshConnectionPhase, ssh::ConnectionStep};

    async fn failure(pane: &Session) -> Arc<str> {
        loop {
            if let Some(SshConnectionPhase::Failed(reason)) = pane.events.ssh_connection_phase() {
                return reason;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    let (Source::Ssh(mut stalled_open), open_root, open_requests, open_server) =
        fixture_server(false).await
    else {
        unreachable!()
    };
    let (Source::Ssh(mut stalled_setup), setup_root, _, setup_server) = fixture_server(false).await
    else {
        unreachable!()
    };
    let (Source::Ssh(healthy), _healthy_root, healthy_opens, healthy_server) =
        fixture_server(false).await
    else {
        unreachable!()
    };
    stalled_open.player.reconnect = false;
    stalled_setup.player.reconnect = false;
    fs::write(open_root.path().join("withhold-session-open"), []).unwrap();
    fs::write(setup_root.path().join("withhold-shell-reply"), []).unwrap();

    let gate = Arc::new(tokio::sync::Semaphore::new(1));
    let start = |options| {
        Session::start_group_ssh(
            options,
            wezterm_term::TerminalSize::default(),
            false,
            gate.clone(),
        )
    };
    let opening = start(stalled_open);
    let setting_up = Session::start(Source::Ssh(stalled_setup));
    tokio::time::timeout(Duration::from_secs(5), async {
        while open_requests.load(Ordering::Relaxed) == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the first host did not request a session channel");
    let waiting = start(healthy);
    assert_eq!(
        waiting.events.ssh_connection_phase(),
        Some(SshConnectionPhase::Queued)
    );
    assert_eq!(healthy_opens.load(Ordering::Relaxed), 0);

    let (open_error, setup_error, ()) = tokio::time::timeout(Duration::from_secs(25), async {
        tokio::join!(failure(&opening), failure(&setting_up), async {
            while waiting.events.ssh_connection_phase() != Some(SshConnectionPhase::Connected) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
    })
    .await
    .expect("the stalled hosts did not time out or the queued host did not connect");
    assert!(
        open_error.contains("SSH session channel open timed out"),
        "{open_error}"
    );
    assert!(
        setup_error.contains("SSH PTY or shell setup timed out"),
        "{setup_error}"
    );
    for (pane, step) in [
        (&opening, ConnectionStep::OpeningSessionChannel),
        (&setting_up, ConnectionStep::RequestingTerminal),
    ] {
        let (reply, inspection) = tokio::sync::oneshot::channel();
        pane.input.send(Command::ReadModes(reply)).unwrap();
        let inspection = inspection.await.unwrap();
        assert!(matches!(
            inspection.ssh_connection,
            Some(SshConnectionPhase::Failed(_))
        ));
        assert!(inspection.ssh.is_none());
        assert_eq!(inspection.ssh_progress.unwrap().step, step);
    }
    assert_eq!(healthy_opens.load(Ordering::Relaxed), 1);
    assert_eq!(gate.available_permits(), 1);
    open_server.abort();
    setup_server.abort();
    healthy_server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stopping_an_ssh_retry_keeps_the_pane_available_for_manual_reconnect() {
    use in_band_resize::Wire;
    use w11term::events::SshConnectionPhase;

    async fn wait_for<T>(description: &str, mut poll: impl FnMut() -> Option<T>) -> T {
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if let Some(result) = poll() {
                    return result;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect(description)
    }

    let accepted = Arc::new(AtomicUsize::new(0));
    let (wire, mut messages) = tokio::sync::mpsc::unbounded_channel();
    let (Source::Ssh(mut ssh), _root, _, server) =
        fixture_with_wire(false, 2, accepted.clone(), Some(wire)).await
    else {
        unreachable!()
    };
    ssh.player.reconnect = true;
    let pane = Session::start(Source::Ssh(ssh));
    let Wire::Shell(_, server_handle) =
        tokio::time::timeout(Duration::from_secs(5), messages.recv())
            .await
            .unwrap()
            .unwrap()
    else {
        panic!("waiting for the first shell");
    };
    let generation = wait_for("first established shell", || {
        pane.ssh_connection_generation()
    })
    .await;
    assert_eq!(pane.events.pending_ssh_attempt(), None);
    server_handle
        .disconnect(
            russh::Disconnect::ByApplication,
            "fixture drops the SSH session".into(),
            "en".into(),
        )
        .await
        .unwrap();

    let attempt = wait_for("the automatic retry to be scheduled", || {
        if matches!(
            pane.events.ssh_connection_phase(),
            Some(SshConnectionPhase::Reconnecting { attempt: Some(_) })
        ) {
            pane.events.pending_ssh_attempt()
        } else {
            None
        }
    })
    .await;
    assert!(pane.events.cancel_ssh_attempt(attempt));
    let restart = wait_for("the stopped pane to be restartable", || {
        pane.events.restart_token()
    })
    .await;
    assert_eq!(
        pane.events.ssh_connection_phase(),
        Some(SshConnectionPhase::Stopped)
    );
    assert_eq!(pane.events.pending_ssh_attempt(), None);
    assert_eq!(pane.ssh_connection_generation(), None);

    // The first automatic retry had a one-second delay.
    tokio::time::sleep(Duration::from_millis(1200)).await;
    assert_eq!(accepted.load(Ordering::Relaxed), 1);
    pane.restart_exited(restart).unwrap();
    assert!(!pane.events.cancel_ssh_attempt(attempt));
    wait_for(
        "the manual reconnect to open a new shell in the same pane",
        || {
            pane.ssh_connection_generation()
                .filter(|next| *next > generation)
        },
    )
    .await;
    assert_eq!(accepted.load(Ordering::Relaxed), 2);
    drop(pane);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn verified_download_checks_every_chunk_before_replacing_the_destination() {
    use sha2::{Digest, Sha256};
    use w11term::sftp::{CHUNK, Job, Operation};

    let (session, _, remote, _, server) = fixture(false).await;
    let local = tempfile::tempdir().unwrap();
    let destination = local.path().join("result.bin");
    let data: Vec<_> = (0..CHUNK * 2 + 71).map(|i| (i % 251) as u8).collect();
    fs::write(remote.path().join("source.bin"), &data).unwrap();
    fs::write(&destination, b"previous version").unwrap();
    let run = |expected_sha256: String| {
        let (reply, response) = tokio::sync::oneshot::channel();
        session
            .input
            .send(Command::Sftp(Job {
                operation: Operation::Get {
                    remote: "/source.bin".into(),
                    local: destination.clone(),
                    overwrite: true,
                    max_bytes: Some(data.len() as u64),
                    expected_sha256: Some(expected_sha256),
                    resume: false,
                    preserve_mtime: false,
                },
                expected_generation: None,
                deadline: tokio::time::Instant::now() + Duration::from_secs(10),
                reply,
                progress: None,
                cancel: None,
            }))
            .unwrap();
        response
    };
    let hex_digest = |data: &[u8]| {
        Sha256::digest(data)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    };
    let digest = hex_digest(&data);
    let mut wrong = data.clone();
    *wrong.last_mut().unwrap() ^= 1;
    let bad_digest = hex_digest(&wrong);
    assert!(
        run(bad_digest)
            .await
            .unwrap()
            .unwrap_err()
            .contains("SHA-256 mismatch")
    );
    assert_eq!(fs::read(&destination).unwrap(), b"previous version");
    assert_eq!(fs::read_dir(local.path()).unwrap().count(), 1);
    let valid = run(digest.to_ascii_uppercase()).await.unwrap().unwrap();
    assert_eq!(valid["sha256"], digest);
    assert_eq!(fs::read(&destination).unwrap(), data);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn drawer_reports_confirmed_transfer_bytes_and_keeps_remote_errors() {
    use tokio::sync::{oneshot, watch};
    use w11term::sftp::{CHUNK, Job, Operation, TransferProgress};

    fn start(
        session: &Session,
        operation: Operation,
    ) -> (
        watch::Receiver<TransferProgress>,
        oneshot::Receiver<Result<Value, String>>,
    ) {
        let (sender, progress) = watch::channel(TransferProgress::default());
        let (reply, response) = oneshot::channel();
        session
            .input
            .send(Command::Sftp(Job {
                expected_generation: None,
                operation,
                deadline: tokio::time::Instant::now() + Duration::from_secs(5),
                reply,
                progress: Some(w11term::sftp::JobProgress::Transfer(sender)),
                cancel: None,
            }))
            .unwrap();
        (progress, response)
    }

    let (session, _, remote, _, server) = fixture(false).await;
    let local = tempfile::tempdir().unwrap();
    let size = CHUNK * 2 + 123;
    let bytes: Vec<_> = (0..size).map(|i| i as u8).collect();
    fs::write(remote.path().join("source"), &bytes).unwrap();
    let destination = local.path().join("download");
    let download = || Operation::Get {
        remote: "/source".into(),
        local: destination.clone(),
        overwrite: true,
        max_bytes: None,
        expected_sha256: None,
        resume: false,
        preserve_mtime: false,
    };
    let hold = remote.path().join("hold-next-chunk");
    fs::write(&hold, []).unwrap();
    fs::write(&destination, b"previous copy").unwrap();
    let (mut progress, response) = start(&session, download());
    let expected_total = Some(size as u64);
    let partial = tokio::time::timeout(Duration::from_secs(5), progress.wait_for(|p| p.bytes > 0))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        *partial,
        TransferProgress {
            bytes: CHUNK as u64,
            total: expected_total,
            files: None,
        }
    );
    drop(partial);
    assert_eq!(fs::read(&destination).unwrap(), b"previous copy");
    fs::remove_file(hold).unwrap();
    assert_eq!(response.await.unwrap().unwrap()["bytes_transferred"], size);
    assert_eq!(
        *progress.borrow(),
        TransferProgress {
            bytes: size as u64,
            total: expected_total,
            files: None,
        }
    );
    assert_eq!(fs::read(&destination).unwrap(), bytes);

    fs::write(remote.path().join("no-fstat"), []).unwrap();
    let (progress, response) = start(&session, download());
    assert_eq!(response.await.unwrap().unwrap()["bytes_transferred"], size);
    assert_eq!(
        *progress.borrow(),
        TransferProgress {
            bytes: size as u64,
            total: None,
            files: None,
        }
    );

    let upload = || Operation::Put {
        local: destination.clone(),
        remote: "/upload".into(),
        overwrite: false,
        atomic: false,
        preserve_times: false,
    };
    let fail = remote.path().join("fail-next-write");
    fs::write(&fail, []).unwrap();
    let (progress, response) = start(&session, upload());
    assert!(
        response
            .await
            .unwrap()
            .unwrap_err()
            .contains("partial file")
    );
    assert_eq!(
        *progress.borrow(),
        TransferProgress {
            bytes: CHUNK as u64,
            total: expected_total,
            files: None,
        }
    );
    let uploaded = remote.path().join("upload");
    assert_eq!(fs::read(&uploaded).unwrap(), &bytes[..CHUNK]);
    fs::remove_file(fail).unwrap();
    // A retry preserves a partial remote destination until overwrite is requested.
    let (_, response) = start(&session, upload());
    assert!(response.await.unwrap().is_err());
    assert_eq!(fs::read(&uploaded).unwrap(), &bytes[..CHUNK]);
    let (progress, response) = start(
        &session,
        Operation::Put {
            local: destination.clone(),
            remote: "/upload".into(),
            overwrite: true,
            atomic: false,
            preserve_times: false,
        },
    );
    assert_eq!(response.await.unwrap().unwrap()["bytes_transferred"], size);
    assert_eq!(
        *progress.borrow(),
        TransferProgress {
            bytes: size as u64,
            total: expected_total,
            files: None,
        }
    );
    assert_eq!(fs::read(uploaded).unwrap(), bytes);
    fs::write(remote.path().join("disconnect-next-write"), []).unwrap();
    let (progress, response) = start(
        &session,
        Operation::Put {
            local: destination,
            remote: "/dropped".into(),
            overwrite: false,
            atomic: false,
            preserve_times: false,
        },
    );
    let error = response
        .await
        .expect("admitted upload lost its reply")
        .unwrap_err();
    assert!(error.contains("partial"), "{error}");
    assert_eq!(progress.borrow().bytes, CHUNK as u64);
    assert_eq!(
        fs::read(remote.path().join("dropped")).unwrap(),
        &bytes[..CHUNK]
    );
    drop(session);
    tokio::time::timeout(Duration::from_secs(5), server)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn asset_pack_sync_verifies_hashes_reuses_cache_and_preserves_old_pack_on_failure() {
    use sha2::{Digest, Sha256};
    let (session, _, root, opens, server) = fixture(false).await;
    let cache = tempfile::tempdir().unwrap();
    fs::write(root.path().join("small-reads"), []).unwrap();
    fs::create_dir_all(root.path().join("assets/sounds")).unwrap();
    let mut wav = Vec::new();
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&836u32.to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&8000u32.to_le_bytes());
    wav.extend_from_slice(&8000u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&8u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&800u32.to_le_bytes());
    wav.extend_from_slice(&[128; 800]);
    let hash: String = Sha256::digest(&wav)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    fs::write(root.path().join("assets/sounds/shot.wav"), &wav).unwrap();
    let manifest = |version: &str, hash: &str| json!({"version":1,"pack_version":version,"files":[{"name":"shot","path":"sounds/shot.wav","kind":"sound","sha256":hash,"size":wav.len()}]});
    fs::write(
        root.path().join("assets/manifest.json"),
        serde_json::to_vec(&manifest("pack1", &hash)).unwrap(),
    )
    .unwrap();
    let (input, mut jobs) = tokio::sync::mpsc::unbounded_channel();
    let commands = session.input.clone();
    let bridge = tokio::spawn(async move {
        while let Some(w11term::terminal::TransportInput::Sftp(job)) = jobs.recv().await {
            commands.send(Command::Sftp(job)).unwrap();
        }
    });
    let help = b"pilot help";
    let help_hash: String = Sha256::digest(help)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    fs::write(root.path().join("assets/help.txt"), help).unwrap();
    let mut initial = manifest("pack1", &hash);
    initial["files"].as_array_mut().unwrap().push(json!({"name":"help","path":"docs/help.txt","kind":"help","sha256":help_hash,"size":help.len()}));
    fs::create_dir_all(root.path().join("assets/docs")).unwrap();
    fs::write(root.path().join("assets/docs/help.txt"), help).unwrap();
    fs::write(
        root.path().join("assets/manifest.json"),
        serde_json::to_vec(&initial).unwrap(),
    )
    .unwrap();
    let store = w11term::assets::Store::default();
    let sync = |version: &str| {
        w11term::assets::sync_into(
            input.clone(),
            "test@loopback:22".into(),
            version.into(),
            store.clone(),
            cache.path().into(),
        )
    };
    assert_eq!(sync("pack1").await.unwrap(), 2);
    let path = store.sound("shot").unwrap();
    assert_eq!(fs::read(&path).unwrap(), wav);
    fs::remove_file(root.path().join("assets/sounds/shot.wav")).unwrap();
    assert_eq!(
        sync("pack1").await.unwrap(),
        0,
        "unchanged content must not be fetched again"
    );
    fs::write(root.path().join("assets/sounds/shot.wav"), &wav).unwrap();
    fs::write(
        root.path().join("assets/manifest.json"),
        serde_json::to_vec(&manifest("pack2", &"0".repeat(64))).unwrap(),
    )
    .unwrap();
    assert!(
        sync("pack2")
            .await
            .unwrap_err()
            .to_string()
            .contains("mismatch")
    );
    let help_path = path.parent().unwrap().join(&help_hash);
    assert_eq!(
        fs::read(&help_path).unwrap(),
        help,
        "failed replacement must retain non-sound files"
    );
    fs::write(
        root.path().join("assets/manifest.json"),
        serde_json::to_vec(&manifest("pack3", &hash)).unwrap(),
    )
    .unwrap();
    let other = w11term::assets::Store::default();
    w11term::assets::sync_into(
        input.clone(),
        "test@loopback:22".into(),
        "pack3".into(),
        other,
        cache.path().into(),
    )
    .await
    .unwrap();
    assert!(
        help_path.exists(),
        "a second pane must not prune the first pane's generation"
    );
    assert_eq!(store.version(), "pack1");
    assert_eq!(store.sound("shot"), Some(path));
    assert_eq!(
        opens.load(Ordering::Relaxed),
        2,
        "asset traffic must reuse the established SSH and SFTP channels"
    );
    bridge.abort();
    drop(session);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn recorder_events_and_wait_for_text_share_the_terminal_output() {
    let (session, _, _root, _opens, server) = fixture(false).await;
    session.player.write().unwrap().mute = true;
    session.player.write().unwrap().remote_sounds = Some(true);
    let registry = registry(&session);
    let capture: w11term::control::CapturePng = Arc::new(|_, _, _| anyhow::bail!("unused"));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bug.vt");
    registry
        .execute(
            Request::Record {
                pane: 1,
                path: Some(path.clone()),
                timed: false,
            },
            capture.clone(),
        )
        .await
        .unwrap();
    let bytes=b"recorded fps=144\x07\x1b]0;Event title\x1b\\\x1b]9;Test notification\x1b\\\x1b]440;1;play;shot\x1b\\";
    let (reply, response) = tokio::sync::oneshot::channel();
    session
        .input
        .send(Command::Raw(bytes.to_vec(), reply))
        .unwrap();
    response.await.unwrap().unwrap();
    registry
        .execute(
            Request::WaitForText {
                pane: 1,
                pattern: "fps=144".into(),
                regex: false,
                connection_generation: None,
                after_frame: None,
                screenshot_path: None,
                timeout_seconds: 3,
            },
            capture.clone(),
        )
        .await
        .unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    let mut cursor = 0;
    let mut events = Vec::new();
    loop {
        let batch = session.events.wait(cursor, Duration::from_secs(1)).await;
        cursor = batch.next;
        events.extend(batch.events);
        if events.iter().any(|e| e.kind == "sound") {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline);
    }
    assert!(events.iter().any(|e| e.kind == "bell"));
    assert!(
        events
            .iter()
            .any(|e| e.kind == "title" && e.data["title"] == "Event title")
    );
    assert!(
        events
            .iter()
            .any(|e| e.kind == "notification" && e.data["body"] == "Test notification")
    );
    assert!(
        events
            .iter()
            .filter(|e| e.kind == "sound")
            .all(|e| e.data["outcome"] == "muted")
    );
    let result = registry
        .execute(
            Request::Record {
                pane: 1,
                path: None,
                timed: false,
            },
            capture.clone(),
        )
        .await
        .unwrap();
    assert_eq!(result["bytes"], bytes.len());
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert!(path.with_extension("vt.json").is_file());
    assert!(
        registry
            .execute(
                Request::Record {
                    pane: 1,
                    path: Some(path),
                    timed: false,
                },
                capture
            )
            .await
            .is_err(),
        "recordings must not overwrite an existing bug capture"
    );
    drop(session);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn transfers_handles_and_rejected_subsystem_without_reconnect() {
    let _pipe = CONTROL_PIPE_FIXTURE.lock().await;
    tokio::time::timeout(Duration::from_secs(30),async {
        let (session,_,root,opens,server)=fixture(false).await;
        let panes=registry(&session);
        let discovery=tempfile::tempdir().unwrap();
        let control=control::Server::start_in_directory(panes,|_,_,_|anyhow::bail!("unused"),discovery.path().into()).unwrap();
        let local=tempfile::tempdir().unwrap();let source=local.path().join("binary source.bin");let dest=local.path().join("download.bin");
        let bytes:Vec<u8>=(0..200_003).map(|i|(i%256) as u8).collect();fs::write(&source,&bytes).unwrap();
        assert_eq!(ok(json!({"op":"info"})).await["version"],3);
        ok(json!({"op":"mkdir","path":"/folder"})).await;
        ok(json!({"op":"put","local":source,"remote":"/folder/日本 file.bin"})).await;
        assert!(!request(json!({"op":"put","local":source,"remote":"/folder/日本 file.bin"})).await.ok);
        assert_eq!(ok(json!({"op":"stat","path":"/folder/日本 file.bin"})).await["attrs"]["size"],bytes.len());
        let download=tokio::spawn({let dest=dest.clone();async move{ok(json!({"op":"get","remote":"/folder/日本 file.bin","local":dest})).await}});
        tokio::time::sleep(Duration::from_millis(40)).await;
        let (tx,rx)=tokio::sync::oneshot::channel();session.input.send(Command::Raw(b"interactive".to_vec(),tx)).unwrap();
        tokio::time::timeout(Duration::from_millis(100),rx).await.expect("SFTP blocked terminal input").unwrap().unwrap();
        assert!(!download.is_finished(),"test transfer finished before input assertion");download.await.unwrap();assert_eq!(fs::read(&dest).unwrap(),bytes);
        assert!(session.frames.load().rows.iter().any(|l|l.as_str().contains("interactive")),"shell echo was not processed during SFTP");
        let limited=local.path().join("limited.bin");
        let reply=request(json!({"op":"get","remote":"/folder/日本 file.bin","local":limited,"max_bytes":100})).await;
        assert!(!reply.ok && reply.error.unwrap().contains("max-bytes")); assert!(!limited.exists());
        fs::write(root.path().join("oversized-reads"),[]).unwrap();
        let reply=request(json!({"op":"get","remote":"/folder/日本 file.bin","local":limited})).await;
        assert!(!reply.ok && reply.error.unwrap().contains("more SFTP data")); assert!(!limited.exists());
        fs::remove_file(root.path().join("oversized-reads")).unwrap();
        fs::write(&dest,b"preserved").unwrap();assert!(!request(json!({"op":"get","remote":"/folder/日本 file.bin","local":dest})).await.ok);assert_eq!(fs::read(&dest).unwrap(),b"preserved");
        ok(json!({"op":"get","remote":"/folder/日本 file.bin","local":dest,"overwrite":true})).await;assert_eq!(fs::read(&dest).unwrap(),bytes);
        let h=ok(json!({"op":"opendir","path":"/folder"})).await["handle"].as_u64().unwrap();
        assert_eq!(ok(json!({"op":"readdir","handle":h})).await["entries"][0]["filename"],"日本 file.bin");
        assert_eq!(ok(json!({"op":"readdir","handle":h})).await["eof"],true);ok(json!({"op":"close","handle":h})).await;
        assert!(!request(json!({"op":"readdir","handle":h})).await.ok);
        let h=ok(json!({"op":"open","path":"/folder/日本 file.bin","flags":["read","write"]})).await["handle"].as_u64().unwrap();
        fs::write(root.path().join("oversized-reads"),[]).unwrap();
        assert!(!request(json!({"op":"read","handle":h,"offset":0,"len":3})).await.ok);
        fs::remove_file(root.path().join("oversized-reads")).unwrap();
        // Abandon an admitted read without resetting the shared channel or its handles.
        let _=fs::remove_file(root.path().join("read-entered"));
        fs::write(root.path().join("pause-reads"),[]).unwrap();
        let (reply,response)=tokio::sync::oneshot::channel();
        session.input.send(Command::Sftp(w11term::sftp::Job{expected_generation:None,operation:w11term::sftp::Operation::Read{handle:h,offset:0,len:3},deadline:tokio::time::Instant::now()+Duration::from_secs(5),reply,progress:None,cancel:None})).unwrap();
        tokio::time::timeout(Duration::from_secs(2), async {
            while !root.path().join("read-entered").exists() { tokio::task::yield_now().await; }
        }).await.unwrap();
        drop(response);
        assert_eq!(ok(json!({"op":"info"})).await["open_handles"],1);
        fs::remove_file(root.path().join("pause-reads")).unwrap();
        ok(json!({"op":"write","handle":h,"offset":1,"data_base64":"AAf/"})).await;
        assert_eq!(ok(json!({"op":"read","handle":h,"offset":1,"len":3})).await["data_base64"],"AAf/");
        ok(json!({"op":"fsetstat","handle":h,"attrs":{"size":4}})).await;
        assert_eq!(ok(json!({"op":"fstat","handle":h})).await["attrs"]["size"],4);ok(json!({"op":"close","handle":h})).await;
        assert_eq!(ok(json!({"op":"ls","path":"/folder"})).await["entries"].as_array().unwrap().len(),1);
        ok(json!({"op":"rename","from":"/folder/日本 file.bin","to":"/folder/renamed"})).await;
        assert!(!request(json!({"op":"remove-dir","path":"/folder"})).await.ok);
        ok(json!({"op":"remove-file","path":"/folder/renamed"})).await;ok(json!({"op":"remove-dir","path":"/folder"})).await;
        assert!(!request(json!({"op":"stat","path":"/missing"})).await.ok);
        assert!(!request(json!({"op":"limits"})).await.ok);
        // Exercise the actual console parser/process through the same running pipe.
        let pid=std::process::id().to_string();
        let output=tokio::task::spawn_blocking(move||std::process::Command::new(env!("CARGO_BIN_EXE_w11term-cli")).args(["--pid",&pid,"sftp","--pane","1","info"]).output().unwrap()).await.unwrap();
        assert!(output.status.success(),"{}",String::from_utf8_lossy(&output.stdout));
        fs::remove_file(root.path().join("read-entered")).unwrap();
        assert_eq!(fs::read_dir(root.path()).unwrap().count(),0);
        let remote_tree = root.path().join("cli-bundle");
        fs::create_dir_all(remote_tree.join("nested/empty")).unwrap();
        fs::write(remote_tree.join("nested/日本.bin"), [0, 255, 19]).unwrap();
        fs::write(remote_tree.join(".marker"), b"complete").unwrap();
        let destination = local.path().join("local bundle");
        let arg = destination.clone();
        let output = tokio::task::spawn_blocking(move || {
            std::process::Command::new(env!("CARGO_BIN_EXE_w11term-cli"))
                .args(["--pid", &std::process::id().to_string(), "sftp", "--pane", "1", "get-dir", "/cli-bundle"])
                .arg(arg)
                .output()
                .unwrap()
        }).await.unwrap();
        assert!(output.status.success(), "get-dir failed: {}", String::from_utf8_lossy(&output.stdout));
        let response: Value = serde_json::from_slice(&output.stdout).unwrap();
        let transfer = &response["result"]["sftp"];
        assert_eq!(transfer["files"], 2);
        assert_eq!(transfer["directories"], 3);
        assert_eq!(transfer["skipped"], 0);
        assert_eq!(transfer["bytes_transferred"], 11);
        assert_eq!(fs::read(destination.join("nested/日本.bin")).unwrap(), [0, 255, 19]);
        assert_eq!(fs::read(destination.join(".marker")).unwrap(), b"complete");
        assert!(destination.join("nested/empty").is_dir());
        let caller_dir = local.path().to_owned();
        let output = tokio::task::spawn_blocking(move || {
            std::process::Command::new(env!("CARGO_BIN_EXE_w11term-cli"))
                .current_dir(caller_dir)
                .args(["--pid", &std::process::id().to_string(), "sftp", "--pane", "1",
                    "put-dir", "local bundle", "pushed 日本"])
                .output().unwrap()
        }).await.unwrap();
        assert!(output.status.success(), "put-dir failed: {} {}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
        let uploaded: Value = serde_json::from_slice(&output.stdout).unwrap();
        let upload = &uploaded["result"]["sftp"];
        assert_eq!(upload["remote"], "pushed 日本");
        assert_eq!(upload["resolved_remote"], "/pushed 日本");
        for field in ["files", "directories", "skipped", "bytes_transferred"] {
            assert_eq!(upload[field], transfer[field], "{field}");
        }
        let pushed = root.path().join("pushed 日本");
        assert_eq!(fs::read(pushed.join("nested/日本.bin")).unwrap(), [0, 255, 19]);
        assert_eq!(fs::read(pushed.join(".marker")).unwrap(), b"complete");
        assert!(pushed.join("nested/empty").is_dir());
        assert_eq!(opens.load(Ordering::Relaxed),2,"SFTP must reuse one sibling channel on the existing SSH connection");
        fs::write(root.path().join("slow"),b"slow").unwrap();
        let handle=ok(json!({"op":"open","path":"/slow","flags":["read"]})).await["handle"].as_u64().unwrap();
        fs::write(root.path().join("pause-reads"),b"").unwrap();
        let timeout_request:Request=serde_json::from_value(json!({"verb":"sftp","pane":1,"timeout_seconds":1,"operation":{"op":"get","remote":"/slow","local":local.path().join("cancelled")}})).unwrap();
        let reply=control::call(Some(std::process::id()),&timeout_request).await.unwrap();
        assert!(!reply.ok);assert!(reply.error.unwrap().contains("timed out"));
        assert!(!local.path().join("cancelled").exists(),"failed download published a partial destination");
        fs::remove_file(root.path().join("pause-reads")).unwrap();
        assert!(!request(json!({"op":"fstat","handle":handle})).await.ok,"timeout must invalidate prior handles");
        ok(json!({"op":"info"})).await;
        assert_eq!(opens.load(Ordering::Relaxed),3,"recovery opens only a new SFTP channel, not a new SSH transport");
        drop(control);drop(session);server.await.unwrap();
        let (session,_,_root,_opens,server)=fixture(true).await;
        let control=control::Server::start_in_directory(registry(&session),|_,_,_|anyhow::bail!("unused"),discovery.path().into()).unwrap();
        let r=request(json!({"op":"info"})).await;assert!(!r.ok);assert!(r.error.unwrap().contains("rejected"));
        let (tx,rx)=tokio::sync::oneshot::channel();session.input.send(Command::Raw(b"still here".to_vec(),tx)).unwrap();rx.await.unwrap().unwrap();
        drop(control);drop(session);server.await.unwrap();
    }).await.expect("SFTP integration timed out");
}
