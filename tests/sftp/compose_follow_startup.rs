use super::*;
use tokio::time::{Instant, sleep, timeout};
use w11term::ssh::health::{
    ComposeLogSource, ContainerId, LogFollow, LogFollowState, LogFollowUpdate,
};

const FIXTURE: &str = "compose-startup-fixture";
const NEWER_CHANNEL: &str = "compose-startup-newer-channel";
const OLDER_CHANNEL: &str = "compose-startup-older-channel";
const RELEASE_OLDER: &str = "compose-startup-release-older";
const RELEASE_LIVE: &str = "compose-startup-release-live";
const CHANNEL_TRACE: &str = "session-channel-trace";
const NEWER_ID: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const OLDER_ID: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const ROWS_PER_SOURCE: usize = 66;
const LABELED_ROW_BYTES: usize = 2050;
const DROPPED: usize = 2 * ROWS_PER_SOURCE - 256 * 1024 / LABELED_ROW_BYTES;
const LIVE_WIRE: &str = "2026-07-01T00:00:01Z current live output\n";
const LIVE_LABEL: &str = "2026-07-01T00:00:01Z [older] current live output";

fn command(id: &str) -> String {
    format!(
        "actual=$(LC_ALL=C docker container inspect --format '{{{{.Id}}}}' -- {id}) || exit $?\n\
         if [ \"$actual\" != '{id}' ]; then\n\
         printf '%s\\n' 'Docker no longer reports the selected container ID' >&2\n\
         exit 1\n\
         fi\n\
         exec env LC_ALL=C docker container logs --timestamps --tail=100 --follow -- {id}"
    )
}

fn row(newer: bool, index: usize, labeled: bool) -> String {
    let (name, second) = if newer { ("newer", 20) } else { ("older", 10) };
    let timestamp = if newer && index == 12 {
        String::new()
    } else {
        format!("2026-07-01T00:00:{second}.{index:09}Z ")
    };
    let label = format!("[{name}] ");
    let message = format!("{name} row {index:02} ");
    let padding = "x".repeat(LABELED_ROW_BYTES - timestamp.len() - label.len() - message.len() - 1);
    if labeled {
        format!("{timestamp}{label}{message}{padding}")
    } else {
        format!("{timestamp}{message}{padding}\n")
    }
}

