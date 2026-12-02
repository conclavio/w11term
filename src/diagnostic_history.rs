use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs::{File, TryLockError},
    io::{ErrorKind, Read},
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

const MAX_RECENT: usize = 12;
const MAX_PINNED: usize = 12;
const MAX_COMPARISONS: usize = 8;
const MAX_COMPARISON_BYTES: usize = 256 * 1024;
const MAX_PATHS: usize = 256;
const MAX_ENTRY_BYTES: usize = 512 * 1024;
const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;
const LABEL: &str = "recent diagnostics files";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    TriageReport,
    TriageComparisonBundle,
    HealthSnapshot,
    HealthComparison,
    HealthHistory,
    HealthOomEvidence,
    HealthLog,
    HealthLogComparison,
    HealthLogTimeline,
    HealthHistoryComparison,
    HealthProcessHandles,
    HealthProcessMemory,
    HealthProcessMemoryHistory,
    HealthProcessMemoryHistoryComparison,
    HealthProcessMemoryComparison,
    HealthProcessStorageHistory,
    HealthProcessStorageComparison,
    CpuProfile,
    PacketCapture,
    SyscallTrace,
}

impl Kind {
    pub fn supports_comparison(self) -> bool {
        !matches!(
            self,
            Self::TriageComparisonBundle
                | Self::HealthComparison
                | Self::HealthHistoryComparison
                | Self::HealthProcessMemoryComparison
                | Self::HealthProcessMemoryHistoryComparison
                | Self::HealthProcessStorageComparison
                | Self::HealthLogComparison
                | Self::HealthLogTimeline
        )
    }

    pub(crate) fn max_paths(self) -> usize {
        if self == Self::SyscallTrace {
            MAX_PATHS
        } else {
            1
        }
    }

    fn valid_paths(self, paths: &[PathBuf]) -> bool {
        !paths.is_empty()
            && paths.len() <= self.max_paths()
            && paths.iter().all(|path| path.is_absolute())
    }

