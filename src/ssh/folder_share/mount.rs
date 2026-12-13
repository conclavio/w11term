//! One passive SSHFS process and one read-only export per explicit grant.
use super::{
    filesystem::Root,
    protocol::{Export, valid_request_encoding},
};
use crate::{
    diagnostic_text::approval_requires_escape,
    ssh::{
        ConnectionShare, NETWORK, durability::bounded_command, sharing::ShellChannel, triage::quote,
    },
};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use bytes::{Buf, Bytes, BytesMut};
use russh::{Channel, ChannelMsg, Sig, client};
use russh_sftp::protocol::{Packet, StatusCode, Version};
use std::{
    borrow::Cow,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{
    sync::{oneshot, watch},
    time::{sleep, timeout},
};

const MAX_PACKET: usize = 64 * 1024;
const MAX_MOUNT_PATH: usize = 4096;
const MAX_MOUNT_RECORD: usize = 4096;

pub fn valid_mount_name(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && name.as_bytes()[0].is_ascii_alphanumeric()
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FolderMountStatus {
    Starting,
    Mounted,
    Unmounting,
    Stopped,
    Failed(String),
}

/// The exact Linux path inspected for this owner-only SSHFS generation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MountedFolder {
    pub generation: String,
    pub path: String,
}

impl MountedFolder {
    /// Format the verified path as one argument for a POSIX shell.
    pub fn posix_shell_path(&self) -> Result<Cow<'_, str>> {
        ensure!(
            self.path.starts_with('/'),
            "The Linux mount path must be absolute"
        );
        ensure!(
            !self.path.chars().any(approval_requires_escape),
            "The Linux path contains invisible or control characters. Open it in the SFTP drawer."
        );
        if self
            .path
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'.' | b'_' | b'-'))
        {
            return Ok(Cow::Borrowed(&self.path));
        }
        Ok(Cow::Owned(quote(&self.path)))
    }
}

struct MountState {
    status: FolderMountStatus,
    folder: Option<MountedFolder>,
}

/// Owns a single export. Dropping the owner revokes new operations and requests
/// teardown even if the pane that opened it is already gone.
pub struct FolderMount {
    state: Arc<Mutex<MountState>>,
    revoked: Arc<AtomicBool>,
    stop: watch::Sender<bool>,
}

impl FolderMount {
    pub fn start(connection: ConnectionShare, mut root: Root, name: &str) -> Result<Self> {
        ensure!(valid_mount_name(name), "Invalid Linux mount name");
        ensure!(!connection.handle().is_closed(), "SSH connection is closed");
        root.pin_write_location()
            .context("Pinning the selected Windows directory")?;
        root.check_write_support()
            .context("Checking Windows folder access")?;
        let state = Arc::new(Mutex::new(MountState {
            status: FolderMountStatus::Starting,
            folder: None,
        }));
        let revoked = root.revoked.clone();
        let (stop, receiver) = watch::channel(false);
        let mount = Self {
            state: state.clone(),
            revoked: revoked.clone(),
            stop,
        };
        let remote = Remote::new(name, root.is_writable());
        NETWORK.spawn(async move {
            let result = run(connection, remote, root, &state, &revoked, receiver).await;
            revoked.store(true, Ordering::Release);
            let mut state = state.lock().unwrap();
            state.folder = None;
            state.status = match result {
                Ok(()) => FolderMountStatus::Stopped,
                Err(e) => FolderMountStatus::Failed(diagnostic(&format!("{e:#}"))),
            };
        });
        Ok(mount)
    }
    pub fn status(&self) -> FolderMountStatus {
        self.state.lock().unwrap().status.clone()
    }
    pub fn mounted_folder(&self) -> Option<MountedFolder> {
        let state = self.state.lock().unwrap();
        if self.revoked.load(Ordering::Acquire) {
            return None;
        }
        state.folder.clone()
    }
    pub fn unmount(&self) {
        let mut state = self.state.lock().unwrap();
        if matches!(
            state.status,
            FolderMountStatus::Starting | FolderMountStatus::Mounted
        ) {
            self.revoked.store(true, Ordering::Release);
            state.folder = None;
            state.status = FolderMountStatus::Unmounting;
            self.stop.send_replace(true);
        }
    }
}
impl Drop for FolderMount {
    fn drop(&mut self) {
        self.unmount();
    }
}

