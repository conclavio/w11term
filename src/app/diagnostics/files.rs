use super::file_picker::{DiagnosticStage, PacketExcerptFolderMode};
use super::*;
use anyhow::{Result, bail, ensure};
use std::{
    io::{self, BufWriter},
    path::PathBuf,
};
use w11term::{
    ssh::{
        PacketCaptureExcerptPair, TriageBatch,
        health::log_snapshot::{bookmarks::Store, search::bookmarked, timeline_report::bundle},
    },
    transcript,
};

pub enum Action {
    Browse,
    BrowseExcerptFolder,
    BrowseComparison,
    BrowseLogTimelineSources,
    BrowseBookmarkTimelineSources,
    Picked(Arc<()>, Result<Option<Selection>, String>),
    BundleProgress(Arc<timeline_bundle_job::Worker>, bundle::Progress),
    CancelBundle(Arc<timeline_bundle_job::Worker>),
    Dropped(DroppedData),
    #[cfg(feature = "ui-smoke")]
    DropFixture(PathBuf),
}

pub enum Pick {
    Open,
    Baseline,
    Candidate(Artifact),
}

pub enum Selection {
    Files(Pick, Artifact),
    ExcerptFolder(PathBuf),
    LogTimelineSources(Vec<PathBuf>),
    LogTimelineBundle(PathBuf),
    OpenSavedLogTimeline(PathBuf),
    ExcerptArchive(PathBuf),
    ImportArchive { archive: PathBuf, parent: PathBuf },
    ArchiveSaved(PathBuf),
}

fn message(action: Action) -> Message {
    Message::Diagnostics(super::Action::Files(action))
}

const COMPARE: &str = "Compare saved diagnostics…";
const OPEN_EXCERPTS: &str = "Open paired packet excerpts…";
const SEARCH_LOGS: &str = "Search saved SSH logs…";
const BOOKMARK_TIMELINE: &str = "Build SSH log bookmark timeline…";

fn artifact(paths: Vec<PathBuf>) -> Result<Artifact> {
    ensure!(
        paths.iter().all(|path| path.is_absolute()),
        "Choose saved files with local filesystem paths"
    );
    let kind = match paths.as_slice() {
        [] => bail!("Choose a saved diagnostic file"),
        [path] => {
            let extension = path
                .extension()
                .and_then(|ext| ext.to_str())
                .map(str::to_ascii_lowercase);
            match extension.as_deref() {
                Some("folded" | "collapsed") => Kind::CpuProfile,
                Some("json") if TriageBatch::has_format(path) => Kind::TriageBatch,
                Some("json") => health::saved_artifact_kind(path).unwrap_or(Kind::TriageReport),
                Some("w11triage") => Kind::TriageComparisonBundle,
                Some("w11deployment") => Kind::DeploymentComparisonBundle,
                Some("w11rollout") => Kind::DeploymentSettingsPackage,
                Some("zip") if w11term::sftp::deployment_evidence::has_format(path) => {
                    Kind::DeploymentEvidence
                }
                Some("w11oom") => Kind::HealthOomEvidence,
                Some("pcap" | "pcapng" | "cap") => Kind::PacketCapture,
                Some("strace") => Kind::SyscallTrace,
                Some("w11log") => Kind::HealthLogComparison,
                Some("w11timeline") => Kind::HealthLogTimeline,
                Some("w11diff") => Kind::FileComparison,
                _ if w11term::ssh::health::log_snapshot::archive::has_magic(path)
                    .unwrap_or(false) =>
                {
                    Kind::HealthLogComparison
                }
                _ if w11term::ssh::health::log_snapshot::has_magic(path).unwrap_or(false) => {
                    Kind::HealthLog
                }
                _ if w11term::syscall_trace::file_pids(&paths)?[0].is_some() => Kind::SyscallTrace,
                _ => bail!(
                    "Choose a saved diagnostic, such as an SSH log snapshot, folded stacks, a Linux triage report, a packet capture, or a syscall trace"
                ),
            }
        }
        _ => {
            w11term::syscall_trace::file_pids(&paths).context(
                "Choose one diagnostic or the matching parts of one split syscall trace",
            )?;
            Kind::SyscallTrace
        }
    };
    Ok(Artifact { kind, paths })
}