    fn accepts_report(self, paths: &[PathBuf], report: &Path) -> bool {
        matches!(
            self,
            Self::SyscallTrace | Self::CpuProfile | Self::PacketCapture
        ) && paths.len() == 1
            && report.is_absolute()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Artifact {
    pub kind: Kind,
    pub paths: Vec<PathBuf>,
}

impl Artifact {
    pub(crate) fn valid(&self) -> bool {
        self.kind.valid_paths(&self.paths)
    }

    /// The ordered paths of an exported Before/After pair in Diagnostics history.
    pub fn packet_excerpt_pair(&self) -> Option<[&Path; 2]> {
        if let (Kind::PacketCapture, [before, after]) = (self.kind, self.paths.as_slice())
            && before != after
            && before.is_absolute()
            && after.is_absolute()
        {
            Some([before.as_path(), after.as_path()])
        } else {
            None
        }
    }

    fn valid_for_history(&self) -> bool {
        self.valid() || self.packet_excerpt_pair().is_some()
    }
}

#[derive(Serialize, Deserialize)]
pub struct Catalog {
    version: u8,
    pub entries: Vec<Entry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub comparisons: Vec<SavedComparison>,
}

impl Default for Catalog {
    fn default() -> Self {
        Self {
            version: 1,
            entries: Vec::new(),
            comparisons: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedComparison {
    pub kind: Kind,
    pub sides: [Vec<PathBuf>; 2],
    #[serde(default)]
    pub capture_reports: [Option<PathBuf>; 2],
}

impl SavedComparison {
    pub fn same_sources(&self, other: &Self) -> bool {
        self.kind == other.kind && self.sides == other.sides
    }

    fn valid(&self) -> bool {
        self.kind.supports_comparison()
            && self.sides[0] != self.sides[1]
            && self
                .sides
                .iter()
                .zip(&self.capture_reports)
                .all(|(paths, report)| {
                    self.kind.valid_paths(paths)
                        && report
                            .as_deref()
                            .is_none_or(|report| self.kind.accepts_report(paths, report))
                })
    }
}

pub enum Edit {
    Load,
    Remember(Artifact, Option<PathBuf>),
    Pin(Artifact, bool),
    Forget(Artifact),
    RememberComparison(Kind, [Vec<PathBuf>; 2]),
    ForgetComparison(SavedComparison),
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    #[serde(flatten)]
    pub artifact: Artifact,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pinned: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capture_report: Option<PathBuf>,
}

impl Entry {
    fn valid(&self) -> bool {
        self.artifact.valid_for_history()
            && self.capture_report.as_ref().is_none_or(|path| {
                self.artifact
                    .kind
                    .accepts_report(&self.artifact.paths, path)
            })
    }

    fn size(&self) -> Result<usize> {
        let bytes = if self.capture_report.is_some() {
            serde_json::to_vec_pretty(self)?
        } else {
            serde_json::to_vec_pretty(&self.artifact)?
        };
        Ok(bytes.len())
    }
}

fn pinned_count(entries: &[Entry]) -> usize {
    entries.iter().take_while(|entry| entry.pinned).count()
}

pub struct Store {
    path: PathBuf,
}

impl Store {
    pub fn user() -> Result<Self> {
        Ok(Self {
            path: crate::keys::data_dir()?.join("recent-diagnostics.json"),
        })
    }

    fn load(&self) -> Result<Catalog> {
        let file = match File::open(&self.path) {
            Ok(file) => file,
            Err(error) if error.kind() == ErrorKind::NotFound => {
                return Ok(Catalog::default());
            }
            Err(error) => return Err(error).context("Opening recent diagnostics files"),
        };
        let mut bytes = Vec::new();
        file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() as u64 <= MAX_FILE_BYTES,
            "Recent diagnostics file is too large"
        );
        let catalog: Catalog =
            serde_json::from_slice(&bytes).context("Reading recent diagnostics files")?;
        let pinned = pinned_count(&catalog.entries);
        let recent = &catalog.entries[pinned..];
        ensure!(
            catalog.version == 1
                && pinned <= MAX_PINNED
                && recent.len() <= MAX_RECENT
                && recent.iter().all(|entry| !entry.pinned)
                && catalog.entries.iter().all(Entry::valid)
                && catalog.comparisons.len() <= MAX_COMPARISONS
                && catalog.comparisons.iter().all(SavedComparison::valid),
            "Recent diagnostics file has invalid entries",
        );
        for entry in &catalog.entries {
            ensure!(
                entry.size()? <= MAX_ENTRY_BYTES,
                "Recent diagnostics file has an oversized entry",
            );
        }
        for comparison in &catalog.comparisons {
            ensure!(
                serde_json::to_vec_pretty(comparison)?.len() <= MAX_COMPARISON_BYTES,
                "Recent diagnostics file has an oversized comparison"
            );
        }
        Ok(catalog)
    }

    pub fn list(&self) -> Result<Vec<Entry>> {
        Ok(self.load()?.entries)
    }

    pub fn remember(&self, artifact: &Artifact) -> Result<Vec<Entry>> {
        self.remember_with_report(artifact, None)
    }

    pub fn remember_with_report(
        &self,
        artifact: &Artifact,
        capture_report: Option<&Path>,
    ) -> Result<Vec<Entry>> {
        self.apply(Edit::Remember(
            artifact.clone(),
            capture_report.map(Path::to_path_buf),
        ))
        .map(|catalog| catalog.entries)
    }

    pub fn set_pinned(&self, artifact: &Artifact, pin: bool) -> Result<Vec<Entry>> {
        self.apply(Edit::Pin(artifact.clone(), pin))
            .map(|catalog| catalog.entries)
    }

    pub fn forget(&self, artifact: &Artifact) -> Result<Vec<Entry>> {
        self.apply(Edit::Forget(artifact.clone()))
            .map(|catalog| catalog.entries)
    }

    pub fn apply(&self, edit: Edit) -> Result<Catalog> {
        if matches!(edit, Edit::Load) {
            return self.load();
        }
        self.update(|catalog| {
            let entries = &mut catalog.entries;
            match &edit {
                Edit::Load => unreachable!(),
                Edit::Remember(artifact, report) => {
                    Self::remember_entry(entries, artifact, report.as_deref())
                }
                Edit::Pin(artifact, pin) => Self::pin_entry(entries, artifact, *pin),
                Edit::Forget(artifact) => {
                    entries.retain(|entry| entry.artifact != *artifact);
                    Ok(())
                }
                Edit::RememberComparison(kind, sides) => {
                    Self::remember_comparison(catalog, *kind, sides)
                }
                Edit::ForgetComparison(comparison) => {
                    catalog
                        .comparisons
                        .retain(|entry| !entry.same_sources(comparison));
                    Ok(())
                }
            }
        })
    }

    fn remember_entry(
        entries: &mut Vec<Entry>,
        artifact: &Artifact,
        capture_report: Option<&Path>,
    ) -> Result<()> {
        ensure!(
            artifact.valid_for_history(),
            "Recent diagnostics requires a valid set of absolute artifact paths"
        );
        let index = entries.iter().position(|entry| entry.artifact == *artifact);
        let previous = index.map(|index| &entries[index]);
        let entry = Entry {
            artifact: artifact.clone(),
            pinned: previous.is_some_and(|entry| entry.pinned),
            capture_report: capture_report
                .map(Path::to_path_buf)
                .or_else(|| previous.and_then(|entry| entry.capture_report.clone())),
        };
        ensure!(
            entry.valid(),
            "A remembered capture report requires an absolute path and one trace, CPU profile, or packet capture"
        );
        ensure!(
            entry.size()? <= MAX_ENTRY_BYTES,
            "The artifact has too many path bytes to remember"
        );
        if let Some(index) = index {
            if entry.pinned {
                entries[index] = entry;
                return Ok(());
            }
            entries.remove(index);
        }
        let pinned = pinned_count(entries);
        entries.insert(pinned, entry);
        entries.truncate(pinned + MAX_RECENT);
        Ok(())
    }

    fn pin_entry(entries: &mut Vec<Entry>, artifact: &Artifact, pin: bool) -> Result<()> {
        let index = entries
            .iter()
            .position(|entry| entry.artifact == *artifact)
            .context("The diagnostic artifact is no longer in the list")?;
        if entries[index].pinned == pin {
            return Ok(());
        }
        ensure!(
            !pin || pinned_count(entries) < MAX_PINNED,
            "Unpin a diagnostic artifact before pinning another",
        );
        let mut entry = entries.remove(index);
        entry.pinned = pin;
        ensure!(
            entry.size()? <= MAX_ENTRY_BYTES,
            "The artifact has too many path bytes to pin"
        );
        let index = if pin { 0 } else { pinned_count(entries) };
        entries.insert(index, entry);
        entries.truncate(pinned_count(entries) + MAX_RECENT);
        Ok(())
    }

    fn remember_comparison(
        catalog: &mut Catalog,
        kind: Kind,
        sides: &[Vec<PathBuf>; 2],
    ) -> Result<()> {
        let previous = catalog
            .comparisons
            .iter()
            .position(|entry| entry.kind == kind && entry.sides == *sides);
        let capture_reports = std::array::from_fn(|side| {
            catalog
                .entries
                .iter()
                .find(|entry| entry.artifact.kind == kind && entry.artifact.paths == sides[side])
                .and_then(|entry| entry.capture_report.clone())
                .or_else(|| {
                    previous
                        .and_then(|index| catalog.comparisons[index].capture_reports[side].clone())
                })
        });
        let entry = SavedComparison {
            kind,
            sides: sides.clone(),
            capture_reports,
        };
        ensure!(
            entry.valid(),
            "A remembered comparison needs two distinct source sets with absolute paths"
        );
        ensure!(
            serde_json::to_vec_pretty(&entry)?.len() <= MAX_COMPARISON_BYTES,
            "The comparison has too many path bytes to remember"
        );
        if let Some(index) = previous {
            catalog.comparisons.remove(index);
        }
        catalog.comparisons.insert(0, entry);
        catalog.comparisons.truncate(MAX_COMPARISONS);
        Ok(())
    }

    fn update(&self, change: impl Fn(&mut Catalog) -> Result<()>) -> Result<Catalog> {
        // Two open windows can finish captures together. Retry contention
        // briefly, and always read the catalog under the write lock.
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let result = crate::stored_json::update(&self.path, LABEL, || {
                let mut catalog = self.load()?;
                change(&mut catalog)?;
                Ok(catalog)
            });
            match result {
                Err(error)
                    if Instant::now() < deadline
                        && matches!(
                            error.downcast_ref::<TryLockError>(),
                            Some(TryLockError::WouldBlock)
                        ) =>
                {
                    thread::sleep(Duration::from_millis(25));
                }
                result => return result,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembers_whole_trace_sets_and_forgets_only_history() {
        let dir = tempfile::tempdir().unwrap();
        let open = || Store {
            path: dir.path().join("history.json"),
        };
        let first = dir.path().join("run.22");
        let second = dir.path().join("run.21");
        std::fs::write(&first, b"trace").unwrap();
        let artifact = Artifact {
            kind: Kind::SyscallTrace,
            paths: vec![first.clone(), second],
        };
        assert!(open().list().unwrap().is_empty());
        open().remember(&artifact).unwrap();
        open().remember(&artifact).unwrap();
        let entries = open().list().unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].artifact, artifact);
        open().forget(&artifact).unwrap();
        assert!(open().list().unwrap().is_empty());
        assert_eq!(std::fs::read(first).unwrap(), b"trace");
    }

    #[test]
    fn remembers_both_orders_and_every_part_of_a_split_comparison() {
        let dir = tempfile::tempdir().unwrap();
        let open = || Store {
            path: dir.path().join("history.json"),
        };
        let sides = [
            vec![dir.path().join("working.22"), dir.path().join("working.21")],
            vec![dir.path().join("failing.42"), dir.path().join("failing.41")],
        ];
        let reversed = [sides[1].clone(), sides[0].clone()];
        for pair in [&sides, &reversed, &sides] {
            open()
                .apply(Edit::RememberComparison(Kind::SyscallTrace, pair.clone()))
                .unwrap();
        }
        let catalog = open().apply(Edit::Load).unwrap();
        assert_eq!(catalog.comparisons.len(), 2);
        assert_eq!(catalog.comparisons[0].sides, sides);
        assert_eq!(catalog.comparisons[1].sides, reversed);
        assert!(
            open()
                .apply(Edit::RememberComparison(Kind::CpuProfile, sides))
                .is_err()
        );
    }

    #[test]
    fn saved_comparison_retains_verified_report_paths_without_file_history() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store {
            path: dir.path().join("history.json"),
        };
        let sides = [
            vec![dir.path().join("before.folded")],
            vec![dir.path().join("after.folded")],
        ];
        let kind = Kind::CpuProfile;
        let before = Artifact {
            kind,
            paths: sides[0].clone(),
        };
        let after = Artifact {
            kind,
            paths: sides[1].clone(),
        };
        let report = dir.path().join("before.json");
        store.remember_with_report(&before, Some(&report)).unwrap();
        store.remember(&after).unwrap();
        store
            .apply(Edit::RememberComparison(kind, sides.clone()))
            .unwrap();
        store.forget(&before).unwrap();

        let catalog = store.apply(Edit::RememberComparison(kind, sides)).unwrap();
        assert_eq!(catalog.comparisons.len(), 1);
        assert_eq!(catalog.comparisons[0].capture_reports, [Some(report), None]);
        let catalog = store
            .apply(Edit::ForgetComparison(catalog.comparisons[0].clone()))
            .unwrap();
        assert!(catalog.comparisons.is_empty());
        assert_eq!(catalog.entries.len(), 1);
        assert_eq!(catalog.entries[0].artifact, after);
    }

    #[test]
    fn packet_excerpt_pairs_round_trip_in_comparison_order() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store {
            path: dir.path().join("history.json"),
        };
        let before = dir.path().join("before.pcap");
        let after = dir.path().join("after.pcapng");
        let pair = Artifact {
            kind: Kind::PacketCapture,
            paths: vec![before.clone(), after.clone()],
        };
        assert!(!pair.valid()); // The launch and control flags still accept one capture per side.
        store.remember(&pair).unwrap();
        store.set_pinned(&pair, true).unwrap();
        store.remember(&pair).unwrap();
        let entries = store.list().unwrap();
        assert_eq!(entries.len(), 1);
        assert!(entries[0].pinned);
        assert_eq!(
            entries[0].artifact.packet_excerpt_pair(),
            Some([before.as_path(), after.as_path()])
        );
        assert!(store.remember_with_report(&pair, Some(&before)).is_err());
        for paths in [
            vec![before.clone(), before.clone()],
            vec![before.clone(), PathBuf::from("relative.pcap")],
            vec![before.clone(), after, dir.path().join("third.pcap")],
        ] {
            assert!(
                store
                    .remember(&Artifact {
                        paths,
                        ..pair.clone()
                    })
                    .is_err()
            );
        }
        assert_eq!(store.list().unwrap(), entries);
    }

    #[test]
    fn remembers_new_report_paths_without_moving_a_pinned_trace() {
        let dir = tempfile::tempdir().unwrap();
        let history = dir.path().join("history.json");
        let store = Store {
            path: history.clone(),
        };
        let trace = Artifact {
            kind: Kind::SyscallTrace,
            paths: vec![dir.path().join("work.strace")],
        };
        let report = dir.path().join("work.json");
        let replacement = dir.path().join("verified again.json");
        store.remember_with_report(&trace, Some(&report)).unwrap();
        store.set_pinned(&trace, true).unwrap();
        store
            .remember_with_report(&trace, Some(&replacement))
            .unwrap();
        store.remember(&trace).unwrap();
        let entries = (Store { path: history }).list().unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].artifact, trace);
        assert!(entries[0].pinned);
        assert_eq!(entries[0].capture_report, Some(replacement));

        let split = Artifact {
            kind: Kind::SyscallTrace,
            paths: vec![report.clone(), dir.path().join("other.2")],
        };
        let triage = Artifact {
            kind: Kind::TriageReport,
            paths: vec![dir.path().join("triage.json")],
        };
        assert!(store.remember_with_report(&split, Some(&report)).is_err());
        assert!(store.remember_with_report(&triage, Some(&report)).is_err());
        assert!(
            store
                .remember_with_report(&trace, Some(Path::new("relative.json")))
                .is_err()
        );
    }

