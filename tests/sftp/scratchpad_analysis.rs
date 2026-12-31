use super::*;
use crate::{TRIAGE_RESPONSE, fixture_counting_accepts};
use russh::{ChannelId, server};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "runs reviewed scratchpad commands from live SSH triage and shares both outputs"]
async fn native_triage_scratchpad_runs_reviewed_commands_and_shares_both_results() {
    exercise(Scenario::Single).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "compares two separately approved groups of three concurrent SSH checks"]
async fn native_triage_scratchpad_overlaps_three_reviewed_checks() {
    exercise(Scenario::Parallel).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "rechecks a truncated live triage sample through a reviewed SSH scratchpad command"]
async fn native_triage_scratchpad_rechecks_a_truncated_sample() {
    exercise(Scenario::Recheck).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "reviews a CPU counter interval and shares only the edited summary"]
async fn native_triage_scratchpad_reviews_counter_deltas() {
    exercise(Scenario::Counters).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "reviews memory and load snapshots before any model request"]
async fn native_triage_scratchpad_reviews_local_snapshots() {
    exercise(Scenario::Snapshots).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "runs a reviewed SSH check before configuring a model and sends only edited evidence"]
async fn native_collect_before_the_first_analysis_request() {
    exercise(Scenario::Initial).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "measures a pair of SSH Health snapshots and shares only the edited follow-up"]
async fn native_triage_scratchpad_collects_ssh_health() {
    exercise(Scenario::Health).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "opens a local SSH scratchpad and shares only an explicitly included check"]