fn picked_artifact(paths: Vec<PathBuf>, stage: DiagnosticStage) -> Result<Option<Artifact>> {
    if paths.is_empty() {
        return Ok(None);
    }
    let artifact = artifact(paths)?;
    ensure!(
        matches!(stage, DiagnosticStage::Open) || artifact.kind.supports_comparison(),
        "Open this file individually from Open saved diagnostic"
    );
    if let DiagnosticStage::Candidate(kind) = stage {
        ensure!(
            artifact.kind == kind,
            "Choose a diagnostic of the same type as the baseline"
        );
    }
    Ok(Some(artifact))
}

fn open_selection(paths: Vec<PathBuf>) -> Result<Option<Selection>> {
    if let [path] = paths.as_slice()
        && path.is_absolute()
    {
        if path.is_dir() {
            return Ok(Some(Selection::ExcerptFolder(path.clone())));
        }
        if let Some(extension) = path.extension().and_then(|extension| extension.to_str()) {
            if extension.eq_ignore_ascii_case("w11timelinebundle") {
                return Ok(Some(Selection::LogTimelineBundle(path.clone())));
            }
            if extension.eq_ignore_ascii_case("zip") {
                if w11term::sftp::deployment_evidence::has_format(path) {
                    return Ok(Some(Selection::Files(
                        Pick::Open,
                        Artifact {
                            kind: Kind::DeploymentEvidence,
                            paths,
                        },
                    )));
                }
                return Ok(Some(Selection::ExcerptArchive(path.clone())));
            }
        }
    }
    Ok(picked_artifact(paths, DiagnosticStage::Open)?
        .map(|artifact| Selection::Files(Pick::Open, artifact)))
}

impl TerminalApp {
    pub(super) fn diagnostics_file_toolbar(&self, ctx: &ViewContext<Self>) -> View {
        let recent = &self.diagnostics_recent;
        let idle = recent.file_picker.is_none();
        let menu = recent
            .file_menu
            .borrow_mut()
            .get_or_insert_with(|| {
                Menu::new(
                    [
                        MenuItem::item("search-logs", SEARCH_LOGS),
                        MenuItem::item("bookmark-timeline", BOOKMARK_TIMELINE),
                        MenuItem::item("compare", COMPARE),
                        MenuItem::item("open-excerpts", OPEN_EXCERPTS),
                    ],
                    ctx.callback(|label: String| match label.as_str() {
                        SEARCH_LOGS => message(Action::BrowseLogTimelineSources),
                        BOOKMARK_TIMELINE => message(Action::BrowseBookmarkTimelineSources),
                        COMPARE => message(Action::BrowseComparison),
                        OPEN_EXCERPTS => message(Action::BrowseExcerptFolder),
                        _ => Message::ControlIdle,
                    }),
                )
            })
            .clone();
        let more = "More diagnostic file actions";
        let buttons = StackPanel::new()
            .orientation(Orientation::Horizontal)
            .spacing(4.0)
            .children((
                Button::new()
                    .style(ButtonStyle::Accent)
                    .min_height(36.0)
                    .is_enabled(idle)
                    .on_click(ctx.callback(|_| message(Action::Browse)))
                    .content("Open saved diagnostic…"),
                title_tools::button(more)
                    .is_enabled(idle)
                    .content(
                        FontIcon::new()
                            .glyph("\u{e712}")
                            .tooltip_with(title_tools::below(more)),
                    )
                    .menu(menu),
            ));
        #[cfg(not(feature = "ui-smoke"))]
        let fixture = View::empty();
        #[cfg(feature = "ui-smoke")]
        let fixture =
            std::env::var_os("W11TERM_TEST_DIAGNOSTIC_DROP").map_or_else(View::empty, |path| {
                let path = PathBuf::from(path);
                Button::new()
                    .horizontal_alignment(HorizontalAlignment::Left)
                    .is_enabled(idle)
                    .on_click(ctx.callback(move |_| message(Action::DropFixture(path.clone()))))
                    .content("Drop fixture diagnostic")
            });
        Border::new()
            .background(Color::rgb(35, 35, 35))
            .drop_policy(idle.then(|| {
                DragDropPolicy::new().storage_items(
                    DragDropAction::new(DragDropOperation::Copy).caption("Open saved diagnostic"),
                )
            }))
            .on_drop(ctx.callback(|data| message(Action::Dropped(data))))
            .content(
                StackPanel::new().spacing(5.0).children((
                    buttons,
                    overview_caption("Drop a diagnostic file, excerpt folder, or ZIP here")
                        .text_wrapping(TextWrapping::Wrap),
                    fixture,
                )),
            )
    }