    #[test]
    fn a_cpu_profile_reopen_preserves_newer_report_associations() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store {
            path: dir.path().join("history.json"),
        };
        let profile = Artifact {
            kind: Kind::CpuProfile,
            paths: vec![dir.path().join("profile.folded")],
        };
        let previous = dir.path().join("previous.json");
        let replacement = dir.path().join("replacement.json");
        store
            .remember_with_report(&profile, Some(&previous))
            .unwrap();
        store
            .remember_with_report(&profile, Some(&replacement))
            .unwrap();
        let reopened = store.remember(&profile).unwrap();
        assert_eq!(reopened[0].capture_report, Some(replacement));
    }

    #[test]
    fn simultaneous_windows_keep_entries_from_both_writers() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.json");
        let artifacts = ["worker.folded", "after.folded"].map(|name| Artifact {
            kind: Kind::CpuProfile,
            paths: vec![dir.path().join(name)],
        });
        let barrier = std::sync::Barrier::new(2);
        thread::scope(|scope| {
            let handles = artifacts.each_ref().map(|artifact| {
                let store = Store { path: path.clone() };
                let barrier = &barrier;
                scope.spawn(move || {
                    barrier.wait();
                    store.remember(artifact).unwrap();
                })
            });
            for handle in handles {
                handle.join().unwrap();
            }
        });
        let entries = (Store { path }).list().unwrap();
        assert_eq!(entries.len(), 2);
        assert!(
            artifacts
                .iter()
                .all(|artifact| entries.iter().any(|entry| entry.artifact == *artifact))
        );
    }

    #[test]
    fn history_waits_for_a_temporarily_busy_writer() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.json");
        let lock = File::create(path.with_extension("lock")).unwrap();
        lock.lock().unwrap();
        let store = Store { path };
        let artifact = Artifact {
            kind: Kind::CpuProfile,
            paths: vec![dir.path().join("after.folded")],
        };
        thread::scope(|scope| {
            let (started, waiting) = std::sync::mpsc::channel();
            let (store, artifact) = (&store, &artifact);
            let writer = scope.spawn(move || {
                started.send(()).unwrap();
                store.remember(artifact)
            });
            waiting.recv().unwrap();
            // Model the interval that a slow sync or scheduler stall can
            // keep a previous writer's lock held.
            thread::sleep(Duration::from_secs(1));
            lock.unlock().unwrap();
            writer.join().unwrap().unwrap();
        });
        assert_eq!(store.list().unwrap()[0].artifact, artifact);
    }

    #[test]
    fn legacy_entries_can_be_pinned_and_survive_recent_eviction() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store {
            path: dir.path().join("history.json"),
        };
        let baseline = Artifact {
            kind: Kind::CpuProfile,
            paths: vec![dir.path().join("baseline.folded")],
        };
        std::fs::write(
            &store.path,
            serde_json::to_vec(&serde_json::json!({"version":1,"entries":[&baseline]})).unwrap(),
        )
        .unwrap();
        assert!(!store.list().unwrap()[0].pinned);
        store.set_pinned(&baseline, true).unwrap();
        for index in 0..=MAX_RECENT {
            store
                .remember(&Artifact {
                    kind: Kind::CpuProfile,
                    paths: vec![dir.path().join(format!("{index}.folded"))],
                })
                .unwrap();
        }
        let entries = store.remember(&baseline).unwrap();
        assert_eq!(entries.len(), MAX_RECENT + 1);
        assert_eq!(entries[0].artifact, baseline);
        assert!(entries[0].pinned);
        assert_eq!(pinned_count(&entries), 1);
        assert!(entries[1..].iter().all(|entry| !entry.pinned));
        assert!(
            !entries
                .iter()
                .any(|entry| entry.artifact.paths[0].ends_with("0.folded"))
        );

        let entries = store.set_pinned(&baseline, false).unwrap();
        assert_eq!(entries.len(), MAX_RECENT);
        assert_eq!(entries[0].artifact, baseline);
        assert_eq!(pinned_count(&entries), 0);
    }
}