async fn wait_gate(path: &Path) -> bool {
    timeout(Duration::from_secs(8), async {
        while !path.is_file() {
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .is_ok()
}

pub(super) fn respond(
    root: &Path,
    request: &[u8],
    channel: ChannelId,
    session: &mut server::Session,
) -> anyhow::Result<bool> {
    if !request.starts_with(b"actual=$(LC_ALL=C docker container inspect ")
        || !root.join(FIXTURE).is_file()
    {
        return Ok(false);
    }
    let newer = if request == command(NEWER_ID).as_bytes() {
        true
    } else if request == command(OLDER_ID).as_bytes() {
        false
    } else {
        session.channel_failure(channel)?;
        return Ok(true);
    };
    let channel_marker = if newer { NEWER_CHANNEL } else { OLDER_CHANNEL };
    fs::write(root.join(channel_marker), channel.to_string())?;
    let handle = session.handle();
    let root = root.to_owned();
    tokio::spawn(async move {
        if !newer && !wait_gate(&root.join(RELEASE_OLDER)).await {
            return;
        }
        let backlog: String = (0..ROWS_PER_SOURCE)
            .map(|index| row(newer, index, false))
            .collect();
        if handle.channel_success(channel).await.is_err() {
            return;
        }
        for packet in backlog.as_bytes().chunks(8191) {
            if handle.data(channel, packet.to_vec()).await.is_err() {
                return;
            }
        }
        if newer {
            // The client retires this channel after consuming its complete backlog.
            let _ = handle.exit_status_request(channel, 0).await;
            let _ = handle.eof(channel).await;
        } else if wait_gate(&root.join(RELEASE_LIVE)).await {
            let _ = handle.data(channel, LIVE_WIRE.as_bytes().to_vec()).await;
        }
    });
    Ok(true)
}

async fn wait_snapshot(
    follow: &mut LogFollow,
    mut ready: impl FnMut(&LogFollowUpdate) -> bool,
) -> LogFollowUpdate {
    timeout(Duration::from_secs(5), async {
        loop {
            if let Some(update) = follow.poll() {
                assert!(
                    matches!(
                        update.state,
                        LogFollowState::Starting | LogFollowState::Following
                    ),
                    "unexpected follow state: {:?}",
                    update.state
                );
                if update.snapshot.is_some() && ready(&update) {
                    return update;
                }
            }
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("Compose follow did not publish the expected snapshot")
}

#[tokio::test]
async fn compose_follow_retains_newer_startup_rows_and_appends_live_output_after_handoff() {
    let (pane, source, remote, opens, server) = fixture(false).await;
    let sibling = Session::start_configured_with_connection(
        source,
        Default::default(),
        false,
        pane.ssh_connection(),
    );
    let mut ready = sibling.ssh_connection_changes();
    let sibling_generation = timeout(Duration::from_secs(5), async {
        loop {
            if let Some(generation) = sibling.health_connection_generation() {
                break generation;
            }
            ready.changed().await.expect("sibling shell closed");
        }
    })
    .await
    .expect("sibling shell never became ready");
    assert_eq!(opens.load(Ordering::Relaxed), 2);
    let root = remote.path();
    fs::write(root.join(FIXTURE), []).unwrap();
    let trace = root.join(CHANNEL_TRACE);
    fs::write(&trace, []).unwrap();
    let sources = [
        ComposeLogSource::new(ContainerId::parse(NEWER_ID.into()).unwrap(), "newer"),
        ComposeLogSource::new(ContainerId::parse(OLDER_ID.into()).unwrap(), "older"),
    ];
    let generation = pane.health_connection_generation().unwrap();
    let mut follow = pane
        .health_target(generation)
        .unwrap()
        .follow_compose_logs(&sources)
        .unwrap();

    let newer = root.join(NEWER_CHANNEL);
    assert!(wait_gate(&newer).await, "newer exec did not start");
    assert!(
        wait_gate(&root.join(OLDER_CHANNEL)).await,
        "older exec did not reach its release gate"
    );
    let newer = fs::read_to_string(newer).unwrap();
    cancellation::wait_for_packet(&trace, &format!("close {newer}")).await;
    // Give the aggregate several polling ticks to consume the newer source while
    // the fixture still withholds the older source's exec acknowledgement.
    let hold_until = Instant::now() + Duration::from_millis(350);
    while Instant::now() < hold_until {
        if let Some(update) = follow.poll() {
            assert_eq!(update.state, LogFollowState::Starting);
            assert!(
                update.snapshot.is_none(),
                "published an incomplete startup snapshot"
            );
        }
        sleep(Duration::from_millis(10)).await;
    }
    fs::write(root.join(RELEASE_OLDER), []).unwrap();

    let first = wait_snapshot(&mut follow, |_| true).await;
    assert_eq!(first.state, LogFollowState::Following);
    assert_eq!(
        first.sources.as_deref(),
        Some([LogFollowState::Ended, LogFollowState::Following].as_slice())
    );
    let startup = first.snapshot.unwrap();
    assert_eq!(startup.first, DROPPED);
    assert!(!startup.shortened);
    let expected: Vec<_> = (DROPPED..ROWS_PER_SOURCE)
        .map(|index| row(false, index, true))
        .chain((0..ROWS_PER_SOURCE).map(|index| row(true, index, true)))
        .collect();
    assert_eq!(startup.lines.len(), expected.len());
    for (index, (actual, expected)) in startup.lines.iter().zip(&expected).enumerate() {
        assert_eq!(actual.as_ref(), expected.as_str(), "startup line {index}");
    }

    // Hand off the live aggregate with one source already ended. Withhold new
    // output until the original shell has actually retired its channel leases.
    let older = fs::read_to_string(root.join(OLDER_CHANNEL)).unwrap();
    let mut retired = pane.ssh_connection_changes();
    assert!(follow.move_to_sibling(sibling.health_target(sibling_generation).unwrap()));
    drop(pane);
    timeout(Duration::from_secs(5), retired.changed())
        .await
        .expect("original shell did not retire")
        .expect("original shell closed without retiring its lease");
    fs::write(root.join(RELEASE_LIVE), []).unwrap();
    let appended = wait_snapshot(&mut follow, |update| {
        update
            .snapshot
            .as_ref()
            .and_then(|snapshot| snapshot.lines.last())
            .is_some_and(|line| line.as_ref() == LIVE_LABEL)
    })
    .await;
    assert_eq!(appended.state, LogFollowState::Following);
    assert_eq!(appended.sources, first.sources);
    let appended = appended.snapshot.unwrap();
    assert_eq!(appended.first, startup.first);
    assert_eq!(appended.lines.len(), startup.lines.len() + 1);
    assert_eq!(
        &appended.lines[..startup.lines.len()],
        startup.lines.as_ref()
    );
    assert_eq!(opens.load(Ordering::Relaxed), 4, "handoff reopened a tail");
    drop(follow);
    cancellation::wait_for_packet(&trace, &format!("close {older}")).await;
    server.abort();
}
