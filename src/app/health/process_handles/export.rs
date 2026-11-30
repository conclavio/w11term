use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use chrono::SecondsFormat;
use serde_json::{Value, json};
use std::io::{self, BufWriter, Write};
use w11term::ssh::health::process_handles::saved::{Endpoint, KIND, VERSION};

const SAVE: &str = "Save open files and handles";
const SNAPSHOT: &str = "Save snapshot…";
const COMPARISON: &str = "Save comparison…";

impl Browser {
    pub(in crate::app::health) fn export_menu(
        &self,
        allowed: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        if self.result.is_none() {
            return View::empty();
        }
        View::component::<ExportMenu>(MenuInput {
            visit: self.visit.clone(),
            enabled: allowed && !self.pending(),
            has_baseline: self.baseline.is_some(),
            sender: ctx.sender(),
        })
    }
}

#[derive(Clone)]
struct MenuInput {
    visit: Arc<()>,
    enabled: bool,
    has_baseline: bool,
    sender: LocalSender<Message>,
}

impl PartialEq for MenuInput {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.visit, &other.visit)
            && self.enabled == other.enabled
            && self.has_baseline == other.has_baseline
    }
}

struct ExportMenu;

impl Component for ExportMenu {
    type Input = MenuInput;
    type Message = ();

    fn create(_: &MenuInput, _: &ComponentContext<Self>) -> Self {
        Self
    }

    fn view(&self, input: &MenuInput, _: &mut ViewContext<Self>) -> View {
        let items = std::iter::once(MenuItem::item("snapshot", SNAPSHOT)).chain(
            input
                .has_baseline
                .then(|| MenuItem::item("comparison", COMPARISON)),
        );
        let visit = input.visit.clone();
        title_tools::button(SAVE)
            .grid_column(1)
            .is_enabled(input.enabled)
            .content(
                FontIcon::new()
                    .glyph("\u{e74e}")
                    .tooltip_with(title_tools::below(SAVE)),
            )
            .menu(Menu::new(
                items,
                input
                    .sender
                    .callback(move |label: String| match label.as_str() {
                        SNAPSHOT => dispatch(Action::Save(visit.clone(), false)),
                        COMPARISON => dispatch(Action::Save(visit.clone(), true)),
                        _ => Message::ControlIdle,
                    }),
            ))
    }
}

impl TerminalApp {
    pub(super) fn save_process_handles(
        &mut self,
        visit: Arc<()>,
        comparison: bool,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(browser) = self
            .health
            .handles
            .as_ref()
            .filter(|browser| Arc::ptr_eq(&browser.visit, &visit) && !browser.pending())
        else {
            return;
        };
        let Some(current) = browser.snapshot_with_history() else {
            return;
        };
        let baseline = browser.baseline.clone().filter(|_| comparison);
        if comparison && baseline.is_none() {
            return;
        }
        let Some(live) = &browser.live else { return };
        let source = live.source;
        let Some(connection) = self
            .health_log_session()
            .filter(|session| session.pane_id == source.pane)
            .and_then(|session| session.ssh_connection_at(source.generation))
        else {
            return;
        };
        let (host, user, port, _) = connection.verified_endpoint();
        self.save_process_handle_report(
            Endpoint {
                host: host.to_owned(),
                user: user.to_owned(),
                port,
            },
            browser.identity,
            current,
            baseline,
            ctx,
        );
    }

    pub(super) fn save_process_handle_report(
        &mut self,
        endpoint: Endpoint,
        identity: (NonZeroU32, u64),
        current: Arc<Snapshot>,
        baseline: Option<Arc<Snapshot>>,
        ctx: &ComponentContext<Self>,
    ) {
        self.begin_text_export(
            text_export::Subject::SshProcessHandles {
                pid: identity.0.get(),
                comparison: baseline.is_some(),
            },
            move |file| {
                let report = document(
                    (&endpoint.host, &endpoint.user, endpoint.port),
                    identity,
                    &current,
                    baseline.as_deref(),
                );
                let mut output = BufWriter::new(file);
                serde_json::to_writer_pretty(&mut output, &report).map_err(io::Error::other)?;
                output.write_all(b"\n")?;
                output.flush()
            },
            ctx,
        );
    }
}

