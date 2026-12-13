use super::*;
use tokio::sync::oneshot;
use w11term::ssh::health::{ComposeLogSource, ContainerId, LogRange};

const FIXTURE: &str = "docker-bounded-logs";
const OVER_WIRE_LIMIT: &str = "docker-bounded-logs-over-wire-limit";
const SINGLE: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const WIDE: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const NARROW: &str = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";
const DENIED: &str = "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd";
const RANGE: &str = "--since=2026-01-01T00:05:00Z --until=2026-01-01T00:09:59.999999999Z";
const PADDED_ROW_BYTES: usize = 2048;
const SINGLE_OLD_ROWS: usize = 180;
const WIDE_OLD_ROWS: usize = 140;
const NARROW_ROWS: usize = 110;
const SINGLE_LATEST: &str =
    "latest stderr\nlatest stdout from several packets\nstdout ending\nstderr ending";
const WIDE_LATEST: &str = concat!(
    "2026-01-01T00:06:00Z wide anchor\n",
    "wide continuation\n",
    "2026-01-01T00:06:02Z wide stderr\n",
    "2026-01-01T00:06:03Z wide final line",
);

#[derive(Clone, Copy)]
enum Reply {
    Recent,
    Wide,
    Narrow,
    Denied,
    OverWireLimit,
}

fn recent_command() -> String {
    format!("LC_ALL=C docker container logs --timestamps --tail=200 -- {SINGLE}")
}

fn compose_command(id: &str) -> String {
    format!(
        "actual=$(LC_ALL=C docker container inspect --format '{{{{.Id}}}}' -- {id}) || exit $?\n\
         if [ \"$actual\" != '{id}' ]; then\n\
         printf '%s\\n' 'Docker no longer reports the selected container ID' >&2\n\
         exit 1\n\
         fi\n\
         exec env LC_ALL=C docker container logs --timestamps {RANGE} -- {id}"
    )
}

fn padded_row(index: usize) -> String {
    let heading = format!("2026-01-01T00:05:01Z padded row {index:03} ");
    let padding = "x".repeat(PADDED_ROW_BYTES - heading.len() - 1);
    format!("{heading}{padding}\n")
}

pub(super) fn respond(
    root: &Path,
    command: &[u8],
    channel: ChannelId,
    session: &mut server::Session,
) -> anyhow::Result<bool> {
    if !root.join(FIXTURE).is_file()
        || !(command.starts_with(b"LC_ALL=C docker container logs --timestamps ")
            || command.starts_with(b"actual=$(LC_ALL=C docker container inspect "))
    {
        return Ok(false);
    }
    let reply = if command == recent_command().as_bytes() {
        if root.join(OVER_WIRE_LIMIT).is_file() {
            Reply::OverWireLimit
        } else {
            Reply::Recent
        }
    } else if command == compose_command(WIDE).as_bytes() {
        Reply::Wide
    } else if command == compose_command(NARROW).as_bytes() {
        Reply::Narrow
    } else if command == compose_command(DENIED).as_bytes() {
        Reply::Denied
    } else {
        session.channel_failure(channel)?;
        return Ok(true);
    };
    session.channel_success(channel)?;
    let handle = session.handle();
    tokio::spawn(async move {
        let Ok(status) = write_reply(&handle, channel, reply).await else {
            return;
        };
        let _ = handle.exit_status_request(channel, status).await;
        let _ = handle.eof(channel).await;
        let _ = handle.close(channel).await;
    });
    Ok(true)
}

async fn write_reply(handle: &server::Handle, channel: ChannelId, reply: Reply) -> Result<u32, ()> {
    let data = |chunk: &[u8]| handle.data(channel, chunk.to_vec());
    let stderr = |chunk: &[u8]| handle.extended_data(channel, 1, chunk.to_vec());
    match reply {
        Reply::Recent | Reply::Wide => {
            let old_rows = if matches!(reply, Reply::Recent) {
                SINGLE_OLD_ROWS
            } else {
                WIDE_OLD_ROWS
            };
            let backlog: String = (0..old_rows).map(padded_row).collect();
            for chunk in backlog.as_bytes().chunks(8191) {
                data(chunk).await.map_err(|_| ())?;
            }
            if matches!(reply, Reply::Recent) {
                data(b"latest stdout from ").await.map_err(|_| ())?;
                stderr(b"latest stderr\n").await.map_err(|_| ())?;
                data(b"several packets\nstdout ending")
                    .await
                    .map_err(|_| ())?;
                stderr(b"stderr ending").await.map_err(|_| ())?;
            } else {
                data(b"2026-01-01T00:06:00Z wide anchor\nwide con")
                    .await
                    .map_err(|_| ())?;
                data(b"tinuation\n2026-01-01T00:06:03Z wide final line")
                    .await
                    .map_err(|_| ())?;
                stderr(b"2026-01-01T00:06:02Z wide stderr\n")
                    .await
                    .map_err(|_| ())?;
            }
        }
        Reply::Narrow => {
            let rows: String = (0..NARROW_ROWS)
                .map(|index| format!("2026-01-01T00:05:03Z narrow row {index:03}\n"))
                .collect();
            data(rows.as_bytes()).await.map_err(|_| ())?;
            data(b"2026-01-01T00:06:01Z narrow bridge\n")
                .await
                .map_err(|_| ())?;
        }
        Reply::Denied => {
            data(b"2026-01-01T00:06:01Z rejected stdout\n")
                .await
                .map_err(|_| ())?;
            stderr(b"fixture Compose access denied\n")
                .await
                .map_err(|_| ())?;
            return Ok(7);
        }
        Reply::OverWireLimit => {
            const CHUNK: usize = 64 * 1024;
            let mut row = vec![b'x'; CHUNK];
            row[CHUNK - 1] = b'\n';
            for _ in 0..=16 * 1024 * 1024 / CHUNK {
                data(&row).await.map_err(|_| ())?;
            }
        }
    }
    Ok(0)
}

