use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{ErrorKind, Read},
    path::{Path, PathBuf},
};

mod path_aliases;
use path_aliases::PathAliases;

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
    FileComparison,
    TriageReport,
    TriageComparisonBundle,
    TriageBatch,
    HealthSnapshot,
    DockerUsageSnapshot,
    DockerUsageArchive,
    DockerUsageRecording,
    DockerUsageRecordingArchive,
    GroupHealthReport,
    GroupHealthRolloutSetup,
    GroupHealthCheck,
    GroupHealthWatch,
    GroupHealthWatchComparison,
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
    DeploymentEvidence,
    DeploymentComparisonBundle,
    DeploymentSettingsPackage,
}

impl Kind {
    pub fn supports_comparison(self) -> bool {
        !matches!(
            self,
            Self::FileComparison
                | Self::TriageComparisonBundle
                | Self::TriageBatch
                | Self::DockerUsageArchive
                | Self::DockerUsageRecordingArchive
                | Self::DeploymentComparisonBundle
                | Self::HealthComparison
                | Self::GroupHealthRolloutSetup
                | Self::GroupHealthWatchComparison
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

    fn same_files(&self, other: &Self, aliases: &mut PathAliases) -> bool {
        self.kind == other.kind && aliases.same(&self.paths, &other.paths)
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

impl Catalog {
    fn collapse_aliases(&mut self, aliases: &mut PathAliases) -> Result<()> {
        let mut entries: Vec<Entry> = Vec::with_capacity(self.entries.len());
        for entry in self.entries.drain(..) {
            if let Some(previous) = entries
                .iter_mut()
                .find(|previous| previous.artifact.same_files(&entry.artifact, aliases))
            {
                if previous.capture_report.is_none() && entry.capture_report.is_some() {
                    previous.capture_report = entry.capture_report;
                    if previous.size()? > MAX_ENTRY_BYTES {
                        previous.capture_report = None;
                    }
                }
            } else {
                entries.push(entry);
            }
        }
        self.entries = entries;

        let mut comparisons: Vec<SavedComparison> = Vec::with_capacity(self.comparisons.len());
        for comparison in self.comparisons.drain(..) {
            if let Some(previous) = comparisons
                .iter_mut()
                .find(|previous| previous.same_files(comparison.kind, &comparison.sides, aliases))
            {
                for (side, duplicate) in comparison.capture_reports.into_iter().enumerate() {
                    if previous.capture_reports[side].is_none() && duplicate.is_some() {
                        previous.capture_reports[side] = duplicate;
                        if previous.size()? > MAX_COMPARISON_BYTES {
                            previous.capture_reports[side] = None;
                        }
                    }
                }
            } else {
                comparisons.push(comparison);
            }
        }
        self.comparisons = comparisons;
        Ok(())
    }

    fn refresh_comparison_reports(&mut self, aliases: &mut PathAliases) {
        for comparison in &mut self.comparisons {
            for (paths, report) in comparison.sides.iter().zip(&mut comparison.capture_reports) {
                if let Some(current) =
                    matching_report(&self.entries, comparison.kind, paths, aliases)
                {
                    *report = Some(current.to_path_buf());
                }
            }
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

    fn same_files(&self, kind: Kind, sides: &[Vec<PathBuf>; 2], aliases: &mut PathAliases) -> bool {
        self.kind == kind
            && self
                .sides
                .iter()
                .zip(sides)
                .all(|(previous, current)| aliases.same(previous, current))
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

    fn size(&self) -> Result<usize> {
        Ok(serde_json::to_vec_pretty(self)?.len())
    }
}

pub enum Edit {
    Load,
    Remember(Artifact, Option<PathBuf>),
    /// Records newly saved capture bytes and their optional verified report, discarding old receipts.
    RememberCapture(Kind, PathBuf, Option<PathBuf>),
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

fn matching_report<'a>(
    entries: &'a [Entry],
    kind: Kind,
    paths: &[PathBuf],
    aliases: &mut PathAliases,
) -> Option<&'a Path> {
    entries.iter().find_map(|entry| {
        let report = entry.capture_report.as_deref()?;
        (entry.artifact.kind == kind && aliases.same(&entry.artifact.paths, paths))
            .then_some(report)
    })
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

    fn load(&self, aliases: &mut PathAliases) -> Result<Catalog> {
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
        let mut catalog: Catalog =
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
                comparison.size()? <= MAX_COMPARISON_BYTES,
                "Recent diagnostics file has an oversized comparison"
            );
        }
        catalog.collapse_aliases(aliases)?;
        Ok(catalog)
    }

    pub fn list(&self) -> Result<Vec<Entry>> {
        Ok(self.load(&mut PathAliases::default())?.entries)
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
        let mut aliases = PathAliases::default();
        let mut catalog = if matches!(edit, Edit::Load) {
            self.load(&mut aliases)?
        } else {
            self.update(&mut aliases, |catalog, aliases| {
                let entries = &mut catalog.entries;
                match &edit {
                    Edit::Load => unreachable!(),
                    Edit::Remember(artifact, report) => {
                        Self::remember_entry(entries, artifact, report.as_deref(), aliases)
                    }
                    Edit::RememberCapture(kind, path, capture_report) => {
                        let artifact = Artifact {
                            kind: *kind,
                            paths: vec![path.clone()],
                        };
                        if let Some(entry) = entries
                            .iter_mut()
                            .find(|entry| entry.artifact.same_files(&artifact, aliases))
                        {
                            entry.capture_report = None;
                        }
                        for comparison in catalog
                            .comparisons
                            .iter_mut()
                            .filter(|comparison| comparison.kind == *kind)
                        {
                            for (paths, report) in
                                comparison.sides.iter().zip(&mut comparison.capture_reports)
                            {
                                if report.is_some() && aliases.same(paths, &artifact.paths) {
                                    *report = None;
                                }
                            }
                        }
                        Self::remember_entry(entries, &artifact, capture_report.as_deref(), aliases)
                    }
                    Edit::Pin(artifact, pin) => Self::pin_entry(entries, artifact, *pin, aliases),
                    Edit::Forget(artifact) => {
                        entries.retain(|entry| !entry.artifact.same_files(artifact, aliases));
                        Ok(())
                    }
                    Edit::RememberComparison(kind, sides) => {
                        Self::remember_comparison(catalog, *kind, sides, aliases)
                    }
                    Edit::ForgetComparison(comparison) => {
                        catalog.comparisons.retain(|entry| {
                            !entry.same_files(comparison.kind, &comparison.sides, aliases)
                        });
                        Ok(())
                    }
                }
            })?
        };
        // Prefer current receipts when reopening a comparison, without replacing its saved fallback.
        catalog.refresh_comparison_reports(&mut aliases);
        Ok(catalog)
    }

    fn remember_entry(
        entries: &mut Vec<Entry>,
        artifact: &Artifact,
        capture_report: Option<&Path>,
        aliases: &mut PathAliases,
    ) -> Result<()> {
        ensure!(
            artifact.valid_for_history(),
            "Recent diagnostics requires a valid set of absolute artifact paths"
        );
        let index = entries
            .iter()
            .position(|entry| entry.artifact.same_files(artifact, aliases));
        let previous = index.map(|index| &entries[index]);
        let entry = Entry {
            artifact: previous.map_or_else(|| artifact.clone(), |entry| entry.artifact.clone()),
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

    fn pin_entry(
        entries: &mut Vec<Entry>,
        artifact: &Artifact,
        pin: bool,
        aliases: &mut PathAliases,
    ) -> Result<()> {
        let index = entries
            .iter()
            .position(|entry| entry.artifact.same_files(artifact, aliases))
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
        aliases: &mut PathAliases,
    ) -> Result<()> {
        ensure!(
            kind.supports_comparison()
                && sides.iter().all(|paths| kind.valid_paths(paths))
                && !aliases.same(&sides[0], &sides[1]),
            "A remembered comparison needs two distinct source sets with absolute paths"
        );
        let previous = catalog
            .comparisons
            .iter()
            .position(|entry| entry.same_files(kind, sides, aliases));
        let capture_reports = std::array::from_fn(|side| {
            matching_report(&catalog.entries, kind, &sides[side], aliases)
                .map(Path::to_path_buf)
                .or_else(|| {
                    previous
                        .and_then(|index| catalog.comparisons[index].capture_reports[side].clone())
                })
        });
        let entry = SavedComparison {
            kind,
            sides: previous.map_or_else(
                || sides.clone(),
                |index| catalog.comparisons[index].sides.clone(),
            ),
            capture_reports,
        };
        ensure!(
            entry.size()? <= MAX_COMPARISON_BYTES,
            "The comparison has too many path bytes to remember"
        );
        if let Some(index) = previous {
            catalog.comparisons.remove(index);
        }
        catalog.comparisons.insert(0, entry);
        catalog.comparisons.truncate(MAX_COMPARISONS);
        Ok(())
    }

    fn update(
        &self,
        aliases: &mut PathAliases,
        change: impl FnOnce(&mut Catalog, &mut PathAliases) -> Result<()>,
    ) -> Result<Catalog> {
        // The diagnostics worker consumes each edit once. A slow flush in
        // another window must not discard the next edit in this queue.
        crate::stored_json::update_waiting(&self.path, LABEL, || {
            let mut catalog = self.load(aliases)?;
            change(&mut catalog, aliases)?;
            Ok(catalog)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{thread, time::Duration};

    fn diagnostic_file(directory: &Path, name: &str) -> (PathBuf, PathBuf) {
        let path = directory.join(name);
        std::fs::write(&path, b"saved diagnostic").unwrap();
        let normalized = std::fs::canonicalize(&path).unwrap();
        let alias = if normalized == path {
            PathBuf::from(normalized.to_str().unwrap().strip_prefix(r"\\?\").unwrap())
        } else {
            normalized
        };
        assert_ne!(path, alias);
        (path, alias)
    }

    #[test]
    fn aliases_share_one_recent_slot_and_keep_the_existing_pin_and_report() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store {
            path: dir.path().join("history.json"),
        };
        let (path, alias) = diagnostic_file(dir.path(), "profile recording.folded");
        let [artifact, alias] = [path.clone(), alias].map(|path| Artifact {
            kind: Kind::CpuProfile,
            paths: vec![path],
        });
        let report = dir.path().join("verified report.json");
        let unrelated = (0..MAX_RECENT - 1)
            .map(|index| Artifact {
                kind: Kind::CpuProfile,
                paths: vec![dir.path().join(format!("missing snapshot {index}.folded"))],
            })
            .collect::<Vec<_>>();
        store
            .remember_with_report(&artifact, Some(&report))
            .unwrap();
        for entry in &unrelated {
            store.remember(entry).unwrap();
        }

        let recent = store.remember(&alias).unwrap();
        assert_eq!(recent.len(), MAX_RECENT);
        assert_eq!(recent[0].artifact, artifact);
        assert_eq!(recent[0].capture_report.as_ref(), Some(&report));
        assert_eq!(recent.last().unwrap().artifact, unrelated[0]);

        store.set_pinned(&alias, true).unwrap();
        let recent = store.remember(&alias).unwrap();
        assert!(recent[0].pinned);
        assert_eq!(recent[0].artifact, artifact);
        assert_eq!(recent[0].capture_report, Some(report));
        assert_eq!(store.forget(&alias).unwrap().len(), MAX_RECENT - 1);
        assert!(path.is_file());
    }

    #[test]
    fn recapture_clears_aliased_report_links_and_keeps_pins_and_comparison_order() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store {
            path: dir.path().join("history.json"),
        };
        let (path, alias) = diagnostic_file(dir.path(), "before.strace");
        let (other_path, _) = diagnostic_file(dir.path(), "after.strace");
        let kind = Kind::SyscallTrace;
        let [before, after] = [path.clone(), other_path].map(|path| Artifact {
            kind,
            paths: vec![path],
        });
        let old_report = dir.path().join("before-report.json");
        let other_report = dir.path().join("after-report.json");
        std::fs::write(&old_report, b"previous receipt").unwrap();
        store
            .remember_with_report(&before, Some(&old_report))
            .unwrap();
        store
            .remember_with_report(&after, Some(&other_report))
            .unwrap();
        store.set_pinned(&before, true).unwrap();

        let sides = [vec![alias.clone()], after.paths.clone()];
        let reversed = [sides[1].clone(), sides[0].clone()];
        let catalog = store
            .apply(Edit::RememberComparison(kind, sides.clone()))
            .unwrap();
        assert_eq!(
            catalog.comparisons[0].capture_reports,
            [Some(old_report.clone()), Some(other_report.clone())]
        );
        store
            .apply(Edit::RememberComparison(kind, reversed.clone()))
            .unwrap();

        std::fs::remove_file(&path).unwrap();
        std::fs::write(&path, b"new capture bytes").unwrap();
        store
            .apply(Edit::RememberCapture(kind, alias, None))
            .unwrap();
        store.remember(&before).unwrap();

        let catalog = store.apply(Edit::Load).unwrap();
        assert_eq!(catalog.entries.len(), 2);
        assert_eq!(catalog.entries[0].artifact, before);
        assert!(catalog.entries[0].pinned);
        assert_eq!(catalog.entries[0].capture_report, None);
        assert_eq!(
            catalog.entries[1].capture_report,
            Some(other_report.clone())
        );
        assert_eq!(catalog.comparisons.len(), 2);
        assert_eq!(catalog.comparisons[0].sides, reversed);
        assert_eq!(
            catalog.comparisons[0].capture_reports,
            [Some(other_report.clone()), None]
        );
        assert_eq!(catalog.comparisons[1].sides, sides);
        assert_eq!(
            catalog.comparisons[1].capture_reports,
            [None, Some(other_report)]
        );
        assert_eq!(std::fs::read(&old_report).unwrap(), b"previous receipt");
    }

    #[test]
    fn recapture_with_report_replaces_aliased_receipt_and_clears_comparison_fallback() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store {
            path: dir.path().join("history.json"),
        };
        let (path, alias) = diagnostic_file(dir.path(), "capture.pcap");
        let kind = Kind::PacketCapture;
        let capture = Artifact {
            kind,
            paths: vec![path],
        };
        let old_report = dir.path().join("old.json");
        let new_report = dir.path().join("new.json");
        store
            .remember_with_report(&capture, Some(&old_report))
            .unwrap();
        let sides = [capture.paths.clone(), vec![dir.path().join("other.pcap")]];
        let original = store.apply(Edit::RememberComparison(kind, sides)).unwrap();
        assert_eq!(
            original.comparisons[0].capture_reports,
            [Some(old_report), None]
        );

        store
            .apply(Edit::RememberCapture(kind, alias, Some(new_report.clone())))
            .unwrap();
        let catalog = store.apply(Edit::Load).unwrap();
        assert_eq!(catalog.entries.len(), 1);
        assert_eq!(catalog.entries[0].artifact, capture);
        assert_eq!(
            catalog.entries[0].capture_report.as_ref(),
            Some(&new_report)
        );
        assert_eq!(
            catalog.comparisons[0].capture_reports,
            [Some(new_report), None]
        );

        // Without the current receipt the saved comparison must not resurrect the old one.
        store.forget(&capture).unwrap();
        let catalog = store.apply(Edit::Load).unwrap();
        assert_eq!(catalog.comparisons[0].capture_reports, [None, None]);
    }

    #[test]
    fn legacy_aliases_merge_with_reports_and_keep_before_after_order() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store {
            path: dir.path().join("history.json"),
        };
        let (before, before_alias) = diagnostic_file(dir.path(), "before profile.folded");
        let (after, after_alias) = diagnostic_file(dir.path(), "after profile.folded");
        let sides = [vec![before], vec![after]];
        let aliased_sides = [vec![before_alias], vec![after_alias]];
        let reversed = [sides[1].clone(), sides[0].clone()];
        let kind = Kind::CpuProfile;
        let before_report = dir.path().join("before profile report.json");
        let after_report = dir.path().join("after profile report.json");
        let entry = |paths: Vec<PathBuf>, pinned, capture_report| Entry {
            artifact: Artifact { kind, paths },
            pinned,
            capture_report,
        };
        let comparison = |sides, capture_reports| SavedComparison {
            kind,
            sides,
            capture_reports,
        };
        let saved = Catalog {
            version: 1,
            entries: vec![
                entry(sides[0].clone(), true, None),
                entry(sides[1].clone(), false, None),
                entry(aliased_sides[0].clone(), false, Some(before_report.clone())),
            ],
            comparisons: vec![
                comparison(aliased_sides.clone(), [None, None]),
                comparison(sides.clone(), [None, Some(after_report.clone())]),
                comparison(reversed.clone(), [None, None]),
            ],
        };
        std::fs::write(&store.path, serde_json::to_vec(&saved).unwrap()).unwrap();

        let catalog = store.apply(Edit::Load).unwrap();
        assert_eq!(catalog.entries.len(), 2);
        assert_eq!(catalog.entries[0].artifact.paths, sides[0]);
        assert!(catalog.entries[0].pinned);
        assert_eq!(
            catalog.entries[0].capture_report.as_ref(),
            Some(&before_report)
        );
        assert_eq!(catalog.comparisons.len(), 2);
        assert_eq!(catalog.comparisons[0].sides, aliased_sides);
        assert_eq!(
            catalog.comparisons[0].capture_reports[1].as_ref(),
            Some(&after_report)
        );
        assert_eq!(catalog.comparisons[1].sides, reversed);

        assert!(
            store
                .apply(Edit::RememberComparison(
                    kind,
                    [sides[0].clone(), aliased_sides[0].clone()]
                ))
                .is_err()
        );
        let catalog = store
            .apply(Edit::RememberComparison(kind, aliased_sides.clone()))
            .unwrap();
        assert_eq!(catalog.comparisons.len(), 2);
        assert_eq!(catalog.comparisons[0].sides, aliased_sides);
        assert_eq!(
            catalog.comparisons[0].capture_reports,
            [Some(before_report.clone()), Some(after_report)]
        );

        let replacement = dir.path().join("new verified profile report.json");
        let before = Artifact {
            kind,
            paths: sides[0].clone(),
        };
        store
            .remember_with_report(&before, Some(&replacement))
            .unwrap();
        let catalog = store.apply(Edit::Load).unwrap();
        assert_eq!(catalog.comparisons[0].capture_reports[0], Some(replacement));

        let stored: Catalog = serde_json::from_slice(&std::fs::read(&store.path).unwrap()).unwrap();
        assert_eq!(stored.entries.len(), 2);
        assert_eq!(stored.comparisons.len(), 2);
        assert_eq!(
            stored.comparisons[0].capture_reports[0],
            Some(before_report)
        );

        let catalog = store
            .apply(Edit::ForgetComparison(comparison(sides, [None, None])))
            .unwrap();
        assert_eq!(catalog.comparisons.len(), 1);
        assert_eq!(catalog.comparisons[0].sides, reversed);
    }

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
    fn saved_comparison_retains_report_after_forget_until_recapture() {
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
        store
            .apply(Edit::RememberCapture(kind, before.paths[0].clone(), None))
            .unwrap();
        let catalog = store.apply(Edit::Load).unwrap();
        assert_eq!(catalog.comparisons[0].capture_reports, [None, None]);

        let catalog = store
            .apply(Edit::ForgetComparison(catalog.comparisons[0].clone()))
            .unwrap();
        assert!(catalog.comparisons.is_empty());
        assert_eq!(catalog.entries.len(), 2);
        assert_eq!(catalog.entries[0].artifact, before);
        assert_eq!(catalog.entries[1].artifact, after);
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
    fn history_keeps_an_edit_when_a_writer_exceeds_the_old_five_second_deadline() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.json");
        let store = Store { path: path.clone() };
        let first = Artifact {
            kind: Kind::CpuProfile,
            paths: vec![dir.path().join("before.folded")],
        };
        store.remember(&first).unwrap();
        let lock = File::create(path.with_extension("lock")).unwrap();
        lock.lock().unwrap();
        let artifact = Artifact {
            kind: Kind::CpuProfile,
            paths: vec![dir.path().join("after.folded")],
        };
        thread::scope(|scope| {
            let (started, waiting) = std::sync::mpsc::channel();
            let (finished, result) = std::sync::mpsc::channel();
            let (store, artifact) = (&store, &artifact);
            let writer = scope.spawn(move || {
                started.send(()).unwrap();
                finished.send(store.remember(artifact)).unwrap();
            });
            waiting.recv().unwrap();
            let early = result.recv_timeout(Duration::from_millis(5500));
            lock.unlock().unwrap();
            assert!(matches!(
                early,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout)
            ));
            result
                .recv_timeout(Duration::from_secs(30))
                .unwrap()
                .unwrap();
            writer.join().unwrap();
        });
        let entries = store.list().unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].artifact, artifact);
        assert_eq!(entries[1].artifact, first);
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