    pub(super) fn diagnostic_files_action(&mut self, action: Action, ctx: &ComponentContext<Self>) {
        if !self.diagnostics_open {
            return;
        }
        let selection = match action {
            Action::Browse
            | Action::BrowseComparison
            | Action::BrowseExcerptFolder
            | Action::BrowseLogTimelineSources
            | Action::BrowseBookmarkTimelineSources => {
                let path = self
                    .diagnostics_recent
                    .entries
                    .first()
                    .map(|row| row.entry.artifact.paths[0].clone())
                    .unwrap_or_else(|| self.store.path().into());
                match action {
                    Action::BrowseExcerptFolder => self.browse_packet_excerpts(path, ctx),
                    Action::BrowseComparison => self.browse_diagnostic(path, Pick::Baseline, ctx),
                    Action::BrowseLogTimelineSources => self.browse_log_timeline_sources(path, ctx),
                    Action::BrowseBookmarkTimelineSources => {
                        self.build_bookmark_timeline(path, ctx)
                    }
                    _ => self.browse_diagnostic(path, Pick::Open, ctx),
                }
                return;
            }
            Action::BundleProgress(worker, progress) => {
                if let Some(job) = &mut self.diagnostics_recent.bundle_job {
                    job.update(&worker, progress);
                }
                return;
            }
            Action::CancelBundle(worker) => {
                if let Some(job) = &self.diagnostics_recent.bundle_job {
                    job.cancel(&worker);
                }
                return;
            }
            Action::Picked(ticket, result) => {
                if self
                    .diagnostics_recent
                    .file_picker
                    .take_if(|pending| Arc::ptr_eq(pending, &ticket))
                    .is_none()
                {
                    return;
                }
                if let Some(job) = self.diagnostics_recent.bundle_job.take()
                    && job.canceled()
                {
                    self.diagnostics_recent.status = Some(job.canceled_label().into());
                    return;
                }
                result
            }
            Action::Dropped(DroppedData::StorageItems(items))
                if self.diagnostics_recent.file_picker.is_none() =>
            {
                let paths: Vec<_> = items
                    .into_iter()
                    .map(|item| PathBuf::from(item.path))
                    .collect();
                self.resolve_diagnostic_selection(ctx, move || open_selection(paths));
                return;
            }
            Action::Dropped(_) => return,
            #[cfg(feature = "ui-smoke")]
            Action::DropFixture(path) => {
                let result = std::fs::read(path)
                    .map_err(anyhow::Error::from)
                    .and_then(|bytes| {
                        serde_json::from_slice::<Vec<String>>(&bytes).map_err(Into::into)
                    });
                match result {
                    Ok(paths) => {
                        let items = paths
                            .into_iter()
                            .map(|path| DroppedStorageItem {
                                name: String::new(),
                                path,
                            })
                            .collect();
                        ctx.sender()
                            .send(message(Action::Dropped(DroppedData::StorageItems(items))));
                    }
                    Err(error) => {
                        self.diagnostics_recent.status =
                            Some(format!("Reading diagnostic drop fixture: {error:#}"))
                    }
                }
                return;
            }
        };
        match selection {
            Ok(Some(Selection::Files(Pick::Open, artifact))) => {
                if artifact.kind != Kind::SyscallTrace
                    && self.diagnostic_ticket(artifact.kind).is_some()
                {
                    self.diagnostics_recent.status =
                        Some("Wait for the current diagnostics job to finish.".into());
                    return;
                }
                self.diagnostics_recent.status = None;
                self.open_diagnostic_artifact(&artifact, ctx);
            }
            Ok(Some(Selection::LogTimelineSources(paths))) => {
                self.diagnostics_recent.status = None;
                self.open_log_timeline_search(paths);
            }
            Ok(Some(Selection::LogTimelineBundle(path))) => {
                self.restore_log_timeline_bundle(path, ctx);
            }
            Ok(Some(Selection::OpenSavedLogTimeline(path))) => {
                self.diagnostics_recent.status = None;
                self.open_saved_log_timeline(path, ctx);
            }
            Ok(Some(Selection::ExcerptFolder(folder))) => {
                self.diagnostics_recent.status = None;
                let started = self.compare_saved_packet_captures(
                    packet_capture::SavedComparison::ExcerptFolder(folder),
                    ctx,
                );
                self.note_comparison_busy(started);
            }
            Ok(Some(Selection::ExcerptArchive(archive))) => {
                self.browse_packet_zip_destination(archive, ctx)
            }
            Ok(Some(Selection::ImportArchive { archive, parent })) => {
                self.diagnostics_recent.status = None;
                let started = self.compare_saved_packet_captures(
                    packet_capture::SavedComparison::ExcerptArchive { archive, parent },
                    ctx,
                );
                self.note_comparison_busy(started);
            }
            Ok(Some(Selection::ArchiveSaved(path))) => {
                self.diagnostics_recent.status =
                    Some(format!("Saved packet excerpt ZIP · {}", path.display()));
            }
            Ok(Some(Selection::Files(Pick::Baseline, before))) => {
                self.browse_diagnostic(before.paths[0].clone(), Pick::Candidate(before), ctx);
            }
            Ok(Some(Selection::Files(Pick::Candidate(before), after))) => {
                self.diagnostics_recent.status = None;
                self.compare_saved_diagnostics(&before, &after, ctx);
            }
            Ok(None) => self.diagnostics_recent.status = None,
            Err(error) => self.diagnostics_recent.status = Some(error),
        }
    }