#[tokio::test]
async fn recent_docker_log_retains_the_mixed_stream_suffix_with_exact_omissions() {
    let (pane, _, remote, _, server) = fixture(false).await;
    fs::write(remote.path().join(FIXTURE), []).unwrap();
    let target = pane
        .health_target(pane.health_connection_generation().unwrap())
        .unwrap();
    let recent = tokio::task::spawn_blocking(move || {
        let (_keep_reading, cancel) = oneshot::channel();
        target
            .container_log_snapshot_blocking(ContainerId::parse(SINGLE.into()).unwrap(), cancel)
            .unwrap()
    })
    .await
    .unwrap();

    let retained_old = (256 * 1024 - SINGLE_LATEST.len()) / PADDED_ROW_BYTES;
    let dropped = SINGLE_OLD_ROWS - retained_old;
    assert_eq!(recent.dropped, dropped);
    assert!(!recent.shortened);
    let mut lines = recent.text.split_inclusive('\n');
    for index in dropped..SINGLE_OLD_ROWS {
        assert!(
            lines.next() == Some(padded_row(index).as_str()),
            "incorrect earlier retained line {index}"
        );
    }
    assert_eq!(lines.collect::<String>(), SINGLE_LATEST);
    server.abort();
}

#[tokio::test]
async fn compose_range_retains_bounded_siblings_and_keeps_the_failed_source_separate() {
    let (pane, _, remote, _, server) = fixture(false).await;
    fs::write(remote.path().join(FIXTURE), []).unwrap();
    let target = pane
        .health_target(pane.health_connection_generation().unwrap())
        .unwrap();
    let logs = tokio::task::spawn_blocking(move || {
        let sources = [(WIDE, "wide"), (DENIED, "denied"), (NARROW, "narrow")]
            .map(|(id, name)| ComposeLogSource::new(ContainerId::parse(id.into()).unwrap(), name));
        let range = LogRange::new(
            "2026-01-01T00:05:00Z".parse().unwrap(),
            "2026-01-01T00:10:00Z".parse().unwrap(),
        )
        .unwrap();
        let (_keep_reading, cancel) = oneshot::channel();
        target
            .compose_logs_blocking(&sources, Some(range), cancel)
            .unwrap()
    })
    .await
    .unwrap();

    assert!(logs.shortened);
    assert_eq!(logs.failures.len(), 1);
    assert_eq!(logs.failures[0].id.full(), DENIED);
    assert!(
        logs.failures[0]
            .diagnostic
            .contains("fixture Compose access denied"),
        "{}",
        logs.failures[0].diagnostic
    );
    assert!(!logs.text.contains("rejected stdout"));
    let mut lines = logs.text.lines();
    let wide_retained = (128 * 1024 - WIDE_LATEST.len()) / PADDED_ROW_BYTES;
    for index in WIDE_OLD_ROWS - wide_retained..WIDE_OLD_ROWS {
        let heading = format!("2026-01-01T00:05:01Z [wide] padded row {index:03} ");
        assert!(
            lines.next().is_some_and(|line| line.starts_with(&heading)),
            "incorrect wide row {index}"
        );
    }
    for index in NARROW_ROWS - 99..NARROW_ROWS {
        let expected = format!("2026-01-01T00:05:03Z [narrow] narrow row {index:03}");
        assert_eq!(lines.next(), Some(expected.as_str()));
    }
    assert_eq!(
        lines.collect::<Vec<_>>(),
        [
            "2026-01-01T00:06:00Z [wide] wide anchor",
            "[wide] wide continuation",
            "2026-01-01T00:06:01Z [narrow] narrow bridge",
            "2026-01-01T00:06:02Z [wide] wide stderr",
            "2026-01-01T00:06:03Z [wide] wide final line",
        ]
    );
    server.abort();
}

#[tokio::test]
async fn recent_docker_log_rejects_output_beyond_the_hard_wire_limit() {
    let (pane, _, remote, _, server) = fixture(false).await;
    fs::write(remote.path().join(FIXTURE), []).unwrap();
    fs::write(remote.path().join(OVER_WIRE_LIMIT), []).unwrap();
    let target = pane
        .health_target(pane.health_connection_generation().unwrap())
        .unwrap();
    let error = tokio::task::spawn_blocking(move || {
        let (_keep_reading, cancel) = oneshot::channel();
        target
            .container_log_snapshot_blocking(ContainerId::parse(SINGLE.into()).unwrap(), cancel)
            .expect_err("over-limit Docker output must fail")
    })
    .await
    .unwrap();
    assert!(
        format!("{error:#}").contains("output exceeds its byte limit"),
        "{error:#}"
    );
    server.abort();
}