fn document(
    (host, user, port): (&str, &str, u16),
    (pid, start_time_ticks): (NonZeroU32, u64),
    current: &Snapshot,
    baseline: Option<&Snapshot>,
) -> Value {
    let comparison = baseline.map(|baseline| {
        let descriptors: Vec<_> = current
            .handles
            .compare_to(&baseline.handles)
            .into_iter()
            .map(|row| {
                let change = match row.change {
                    HandleChange::Unchanged => "unchanged",
                    HandleChange::Added => "added",
                    HandleChange::Removed => "removed",
                    HandleChange::TargetChanged => "target_changed",
                    HandleChange::Incomplete => "incomplete",
                };
                json!({"number": row.displayed().number, "change": change})
            })
            .collect();
        json!({"baseline": sample(baseline), "descriptors": descriptors})
    });
    json!({
        "kind": KIND,
        "schema_version": VERSION,
        "endpoint": {"host": host, "user": user, "port": port},
        "process": {"pid": pid.get(), "start_time_ticks": start_time_ticks},
        "current": sample(current),
        "comparison": comparison,
    })
}

fn sample(snapshot: &Snapshot) -> Value {
    let handles = &snapshot.handles;
    let entries: Vec<_> = handles
        .entries
        .iter()
        .map(|entry| {
            let target = (!entry.target.is_empty()).then(|| String::from_utf8_lossy(&entry.target));
            let target_bytes = std::str::from_utf8(&entry.target)
                .is_err()
                .then(|| STANDARD.encode(&entry.target));
            let socket = entry.socket.map(|socket| {
                json!({
                    "protocol": socket.protocol,
                    "local": socket.local,
                    "peer": socket.peer,
                    "state": socket.state,
                })
            });
            json!({
                "number": entry.number,
                "target": target,
                "target_bytes_base64": target_bytes,
                "offset": entry.offset,
                "flags_octal": entry.flags.map(|flags| format!("0{flags:o}")),
                "mount_id": entry.mount_id,
                "inode": entry.inode,
                "socket": socket,
            })
        })
        .collect();
    json!({
        "sampled_at": snapshot.observed_at.to_rfc3339_opts(SecondsFormat::Millis, false),
        "boot_id": handles.boot_id,
        "descriptor_usage": handles.usage,
        "descriptor_history": snapshot.descriptor_history.as_deref(),
        "descriptor_limit_reached": handles.limited,
        "socket_scan_limit_reached": handles.sockets_limited,
        "handles": entries,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::DateTime;
    use w11term::ssh::health::{
        HISTORY_SLOTS,
        process_handles::{DescriptorHistory, DescriptorObservation, DescriptorUsage},
    };

    fn snapshot(at: &str, entries: &[(u32, &[u8])], limited: bool) -> Snapshot {
        Snapshot {
            observed_at: DateTime::parse_from_rfc3339(at).unwrap(),
            descriptor_history: None,
            handles: Arc::new(ProcessHandles {
                entries: entries
                    .iter()
                    .map(|&(number, target)| ProcessHandle {
                        number,
                        target: target.into(),
                        offset: None,
                        flags: None,
                        mount_id: None,
                        inode: None,
                        socket: None,
                    })
                    .collect(),
                limited,
                boot_id: None,
                usage: None,
                sockets_limited: false,
                capture_namespace: None,
            }),
        }
    }

    #[test]
    fn report_keeps_watch_times_gaps_and_partial_counts_and_checks_history_identity() {
        let first = "2026-11-01T01:59:53.000-07:00";
        let last = "2026-11-01T01:00:08.000-08:00";
        let boot = "90a364b8-a5d7-405f-8d04-920a94650d99";
        let mut current = snapshot(first, &[], false);
        let mut history = DescriptorHistory::default();
        history.boot_id = Some(boot.into());
        for (index, sampled_at, count, complete) in [
            (HISTORY_SLOTS - 4, first, 0, true),
            (
                HISTORY_SLOTS - 2,
                "2026-11-01T01:00:03.000-08:00",
                65_537,
                false,
            ),
            (HISTORY_SLOTS - 1, last, 12, true),
        ] {
            history.buckets[index] = Some(DescriptorObservation {
                sampled_at: sampled_at.into(),
                usage: DescriptorUsage {
                    count,
                    complete,
                    soft_limit: None,
                    hard_limit: None,
                },
            });
        }
        current.descriptor_history = Some(Arc::new(history));
        let report = document(
            ("example.test", "user", 2200),
            (NonZeroU32::new(42).unwrap(), 7),
            &current,
            None,
        );
        let reopen = |value: &Value| Report::parse(&serde_json::to_vec(value).unwrap());
        let opened = reopen(&report).unwrap();
        assert_eq!(opened.current.boot_id(), Some(boot));
        assert_eq!(opened.current.observed_at, current.observed_at);
        let history = opened.current.descriptor_history.unwrap();
        let tail = &history.buckets[HISTORY_SLOTS - 4..];
        assert_eq!(tail[0].as_ref().unwrap().sampled_at, first);
        assert!(tail[1].is_none());
        assert_eq!(tail[2].as_ref().unwrap().usage.count, 65_537);
        assert_eq!(tail[3].as_ref().unwrap().sampled_at, last);
        assert_eq!(
            &history.complete_counts()[HISTORY_SLOTS - 4..],
            &[Some(0), None, None, Some(12)]
        );

        let mut bad_boot = report.clone();
        bad_boot["current"]["boot_id"] = "b742b517-2a66-4036-8456-55dbe60a2bed".into();
        assert!(
            reopen(&bad_boot)
                .err()
                .unwrap()
                .to_string()
                .contains("different Linux boot")
        );

        let mut bad_sample = report.clone();
        bad_sample["current"]["descriptor_history"]["buckets"][HISTORY_SLOTS - 1]["usage"]["count"] =
            65_537.into();
        assert!(reopen(&bad_sample).is_err());
        let mut invalid_interval = report.clone();
        invalid_interval["current"]["descriptor_history"]["bucket_seconds"] = 1.into();
        assert!(reopen(&invalid_interval).is_err());
        let mut no_latest = report;
        no_latest["current"]["descriptor_history"]["buckets"][HISTORY_SLOTS - 1] = Value::Null;
        assert!(reopen(&no_latest).is_err());
    }

    #[test]
    fn pairing_uses_the_requested_order_and_rejects_reused_pids_or_embedded_baselines() {
        let folder = tempfile::tempdir().unwrap();
        let [before_path, after_path] =
            ["before.json", "after.json"].map(|name| folder.path().join(name));
        let mut before = snapshot("2026-11-01T01:55:00-07:00", &[(3, b"/tmp/old")], false);
        let mut after = snapshot("2026-11-01T01:05:00-08:00", &[(5, b"/tmp/new")], false);
        let boot = "90a364b8-a5d7-405f-8d04-920a94650d99";
        let next_boot = "b742b517-2a66-4036-8456-55dbe60a2bed";
        Arc::get_mut(&mut before.handles).unwrap().boot_id = Some(boot.into());
        Arc::get_mut(&mut after.handles).unwrap().boot_id = Some(boot.into());
        let endpoint = ("example.test", "player", 2200);
        let pid = NonZeroU32::new(42).unwrap();
        let first = document(endpoint, (pid, 7), &before, None);
        let mut second = document(endpoint, (pid, 7), &after, None);
        std::fs::write(&before_path, serde_json::to_vec(&first).unwrap()).unwrap();
        let pair = |candidate: &Value| {
            std::fs::write(&after_path, serde_json::to_vec(candidate).unwrap()).unwrap();
            Report::compare([&before_path, &after_path])
        };
        let comparison = pair(&second).unwrap();
        assert_eq!(comparison.current.observed_at, after.observed_at);
        assert_eq!(comparison.current.handles.boot_id.as_deref(), Some(boot));
        assert_eq!(comparison.baseline.unwrap().observed_at, before.observed_at);

        second["current"]["boot_id"] = next_boot.into();
        assert!(
            pair(&second)
                .err()
                .unwrap()
                .to_string()
                .contains("different Linux boots")
        );
        second["current"].as_object_mut().unwrap().remove("boot_id");
        assert!(pair(&second).unwrap().current.handles.boot_id.is_none());

        second["process"]["start_time_ticks"] = 8.into();
        assert!(
            pair(&second)
                .err()
                .unwrap()
                .to_string()
                .contains("same PID and process start time")
        );
        second["process"]["start_time_ticks"] = 7.into();
        second["endpoint"]["user"] = "root".into();
        assert!(
            pair(&second)
                .err()
                .unwrap()
                .to_string()
                .contains("same SSH endpoint and user")
        );
        let bundle = document(endpoint, (pid, 7), &after, Some(&before));
        assert!(
            pair(&bundle)
                .err()
                .unwrap()
                .to_string()
                .contains("two individual handle snapshots")
        );
        let mut bundle = bundle;
        bundle["current"]["boot_id"] = next_boot.into();
        let failure = Report::parse(&serde_json::to_vec(&bundle).unwrap())
            .err()
            .unwrap();
        assert!(failure.to_string().contains("different Linux boots"));
    }

    #[test]
    fn report_preserves_sample_offsets_raw_targets_and_incomplete_comparisons() {
        let before = "2026-11-01T01:55:00.000-07:00";
        let after = "2026-11-01T01:05:00.000-08:00";
        let baseline = snapshot(before, &[(3, b"/tmp/old"), (5, b"/tmp/missing")], false);
        let current = snapshot(after, &[(3, b"/tmp/\xff\n"), (7, b"")], true);
        let report = document(
            ("example.test", "user", 2200),
            (NonZeroU32::new(42).unwrap(), 7),
            &current,
            Some(&baseline),
        );
        assert_eq!(report["current"]["sampled_at"], after);
        assert_eq!(report["comparison"]["baseline"]["sampled_at"], before);
        assert_eq!(report["current"]["descriptor_limit_reached"], true);
        let handles = &report["current"]["handles"];
        assert_eq!(handles[0]["target_bytes_base64"], "L3RtcC//Cg==");
        assert!(handles[1]["target"].is_null());
        assert!(handles[1]["target_bytes_base64"].is_null());
        assert_eq!(
            report["comparison"]["descriptors"],
            json!([
                {"number": 3, "change": "target_changed"},
                {"number": 5, "change": "incomplete"},
                {"number": 7, "change": "added"}
            ])
        );

        let mut report = report;
        report["comparison"]["descriptors"][0]["change"] = "unchanged".into();
        let opened = Report::parse(&serde_json::to_vec(&report).unwrap()).unwrap();
        let opened_baseline = opened.baseline.unwrap();
        assert_eq!(opened_baseline.observed_at, baseline.observed_at);
        assert_eq!(
            opened.current.observed_at.offset(),
            current.observed_at.offset()
        );
        assert_eq!(opened.current.handles.entries[0].target, b"/tmp/\xff\n");
        assert!(opened.current.handles.capture_namespace.is_none());
        assert_eq!(
            opened.current.handles.compare_to(&opened_baseline.handles)[0].change,
            HandleChange::TargetChanged
        );

        let duplicate = report["current"]["handles"][0].clone();
        report["current"]["handles"]
            .as_array_mut()
            .unwrap()
            .push(duplicate);
        let parse_error = Report::parse(&serde_json::to_vec(&report).unwrap())
            .err()
            .unwrap();
        assert!(
            parse_error
                .to_string()
                .contains("Duplicate descriptor number")
        );
    }
}