    fn browse_diagnostic(&mut self, path: PathBuf, pick: Pick, ctx: &ComponentContext<Self>) {
        let Some(owner) = self.keyboard.hwnd().map(|hwnd| hwnd.0 as usize) else {
            return;
        };
        self.resolve_diagnostic_selection(ctx, move || {
            let stage = match &pick {
                Pick::Open => DiagnosticStage::Open,
                Pick::Baseline => DiagnosticStage::Baseline,
                Pick::Candidate(before) => DiagnosticStage::Candidate(before.kind),
            };
            let paths = file_picker::pick_paths(
                owner,
                file_picker::Purpose::OpenDiagnostic { path, stage },
            )?;
            if matches!(pick, Pick::Open) {
                return open_selection(paths);
            }
            Ok(picked_artifact(paths, stage)?.map(|artifact| Selection::Files(pick, artifact)))
        });
    }

    fn browse_log_timeline_sources(&mut self, path: PathBuf, ctx: &ComponentContext<Self>) {
        let Some(owner) = self.keyboard.hwnd().map(|hwnd| hwnd.0 as usize) else {
            return;
        };
        self.resolve_diagnostic_selection(ctx, move || {
            use w11term::ssh::health::log_snapshot::timeline_report::MAX_SOURCES;
            let paths =
                file_picker::pick_paths(owner, file_picker::Purpose::OpenLogTimelineSources(path))?;
            ensure!(
                paths.len() <= MAX_SOURCES && paths.iter().all(|path| path.is_absolute()),
                "Choose up to {MAX_SOURCES} saved SSH log snapshots with local filesystem paths"
            );
            Ok((!paths.is_empty()).then_some(Selection::LogTimelineSources(paths)))
        });
    }

    fn build_bookmark_timeline(&mut self, path: PathBuf, ctx: &ComponentContext<Self>) {
        if self.diagnostics_recent.file_picker.is_some() {
            return;
        }
        let Some(owner) = self.keyboard.hwnd().map(|hwnd| hwnd.0 as usize) else {
            return;
        };
        let sender = ctx.sender();
        let job = timeline_bundle_job::Job::new(timeline_bundle_job::Kind::BuildBookmarks)
            .with_updates(move |worker, progress| {
                sender.send(message(Action::BundleProgress(worker, progress)));
            });
        let worker = job.worker();
        self.resolve_diagnostic_selection(ctx, move || {
            let snapshots =
                file_picker::pick_paths(owner, file_picker::Purpose::OpenLogTimelineSources(path))?;
            if snapshots.is_empty() {
                return Ok(None);
            }
            let Some(destination) = file_picker::pick(owner, file_picker::Purpose::SshLogTimeline)?
            else {
                return Ok(None);
            };
            let report = bookmarked::build_reporting(
                &snapshots,
                &Store::user()?,
                worker.token(),
                |current, total| worker.observe(bundle::Progress::Verifying { current, total }),
            )?;
            transcript::save_with(&destination.path, false, |file| {
                report.write(BufWriter::new(file))?;
                worker
                    .observe(bundle::Progress::Publishing)
                    .map_err(io::Error::other)
            })?;
            Ok(Some(Selection::OpenSavedLogTimeline(destination.path)))
        });
        self.diagnostics_recent.bundle_job = Some(job);
    }

