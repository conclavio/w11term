use super::*;
use text_export::{Export, FolderComparisonTarget, Subject};
use w11term::sftp::{
    FolderReportEndpoint as Endpoint, write_folder_comparison_report as write_report,
};

pub(super) fn controls(
    target: FolderComparisonTarget,
    export: &Export,
    context: &ViewContext<TerminalApp>,
) -> Vec<KeyedView> {
    let mut rows = vec![KeyedView::new(
        "save-comparison",
        Button::new()
            .is_enabled(export.pending.is_none())
            .on_click(context.callback(move |_| {
                Message::Export(text_export::Action::SaveFolderComparison(target))
            }))
            .content("Save comparison as JSON…"),
    )];
    if let Some(status) = export.folder_status(target) {
        rows.push(KeyedView::new(
            "export-status",
            TextBlock::new()
                .automation_id("sftp-folder-comparison-export-status")
                .text(status)
                .text_wrapping(TextWrapping::Wrap),
        ));
    }
    rows
}

struct CapturedReport {
    report: Arc<FolderComparison>,
    checks: Arc<verify::Checks>,
    window_destinations: Option<(String, String)>,
}

impl FileDrawer {
    fn captured_for_export(&self, target: FolderComparisonTarget) -> Option<CapturedReport> {
        let panel = self.folder_report.as_ref()?;
        if !self.open
            || self.generation != target.generation
            || panel.serial != target.serial
            || panel.revision != target.revision
            || panel.verification.open
        {
            return None;
        }
        let State::Loaded(Ok(Report::Comparison(report))) = &panel.state else {
            return None;
        };
        Some(CapturedReport {
            report: report.clone(),
            checks: panel.verification.checks.clone(),
            window_destinations: panel.window.as_ref().map(|window| {
                (
                    window.reference.peer.destination_label(),
                    window.current.destination_label(),
                )
            }),
        })
    }
}

impl TerminalApp {
    pub(in crate::app) fn save_folder_comparison(
        &mut self,
        target: FolderComparisonTarget,
        context: &ComponentContext<Self>,
    ) {
        let Some(tab) = self.tab_for_pane(target.pane) else {
            return;
        };
        if self.tabs.active_id() != Some(tab) {
            return;
        }
        let Some(AppTab {
            page: super::Page::Terminal(tab),
            ..
        }) = self.tabs.get(tab)
        else {
            return;
        };
        if tab.session.frames.load().connection_generation != target.generation {
            return;
        }
        let Source::Ssh(ssh) = &tab.source else {
            return;
        };
        let Some(captured) = tab.files.captured_for_export(target) else {
            return;
        };
        let (host, port, user) = (ssh.host.clone(), ssh.port, ssh.user.clone());
        self.begin_text_export(
            Subject::FolderComparison(target),
            move |file| {
                write_report(
                    file,
                    Endpoint {
                        host: host.as_str().into(),
                        port,
                        user: user.as_str().into(),
                    },
                    &captured.report,
                    &captured.checks,
                    captured
                        .window_destinations
                        .as_ref()
                        .map(|(reference, current)| (reference.as_str(), current.as_str())),
                )
            },
            context,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use w11term::sftp::{
        FolderChange, FolderDifference, FolderReferenceSource, VerifiedFolderFile,
    };

    fn report() -> FolderComparison {
        FolderComparison {
            reference_root: r"C:\baseline".into(),
            reference_origin: FolderOrigin::Windows,
            current_root: "/srv/site".into(),
            matching: 4,
            reference_only: 1,
            differences: vec![FolderDifference {
                path: "docs/雪.txt".into(),
                change: FolderChange::ReferenceOnly,
                reference: Some(
                    serde_json::from_value(json!({
                        "kind": 0o100000, "size": 23, "mtime": null,
                    }))
                    .unwrap(),
                ),
                current: None,
            }],
            ..Default::default()
        }
    }

    #[test]
    fn json_preserves_origin_unicode_and_absent_metadata() {
        let mut bytes = Vec::new();
        let checks = verify::Checks::from([(
            "docs/check.txt".into(),
            verify::CompletedCheck {
                completed_at_unix_seconds: Some(1_700_000_010),
                digests: VerifiedFolderFile {
                    reference_sha256: "a".repeat(64),
                    current_sha256: "b".repeat(64),
                },
            },
        )]);
        write_report(
            &mut bytes,
            Endpoint {
                host: "test.example".into(),
                port: 2222,
                user: "ops".into(),
            },
            &report(),
            &checks,
            None,
        )
        .unwrap();
        let data: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(data["schema_version"], 1);
        assert_eq!(
            data["ssh"],
            json!({"host":"test.example","port":2222,"user":"ops"})
        );
        assert_eq!(
            data["reference"],
            json!({"origin":"windows","path":r"C:\baseline"})
        );
        assert_eq!(
            data["current"],
            json!({"origin":"remote","path":"/srv/site"})
        );
        assert_eq!(data["counts"]["matching"], 4);
        assert_eq!(data["counts"]["reference_only"], 1);
        assert_eq!(
            data["file_verifications"],
            json!([{
                "path":"docs/check.txt", "result":"different",
                "completed_at_unix_seconds":1_700_000_010,
                "reference_sha256":"a".repeat(64), "current_sha256":"b".repeat(64),
            }])
        );
        assert_eq!(
            data["differences"],
            json!([{
                "path":"docs/雪.txt", "change":"reference_only",
                "reference":{"kind":"file","size_bytes":23,"modified_unix_seconds":null},
                "current":null,
            }])
        );
    }

    #[test]
    fn json_distinguishes_the_saved_source_from_the_current_connection() {
        let report = FolderComparison {
            reference_root: "/srv/old".into(),
            reference_origin: FolderOrigin::Remote,
            reference_saved_source: Some(FolderReferenceSource {
                endpoint: Some("ops@old.example:22".into()),
                saved_unix_seconds: 1_700_000_010,
            }),
            ..report()
        };
        let mut bytes = Vec::new();
        write_report(
            &mut bytes,
            Endpoint {
                host: "new.example".into(),
                port: 22,
                user: "ops".into(),
            },
            &report,
            &verify::Checks::default(),
            None,
        )
        .unwrap();
        let data: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(data["ssh"]["host"], "new.example");
        assert_eq!(
            data["reference"]["saved_source"],
            json!({"endpoint": "ops@old.example:22", "saved_unix_seconds": 1_700_000_010})
        );
    }

    #[test]
    fn save_target_stays_bound_to_the_report_across_refresh() {
        let original = Arc::new(report());
        let mut files = FileDrawer {
            open: true,
            generation: 3,
            ..Default::default()
        };
        let serial = files.begin_folder_report(Kind::Comparison, "/srv/site".into());
        files.folder_report.as_mut().unwrap().state =
            State::Loaded(Ok(Report::Comparison(original.clone())));
        let target = FolderComparisonTarget {
            pane: 1,
            generation: 3,
            serial,
            revision: 0,
        };
        let captured = files.captured_for_export(target).unwrap();
        assert!(Arc::ptr_eq(&captured.report, &original));
        let panel = files.folder_report.as_mut().unwrap();
        panel.revision += 1;
        let mut replacement = report();
        replacement.current_root = "/replacement".into();
        panel.state = State::Loaded(Ok(Report::Comparison(Arc::new(replacement))));
        assert!(files.captured_for_export(target).is_none());
        assert_eq!(captured.report.current_root, "/srv/site");
        files.generation += 1;
        assert!(
            files
                .captured_for_export(FolderComparisonTarget {
                    revision: 1,
                    ..target
                })
                .is_none()
        );
    }
}