fn diagnostic(message: &str) -> String {
    message
        .chars()
        .take(512)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

// No user-supplied text is shell source. A validated name travels as one base64
// argument with no shell metacharacters; $2 is a client-generated hex token.
struct Remote {
    name: String,
    token: String,
    writable: bool,
}
impl Remote {
    fn new(name: &str, writable: bool) -> Self {
        Self {
            name: name.to_owned(),
            token: format!("w11term-{:032x}", rand::random::<u128>()),
            writable,
        }
    }
    fn command(&self, script: &str) -> String {
        format!(
            "exec /bin/sh -c '{}' w11term {} {} {}",
            script.replace('\'', "'\\''"),
            STANDARD.encode(&self.name),
            self.token,
            if self.writable { "rw" } else { "ro" }
        )
    }
}

const START: &str = r#"set -eu
PATH=/usr/sbin:/usr/bin:/sbin:/bin; LC_ALL=C; export PATH LC_ALL
fail() { printf '%s\n' "$*" >&2; exit 1; }
for tool in sshfs fusermount3 flock mountpoint stat find findmnt base64 id; do
    command -v "$tool" >/dev/null || fail "Folder sharing requires $tool on the SSH host"
done
[ -c /dev/fuse ] && [ -r /dev/fuse ] && [ -w /dev/fuse ] || fail "No access to /dev/fuse"
name=$(printf '%s' "$1" | base64 -d)
uid=$(id -u)
umask 077
case "$HOME" in /*) ;; *) fail 'An absolute home directory is required';; esac
[ ! -L "$HOME" ] && cd -P "$HOME" && [ "$PWD" = "$HOME" ] || fail 'A real home directory is required'
[ "$(stat -c %u .)" = "$uid" ] || fail 'The account must own its home directory'
mode=$(stat -c %a .)
[ "$((0$mode & 022))" = 0 ] || fail 'The home directory is writable by another user'
mount_dir() {
    [ ! -L "$1" ] || fail 'Folder sharing refuses symbolic links'
    if [ -d "$1" ]; then
        if mountpoint -q -- "$1"; then fail 'The destination is already mounted'
        else code=$?; [ "$code" = 32 ] || fail 'Cannot verify the mount directory'; fi
    fi
    if [ ! -d "$1" ]; then mkdir -m 700 -- "$1" 2>/dev/null || [ -d "$1" ] || fail 'Cannot create the mount directory'; fi
    [ ! -L "$1" ] && [ "$(stat -c '%u' -- "$1")" = "$uid" ] || fail 'The account must own its mount directories'
    mode=$(stat -c %a -- "$1")
    if [ "$2" = parent ]; then
        [ "$((0$mode & 022))" = 0 ] || fail 'The mount parent is writable by another user'
    else
        [ "$mode" = 700 ] || fail 'The mount and lock directories must have mode 0700'
    fi
}
mount_dir windows parent
cd -P windows
mount_dir .w11term-locks private
mount_dir ".w11term-locks/$name" private
exec 9<".w11term-locks/$name"
flock -n 9 || fail 'Another folder mount already holds this name'
mount_dir "$name" private
cd -P "$name"
[ "$PWD" = "$HOME/windows/$name" ] || fail 'The mount point changed'
contents=$(find . -mindepth 1 -maxdepth 1 -printf x -quit) || fail 'Cannot inspect the mount point'
[ -z "$contents" ] || fail 'The mount point is not empty'
case "$3" in
    ro) access=ro ;;
    rw) access=rw,sshfs_sync,direct_io,max_write=32768 ;;
    *) fail 'Invalid folder access mode' ;;
esac
exec sshfs -f -o "passive,$access,auto_unmount,subtype=sshfs.$2,fsname=$2" :/ .
"#;

const PROBE: &str = r#"set -eu
PATH=/usr/sbin:/usr/bin:/sbin:/bin; LC_ALL=C; export PATH LC_ALL
name=$(printf '%s' "$1" | base64 -d)
target="$HOME/windows/$name"
printf '%s ' "$(id -u)"
findmnt --kernel --raw --noheadings --nocanonicalize --mountpoint "$target" --output FSTYPE,SOURCE,VFS-OPTIONS,FS-OPTIONS
if [ "${#target}" -le 4096 ]; then printf '\000%s' "$target"; fi
"#;

// Search kernel mountinfo by the generation's subtype, even if a parent was
// renamed. Never send a path-based unmount or remove a user's directory.
const ABSENT: &str = r#"exec /usr/bin/awk -v type="fuse.sshfs.$2" '{for (i=7;i<=NF;i++) if ($i == "-" && $(i+1) == type) found=1} END {exit found ? 1 : 0}' /proc/self/mountinfo"#;

// libfuse 3.15 taught its setuid helper to retry the dead-filesystem check
// as the mount owner. Earlier helpers silently leave owner-only mounts
// behind after the SSHFS process exits.
const HELPER_VERSION: &str =
    "PATH=/usr/sbin:/usr/bin:/sbin:/bin; LC_ALL=C; export PATH LC_ALL; exec fusermount3 --version";

fn check_helper_version(stdout: &[u8]) -> Result<()> {
    let version = std::str::from_utf8(stdout)
        .ok()
        .and_then(|line| line.trim().strip_prefix("fusermount3 version: "))
        .and_then(|number| semver::Version::parse(number).ok())
        .context("Could not verify fusermount3. Install FUSE 3.15.0 or newer on the SSH host")?;
    ensure!(
        version >= semver::Version::new(3, 15, 0),
        "Found fusermount3 {version}. Upgrade the SSH host's fuse3 package to 3.15.0 or newer for reliable owner-only unmount"
    );
    Ok(())
}

async fn verify(
    link: &ConnectionShare,
    remote: &Remote,
    absent: bool,
) -> Result<Option<MountedFolder>> {
    let command = remote.command(if absent { ABSENT } else { PROBE });
    loop {
        let limit = if absent {
            MAX_MOUNT_RECORD
        } else {
            MAX_MOUNT_RECORD + 1 + MAX_MOUNT_PATH
        };
        let answer = bounded_command(link, &command, limit).await?;
        if absent && answer.status == 0 {
            return Ok(None);
        }
        if !absent && answer.status == 0 {
            return verify_record(&answer.stdout, &remote.token, &remote.name, remote.writable);
        }
        ensure!(
            answer.status == 1,
            "Could not inspect Linux mount state: {}",
            diagnostic(&String::from_utf8_lossy(&answer.stderr))
        );
        sleep(Duration::from_millis(200)).await;
    }
}

fn verify_record(
    bytes: &[u8],
    token: &str,
    name: &str,
    writable: bool,
) -> Result<Option<MountedFolder>> {
    // findmnt checks this exact mountpoint without canonicalization. Keep its
    // ASCII record separate from the raw Linux pathname (which need not be UTF-8).
    let mut parts = bytes.splitn(2, |&b| b == 0);
    let record = parts.next().unwrap();
    ensure!(
        record.len() <= MAX_MOUNT_RECORD,
        "Linux mount record is too long"
    );
    let text = std::str::from_utf8(record)?;
    let fields: Vec<_> = text.split_ascii_whitespace().collect();
    let [uid, fs_type, source, vfs_options, fs_options] = fields.as_slice() else {
        bail!("Could not identify one Linux mount at the destination");
    };
    ensure!(
        *fs_type == format!("fuse.sshfs.{token}") && *source == token,
        "A different filesystem occupies the mount point ({fs_type}, {source})"
    );
    let owner = format!(
        "user_id={}",
        uid.parse::<u32>().context("Invalid Linux account uid")?
    );
    let mode = if writable { "rw" } else { "ro" };
    ensure!(
        vfs_options
            .split(',')
            .filter(|s| matches!(*s, "ro" | "rw"))
            .eq([mode])
            && fs_options.split(',').any(|s| s == owner)
            && !vfs_options
                .split(',')
                .chain(fs_options.split(','))
                .any(|s| matches!(s, "allow_other" | "allow_root")),
        "SSHFS did not mount with the requested {mode} mode and owner-only access"
    );
    let Some(path) = parts
        .next()
        .filter(|b| b.len() <= MAX_MOUNT_PATH)
        .and_then(|b| std::str::from_utf8(b).ok())
    else {
        return Ok(None);
    };
    let valid = path.strip_prefix('/').is_some_and(|relative| {
        relative
            .split('/')
            .all(|part| !matches!(part, "" | "." | ".."))
    }) && path.rsplit('/').take(2).eq([name, "windows"])
        && !path.chars().any(char::is_control);
    Ok(valid.then(|| MountedFolder {
        generation: token.to_owned(),
        path: path.to_owned(),
    }))
}

async fn run(
    link: ConnectionShare,
    remote: Remote,
    root: Root,
    state: &Mutex<MountState>,
    revoked: &Arc<AtomicBool>,
    mut stop: watch::Receiver<bool>,
) -> Result<()> {
    if *stop.borrow() {
        return Ok(());
    }
    let helper = tokio::select! {
        biased;
        _ = stop.changed() => return Ok(()),
        answer = bounded_command(&link, HELPER_VERSION, 1024) =>
            answer.context("Could not check fusermount3 on the SSH host")?,
    };
    ensure!(
        helper.status == 0,
        "Could not run fusermount3. Install FUSE 3.15.0 or newer on the SSH host"
    );
    check_helper_version(&helper.stdout)?;
    let mut shell = tokio::select! {
        biased;
        _ = stop.changed() => return Ok(()),
        channel = timeout(Duration::from_secs(12), link.open_shell()) => {
            channel.context("Timed out opening the mount channel")??
        }
    };
    if *stop.borrow() {
        return Ok(());
    }
    timeout(
        Duration::from_secs(6),
        shell.channel().exec(true, remote.command(START)),
    )
    .await
    .context("Timed out starting SSHFS")??;
    let (init, initialized) = oneshot::channel();
    let (enable, enabled) = oneshot::channel();
    let mut mounted = false;
    let mut closed = false;
    let result = {
        let service = serve(
            shell.channel(),
            Export::new(root),
            remote.writable,
            revoked,
            init,
            enabled,
            &mut closed,
        );
        tokio::pin!(service);
        let ready = timeout(Duration::from_secs(24), async {
            initialized.await.context("SSHFS did not negotiate SFTP")?;
            verify(&link, &remote, false).await
        });
        tokio::pin!(ready);
        let mut enable = Some(enable);
        loop {
            tokio::select! {
                biased;
                _ = stop.changed() => break Ok(()),
                done = &mut service => {
                    if done.is_ok() && enable.is_some() { break Err(anyhow::anyhow!("SSHFS exited before mounting")); }
                    break done;
                }
                confirmed = &mut ready, if enable.is_some() => {
                    let folder = match confirmed.context("Timed out verifying the Linux mount").and_then(|r| r) {
                        Ok(folder) => folder,
                        Err(e) => break Err(e),
                    };
                    let mut state = state.lock().unwrap();
                    if state.status != FolderMountStatus::Starting {break Ok(());}
                    state.folder = folder;
                    state.status = FolderMountStatus::Mounted;
                    mounted = true;
                    let _ = enable.take().unwrap().send(());
                }
            }
        }
    };
    revoked.store(true, Ordering::Release);
    let shutdown = async {
        if closed {
            (true, String::new())
        } else {
            finish(shell, mounted).await
        }
    };
    let absent = async {
        timeout(Duration::from_secs(12), verify(&link, &remote, true))
            .await
            .context("Timed out verifying the SSHFS generation is absent from Linux mountinfo")?
            .map(|_| ())
    };
    let cleanup = confirm_shutdown(mounted, shutdown, absent).await;
    match (result, cleanup) {
        (Err(start), Err(stop)) => Err(anyhow::anyhow!(
            "{start:#}. Mount cleanup unconfirmed: {stop:#}"
        )),
        (result, cleanup) => result.and(cleanup),
    }
}

async fn confirm_shutdown(
    mounted: bool,
    shutdown: impl Future<Output = (bool, String)>,
    absent: impl Future<Output = Result<()>>,
) -> Result<()> {
    // Before a mount has been seen, an early empty mount table cannot prove
    // that the remote startup script has stopped. Once verified, mountinfo
    // can confirm removal even if inherited stderr delays SSH CLOSE.
    let ((exited, stderr), absent) = if mounted {
        tokio::join!(shutdown, absent)
    } else {
        (shutdown.await, absent.await)
    };
    let result = absent.and_then(|()| {
        ensure!(
            mounted || exited,
            "Could not confirm the SSHFS startup process exited"
        );
        Ok(())
    });
    if stderr.is_empty() {
        result
    } else {
        result.with_context(|| format!("SSHFS shutdown: {stderr}"))
    }
}

async fn finish(mut shell: ShellChannel, mounted: bool) -> (bool, String) {
    let ch = shell.channel();
    // A verified read-only mount has a separate fusermount3 auto-unmount
    // helper. Killing this channel's SSHFS process lets that helper match the
    // generation-specific subtype without SSHFS performing its normal unmount
    // by pathname. Let a partially started helper finish initialization.
    let mut stderr = Vec::new();
    let mut exited = false;
    let _ = timeout(Duration::from_secs(2), async {
        let _ = ch.signal(if mounted { Sig::KILL } else { Sig::TERM }).await;
        let _ = ch.eof().await;
        loop {
            match ch.wait().await {
                Some(ChannelMsg::Close) | None => {
                    exited = true;
                    break;
                }
                Some(ChannelMsg::ExitStatus { .. } | ChannelMsg::ExitSignal { .. }) => {
                    exited = true
                }
                Some(ChannelMsg::ExtendedData { data, .. }) => {
                    let take = data.len().min(2048 - stderr.len());
                    stderr.extend_from_slice(&data[..take]);
                }
                _ => {}
            }
        }
    })
    .await;
    let _ = timeout(Duration::from_secs(1), shell.close()).await;
    (exited, diagnostic(String::from_utf8_lossy(&stderr).trim()))
}

enum Request {
    Init,
    Reply(Packet),
    Disk(Packet),
}

fn is_root_query(packet: &Packet) -> bool {
    let path = match packet {
        Packet::RealPath(p) => &p.path,
        Packet::Stat(p) => &p.path,
        Packet::Lstat(p) => &p.path,
        _ => return false,
    };
    matches!(path.as_str(), "/" | ".")
}

fn decode(mut body: Bytes, initialized: bool, writable: bool) -> Result<Request> {
    ensure!(body.len() >= 5, "Truncated SFTP request");
    let kind = body[0];
    let id = u32::from_be_bytes(body[1..5].try_into()?);
    if kind == 1 {
        ensure!(
            !initialized && id >= 3 && body.len() == 5,
            "Invalid SFTP initialization"
        );
        return Ok(Request::Init);
    }
    ensure!(initialized, "Missing SFTP initialization");
    // For a read-only share, reject mutations before allocating their payloads.
    match kind {
        6 | 9 | 10 | 13 | 14 | 15 | 18 if !writable => Ok(Request::Reply(Packet::error(
            id,
            StatusCode::PermissionDenied,
        ))),
        3..=18 => {
            if !valid_request_encoding(&body) {
                return Ok(Request::Reply(Packet::error(id, StatusCode::BadMessage)));
            }
            let packet = Packet::try_from(&mut body)?;
            ensure!(body.is_empty(), "Trailing SFTP input");
            Ok(Request::Disk(packet))
        }
        20 => Ok(Request::Reply(Packet::error(
            id,
            StatusCode::PermissionDenied,
        ))),
        19 | 200 => Ok(Request::Reply(Packet::error(id, StatusCode::OpUnsupported))),
        _ => bail!("Unexpected SFTP packet type"),
    }
}

async fn serve(
    channel: &mut Channel<client::Msg>,
    mut export: Export,
    writable: bool,
    revoked: &Arc<AtomicBool>,
    init: oneshot::Sender<()>,
    enabled: oneshot::Receiver<()>,
    closed: &mut bool,
) -> Result<()> {
    let mut frames = BytesMut::new();
    let mut init = Some(init);
    let mut enabled = Some(enabled);
    let mut accepted = false;
    let mut code = None;
    let mut stderr = Vec::new();
    while let Some(msg) = channel.wait().await {
        match msg {
            ChannelMsg::Success => accepted = true,
            ChannelMsg::Failure => bail!("The SSH server refused the SSHFS exec channel"),
            ChannelMsg::ExtendedData { data, .. } => {
                let take = data.len().min(2048 - stderr.len());
                stderr.extend_from_slice(&data[..take]);
            }
            ChannelMsg::ExitStatus { exit_status } => code = Some(exit_status),
            ChannelMsg::Close => break,
            ChannelMsg::Data { data } => {
                ensure!(
                    accepted && data.len() + frames.len() <= 2 * MAX_PACKET,
                    "Invalid SSHFS input window"
                );
                frames.extend_from_slice(&data);
                while frames.len() >= 4 {
                    let length = u32::from_be_bytes(frames[..4].try_into()?) as usize;
                    ensure!(
                        (1..=MAX_PACKET).contains(&length),
                        "Invalid SSHFS packet length"
                    );
                    if frames.len() < 4 + length {
                        break;
                    }
                    frames.advance(4);
                    let reply =
                        match decode(frames.split_to(length).freeze(), init.is_none(), writable)? {
                            Request::Init => {
                                let _ = init.take().unwrap().send(());
                                Packet::from(Version::new())
                            }
                            Request::Reply(p) => p,
                            Request::Disk(p) => {
                                // SSHFS can stat its synthetic root during startup. Only
                                // the verified mount may enumerate names or read files.
                                if !is_root_query(&p)
                                    && let Some(gate) = enabled.take()
                                {
                                    gate.await.context("Folder mount was not verified")?;
                                }
                                let gate = revoked.clone();
                                let (next, reply) = tokio::task::spawn_blocking(move || {
                                    ensure!(!gate.load(Ordering::Acquire), "Folder share revoked");
                                    let packet = export.reply(p);
                                    anyhow::Ok((export, packet))
                                })
                                .await??;
                                export = next;
                                reply
                            }
                        };
                    ensure!(!revoked.load(Ordering::Acquire), "Folder share revoked");
                    channel.data_bytes(Bytes::try_from(reply)?).await?;
                }
            }
            _ => {}
        }
    }
    *closed = true;
    ensure!(
        accepted && init.is_none() && code == Some(0) && frames.is_empty(),
        "SSHFS exited ({code:?}): {}",
        diagnostic(&String::from_utf8_lossy(&stderr))
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use russh_sftp::protocol::{RealPath, Status};

    #[test]
    fn helper_must_support_owner_only_auto_unmount() {
        for output in [
            "fusermount3 version: 3.15.0\n",
            "fusermount3 version: 3.17.2",
        ] {
            assert!(check_helper_version(output.as_bytes()).is_ok(), "{output}");
        }
        for output in [
            "fusermount3 version: 3.14.9",
            "fusermount3 version: 3.15.0-rc.1",
            "fusermount3 version: unknown",
            "sshfs version: 3.17.2",
            "",
        ] {
            let error = check_helper_version(output.as_bytes()).unwrap_err();
            assert!(error.to_string().contains("3.15.0 or newer"), "{output}");
        }
    }

    #[tokio::test]
    async fn verified_mount_can_disappear_before_ssh_close_but_startup_must_exit() -> Result<()> {
        let (probed, seen) = oneshot::channel();
        let drain = async {
            seen.await.unwrap();
            (false, String::new())
        };
        let kernel_absence = async {
            probed.send(()).unwrap();
            Ok(())
        };
        timeout(
            Duration::from_secs(2),
            confirm_shutdown(true, drain, kernel_absence),
        )
        .await??;

        let (done, confirmed) = oneshot::channel();
        let drain = async {
            done.send(()).unwrap();
            (false, String::new())
        };
        let kernel_absence = async {
            confirmed.await.unwrap();
            Ok(())
        };
        let error = confirm_shutdown(false, drain, kernel_absence)
            .await
            .unwrap_err();
        assert!(error.to_string().contains("startup process exited"));
        Ok(())
    }

    #[test]
    fn mount_names_are_portable_components_transported_as_data() {
        for s in [
            "",
            ".",
            "..",
            ".w11term-locks",
            "-opt",
            "a/b",
            "a\\b",
            "a:b",
            "a b",
            "$HOME",
            "x'y",
            "x;y",
            "雪",
        ] {
            assert!(!valid_mount_name(s), "{s:?}");
        }
        assert!(valid_mount_name(&"a".repeat(64)));
        assert!(!valid_mount_name(&"a".repeat(65)));
        let name = "HUD_assets-3.4";
        assert!(valid_mount_name(name));
        let remote = Remote::new(name, false);
        let command = remote.command(START);
        assert!(!command.contains(name));
        assert!(command.contains(&format!(" {} ", STANDARD.encode(name))));
        assert!(command.ends_with(" ro"));
        let writer = Remote::new(name, true);
        assert_ne!(remote.token, writer.token);
        assert!(writer.command(START).ends_with(" rw"));
    }

    #[test]
    fn readiness_requires_the_exact_mount_generation_owner_and_access() {
        let valid =
            "1001 fuse.sshfs.w11term-test w11term-test ro,nosuid rw,user_id=1001,group_id=1001";
        assert_eq!(
            verify_record(valid.as_bytes(), "w11term-test", "hud", false).unwrap(),
            None
        );
        for mismatch in [
            valid.replace("user_id=1001", "user_id=0"),
            valid.replace("ro,nosuid", "rw,nosuid"),
            valid.replace("ro,nosuid", "ro,rw,nosuid"),
            valid.replace("nosuid", "allow_other"),
            valid.replace("group_id=1001", "allow_root"),
            format!("{valid}\n{valid}"),
        ] {
            assert!(
                verify_record(
                    format!("{mismatch}\0/home/test/windows/hud").as_bytes(),
                    "w11term-test",
                    "hud",
                    false
                )
                .is_err()
            );
        }
        assert!(verify_record(valid.as_bytes(), "w11term-other", "hud", false).is_err());
        assert!(verify_record(valid.as_bytes(), "w11term-test", "hud", true).is_err());
        let writable = valid.replace("ro,nosuid", "rw,nosuid");
        assert!(verify_record(writable.as_bytes(), "w11term-test", "hud", true).is_ok());
    }

    #[test]
    fn mount_path_is_optional_lossless_and_bound_to_the_verified_record() {
        let record = b"1001 fuse.sshfs.w11term-test w11term-test ro rw,user_id=1001\n\0";
        let inspect = |path: &[u8]| {
            verify_record(
                &[record.as_slice(), path].concat(),
                "w11term-test",
                "hud",
                false,
            )
            .unwrap()
        };
        let valid = "/srv/a 雪/'$()\\name/windows/hud";
        assert_eq!(
            inspect(valid.as_bytes()),
            Some(MountedFolder {
                generation: "w11term-test".into(),
                path: valid.into()
            })
        );
        for invalid in [
            b"".as_slice(),
            b"relative/windows/hud",
            b"/bad/../windows/hud",
            b"/./windows/hud",
            b"/duplicate//windows/hud",
            b"/a/\0b/windows/hud",
            b"/line\nbreak/windows/hud",
            b"/bad\xff/windows/hud",
            "/control\u{0085}/windows/hud".as_bytes(),
            b"/unrelated",
            b"/home/test/other/hud",
            b"/home/test/windows/other",
            b"/home/test/windows/hud/",
        ] {
            assert_eq!(inspect(invalid), None, "{invalid:?}");
        }
        let suffix = "/windows/hud";
        let longest = format!("/{}{suffix}", "a".repeat(MAX_MOUNT_PATH - suffix.len() - 1));
        assert_eq!(inspect(longest.as_bytes()).unwrap().path, longest);
        assert_eq!(inspect(format!("/x{}", &longest[1..]).as_bytes()), None);
    }

    #[test]
    fn shell_path_copies_one_literal_argument() -> Result<()> {
        for (path, expected) in [
            ("/home/pilot/windows/HUD_2.0", "/home/pilot/windows/HUD_2.0"),
            (
                "/home/O'Brien workspace/windows/hud",
                r"'/home/O'\''Brien workspace/windows/hud'",
            ),
            (
                r"/home/資料\archive/windows/hud",
                r"'/home/資料\archive/windows/hud'",
            ),
        ] {
            let mounted = MountedFolder {
                generation: "fixture".into(),
                path: path.into(),
            };
            let shell_path = mounted.posix_shell_path()?;
            assert_eq!(shell_path, expected);
            assert_eq!(shlex::split(&shell_path), Some(vec![path.to_owned()]));
        }
        let relative = MountedFolder {
            generation: "fixture".into(),
            path: "home/pilot/windows/hud".into(),
        };
        assert!(relative.posix_shell_path().is_err());
        Ok(())
    }

    #[test]
    fn invisible_path_characters_are_refused_for_shell_copy_and_kept_for_sftp() -> Result<()> {
        for hidden in ['\u{202e}', '\u{2028}', '\u{2029}', '\u{200b}'] {
            let path = format!("/home/user{hidden}/windows/hud");
            let record = format!("1001 fuse.sshfs.fixture fixture ro rw,user_id=1001\n\0{path}");
            let mounted = verify_record(record.as_bytes(), "fixture", "hud", false)?.unwrap();
            assert!(mounted.posix_shell_path().is_err());
            assert_eq!(mounted.path, path);
        }
        Ok(())
    }

    #[test]
    fn unmount_or_drop_revokes_the_root_once_before_returning() -> Result<()> {
        let temp = tempfile::tempdir()?;
        std::fs::write(temp.path().join("file"), b"local")?;
        for initial in [FolderMountStatus::Starting, FolderMountStatus::Mounted] {
            let root = Root::open(temp.path())?;
            let (stop, watch) = watch::channel(false);
            let folder = (initial == FolderMountStatus::Mounted).then(|| MountedFolder {
                generation: "fixture".into(),
                path: "/home/test/windows/hud".into(),
            });
            let mount = FolderMount {
                state: Arc::new(Mutex::new(MountState {
                    status: initial.clone(),
                    folder: folder.clone(),
                })),
                revoked: root.revoked.clone(),
                stop,
            };
            assert_eq!(mount.mounted_folder(), folder);
            if initial == FolderMountStatus::Mounted {
                mount.unmount();
                assert_eq!(mount.mounted_folder(), None);
                mount.unmount();
                assert_eq!(mount.status(), FolderMountStatus::Unmounting);
            }
            drop(mount);
            assert!(*watch.borrow());
            assert_eq!(
                root.file("file").unwrap_err().kind(),
                std::io::ErrorKind::Interrupted
            );
            assert!(root.metadata("/").is_err() && root.list("/").is_err());
        }
        Ok(())
    }

    #[test]
    fn wire_gates_disk_access_and_rejects_malformed_frames() -> Result<()> {
        let init = Bytes::from_static(&[1, 0, 0, 0, 3]);
        assert!(matches!(decode(init.clone(), false, false)?, Request::Init));
        assert!(decode(init, true, false).is_err());
        let mut wire = Bytes::try_from(Packet::from(RealPath {
            id: 1,
            path: "/a".into(),
        }))?;
        wire.advance(4);
        assert!(decode(wire.clone(), false, false).is_err());
        assert!(matches!(
            decode(wire, true, false)?,
            Request::Disk(Packet::RealPath(_))
        ));
        assert!(is_root_query(
            &RealPath {
                id: 1,
                path: "/".into()
            }
            .into()
        ));
        assert!(!is_root_query(
            &RealPath {
                id: 1,
                path: "/a".into()
            }
            .into()
        ));
        assert!(!is_root_query(
            &russh_sftp::protocol::OpenDir {
                id: 1,
                path: "/".into()
            }
            .into()
        ));
        let denied = Bytes::from_static(&[6, 0, 0, 0, 9, 255, 255, 255, 255]);
        assert!(matches!(
            decode(denied.clone(), true, false)?,
            Request::Reply(Packet::Status(Status {
                id: 9,
                status_code: StatusCode::PermissionDenied,
                ..
            }))
        ));
        assert!(decode(Bytes::from_static(&[104, 0, 0, 0, 1]), true, false).is_err());
        for malformed in [
            denied,
            Bytes::from_static(&[16, 0, 0, 0, 1, 0, 0, 0, 1, 255]),
        ] {
            assert!(matches!(
                decode(malformed, true, true)?,
                Request::Reply(Packet::Status(Status {
                    status_code: StatusCode::BadMessage,
                    ..
                }))
            ));
        }
        let remove = Bytes::from_static(&[13, 0, 0, 0, 1, 0, 0, 0, 2, b'/', b'x']);
        assert!(matches!(
            decode(remove.clone(), true, true)?,
            Request::Disk(Packet::Remove(_))
        ));
        assert!(matches!(
            decode(remove, true, false)?,
            Request::Reply(Packet::Status(Status {
                status_code: StatusCode::PermissionDenied,
                ..
            }))
        ));
        Ok(())
    }
}