    fn restore_log_timeline_bundle(&mut self, archive: PathBuf, ctx: &ComponentContext<Self>) {
        if self.diagnostics_recent.file_picker.is_some() {
            return;
        }
        let Some(owner) = self.keyboard.hwnd().map(|hwnd| hwnd.0 as usize) else {
            return;
        };
        let sender = ctx.sender();
        let job = timeline_bundle_job::Job::new(timeline_bundle_job::Kind::Restore).with_updates(
            move |worker, progress| {
                sender.send(message(Action::BundleProgress(worker, progress)));
            },
        );
        let worker = job.worker();
        self.resolve_diagnostic_selection(ctx, move || {
            let purpose = file_picker::Purpose::RestoreLogTimelineBundle(archive.clone());
            let Some(parent) = file_picker::pick(owner, purpose)? else {
                return Ok(None);
            };
            let unpacked = bundle::unpack_in_parent_reporting(
                &archive,
                &parent.path,
                worker.token(),
                |progress| worker.observe(progress),
            )?;
            Ok(Some(Selection::OpenSavedLogTimeline(unpacked.report)))
        });
        self.diagnostics_recent.bundle_job = Some(job);
    }

    fn browse_packet_excerpts(&mut self, path: PathBuf, ctx: &ComponentContext<Self>) {
        let Some(owner) = self.keyboard.hwnd().map(|hwnd| hwnd.0 as usize) else {
            return;
        };
        self.resolve_diagnostic_selection(ctx, move || {
            let purpose = file_picker::Purpose::PacketExcerptFolder {
                path,
                mode: PacketExcerptFolderMode::Open,
            };
            Ok(file_picker::pick(owner, purpose)?
                .map(|folder| Selection::ExcerptFolder(folder.path)))
        });
    }

    fn browse_packet_zip_destination(&mut self, archive: PathBuf, ctx: &ComponentContext<Self>) {
        if self.packet_capture.pending.is_some() {
            self.note_comparison_busy(false);
            return;
        }
        let Some(owner) = self.keyboard.hwnd().map(|hwnd| hwnd.0 as usize) else {
            return;
        };
        self.resolve_diagnostic_selection(ctx, move || {
            let purpose = file_picker::Purpose::PacketExcerptFolder {
                path: archive.clone(),
                mode: PacketExcerptFolderMode::Import,
            };
            Ok(
                file_picker::pick(owner, purpose)?.map(|folder| Selection::ImportArchive {
                    archive,
                    parent: folder.path,
                }),
            )
        });
    }

    pub(super) fn browse_packet_zip_export(
        &mut self,
        artifact: &Artifact,
        ctx: &ComponentContext<Self>,
    ) {
        let Some((paths, folder)) = packet_archive_source(artifact) else {
            return;
        };
        let Some(owner) = self.keyboard.hwnd().map(|hwnd| hwnd.0 as usize) else {
            return;
        };
        let paths = paths.map(Path::to_path_buf);
        let purpose = file_picker::Purpose::SavePacketExcerptZip(folder.to_owned());
        self.resolve_diagnostic_selection(ctx, move || {
            let Some(destination) = file_picker::pick(owner, purpose)? else {
                return Ok(None);
            };
            PacketCaptureExcerptPair::pack_saved_pair(
                paths.each_ref().map(PathBuf::as_path),
                &destination.path,
            )?;
            Ok(Some(Selection::ArchiveSaved(destination.path)))
        });
    }