async fn native_open_ssh_scratchpad_without_a_terminal_capture() {
    exercise(Scenario::Standalone {
        missing_default: false,
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "keeps SSH checks local until an unavailable default provider is resolved"]
async fn native_local_ssh_checks_survive_a_missing_default_provider() {
    exercise(Scenario::Standalone {
        missing_default: true,
    })
    .await;
}

enum Scenario {
    Standalone { missing_default: bool },
    Counters,
    Snapshots,
    Health,
    Initial,
    Single,
    Parallel,
    Recheck,
}

async fn exercise(scenario: Scenario) {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let health = matches!(scenario, Scenario::Health);
    let counters = matches!(scenario, Scenario::Counters);
    let snapshots = matches!(scenario, Scenario::Snapshots);
    let parallel = matches!(scenario, Scenario::Parallel);
    let recheck = matches!(scenario, Scenario::Recheck);
    let initial = matches!(scenario, Scenario::Initial);
    let standalone = matches!(scenario, Scenario::Standalone { .. });
    let use_folder = matches!(
        scenario,
        Scenario::Standalone {
            missing_default: false
        }
    );
    let transports = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, channels, server) =
        fixture_counting_accepts(false, 2, transports.clone()).await
    else {
        unreachable!()
    };
    let peer = remote.path();
    if counters {
        fs::write(peer.join("scratchpad-counters"), []).unwrap();
    }
    if recheck {
        fs::write(peer.join("scratchpad-recheck"), []).unwrap();
    }
    let report = if recheck || initial {
        let clipped = STANDARD.encode("truncated row 1\n".repeat(1024));
        TRIAGE_RESPONSE.replace(
            "top\t1000\t1010\t0\t\t",
            &format!("top\t1000\t1010\t153\t{clipped}\t"),
        )
    } else {
        TRIAGE_RESPONSE.to_owned()
    };
    let report = if snapshots {
        fs::write(peer.join("scratchpad-snapshots"), []).unwrap();
        report
            .replace("free\t1000\t1010\t0\t\t", "free\t1000\t1010\t127\t\t")
            .replace(
                "uptime\t1000\t1010\t0\tdXB0aW1lCg==\t",
                "uptime\t1000\t1010\t127\t\t",
            )
    } else if recheck {
        report
            .replace("iostat\t1000\t2000\t0\t\t", "iostat\t1000\t2000\t127\t\t")
            .replace("sar-dev\t1000\t2000\t0\t\t", "sar-dev\t1000\t2000\t127\t\t")
    } else {
        report
    };
    fs::write(peer.join("triage-response"), report).unwrap();
    fs::write(peer.join("keyboard-input.bin"), []).unwrap();
    fs::write(peer.join("scratchpad-exec"), []).unwrap();
    if health {
        fs::write(peer.join("health-mode"), "sample").unwrap();
        fs::write(peer.join("health-trace"), []).unwrap();
        let sample = |uptime: &str, busy: u64, idle: u64, faults: u64| {
            format!(
                concat!(
                    "w11term-health-v1\nboot-id\t0b95c6a7-b869-42c8-9a3c-061d23ac6001\n",
                    "uptime\t{0}\nload\t7.25\t2.50\t0.75\n",
                    "cpu\tcpu\t{1}\t0\t0\t{2}\ncpu\tcpu0\t100\t0\t0\t{2}\ncpu\tcpu1\t{1}\t0\t0\t400\n",
                    "memory-activity\tpswpin\t100\nmemory-activity\tpswpout\t{1}\nmemory-activity\tpgmajfault\t{3}\n",
                    "memory\tMemTotal\t8192\nmemory\tMemFree\t2048\nmemory\tMemAvailable\t4096\n",
                    "memory\tSwapTotal\t1024\nmemory\tSwapFree\t768\n",
                    "pressure\tcpu\tsome avg10=14.50 avg60=3.00 avg300=0.00 total={5}\n",
                    "pressure\tmemory\tfull avg10=0.00 avg60=0.00 avg300=0.00 total=0\n",
                    "pressure\tio\tfull avg10=1.50 avg60=0.50 avg300=0.10 total=500\n",
                    "block-io\t8\t0\tprivate-disk\t9\t{1}\t{2}\t{4}\t0\nblock-io-end\t{0}\tcomplete\n",
                    "network\tprivate-link\t3\t{1}\t{2}\t0\t{3}\t0\t0\nnetwork-end\t{0}\tcomplete\n",
                    "mount\t17\t/health-private\text4\t8:1\nend\n",
                ),
                uptime,
                busy,
                idle,
                faults,
                busy * 20,
                busy * 1234 + 6000
            )
        };
        fs::write(peer.join("health-sample"), sample("100.5", 100, 400, 20)).unwrap();
        fs::write(peer.join("health-next"), sample("105.5", 200, 500, 21)).unwrap();
        fs::write(peer.join("health-start"), sample("118.5", 300, 600, 22)).unwrap();
        fs::write(peer.join("health-end"), sample("123.5", 330, 690, 25)).unwrap();
    }
    if parallel {
        fs::write(peer.join("scratchpad-parallel"), []).unwrap();
    }
    if let Scenario::Standalone { missing_default } = scenario {
        fs::write(peer.join("scratchpad-standalone"), []).unwrap();
        if missing_default {
            fs::write(peer.join("missing-provider"), []).unwrap();
        }
    }
    if use_folder {
        fs::write(
            peer.join("copy-history.vt"),
            "\x1b]7;file://foreign.invalid/srv/foreign\x07foreign-osc-ready\r\n",
        )
        .unwrap();
        fs::write(peer.join("hold-shell-output"), []).unwrap();
        fs::write(
            peer.join("deferred-output.vt"),
            "\x1b]7;file://127.0.0.1/srv/Operator%27s%20folder\x07source-folder-ready\r\n",
        )
        .unwrap();
    }
    if initial {
        fs::write(peer.join("scratchpad-initial"), []).unwrap();
    }
    let state = tempfile::tempdir().unwrap();
    let root = state.path().to_owned();
    fs::write(root.join("peer"), peer.to_str().unwrap()).unwrap();
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    fs::write(
        root.join("port"),
        listener.local_addr().unwrap().port().to_string(),
    )
    .unwrap();
    let provider = std::thread::spawn(move || serve(listener, &root, scenario));
    drive_mixed_gui("scratchpad-analysis-ui.ps1", &ssh, state.path());
    let listener = provider.join().unwrap();
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    assert_eq!(transports.load(Ordering::Relaxed), 1);
    if health {
        // Interactive session, triage, two manual snapshots, one canceled
        // measurement and one completed pair. No sixth probe after Stop.
        assert_eq!(channels.load(Ordering::Relaxed), 7);
        let trace = fs::read_to_string(peer.join("health-trace")).unwrap();
        // Channel-close events for all session channels share this trace.
        let requests: Vec<_> = trace
            .lines()
            .filter(|line| !line.starts_with("close "))
            .collect();
        assert_eq!(requests.len(), 5, "{trace}");
        assert!(
            requests.iter().all(|line| line.starts_with("probe ")),
            "{trace}"
        );
        assert!(fs::read(peer.join("scratchpad-exec")).unwrap().is_empty());
    } else if snapshots {
        assert_eq!(channels.load(Ordering::Relaxed), 5);
        assert_eq!(
            fs::read(peer.join("scratchpad-exec")).unwrap(),
            b"cat /proc/meminfo\ncat /proc/loadavg\ncat /proc/pressure/cpu\ncat /proc/pressure/memory\ncat /proc/pressure/io\n"
        );
    } else if counters {
        assert_eq!(channels.load(Ordering::Relaxed), 3);
        assert_eq!(
            fs::read(peer.join("scratchpad-exec")).unwrap(),
            b"grep '^cpu' /proc/stat && sleep 2 && grep '^cpu' /proc/stat\n"
        );
    } else if initial || standalone {
        // Standalone opens only the interactive shell and one approved check.
        assert_eq!(
            channels.load(Ordering::Relaxed),
            if standalone { 2 } else { 3 }
        );
        let expected = if use_folder {
            crate::Peer::FOLDER_UPTIME
        } else {
            b"uptime -p"
        };
        assert_eq!(
            fs::read(peer.join("scratchpad-exec")).unwrap(),
            [expected, b"\n"].concat()
        );
    } else if recheck {
        assert_eq!(channels.load(Ordering::Relaxed), 3);
        let trace = fs::read_to_string(peer.join("scratchpad-exec")).unwrap();
        assert_eq!(trace.lines().count(), 1);
        assert!(trace.ends_with("-c 'top -b -n 1 -w 120'\n"), "{trace}");
    } else if parallel {
        // Interactive shell, triage and two groups of three approved commands.
        assert_eq!(channels.load(Ordering::Relaxed), 8);
        let trace = fs::read_to_string(peer.join("scratchpad-exec")).unwrap();
        let mut commands = trace.lines().collect::<Vec<_>>();
        assert_eq!(commands.len(), 6);
        for group in commands.as_chunks_mut::<3>().0 {
            group.sort_unstable();
            assert_eq!(
                *group,
                ["mpstat -P ALL 1 3", "pidstat -u 1 3", "vmstat 1 3"]
            );
        }
        assert!(peer.join("scratchpad-overlap").is_file());
        assert!(peer.join("scratchpad-repeat-overlap").is_file());
    } else {
        // Interactive shell, triage, one stopped, two completed, one partially kept
        // and one explicitly approved repeat. Cancelling a repeat opens no channel.
        assert_eq!(channels.load(Ordering::Relaxed), 7);
        assert_eq!(
            fs::read(peer.join("scratchpad-exec")).unwrap(),
            b"vmstat 1 5\nuptime -p\ndf -h\nmpstat 1 5\ndf -h\n"
        );
    }
    assert!(
        fs::read(peer.join("keyboard-input.bin"))
            .unwrap()
            .is_empty()
    );
    server.abort();
}

impl crate::Peer {
    pub(crate) const FOLDER_UPTIME: &[u8] = b"cd '/srv/Operator'\\''s folder' || exit 1\nuptime -p";

    pub(crate) fn inspected_scratchpad_exec(
        &mut self,
        c: ChannelId,
        command: &[u8],
        s: &mut server::Session,
    ) -> anyhow::Result<()> {
        let [state, journal] =
            w11term::ssh::health::ServiceUnit::parse_instance("worker@canonical.service")?
                .scratchpad_checks()
                .unwrap();
        let [status, io] = w11term::ssh::health::process_scratchpad_checks(
            std::num::NonZeroU32::new(124).unwrap(),
            15,
        );
        let (name, output) = if command.starts_with(b"/bin/sh -c '# Block device ") {
            anyhow::ensure!(self.root.join("approve-block-checks").is_file());
            let [queue, counters] =
                w11term::ssh::health::NamedBlockDevice::new("nvme0n1p1", (259, 1), 15)
                    .unwrap()
                    .scratchpad_checks();
            if command == queue.as_bytes() {
                (
                    "checked-queue",
                    "size=2097152\nro=0\nlogical_block_size=512\nphysical_block_size=4096\nrotational=0\nread_ahead_kb=128\n",
                )
            } else {
                anyhow::ensure!(command == counters.as_bytes());
                (
                    "checked-storage",
                    concat!(
                        "uptime=100.25\nreads=20\nread_sectors=100\nread_ms=90\nwrites=5\nwrite_sectors=200\nwrite_ms=50\nin_flight=7\nbusy_ms=8000\nweighted_ms=10000\n",
                        "uptime=101.50\nreads=22\nread_sectors=110\nread_ms=95\nwrites=9\nwrite_sectors=220\nwrite_ms=62\nin_flight=2\nbusy_ms=8750\nweighted_ms=13125\n",
                    ),
                )
            }
        } else if command.starts_with(b"/bin/sh -c '# Interface ") {
            anyhow::ensure!(self.root.join("approve-interface-checks").is_file());
            let [link, traffic] = w11term::ssh::health::NamedInterface::new(
                "eth0.25",
                std::num::NonZeroU32::new(7).unwrap(),
            )
            .unwrap()
            .scratchpad_checks();
            if command == link.as_bytes() {
                (
                    "checked-link",
                    "operstate=up\ncarrier=1\nmtu=1450\nspeed=1000\nduplex=full\ntx_queue_len=1000\n",
                )
            } else {
                anyhow::ensure!(command == traffic.as_bytes());
                (
                    "checked-traffic",
                    concat!(
                        "uptime=39212.45\nrx_bytes=8192\nrx_packets=8\nrx_errors=0\nrx_dropped=11\n",
                        "tx_bytes=1000\ntx_packets=2\ntx_errors=1\ntx_dropped=0\n",
                        "uptime=39213.45\nrx_bytes=12288\nrx_packets=12\nrx_errors=0\nrx_dropped=13\n",
                        "tx_bytes=2024\ntx_packets=3\ntx_errors=1\ntx_dropped=0\n",
                    ),
                )
            }
        } else if command == state.as_bytes() || command == journal.as_bytes() {
            anyhow::ensure!(self.root.join("approve-service-checks").is_file());
            if command == state.as_bytes() {
                (
                    "checked-state",
                    concat!(
                        "Result=success\nMainPID=43215\nNRestarts=4\nExecMainCode=0\nExecMainStatus=0\n",
                        "Id=worker@canonical.service\nActiveState=active\nSubState=running\n",
                        "ActiveEnterTimestamp=Tue 2026-01-13 12:34:56 UTC\nInactiveEnterTimestamp=\n",
                    ),
                )
            } else {
                (
                    "checked-journal",
                    concat!(
                        "2026-01-13T12:34:55.100000+0000 private systemd[1]: worker@canonical.service: Failed with result 'timeout'.\n",
                        "2026-01-13T12:34:55.200000+0000 private systemd[1]: worker@canonical.service: Scheduled restart job, restart counter is at 4.\n",
                        "2026-01-13T12:34:56.100000+0000 private worker[43215]: Started on private network.\n",
                    ),
                )
            }
        } else if command.starts_with(b"/bin/sh -c '# Docker container ") {
            anyhow::ensure!(self.root.join("approve-container-checks").is_file());
            let id = w11term::ssh::health::ContainerId::parse(fs::read_to_string(
                self.root.join("docker-id"),
            )?)?;
            let [state, usage] = id.scratchpad_checks();
            if command == state.as_bytes() {
                (
                    "checked-container-state",
                    "State: running\nHealth: healthy\nRestarts: 3\nOOM killed: false\nExit code: 0\n",
                )
            } else {
                anyhow::ensure!(command == usage.as_bytes());
                (
                    "checked-container-usage",
                    concat!(
                        "CPU: 218.75%\nMemory: 8MiB / 64MiB\nMemory percent: 12.50%\n",
                        "Network I/O: 1.02kB / 0B\nBlock I/O: 4.1MB / 512B\nTasks: 7\n",
                    ),
                )
            }
        } else {
            anyhow::ensure!(self.root.join("approve-process-checks").is_file());
            if command == status.as_bytes() {
                (
                    "checked-status",
                    "State:\tS (private)\nVmHWM:\t12288 kB\nVmRSS:\t4096 kB\nVmSwap: 0 kB\nThreads:\t3\nvoluntary_ctxt_switches: 123456\n",
                )
            } else {
                anyhow::ensure!(command == io.as_bytes());
                (
                    "checked-io",
                    concat!(
                        "Before\nrchar: 75311\nwchar: 100\nsyscr: 120\nsyscw: 200\n",
                        "read_bytes: 9000\nwrite_bytes: 3000\ncancelled_write_bytes: 0\n",
                        "After one second\nrchar: 75312\nwchar: 100\nsyscr: 123\nsyscw: 200\n",
                        "read_bytes: 13096\nwrite_bytes: 3000\ncancelled_write_bytes: 1024\n",
                    ),
                )
            }
        };
        fs::File::create_new(self.root.join(name))?;
        s.channel_success(c)?;
        s.data(c, output.as_bytes().to_vec())?;
        s.exit_status_request(c, 0)?;
        s.eof(c)?;
        s.close(c)?;
        Ok(())
    }

    pub(crate) fn parallel_scratchpad_exec(
        &mut self,
        c: ChannelId,
        command: &[u8],
        s: &mut server::Session,
    ) -> anyhow::Result<()> {
        writeln!(
            fs::OpenOptions::new()
                .append(true)
                .open(self.root.join("scratchpad-exec"))?,
            "{}",
            std::str::from_utf8(command)?
        )?;
        let index = match command {
            b"vmstat 1 3" => 0,
            b"mpstat -P ALL 1 3" => 1,
            b"pidstat -u 1 3" => 2,
            _ => anyhow::bail!("Unexpected command in the parallel review"),
        };
        let (approval, marker, reading) = if self.root.join("scratchpad-overlap").is_file() {
            ("parallel-repeat", "scratchpad-repeat-overlap", "after")
        } else {
            ("parallel-run", "scratchpad-overlap", "before")
        };
        anyhow::ensure!(self.root.join(approval).is_file());
        anyhow::ensure!(!self.root.join(marker).is_file());
        anyhow::ensure!(self.scratchpad_checks[index].is_none());
        anyhow::ensure!(!self.scratchpad_checks.contains(&Some(c)));
        self.scratchpad_checks[index] = Some(c);
        self.keep_after_eof.insert(c);
        s.channel_success(c)?;

        // Accept stdin EOF but withhold every result until all three distinct
        // exec channels are open together on this Peer. A serial loop cannot pass.
        let [Some(first), Some(second), Some(third)] = self.scratchpad_checks else {
            return Ok(());
        };
        for channel in [first, second, third] {
            anyhow::ensure!(self.keep_after_eof.contains(&channel));
        }
        self.scratchpad_checks = [None; 3];
        fs::write(self.root.join(marker), [])?;
        for (channel, output, status) in [
            (third, "process-reading", 0),
            (second, "core-reading", 7),
            (first, "memory-reading", 0),
        ] {
            let stdout = format!("shared-row\n{output}-{reading}\n");
            s.data(channel, stdout.into_bytes())?;
            if channel == second {
                s.extended_data(channel, 1, b"core-warning".to_vec())?;
            }
            s.exit_status_request(channel, status)?;
            s.eof(channel)?;
            s.close(channel)?;
        }
        Ok(())
    }
}

fn serve(listener: TcpListener, root: &Path, scenario: Scenario) -> TcpListener {
    const SUGGESTIONS: &str = concat!(
        "~~~bash\nuptime\n~~~\n\n",
        "~~~bash\ndf -h\n~~~\n\n",
        "~~~text\nnot a command\n~~~"
    );
    // Keep the scratchpad well below the suggestions on a desktop display.
    let suggestions = SUGGESTIONS.to_owned()
        + &"\n\nCompare these readings with the baseline from the same host.".repeat(60);
    listener.set_nonblocking(true).unwrap();
    for (index, answer) in [suggestions.as_str(), "Combined results reviewed"]
        .iter()
        .take(match scenario {
            Scenario::Snapshots => 0,
            Scenario::Single | Scenario::Health | Scenario::Counters => 2,
            Scenario::Initial
            | Scenario::Standalone { .. }
            | Scenario::Parallel
            | Scenario::Recheck => 1,
        })
        .enumerate()
    {
        let deadline = std::time::Instant::now() + Duration::from_secs(180);
        let mut client = loop {
            match listener.accept() {
                Ok((client, _)) => break client,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    assert!(std::time::Instant::now() < deadline, "missing POST {index}");
                    std::thread::sleep(Duration::from_millis(25));
                }
                Err(e) => panic!("{e}"),
            }
        };
        assert!(root.join(format!("approved-{index}")).is_file());
        client.set_nonblocking(false).unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let (method, headers, body) = receive(&mut client);
        assert_eq!(method, "POST /api/v1/chat/completions HTTP/1.1");
        assert!(headers.contains("authorization: bearer w11term-fixture-key\r\n"));
        let payload = String::from_utf8_lossy(&body);
        for omitted in [
            "vmstat-private",
            "warning-private",
            "mpstat-private",
            "partial-private",
            "late-private",
        ] {
            assert!(
                !payload.contains(omitted),
                "unexpected {omitted} in POST {index}"
            );
        }
        let request: Value = serde_json::from_slice(&body).unwrap();
        let messages = request["messages"].as_array().unwrap();
        if matches!(scenario, Scenario::Initial | Scenario::Standalone { .. }) {
            assert_eq!(messages.len(), 4);
            let original = if matches!(scenario, Scenario::Standalone { .. }) {
                assert!(
                    messages[0]["content"]
                        .as_str()
                        .unwrap()
                        .contains("SSH scratchpad")
                );
                assert!(!payload.contains("palette-ssh") && !payload.contains("127.0.0.1"));
                assert!(!payload.contains("/srv/") && !payload.contains("foreign.invalid"));
                "SSH scratchpad"
            } else {
                "Reviewed report excerpt"
            };
            assert_eq!(messages[1], json!({"role":"user","content": original}));
            assert_eq!(messages[2]["role"], "user");
            let evidence = messages[2]["content"].as_str().unwrap();
            assert!(evidence.contains("Results of SSH checks"));
            assert!(evidence.contains("uptime -p") && evidence.contains("[masked reading]"));
            assert!(
                !payload.contains("uptime-result") && !payload.contains("vmstat stdout excerpt")
            );
            assert_eq!(
                messages[3],
                json!({"role":"user","content":"Compare the two readings"})
            );
        } else {
            assert_eq!(messages.len(), 3 + 3 * index);
            let system = messages[0]["content"].as_str().unwrap();
            assert!(
                system.contains("Avoid utilities marked missing")
                    && system.contains("read-only /proc")
            );
            let report = messages[1]["content"].as_str().unwrap();
            assert!(report.contains("mpstat -P ALL 1 5 · Utility missing · Exit 127"));
            assert!(report.contains("vmstat 1 5 · OK · Exit 0 · Ran +0 to +1000 ms"));
            assert!(report.contains("Started +0 ms · Finish unrecorded"));
            assert!(
                messages[1]["content"]
                    .as_str()
                    .unwrap()
                    .contains("vmstat stdout excerpt")
            );
            assert_eq!(
                messages[2],
                json!({"role":"user","content":"What should I check?"})
            );
            if index == 1 && matches!(scenario, Scenario::Counters) {
                assert_eq!(messages[4]["role"], "user");
                let evidence = messages[4]["content"].as_str().unwrap();
                assert!(
                    evidence.contains(
                        "Local interval · CPU busy 50.0% · Busiest CPU [masked] at 100.0%"
                    )
                );
                for hidden in [
                    "Busiest CPU 1",
                    "cpu0 9001",
                    "cpu1 4321",
                    "cpu1 4521",
                    "13322",
                    "13522",
                    "grep '^cpu'",
                ] {
                    assert!(!payload.contains(hidden), "restored removed data: {hidden}");
                }
                assert_eq!(
                    messages[5],
                    json!({"role":"user","content":"Is the average hiding a busy core?"})
                );
            } else if index == 1 && matches!(scenario, Scenario::Health) {
                assert_eq!(messages[4]["role"], "user");
                let evidence = messages[4]["content"].as_str().unwrap();
                assert!(evidence.contains("SSH Health snapshot"));
                assert!(evidence.contains("[masked load]") && evidence.contains("RAM available"));
                assert!(evidence.contains("CPU busy 50%"));
                assert!(evidence.contains("Busiest CPU [masked] at 100%"));
                assert!(evidence.contains("CPU some stalls 123.400 ms"));
                assert!(evidence.contains("Memory full stalls 0.000 ms"));
                assert!(!evidence.contains("total=") && !evidence.contains("252800"));
                assert!(evidence.contains("Busy 40%") && evidence.contains("Write 10240 B/s"));
                assert!(evidence.contains("RX 20 B/s") && evidence.contains("RX drops 1"));
                assert!(!payload.contains("private-disk") && !payload.contains("private-link"));
                assert!(evidence.contains("Major page faults 0.200 faults/s"));
                assert!(!evidence.contains("7.25") && !evidence.contains("Busiest CPU 1"));
                assert!(!payload.contains("health-private") && !payload.contains("0b95c6a7"));
                assert_eq!(
                    messages[5],
                    json!({"role":"user","content":"Compare this reading with triage"})
                );
            } else if index == 1 {
                assert_eq!(
                    messages[3],
                    json!({"role":"assistant","content":suggestions})
                );
                assert_eq!(messages[4]["role"], "user");
                let evidence = messages[4]["content"].as_str().unwrap();
                for expected in [
                    "uptime -p",
                    "uptime-result",
                    "df -h",
                    "disk-result",
                    "disk-warning",
                    "exit 7",
                ] {
                    assert!(evidence.contains(expected), "missing {expected}");
                }
                assert!(!evidence.contains("not a command"));
                // The original triage report references both sampling tools. Only the
                // completed commands should be present in the new attachment.
                assert!(!evidence.contains("vmstat 1 5"));
                assert!(!evidence.contains("mpstat 1 5"));
                assert!(!evidence.contains("Partial output"));
                assert_eq!(
                    messages[5],
                    json!({"role":"user","content":"What do both results mean?"})
                );
            }
        }
        let reply = json!({"model":"fixture/model","choices":[{"message":{"content":answer},"finish_reason":"stop"}]})
            .to_string();
        write!(
            client,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
            reply.len()
        )
        .unwrap();
    }
    listener
}
