use super::*;
use std::num::NonZeroU64;
use tokio::sync::oneshot;
use w11term::ssh::health::{
    Journal, JournalBootId, JournalFilter, JournalSeverity,
    log_snapshot::capture::{Options, Source},
};

const BOOT_ID: &str = "9bad41f7-3825-4cc5-b7e9-28eba53a1615";
const COMMAND: &str = concat!(
    "LC_ALL=C SYSTEMD_COLORS=0 SYSTEMD_URLIFY=0 journalctl --no-pager --quiet ",
    "--output=short-iso --lines=200 --system --priority=warning ",
    "--boot=9bad41f738254cc5b7e928eba53a1615",
);
const MODE_FILE: &str = "recent-journal-mode";
const OLD_ROWS: usize = 180;
const OLD_ROW_LEN: usize = 2048;
const LATEST: &str = "2026-01-01T00:00:01+0000 latest café\n2026-01-01T00:00:02+0000 latest 最後\n";
const DROPPED: usize = OLD_ROWS - (256 * 1024 - LATEST.len()) / OLD_ROW_LEN;

fn old_row(index: usize) -> String {
    let heading = format!("2026-01-01T00:00:00+0000 old-{index:03} ");
    let padding = "x".repeat(OLD_ROW_LEN - heading.len() - 1);
    format!("{heading}{padding}\n")
}

pub(super) fn respond(
    root: &Path,
    command: &[u8],
    channel: ChannelId,
    session: &mut server::Session,
) -> anyhow::Result<bool> {
    if !command.starts_with(b"LC_ALL=C SYSTEMD_COLORS=0 SYSTEMD_URLIFY=0 journalctl ")
        || !root.join(MODE_FILE).is_file()
    {
        return Ok(false);
    }
    if command != COMMAND.as_bytes() {
        session.channel_failure(channel)?;
        return Ok(true);
    }
    let mode = fs::read_to_string(root.join(MODE_FILE))?;
    session.channel_success(channel)?;
    let handle = session.handle();
    tokio::spawn(async move {
        let oldest: String = (0..OLD_ROWS).map(old_row).collect();
        let after_first_byte = LATEST.find('é').unwrap() + 1;
        let inside_second_character = LATEST.find('最').unwrap() + 2;
        let latest = LATEST.as_bytes();
        let chunks = oldest.as_bytes().chunks(8191).chain([
            &latest[..after_first_byte],
            &latest[after_first_byte..inside_second_character],
            &latest[inside_second_character..],
        ]);
        for chunk in chunks {
            if handle.data(channel, chunk.to_vec()).await.is_err() {
                return;
            }
        }
        if mode == "incomplete"
            && handle
                .data(channel, b"unfinished terminal record".to_vec())
                .await
                .is_err()
        {
            return;
        }
        let status = if mode == "denied" {
            let _ = handle
                .extended_data(channel, 1, b"fixture journal access denied\n".to_vec())
                .await;
            1
        } else {
            0
        };
        let _ = handle.exit_status_request(channel, status).await;
        let _ = handle.eof(channel).await;
        let _ = handle.close(channel).await;
    });
    Ok(true)
}

fn filter() -> JournalFilter {
    JournalFilter {
        severity: JournalSeverity::Warning,
        boot: JournalBootId::from_kernel_id(BOOT_ID),
    }
}

fn assert_retained_suffix(output: &str) {
    let mut lines = output.split_inclusive('\n');
    for index in DROPPED..OLD_ROWS {
        let expected = old_row(index);
        assert!(
            lines.next() == Some(expected.as_str()),
            "unexpected journal line at retained old row {index}"
        );
    }
    assert_eq!(lines.collect::<String>(), LATEST);
}

#[tokio::test]
async fn recent_journal_retains_whole_lines_from_real_ssh_and_saves_the_omission_count() {
    let (pane, _, remote, _, server) = fixture(false).await;
    fs::write(remote.path().join(MODE_FILE), "complete").unwrap();
    let generation = pane.health_connection_generation().unwrap();
    let target = pane.health_target(generation).unwrap();
    let snapshot = tokio::task::spawn_blocking(move || {
        let (_keep_reading, cancel) = oneshot::channel();
        target
            .journal_snapshot_blocking(Journal::System(&filter()), cancel)
            .unwrap()
    })
    .await
    .unwrap();
    assert_eq!(snapshot.dropped, DROPPED);
    assert!(!snapshot.shortened);
    assert_retained_suffix(&snapshot.text);

    let output = tempfile::tempdir().unwrap();
    let path = output.path().join("recent.txt");
    let no_png: control::CapturePng = Arc::new(|_, _, _| unreachable!("journal uses no capture"));
    let receipt = registry(&pane)
        .execute(
            Request::SshHealthLog {
                pane: 1,
                connection_generation: NonZeroU64::new(generation),
                command_id: None,
                options: Options {
                    source: Source::Journal {
                        severity: JournalSeverity::Warning,
                        boot: filter().boot.map(|boot| boot.as_str().to_owned()),
                    },
                    range: None,
                    original_timestamps: true,
                },
                output_file: path.clone(),
            },
            no_png,
        )
        .await
        .unwrap();
    assert_eq!(receipt["snapshot_path"], json!(path));
    assert_eq!(receipt["dropped_lines"], json!(DROPPED));
    assert_eq!(receipt["some_lines_shortened"], json!(false));
    let saved = fs::read_to_string(path).unwrap();
    assert!(
        saved
            .lines()
            .any(|line| line.contains(&format!("{DROPPED} earlier journal lines omitted"))),
        "saved journal omitted the truncation metadata"
    );
    let (_, body) = saved.split_once("\n\n").unwrap();
    assert_retained_suffix(body);
    server.abort();
}

#[tokio::test]
async fn recent_journal_omits_an_unfinished_tail_and_preserves_remote_failure() {
    let (pane, _, remote, _, server) = fixture(false).await;
    let mode = remote.path().join(MODE_FILE);
    let generation = pane.health_connection_generation().unwrap();
    let unfinished = pane.health_target(generation).unwrap();
    let failing = pane.health_target(generation).unwrap();
    let (snapshot, error) = tokio::task::spawn_blocking(move || {
        fs::write(&mode, "incomplete").unwrap();
        let (_keep_reading, cancel) = oneshot::channel();
        let snapshot = unfinished
            .journal_snapshot_blocking(Journal::System(&filter()), cancel)
            .unwrap();
        fs::write(mode, "denied").unwrap();
        let (_keep_reading, cancel) = oneshot::channel();
        let error = failing
            .journal_snapshot_blocking(Journal::System(&filter()), cancel)
            .err()
            .expect("a failed journal command must not return partial stdout");
        (snapshot, error)
    })
    .await
    .unwrap();
    assert_eq!(snapshot.dropped, DROPPED);
    assert!(snapshot.shortened);
    assert_retained_suffix(&snapshot.text);
    let error = format!("{error:#}");
    assert!(error.contains("fixture journal access denied"), "{error}");
    assert!(!error.contains("exceeds its byte limit"), "{error}");
    server.abort();
}