    fn resolve_diagnostic_selection(
        &mut self,
        ctx: &ComponentContext<Self>,
        resolve: impl FnOnce() -> Result<Option<Selection>> + Send + 'static,
    ) {
        let state = &mut self.diagnostics_recent;
        if state.file_picker.is_some() {
            return;
        }
        let ticket = Arc::new(());
        state.file_picker = Some(ticket.clone());
        state.status = None;
        let rejected = message(Action::Picked(
            ticket.clone(),
            Err("Diagnostic file selection unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |cancel| {
                let result = if cancel.is_cancelled() {
                    Ok(None)
                } else {
                    resolve().map_err(|error| format!("{error:#}"))
                };
                message(Action::Picked(ticket, result))
            },
            rejected,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_snapshot_headers_work_for_opening_and_comparison() -> Result<()> {
        let state = tempfile::tempdir()?;
        let path = state.path().join("renamed.log");
        std::fs::write(&path, b"w11term SSH log snapshot\n")?;
        for stage in [
            DiagnosticStage::Open,
            DiagnosticStage::Baseline,
            DiagnosticStage::Candidate(Kind::HealthLog),
        ] {
            let artifact = picked_artifact(vec![path.clone()], stage)?.unwrap();
            assert_eq!(artifact.kind, Kind::HealthLog);
        }
        Ok(())
    }

    #[test]
    fn recognizes_renamed_triage_batches_on_both_sides_but_rejects_mixed_inputs() -> Result<()> {
        let root = tempfile::tempdir()?;
        let path = root.path().join("incident.json");
        std::fs::write(
            &path,
            br#"{"kind":"w11term-linux-triage-batch","schema_version":1}"#,
        )?;
        let artifact = picked_artifact(vec![path.clone()], DiagnosticStage::Open)?.unwrap();
        assert_eq!(artifact.kind, Kind::TriageBatch);
        let baseline = picked_artifact(vec![path.clone()], DiagnosticStage::Baseline)?.unwrap();
        assert_eq!(baseline.kind, Kind::TriageBatch);
        assert_eq!(
            picked_artifact(
                vec![path.clone()],
                DiagnosticStage::Candidate(baseline.kind)
            )?
            .unwrap()
            .kind,
            Kind::TriageBatch
        );
        assert!(
            picked_artifact(vec![path], DiagnosticStage::Candidate(Kind::TriageReport)).is_err()
        );
        Ok(())
    }

    #[test]
    fn routes_file_types_and_validated_split_groups_to_their_viewers() {
        let root = std::path::absolute("saved diagnostics").unwrap();
        for (name, expected) in [
            ("cpu.FOLDED", Kind::CpuProfile),
            ("cpu.collapsed", Kind::CpuProfile),
            ("triage.json", Kind::TriageReport),
            ("comparison.W11TRIAGE", Kind::TriageComparisonBundle),
            ("captured panes.W11DIFF", Kind::FileComparison),
            ("comparison.W11DEPLOYMENT", Kind::DeploymentComparisonBundle),
            ("fleet.W11ROLLOUT", Kind::DeploymentSettingsPackage),
            ("network.PCAPNG", Kind::PacketCapture),
            ("network.cap", Kind::PacketCapture),
            ("trace.strace", Kind::SyscallTrace),
            ("run.94", Kind::SyscallTrace),
        ] {
            assert_eq!(artifact(vec![root.join(name)]).unwrap().kind, expected);
        }
        let split = vec![root.join("run.94"), root.join("run.12")];
        let picked = artifact(split.clone()).unwrap();
        assert_eq!(picked.kind, Kind::SyscallTrace);
        assert_eq!(picked.paths, split);

        for invalid in [
            vec![PathBuf::from("relative.folded")],
            vec![PathBuf::new()],
            vec![root.join("run.0")],
            vec![root.join("settings.toml")],
            vec![root.join("run.12"), root.join("other.13")],
            vec![root.join("run.12"), root.join("run.12")],
            vec![root.join("cpu.folded"), root.join("network.pcap")],
        ] {
            assert!(artifact(invalid.clone()).is_err(), "{invalid:?}");
        }
    }

    #[test]
    fn comparison_picker_validates_each_run_and_preserves_split_members() {
        let root = std::path::absolute("saved diagnostics").unwrap();
        let baseline = picked_artifact(
            vec![root.join("working.42"), root.join("working.43")],
            DiagnosticStage::Baseline,
        )
        .unwrap()
        .unwrap();
        assert_eq!(baseline.kind, Kind::SyscallTrace);
        let stage = DiagnosticStage::Candidate(baseline.kind);
        let failing = vec![root.join("failing.500"), root.join("failing.501")];
        assert_eq!(
            picked_artifact(failing.clone(), stage)
                .unwrap()
                .unwrap()
                .paths,
            failing
        );
        assert!(picked_artifact(Vec::new(), stage).unwrap().is_none());
        assert!(picked_artifact(vec![root.join("profile.folded")], stage).is_err());
        let packet = picked_artifact(vec![root.join("before.pcap")], DiagnosticStage::Baseline)
            .unwrap()
            .unwrap();
        assert_eq!(packet.kind, Kind::PacketCapture);
        let stage = DiagnosticStage::Candidate(packet.kind);
        assert_eq!(
            picked_artifact(vec![root.join("after.pcapng")], stage)
                .unwrap()
                .unwrap()
                .paths,
            [root.join("after.pcapng")]
        );
        assert!(picked_artifact(vec![root.join("profile.folded")], stage).is_err());
        assert!(
            picked_artifact(
                vec![root.join("after.pcap"), root.join("other.pcap")],
                stage
            )
            .is_err()
        );
    }
}
