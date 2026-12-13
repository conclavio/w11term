use super::*;
use std::{borrow::Cow, collections::BTreeMap, ffi::OsStr};

const VERSION: u8 = 1;
const MAX_RECORDS: usize = 1024;
const PEER_FILE: &str = "peer.json";
mod deletion;
#[cfg(test)]
mod deletion_tests;
mod deployments;
mod offline;
pub(in crate::app::file_drawer) use deployments::DeploymentMatch;
pub(in crate::app::file_drawer) use offline::list_offline;

#[derive(Serialize, Deserialize)]
struct Record {
    version: u8,
    path: String,
    draft: String,
}

pub(super) struct Registration {
    directory: PathBuf,
    path: String,
    peer: BookmarkPeer,
}

#[derive(Clone, Default)]
pub struct Files {
    pub(in crate::app::file_drawer) paths: Vec<SavedFile>,
    pub scan_limited: bool,
}

impl Files {
    pub(in crate::app::file_drawer) fn update_version(&mut self, digest: &str, entry: &CopyEntry) {
        if let Some(file) = self
            .paths
            .iter_mut()
            .find(|file| file.target.digest == digest)
        {
            file.copies.retain(|copy| copy.path != entry.path);
            file.copies.push(entry.clone());
            file.refresh_modified();
            self.sort_paths();
        }
    }

    pub(in crate::app::file_drawer) fn remove_version(&mut self, digest: &str, path: &Path) {
        if let Some(index) = self
            .paths
            .iter()
            .position(|file| file.target.digest == digest)
        {
            let file = &mut self.paths[index];
            file.copies.retain(|copy| copy.path != path);
            if file.copies.is_empty() {
                self.paths.remove(index);
            } else {
                file.refresh_modified();
            }
            self.sort_paths();
        }
    }

    fn sort_paths(&mut self) {
        self.paths.sort_unstable_by(|a, b| {
            b.modified
                .cmp(&a.modified)
                .then_with(|| a.path.cmp(&b.path))
                .then_with(|| a.target.digest.cmp(&b.target.digest))
        });
    }
}

#[derive(Clone)]
pub(in crate::app::file_drawer) struct SavedFile {
    pub path: String,
    pub modified: Option<SystemTime>,
    pub origin: Option<Arc<str>>,
    pub target: Arc<LocalTarget>,
    pub copies: Vec<CopyEntry>,
}

impl SavedFile {
    pub fn has_active_copy(&self) -> bool {
        self.copies.iter().any(|copy| !copy.archived)
    }

    fn refresh_modified(&mut self) {
        self.modified = self
            .copies
            .iter()
            .filter(|copy| !copy.archived)
            .filter_map(|copy| copy.modified)
            .max();
    }
}

pub(in crate::app::file_drawer) struct LocalTarget {
    directory: PathBuf,
    pub digest: String,
    names: WorkingNames,
    index: Option<(PathBuf, String)>,
}

pub struct LocalReview {
    pub(in crate::app::file_drawer) text: String,
    pub(in crate::app::file_drawer) difference: Result<Difference, String>,
    format: CopyFormat,
    original: Arc<CapturedOriginal>,
}

pub struct LocalComparison {
    pub(in crate::app::file_drawer) baseline: CopyEntry,
    pub(in crate::app::file_drawer) difference: Difference,
    text: String,
    format: CopyFormat,
    original: Arc<CapturedOriginal>,
}

pub(crate) struct EditSource {
    pub text: String,
    pub requires_text_copy: bool,
    original: Arc<CapturedOriginal>,
}

struct CapturedOriginal {
    text: Result<String, String>,
    sha256: String,
    rollback: bool,
}

impl CapturedOriginal {
    fn load(draft: &Path, record: &RecoveryRecord) -> Arc<Self> {
        Arc::new(Self {
            text: read_original(draft, record).map_err(|error| format!("{error:#}")),
            sha256: record.original_sha256.clone(),
            rollback: record.rollback,
        })
    }
}

impl LocalReview {
    fn new(text: String, format: CopyFormat, original: Arc<CapturedOriginal>) -> Self {
        let difference = original
            .text
            .as_ref()
            .map(|original| Difference::compare_files(original, &text))
            .map_err(Clone::clone);
        Self {
            text,
            difference,
            format,
            original,
        }
    }

    pub(in crate::app::file_drawer) fn can_create_rollback(&self) -> bool {
        self.original
            .text
            .as_deref()
            .is_ok_and(|text| text != self.text)
    }

    pub(in crate::app::file_drawer) fn uses_rollback_baseline(&self) -> bool {
        self.original.rollback
    }

    pub(in crate::app::file_drawer) fn original_text(&self) -> Option<&str> {
        self.original.text.as_deref().ok()
    }

    #[cfg(test)]
    pub(in crate::app::file_drawer) fn for_restore_test(text: String) -> Self {
        Self::new(
            text,
            CopyFormat::Exact,
            Arc::new(CapturedOriginal {
                text: Ok(String::new()),
                sha256: sha256(b""),
                rollback: false,
            }),
        )
    }

    pub(in crate::app::file_drawer) fn review_on_ssh(&self, current: String) -> Result<Update> {
        let candidate = if sha256(current.as_bytes()) == self.original.sha256 {
            MergeCandidate::Ready(Review::snapshot(&current, &self.text)?)
        } else {
            let original = self.original.text.as_ref().map_err(|error| anyhow!(
                "The SSH file changed and its captured original is unavailable. Use Restore to SSH to save a separate file. {error}"
            ))?;
            MergeCandidate::prepare(original, &current, &self.text)?
        };
        Ok(match candidate {
            MergeCandidate::Ready(review) => Update::Refreshed {
                current,
                review: Arc::new(review),
            },
            MergeCandidate::Conflicts(plan) => Update::Conflicts {
                current,
                plan: Arc::new(plan),
            },
        })
    }
}

pub(crate) struct LocalMerge {
    pub plan: Arc<MergePlan>,
    original: Arc<CapturedOriginal>,
}

impl LocalMerge {
    pub(in crate::app::file_drawer) fn review(&self, text: String) -> Result<LocalReview> {
        ensure!(
            text.len() <= w11term::sftp::TEXT_PREVIEW_MAX_BYTES && !text.contains('\0'),
            "The merged text exceeds the working-copy limit of 256 KiB"
        );
        Ok(LocalReview::new(
            text,
            CopyFormat::Exact,
            self.original.clone(),
        ))
    }
}

impl LocalComparison {
    pub(in crate::app::file_drawer) fn baseline_text(&self) -> &str {
        &self.text
    }

    pub(in crate::app::file_drawer) fn plan_merge(
        &self,
        selected: &LocalReview,
    ) -> Result<LocalMerge> {
        ensure!(
            selected.original.sha256 == self.original.sha256,
            "These copies were made from different SSH originals"
        );
        let original = if selected.original.text.is_ok() {
            &selected.original
        } else {
            &self.original
        };
        let base = original.text.as_deref().map_err(|error| {
            anyhow!("The common original is unavailable for these saved copies. {error}")
        })?;
        let format = TextDraft::new(base);
        let selected = merge_text(&selected.text, selected.format, &format);
        let other = merge_text(&self.text, self.format, &format);
        Ok(LocalMerge {
            plan: Arc::new(plan_file_merge(base, &other, &selected)?),
            original: original.clone(),
        })
    }
}

fn merge_text<'a>(text: &'a str, format: CopyFormat, original: &TextDraft) -> Cow<'a, str> {
    match format {
        CopyFormat::Editor => Cow::Owned(saved_copy_draft(original.clone(), text).contents()),
        CopyFormat::Exact => Cow::Borrowed(text),
    }
}

impl LocalTarget {
    pub(in crate::app::file_drawer) fn new(
        data: &Path,
        peer: &BookmarkPeer,
        remote: &str,
    ) -> Result<Self> {
        let (_, name) = split_remote_file(remote).context("Invalid remote working-copy path")?;
        let digest = target_digest(peer, remote)?;
        Ok(Self::from_digest(data, digest, name))
    }

    fn from_digest(data: &Path, digest: String, name: &str) -> Self {
        Self {
            directory: data.join("editor-work").join(&digest),
            digest,
            names: WorkingNames::new(name),
            index: None,
        }
    }

    pub(in crate::app::file_drawer) fn catalog(&self) -> Result<Catalog> {
        catalog(&self.directory, &self.digest, &self.names, None, false)
    }

    pub(in crate::app::file_drawer) fn catalog_with(
        &self,
        path: PathBuf,
        archived: bool,
    ) -> Result<Catalog> {
        let (draft, record) = self.validate(&path)?;
        let entry = snapshot_entry(&path, draft, &record, archived)?;
        let mut catalog = catalog(&self.directory, &self.digest, &self.names, None, archived)?;
        if let Some(existing) = catalog
            .copies
            .iter_mut()
            .find(|copy| copy.path == entry.path)
        {
            *existing = entry;
        } else {
            catalog.limited |= catalog.copies.len() == COPY_DISPLAY_LIMIT;
            catalog.copies.truncate(COPY_DISPLAY_LIMIT - 1);
            catalog.copies.push(entry);
        }
        catalog.copies.sort_unstable_by(|a, b| {
            b.modified
                .cmp(&a.modified)
                .then_with(|| a.path.cmp(&b.path))
        });
        Ok(catalog)
    }

    pub(in crate::app::file_drawer) fn review(&self, path: &Path) -> Result<LocalReview> {
        let (draft, record) = self.validate(path)?;
        let (text, format) = read_version(draft, path, &record)?;
        Ok(LocalReview::new(
            text,
            format,
            CapturedOriginal::load(draft, &record),
        ))
    }

    pub(in crate::app::file_drawer) fn compare(
        &self,
        baseline: &Path,
        selected_path: &Path,
        selected: &LocalReview,
    ) -> Result<LocalComparison> {
        ensure!(
            baseline != selected_path,
            "Choose two distinct saved copies"
        );
        let (baseline, text, format, original) = self
            .read_snapshot(baseline, false)
            .context("Could not read the comparison baseline")?;
        Ok(LocalComparison {
            difference: Difference::compare_files(&text, &selected.text),
            baseline,
            text,
            format,
            original,
        })
    }

    pub(in crate::app::file_drawer) fn refresh_review(
        &self,
        path: &Path,
        archived: bool,
    ) -> Result<(CopyEntry, LocalReview)> {
        let (entry, text, format, original) = self.read_snapshot(path, archived)?;
        Ok((entry, LocalReview::new(text, format, original)))
    }

    fn read_snapshot(
        &self,
        path: &Path,
        archived: bool,
    ) -> Result<(CopyEntry, String, CopyFormat, Arc<CapturedOriginal>)> {
        let (draft, record) = self.validate(path)?;
        let entry = snapshot_entry(path, draft, &record, archived)?;
        let (text, format) = read_version(draft, path, &record)?;
        Ok((entry, text, format, CapturedOriginal::load(draft, &record)))
    }

    pub(in crate::app::file_drawer) fn save_merge(
        &self,
        merge: &LocalMerge,
        review: &LocalReview,
    ) -> Result<(CopyEntry, Catalog)> {
        self.save_version(&merge.original, &review.text, None)
    }

    pub(in crate::app::file_drawer) fn edit_source(&self, path: &Path) -> Result<EditSource> {
        let (draft, record) = self.validate(path)?;
        let text = deployment::saved_text(draft, path)?;
        Ok(EditSource {
            text,
            requires_text_copy: is_workspace_copy(path),
            original: CapturedOriginal::load(draft, &record),
        })
    }

    pub(in crate::app::file_drawer) fn save_edit(
        &self,
        source: &EditSource,
        text: String,
    ) -> Result<(CopyEntry, Catalog, LocalReview)> {
        ensure!(
            source.requires_text_copy || text != source.text,
            "Make a change before saving a new copy"
        );
        let (entry, catalog) = self.save_version(&source.original, &text, None)?;
        Ok((
            entry,
            catalog,
            LocalReview::new(text, CopyFormat::Exact, source.original.clone()),
        ))
    }

    pub(in crate::app::file_drawer) fn import_version(
        &self,
        baseline: &Path,
        text: String,
    ) -> Result<(CopyEntry, Catalog, LocalReview)> {
        let (folder, record) = self.validate(baseline)?;
        ensure!(
            !archived_copy(folder)?,
            "Return this version to active copies before importing"
        );
        let receipt = deployment::receipt(folder)?;
        working_metadata(&deployment::stored_path(folder, baseline, receipt.as_ref()))?;
        let original = CapturedOriginal::load(folder, &record);
        let (entry, catalog) = self.save_version(&original, &text, None)?;
        Ok((
            entry,
            catalog,
            LocalReview::new(text, CopyFormat::Exact, original),
        ))
    }

    pub(in crate::app::file_drawer) fn create_rollback(
        &self,
        path: &Path,
        reviewed: &LocalReview,
    ) -> Result<(CopyEntry, Catalog, LocalReview)> {
        let (folder, record) = self.validate(path)?;
        ensure!(
            !archived_copy(folder)?,
            "Return this version to active copies before creating a rollback"
        );
        ensure!(
            record.original_sha256 == reviewed.original.sha256,
            "Refresh the selected review before creating a rollback"
        );
        let original = reviewed
            .original
            .text
            .as_deref()
            .map_err(|error| anyhow!("The captured SSH original is unavailable. {error}"))?;
        ensure!(
            original != reviewed.text,
            "This review has no changes to roll back"
        );
        let baseline = Arc::new(CapturedOriginal {
            text: Ok(reviewed.text.clone()),
            sha256: sha256(reviewed.text.as_bytes()),
            rollback: true,
        });
        let (entry, catalog) = self.save_version(&baseline, original, Some("Rollback".into()))?;
        Ok((
            entry,
            catalog,
            LocalReview::new(original.to_owned(), CopyFormat::Exact, baseline),
        ))
    }

    fn save_version(
        &self,
        original: &CapturedOriginal,
        text: &str,
        name: Option<String>,
    ) -> Result<(CopyEntry, Catalog)> {
        let (index, path) = self
            .index
            .as_ref()
            .context("The working-copy index is unavailable")?;
        ensure!(
            regular_directory(index) && index.parent().is_some_and(regular_directory),
            "The working-copy index directory is unavailable"
        );
        let record = RecoveryRecord {
            version: RECOVERY_VERSION,
            target_sha256: self.digest.clone(),
            original_sha256: original.sha256.clone(),
            filename: self.names.current.clone(),
            format: CopyFormat::Exact,
            rollback: original.rollback,
            name,
        };
        self.publish_version(record, original.text.as_deref().ok(), text, |folder| {
            publish_marker(index, path, &self.digest, folder)
        })
    }

    fn publish_version(
        &self,
        record: RecoveryRecord,
        original: Option<&str>,
        text: &str,
        register: impl FnOnce(&Path) -> Result<()>,
    ) -> Result<(CopyEntry, Catalog)> {
        let mut catalog = self.catalog()?;
        let (folder, saved) = create_working_copy(&self.directory, &record, original, text)?;
        let meta = fs::symlink_metadata(&saved)?;
        let entry = CopyEntry::from_metadata(saved, &meta, CopyAction::Local, record.name, None);
        register(folder.path())?;
        let _ = folder.keep();
        catalog.limited |= catalog.copies.len() == COPY_DISPLAY_LIMIT;
        catalog.copies.truncate(COPY_DISPLAY_LIMIT - 1);
        catalog.copies.insert(0, entry.clone());
        Ok((entry, catalog))
    }

    pub(in crate::app::file_drawer) fn name_copy(
        &self,
        path: PathBuf,
        name: &str,
    ) -> Result<CopyEntry> {
        let name = valid_version_name(name)?.map(str::to_owned);
        let (draft, mut record) = self.validate(&path)?;
        let archived = archived_copy(draft)?;
        let changed = record.name != name;
        record.name = name;
        let entry =
            CopyEntry::for_registered(draft, path.clone(), CopyAction::Local, &record, archived)?;
        if record.name.is_some()
            && let Some((directory, remote)) = &self.index
        {
            ensure!(
                regular_directory(directory) && directory.parent().is_some_and(regular_directory),
                "The working-copy index directory is unavailable"
            );
            publish_marker(directory, remote, &self.digest, draft)?;
        }
        if changed {
            let mut temporary = tempfile::NamedTempFile::new_in(draft)?;
            serde_json::to_writer(temporary.as_file_mut(), &record)?;
            temporary.as_file().sync_all()?;
            temporary.persist(draft.join(RECOVERY_RECORD))?;
        }
        Ok(entry)
    }

    pub(in crate::app::file_drawer) fn set_archived(
        &self,
        path: PathBuf,
        archived: bool,
    ) -> Result<CopyEntry> {
        let (draft, record) = self.validate(&path)?;
        let entry =
            CopyEntry::for_registered(draft, path.clone(), CopyAction::Local, &record, archived)?;
        if archived != archived_copy(draft)? {
            let marker = draft.join(ARCHIVE_MARKER);
            if archived {
                let (index, remote) = self
                    .index
                    .as_ref()
                    .context("The working-copy index is unavailable")?;
                ensure!(
                    regular_directory(index) && index.parent().is_some_and(regular_directory),
                    "The working-copy index directory is unavailable"
                );
                publish_marker(index, remote, &self.digest, draft)?;
                match fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&marker)
                {
                    Ok(_) => {}
                    Err(error)
                        if error.kind() == ErrorKind::AlreadyExists && archived_copy(draft)? => {}
                    Err(error) => return Err(error).context("Archiving the working copy"),
                }
            } else {
                match fs::remove_file(marker) {
                    Ok(()) => {}
                    Err(error) if error.kind() == ErrorKind::NotFound => {}
                    Err(error) => {
                        return Err(error).context("Returning the working copy to active copies");
                    }
                }
            }
        }
        Ok(entry)
    }

    pub(in crate::app::file_drawer) fn reopen(&self, path: PathBuf) -> Result<()> {
        self.validate(&path)?;
        super::reopen(path)?;
        Ok(())
    }

    pub(in crate::app::file_drawer) fn save_copy(
        &self,
        source: &Path,
        owner: usize,
    ) -> Result<Option<PathBuf>> {
        self.validate(source)?;
        let Some(selection) = file_picker::pick(
            owner,
            file_picker::Purpose::SaveEditorCopy(self.names.current.clone()),
        )?
        else {
            return Ok(None);
        };
        let (draft, _) = self.validate(source)?;
        let receipt = deployment::receipt(draft)?;
        if receipt.is_some() {
            let text = deployment::saved_text(draft, source)?;
            w11term::sftp::export_editor_text(&text, &selection.path)?;
        } else {
            w11term::sftp::export_editor_copy(source, &selection.path)?;
        }
        Ok(Some(selection.path))
    }

    fn validate<'a>(&self, path: &'a Path) -> Result<(&'a Path, RecoveryRecord)> {
        let draft = path
            .parent()
            .filter(|work| work.ends_with(WORK_DIRECTORY))
            .and_then(Path::parent)
            .filter(|draft| draft.parent() == Some(&self.directory))
            .context("Choose a registered copy for this SSH file")?;
        ensure!(
            regular_directory(&self.directory),
            "Choose a registered copy for this SSH file"
        );
        let record = registered_record(draft, &self.digest, &self.names)?;
        ensure!(
            path.file_name() == Some(std::ffi::OsStr::new(&record.filename)),
            "Choose a registered copy for this SSH file"
        );
        Ok((draft, record))
    }
}

impl Registration {
    pub(super) fn new(data: &Path, peer: &BookmarkPeer, path: &str) -> Result<Option<Self>> {
        if split_remote_file(path).is_none() {
            return Ok(None);
        }
        Ok(Some(Self {
            directory: index_directory(data, peer)?,
            path: path.into(),
            peer: peer.clone(),
        }))
    }

    pub(super) fn publish(&self, target: &str, folder: &Path) -> Result<()> {
        fs::create_dir_all(&self.directory)?;
        ensure!(
            regular_directory(&self.directory),
            "Invalid working-copy index directory"
        );
        publish_marker(&self.directory, &self.path, target, folder)?;
        remember_peer(&self.directory, &self.peer)
    }
}

pub(in crate::app::file_drawer) fn save_ssh_snapshot(
    data: &Path,
    peer: &BookmarkPeer,
    path: &str,
    text: String,
) -> Result<(CopyEntry, Catalog, LocalReview)> {
    let (_, name) = split_remote_file(path).context("Invalid SSH snapshot path")?;
    let Recovery {
        mut record,
        original,
        index,
        ..
    } = Recovery::new(data, peer, path, name, &text)?;
    let registration = index.context("The working-copy index is unavailable")?;
    let target = LocalTarget::new(data, peer, path)?;
    record.name = Some("SSH snapshot".into());
    record.format = CopyFormat::Exact;
    let baseline = Arc::new(CapturedOriginal {
        text: Ok(original),
        sha256: record.original_sha256.clone(),
        rollback: false,
    });
    let (entry, catalog) = target.publish_version(record, Some(&text), &text, |folder| {
        registration.publish(&target.digest, folder)
    })?;
    Ok((
        entry,
        catalog,
        LocalReview::new(text, CopyFormat::Exact, baseline),
    ))
}

fn publish_marker(directory: &Path, path: &str, target: &str, folder: &Path) -> Result<()> {
    let draft = folder
        .file_name()
        .and_then(OsStr::to_str)
        .filter(|name| draft_name(name))
        .context("Invalid working-copy folder name")?;
    let record = Record {
        version: VERSION,
        path: path.into(),
        draft: draft.into(),
    };
    let path = directory.join(marker_name(target, draft));
    let mut temporary = tempfile::NamedTempFile::new_in(directory)?;
    serde_json::to_writer(temporary.as_file_mut(), &record)?;
    temporary.as_file().sync_all()?;
    temporary.persist(path)?;
    Ok(())
}

pub(in crate::app::file_drawer) fn list(data: &Path, peer: &BookmarkPeer) -> Result<Files> {
    let directory = index_directory(data, peer)?;
    let meta = match fs::symlink_metadata(&directory) {
        Ok(meta) => meta,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Files::default()),
        Err(error) => return Err(error).context("Reading the working-copy index"),
    };
    ensure!(
        meta.is_dir() && !reparse_point(&meta),
        "Invalid working-copy index directory"
    );
    let mut paths = BTreeMap::new();
    let mut remaining = MAX_RECORDS;
    let origin: Arc<str> = peer.destination_label().into();
    let scan_limited = visit_markers(&directory, &mut remaining, |marker| {
        if let Ok(file) = read_record(marker).and_then(|record| {
            let target = LocalTarget::new(data, peer, &record.path)?;
            indexed_file(record, marker, target, Some(origin.clone()))
        }) {
            insert_file(&mut paths, file);
        }
    })?;
    if !paths.is_empty() {
        // Older markers can acquire their peer identity on an authenticated visit.
        let _ = remember_peer(&directory, peer);
    }
    Ok(sorted_files(paths, scan_limited))
}

fn visit_markers(
    directory: &Path,
    remaining: &mut usize,
    mut visit: impl FnMut(&Path),
) -> Result<bool> {
    for entry in fs::read_dir(directory)? {
        if entry
            .as_ref()
            .is_ok_and(|entry| entry.file_name() == PEER_FILE)
        {
            continue;
        }
        if *remaining == 0 {
            return Ok(true);
        }
        *remaining -= 1;
        if let Ok(entry) = entry {
            visit(&entry.path());
        }
    }
    Ok(false)
}

fn insert_file(paths: &mut BTreeMap<String, SavedFile>, mut file: SavedFile) {
    match paths.entry(file.target.digest.clone()) {
        std::collections::btree_map::Entry::Vacant(entry) => {
            entry.insert(file);
        }
        std::collections::btree_map::Entry::Occupied(mut entry) => {
            let existing = entry.get_mut();
            if existing.origin.is_none() && file.origin.is_some() {
                file.copies.append(&mut existing.copies);
                *existing = file;
            } else {
                existing.copies.append(&mut file.copies);
            }
        }
    }
}

fn sorted_files(paths: BTreeMap<String, SavedFile>, scan_limited: bool) -> Files {
    let mut paths: Vec<_> = paths.into_values().collect();
    for file in &mut paths {
        file.copies.sort_unstable_by(|a, b| a.path.cmp(&b.path));
        file.copies.dedup_by(|a, b| a.path == b.path);
        file.refresh_modified();
    }
    let mut files = Files {
        paths,
        scan_limited,
    };
    files.sort_paths();
    files
}

fn read_record(marker: &Path) -> Result<Record> {
    let text = w11term::sftp::local_preview_text(marker, &TransferCancel::default())?;
    let record: Record = serde_json::from_str(&text)?;
    ensure!(
        record.version == VERSION && draft_name(&record.draft),
        "Invalid working-copy index record"
    );
    Ok(record)
}

fn indexed_file(
    record: Record,
    marker: &Path,
    mut target: LocalTarget,
    origin: Option<Arc<str>>,
) -> Result<SavedFile> {
    ensure!(
        marker
            .file_name()
            .is_some_and(|name| name == marker_name(&target.digest, &record.draft).as_str()),
        "Invalid working-copy index record"
    );
    ensure!(
        regular_directory(&target.directory),
        "Missing working-copy directory"
    );
    let draft = target.directory.join(&record.draft);
    let record_for_copy = registered_record(&draft, &target.digest, &target.names)?;
    let archived = archived_copy(&draft)?;
    let local_path = draft.join(WORK_DIRECTORY).join(&record_for_copy.filename);
    let entry = CopyEntry::for_registered(
        &draft,
        local_path,
        CopyAction::Local,
        &record_for_copy,
        archived,
    )?;
    target.index = marker
        .parent()
        .map(|directory| (directory.to_path_buf(), record.path.clone()));
    Ok(SavedFile {
        path: record.path,
        modified: None,
        origin,
        target: Arc::new(target),
        copies: vec![entry],
    })
}

fn snapshot_entry(
    path: &Path,
    draft: &Path,
    record: &RecoveryRecord,
    archived: bool,
) -> Result<CopyEntry> {
    ensure!(
        archived_copy(draft)? == archived,
        "This version moved between active and archived copies. Reopen the picker to refresh the list."
    );
    CopyEntry::for_registered(draft, path.to_owned(), CopyAction::Local, record, archived)
}

fn index_directory(data: &Path, peer: &BookmarkPeer) -> Result<PathBuf> {
    let digest = sha256(&serde_json::to_vec(peer)?);
    Ok(data.join("editor-work").join("recent").join(digest))
}

fn read_peer(data: &Path, directory: &Path) -> Result<BookmarkPeer> {
    let text =
        w11term::sftp::local_preview_text(&directory.join(PEER_FILE), &TransferCancel::default())?;
    let peer: BookmarkPeer = serde_json::from_str(&text)?;
    ensure!(
        index_directory(data, &peer)? == directory,
        "The saved SSH destination does not match its working-copy index"
    );
    Ok(peer)
}

fn remember_peer(directory: &Path, peer: &BookmarkPeer) -> Result<()> {
    let path = directory.join(PEER_FILE);
    let current = w11term::sftp::local_preview_text(&path, &TransferCancel::default())
        .ok()
        .and_then(|text| serde_json::from_str::<BookmarkPeer>(&text).ok());
    if current.as_ref() != Some(peer) {
        let mut temporary = tempfile::NamedTempFile::new_in(directory)?;
        serde_json::to_writer(temporary.as_file_mut(), peer)?;
        temporary.as_file().sync_all()?;
        temporary.persist(path)?;
    }
    Ok(())
}

fn marker_name(target: &str, draft: &str) -> String {
    format!("{}.json", sha256(format!("{target}/{draft}").as_bytes()))
}

fn draft_name(name: &str) -> bool {
    name.starts_with("draft-")
        && name.len() <= 96
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

pub(in crate::app::file_drawer) fn split_remote_file(path: &str) -> Option<(&str, &str)> {
    let (parent, name) = path.rsplit_once('/')?;
    let parent = if parent.is_empty() { "/" } else { parent };
    if parent.contains('\\') || w11term::profiles::bookmark_directory(parent) != Some(parent) {
        return None;
    }
    (entry_path(parent, name).ok()?.as_str() == path).then_some((parent, name))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn peer(port: u16, fingerprint: &str) -> Result<BookmarkPeer> {
        Ok(serde_json::from_value(serde_json::json!({
            "host": "server", "user": "alice", "port": port, "fingerprint": fingerprint,
        }))?)
    }

    fn save(data: &Path, peer: &BookmarkPeer, path: &str) -> Result<(tempfile::TempDir, PathBuf)> {
        let (_, name) = split_remote_file(path).context("Expected a canonical remote path")?;
        let recovery = Recovery::new(data, peer, path, name, "original")?;
        let (folder, copy) = recovery.create("modified", CopyFormat::Editor)?;
        recovery
            .index
            .as_ref()
            .unwrap()
            .publish(&recovery.record.target_sha256, folder.path())?;
        Ok((folder, copy))
    }

    fn marker(data: &Path, peer: &BookmarkPeer) -> Result<PathBuf> {
        fs::read_dir(index_directory(data, peer)?)?
            .find_map(|entry| {
                let entry = entry.ok()?;
                (entry.file_name() != PEER_FILE).then(|| entry.path())
            })
            .context("Expected an indexed working copy")
    }

    fn paths(files: &Files) -> Vec<(&str, Option<SystemTime>)> {
        files
            .paths
            .iter()
            .map(|file| (file.path.as_str(), file.modified))
            .collect()
    }

    #[test]
    fn a_version_name_persists_in_both_catalogs_and_can_be_cleared() -> Result<()> {
        let data = tempfile::tempdir()?;
        let endpoint = peer(22, "SHA256:host")?;
        let other_endpoint = peer(22, "SHA256:other")?;
        let remote = "/work/start.sh";
        let (draft, selected) = save(data.path(), &endpoint, remote)?;
        let (_sibling, sibling) = save(data.path(), &endpoint, remote)?;
        let (_foreign, foreign) = save(data.path(), &other_endpoint, remote)?;
        let target = LocalTarget::new(data.path(), &endpoint, remote)?;
        let files = list_offline(data.path())?;
        assert_eq!(files.paths.len(), 2);

        assert!(target.name_copy(foreign, "wrong destination").is_err());
        assert!(target.name_copy(selected.clone(), "two\nlines").is_err());
        assert!(
            target
                .name_copy(selected.clone(), &"雪".repeat(81))
                .is_err()
        );
        let before = fs::read(&selected)?;
        let original = fs::read(draft.path().join(ORIGINAL_FILE))?;
        let entry = target.name_copy(selected.clone(), "  Before deploy 雪  ")?;
        assert_eq!(entry.name.as_deref(), Some("Before deploy 雪"));
        assert!(entry.label.starts_with("Before deploy 雪 · "));

        let reopened = LocalTarget::new(data.path(), &endpoint, remote)?.catalog()?;
        for entry in &reopened.copies {
            if entry.path == selected {
                assert_eq!(entry.name.as_deref(), Some("Before deploy 雪"));
            } else {
                assert_eq!(entry.path, sibling);
                assert!(entry.name.is_none());
            }
        }
        let recovery = Recovery::new(
            data.path(),
            &endpoint,
            remote,
            "start.sh",
            "changed SSH original",
        )?;
        let catalog = recovery.catalog()?;
        let named = catalog
            .copies
            .iter()
            .find(|entry| entry.path == selected)
            .unwrap();
        assert!(named.label.starts_with("Before deploy 雪 · "));
        assert!(named.label.ends_with(" · Remote file changed"));
        assert_eq!(fs::read(&selected)?, before);
        assert_eq!(fs::read(draft.path().join(ORIGINAL_FILE))?, original);
        let offline = list_offline(data.path())?;
        let named: Vec<_> = offline
            .paths
            .iter()
            .flat_map(|file| &file.copies)
            .filter(|entry| entry.name.is_some())
            .collect();
        assert_eq!(named.len(), 1);
        assert_eq!(named[0].path, selected);
        assert_eq!(named[0].name.as_deref(), Some("Before deploy 雪"));

        target.name_copy(selected.clone(), "   ")?;
        let catalog = target.catalog()?;
        assert!(catalog.copies.iter().all(|entry| entry.name.is_none()));
        assert!(
            list_offline(data.path())?
                .paths
                .iter()
                .flat_map(|file| &file.copies)
                .all(|entry| entry.name.is_none())
        );
        assert_eq!(target.review(&selected)?.text.as_bytes(), &before);
        Ok(())
    }

    #[test]
    fn a_named_legacy_copy_can_be_found_even_outside_the_local_catalog_limit() -> Result<()> {
        let data = tempfile::tempdir()?;
        let endpoint = peer(22, "SHA256:host")?;
        let remote = "/work/start.sh";
        let recovery = Recovery::new(data.path(), &endpoint, remote, "start.sh", "original")?;
        let (_old, legacy) = recovery.create("legacy", CopyFormat::Editor)?;
        fs::OpenOptions::new()
            .write(true)
            .open(&legacy)?
            .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000))?;
        let _other = (0..COPY_DISPLAY_LIMIT)
            .map(|_| save(data.path(), &endpoint, remote))
            .collect::<Result<Vec<_>>>()?;
        let files = list(data.path(), &endpoint)?;
        let target = &files.paths[0].target;
        assert!(
            target
                .catalog()?
                .copies
                .iter()
                .all(|entry| entry.path != legacy)
        );
        target.name_copy(legacy.clone(), "Legacy version")?;

        let offline = list_offline(data.path())?;
        let file = &offline.paths[0];
        let named: Vec<_> = file
            .copies
            .iter()
            .filter(|entry| entry.name.is_some())
            .collect();
        assert_eq!(named.len(), 1);
        assert_eq!(named[0].path, legacy);
        let catalog = file.target.catalog_with(legacy.clone(), false)?;
        assert!(catalog.limited);
        assert_eq!(catalog.copies.len(), COPY_DISPLAY_LIMIT);
        assert!(catalog.copies.iter().any(|entry| entry.path == legacy));
        assert_eq!(file.target.review(&legacy)?.text, "legacy");
        Ok(())
    }

    #[test]
    fn importing_offline_inherits_the_selected_original_and_preserves_both_versions() -> Result<()>
    {
        let data = tempfile::tempdir()?;
        let endpoint = peer(22, "SHA256:host")?;
        let other_endpoint = peer(22, "SHA256:other")?;
        let remote = "/work/start.sh";
        let (draft, seed) = save(data.path(), &endpoint, remote)?;
        let (_foreign, different) = save(data.path(), &other_endpoint, remote)?;
        let target = list(data.path(), &endpoint)?.paths.remove(0).target;
        let source = "\u{feff}keep\r\nchanged locally\nlast\r\n";
        let original = fs::read(draft.path().join(ORIGINAL_FILE))?;
        let seed_bytes = fs::read(&seed)?;
        assert!(target.import_version(&different, source.into()).is_err());
        assert!(target.import_version(&seed, "not\0text".into()).is_err());
        assert!(
            target
                .import_version(&seed, "x".repeat(w11term::sftp::TEXT_PREVIEW_MAX_BYTES + 1))
                .is_err()
        );
        assert_eq!(target.catalog()?.copies.len(), 1);
        let (entry, catalog, review) = target.import_version(&seed, source.into())?;
        assert_ne!(entry.path, seed);
        assert_eq!(catalog.copies.len(), 2);
        assert_eq!(catalog.copies[0].path, entry.path);
        assert_eq!(fs::read(&entry.path)?, source.as_bytes());
        assert_eq!(fs::read(&seed)?, seed_bytes);
        assert_eq!(review.text, source);
        assert_eq!(
            review.original.text.as_deref().unwrap().as_bytes(),
            original
        );

        let files = list_offline(data.path())?;
        let destination = files
            .paths
            .iter()
            .find(|file| file.copies.iter().any(|copy| copy.path == entry.path))
            .unwrap();
        assert_eq!(destination.target.digest, target.digest);
        let reopened = destination.target.review(&entry.path)?;
        assert_eq!(
            reopened.original.sha256,
            target.review(&seed)?.original.sha256
        );
        assert_eq!(reopened.text, source);
        target.set_archived(seed.clone(), true)?;
        assert!(target.import_version(&seed, source.into()).is_err());
        Ok(())
    }

    #[test]
    fn only_an_acknowledged_upload_records_the_exact_deployed_snapshot() -> Result<()> {
        let data = tempfile::tempdir()?;
        let endpoint = peer(22, "SHA256:host")?;
        let remote = "/work/deploy.sh";
        let original = "\u{feff}start\r\nold line\n";
        let uploaded = "\u{feff}start\r\ndeployed line\n";
        let recovery = Recovery::new(data.path(), &endpoint, remote, "deploy.sh", original)?;
        let pending = Arc::new(recovery.prepare_deployment(uploaded)?);
        let files = list(data.path(), &endpoint)?;
        let copy = files.paths[0].copies[0].path.clone();
        let draft = copy.parent().and_then(Path::parent).unwrap();
        assert!(files.paths[0].copies[0].deployed_at.is_none());
        assert!(deployment::receipt(draft)?.is_none());

        let (send, reply) = tokio::sync::oneshot::channel();
        let finished = deployment::record_on_success(reply, pending.clone())?;
        send.send(Err("The remote file changed".into())).unwrap();
        assert!(finished.blocking_recv()?.is_err());
        assert!(deployment::receipt(draft)?.is_none());

        fs::write(&copy, "changed the editable working file")?;
        let (send, reply) = tokio::sync::oneshot::channel();
        let finished = deployment::record_on_success(reply, pending)?;
        send.send(Ok(serde_json::json!({}))).unwrap();
        assert!(
            finished
                .blocking_recv()?
                .unwrap()
                .get("deployment_record_error")
                .is_none()
        );

        let files = list_offline(data.path())?;
        let entry = &files.paths[0].copies[0];
        assert_eq!(entry.path, copy);
        assert!(entry.deployed_at.is_some());
        let target = &files.paths[0].target;
        assert_eq!(target.review(&copy)?.text, uploaded);
        assert_eq!(target.edit_source(&copy)?.text, uploaded);
        assert!(target.reopen(copy.clone()).is_err());
        let MergeCandidate::Ready(review) = recovery.read(&copy, None)? else {
            panic!("the deployed copy still belongs to its captured original");
        };
        assert_eq!(review.draft.contents(), uploaded);

        let receipt = deployment::receipt(draft)?.unwrap();
        fs::write(
            deployment::stored_path(draft, &copy, Some(&receipt)),
            "damaged snapshot",
        )?;
        assert!(target.review(&copy).is_err());
        Ok(())
    }

    #[test]
    fn ssh_snapshot_creates_a_first_named_version_with_an_exact_offline_baseline() -> Result<()> {
        let data = tempfile::tempdir()?;
        let endpoint = peer(2222, "SHA256:host")?;
        let path = "/work/starting 雪.txt";
        let text = "\u{feff}captured\r\nexact\rending\n";
        assert!(list(data.path(), &endpoint)?.paths.is_empty());
        assert!(save_ssh_snapshot(data.path(), &endpoint, path, "binary\0".into()).is_err());
        assert!(list(data.path(), &endpoint)?.paths.is_empty());
        let (entry, catalog, review) =
            save_ssh_snapshot(data.path(), &endpoint, path, text.into())?;
        assert_eq!(catalog.copies.len(), 1);
        assert_eq!(entry.path, catalog.copies[0].path);
        assert_eq!(entry.name.as_deref(), Some("SSH snapshot"));
        assert!(entry.deployed_at.is_none());
        assert_eq!(fs::read(&entry.path)?, text.as_bytes());
        assert!(review.difference.as_ref().unwrap().changes.is_empty());
        assert_eq!(review.original_text(), Some(text));

        let files = list_offline(data.path())?;
        assert_eq!(files.paths[0].path, path);
        let target = &files.paths[0].target;
        assert!(target.match_deployment(text)?.newest.is_none());
        fs::write(&entry.path, "local edit")?;
        let reopened = target.review(&entry.path)?;
        assert_eq!(reopened.text, "local edit");
        assert_eq!(reopened.original_text(), Some(text));
        Ok(())
    }

    #[test]
    fn deployment_match_checks_the_exact_target_receipt_and_snapshot() -> Result<()> {
        let data = tempfile::tempdir()?;
        let endpoint = peer(22, "SHA256:host")?;
        let other_endpoint = peer(22, "SHA256:other")?;
        let remote = "/work/deploy.sh";
        let original = "start\r\nold\r\n";
        let uploaded = "\u{feff}start\r\nnew\r\n";
        let recovery = Recovery::new(data.path(), &endpoint, remote, "deploy.sh", original)?;
        recovery.save_local_copy(uploaded)?;
        let pending = recovery.prepare_deployment(uploaded)?;
        Recovery::new(data.path(), &other_endpoint, remote, "deploy.sh", original)?
            .prepare_deployment(uploaded)?
            .confirm()?;
        Recovery::new(
            data.path(),
            &endpoint,
            "/other/deploy.sh",
            "deploy.sh",
            original,
        )?
        .prepare_deployment(uploaded)?
        .confirm()?;
        let indexed = list(data.path(), &endpoint)?;
        let target = &indexed
            .paths
            .iter()
            .find(|file| file.path == remote)
            .unwrap()
            .target;
        assert!(target.match_deployment(uploaded)?.newest.is_none());

        pending.confirm()?;
        let first = target.match_deployment(uploaded)?.newest.unwrap();
        assert!(
            target
                .match_deployment(&uploaded.replace("\r\n", "\n"))?
                .newest
                .is_none()
        );
        let first_draft = first.path.parent().and_then(Path::parent).unwrap();
        fs::write(&first.path, "the mutable working copy changed")?;
        target.set_archived(first.path.clone(), true)?;
        let archived = target.match_deployment(uploaded)?.newest.unwrap();
        assert_eq!(archived.path, first.path);
        assert!(archived.archived);

        recovery.prepare_deployment(uploaded)?.confirm()?;
        let second = target
            .catalog()?
            .copies
            .into_iter()
            .find(|entry| entry.deployed_at.is_some())
            .unwrap();
        assert_eq!(
            target.match_deployment(uploaded)?.newest.unwrap().path,
            second.path
        );
        let second_draft = second.path.parent().and_then(Path::parent).unwrap();
        let receipt = deployment::receipt(second_draft)?.unwrap();
        fs::write(
            deployment::stored_path(second_draft, &second.path, Some(&receipt)),
            "damaged snapshot",
        )?;
        assert_eq!(
            target.match_deployment(uploaded)?.newest.unwrap().path,
            first.path
        );

        let receipt = deployment::receipt(first_draft)?.unwrap();
        fs::remove_file(deployment::stored_path(
            first_draft,
            &first.path,
            Some(&receipt),
        ))?;
        assert!(target.match_deployment(uploaded)?.newest.is_none());
        Ok(())
    }

    #[test]
    fn rollback_reverses_the_reviewed_snapshots_and_preserves_later_ssh_changes() -> Result<()> {
        let data = tempfile::tempdir()?;
        let endpoint = peer(22, "SHA256:host")?;
        let other_endpoint = peer(22, "SHA256:other")?;
        let remote = "/work/deploy.sh";
        let before = "\u{feff}start\r\nold command\nlast\r\n";
        let deployed = "\u{feff}start\r\nnew command\nlast\r\n";
        let recovery = Recovery::new(data.path(), &endpoint, remote, "deploy.sh", before)?;
        let source = recovery.save_local_copy(deployed)?;
        let (_unrelated, unrelated) = save(data.path(), &other_endpoint, remote)?;
        let target = list(data.path(), &endpoint)?.paths.remove(0).target;
        let reviewed = target.review(&source)?;
        assert!(reviewed.can_create_rollback());
        assert!(target.create_rollback(&unrelated, &reviewed).is_err());
        fs::write(&source, "not in the reviewed snapshot")?;

        let (entry, catalog, rollback) = target.create_rollback(&source, &reviewed)?;
        assert_eq!(entry.name.as_deref(), Some("Rollback"));
        assert_eq!(catalog.copies.len(), 2);
        assert_eq!(fs::read_to_string(&source)?, "not in the reviewed snapshot");
        assert_eq!(fs::read(&entry.path)?, before.as_bytes());
        assert!(rollback.uses_rollback_baseline());

        let reopened = list(data.path(), &endpoint)?
            .paths
            .remove(0)
            .target
            .review(&entry.path)?;
        assert!(reopened.uses_rollback_baseline());
        assert_eq!(reopened.original.text.as_deref().unwrap(), deployed);
        let current = deployed.replace("last", "server added this later");
        let Update::Refreshed { review, .. } = reopened.review_on_ssh(current)? else {
            panic!("independent edits should merge");
        };
        assert_eq!(
            review.draft.contents(),
            before.replace("last", "server added this later")
        );
        let Update::Refreshed { review, .. } = reopened.review_on_ssh(before.into())? else {
            panic!("a version that was never applied needs no rollback");
        };
        assert!(!review.changed);
        assert!(matches!(
            reopened.review_on_ssh(deployed.replace("new command", "conflicting command"))?,
            Update::Conflicts { .. }
        ));
        Ok(())
    }

    #[test]
    fn a_rollback_merges_its_bom_change_independently_of_later_ssh_text_edits() -> Result<()> {
        let data = tempfile::tempdir()?;
        let endpoint = peer(22, "SHA256:host")?;
        let remote = "/work/deploy.sh";
        let recovery =
            |current: &str| Recovery::new(data.path(), &endpoint, remote, "deploy.sh", current);
        for (before_bom, deployed_bom) in [("\u{feff}", ""), ("", "\u{feff}")] {
            let before = format!("{before_bom}start\r\nlast\n");
            let deployed = format!("{deployed_bom}start\r\nlast\n");
            let source = recovery(&before)?.save_local_copy(&deployed)?;
            let target = list(data.path(), &endpoint)?.paths.remove(0).target;
            let (entry, _, rollback) = target.create_rollback(&source, &target.review(&source)?)?;
            let MergeCandidate::Ready(direct) = recovery(&deployed)?.read(&entry.path, None)?
            else {
                panic!("the rollback should be directly reviewable");
            };
            assert_eq!(direct.draft.contents(), before);

            let current = format!("{deployed_bom}start\r\nserver edit\n");
            let expected = format!("{before_bom}start\r\nserver edit\n");
            let MergeCandidate::Ready(recovered) = recovery(&current)?.read(&entry.path, None)?
            else {
                panic!("a BOM change and an independent text edit should merge");
            };
            assert_eq!(recovered.draft.contents(), expected);
            let Update::Refreshed { review, .. } = rollback.review_on_ssh(current)? else {
                panic!("library and editor recovery should agree for the rollback");
            };
            assert_eq!(review.draft.contents(), expected);
        }
        Ok(())
    }

    #[test]
    fn rollback_requires_a_changed_active_review_with_a_verified_original() -> Result<()> {
        let data = tempfile::tempdir()?;
        let endpoint = peer(22, "SHA256:host")?;
        let remote = "/work/deploy.sh";
        let (folder, source) = save(data.path(), &endpoint, remote)?;
        let target = list(data.path(), &endpoint)?.paths.remove(0).target;
        let reviewed = target.review(&source)?;
        target.set_archived(source.clone(), true)?;
        assert!(target.create_rollback(&source, &reviewed).is_err());
        target.set_archived(source.clone(), false)?;

        fs::write(&source, "original")?;
        let identical = target.review(&source)?;
        assert!(!identical.can_create_rollback());
        assert!(target.create_rollback(&source, &identical).is_err());
        fs::remove_file(folder.path().join(ORIGINAL_FILE))?;
        let missing = target.review(&source)?;
        assert!(!missing.can_create_rollback());
        assert!(target.create_rollback(&source, &missing).is_err());
        assert_eq!(target.catalog()?.copies.len(), 1);
        Ok(())
    }

    #[test]
    fn archive_preserves_exact_copies_and_keeps_other_ssh_destinations_active() -> Result<()> {
        let data = tempfile::tempdir()?;
        let endpoint = peer(22, "SHA256:host")?;
        let other_endpoint = peer(22, "SHA256:other")?;
        let remote = "/work/start.sh";
        let recovery = Recovery::new(data.path(), &endpoint, remote, "start.sh", "original")?;
        let (legacy, selected) = recovery.create("archived edits", CopyFormat::Editor)?;
        let (_sibling, sibling) = save(data.path(), &endpoint, remote)?;
        let (_foreign, foreign) = save(data.path(), &other_endpoint, remote)?;
        let target = list(data.path(), &endpoint)?.paths.remove(0).target;
        assert!(target.set_archived(foreign.clone(), true).is_err());
        let original = fs::read(legacy.path().join(ORIGINAL_FILE))?;
        let modified = working_metadata(&selected)?.modified()?;
        assert!(target.set_archived(selected.clone(), true)?.archived);
        assert!(target.set_archived(selected.clone(), true)?.archived);
        assert_eq!(recovery.catalog()?.copies[0].path, sibling);
        assert!(recovery.read(&selected, None).is_err());
        assert!(target.catalog_with(selected.clone(), false).is_err());

        let offline = list_offline(data.path())?;
        let archived: Vec<_> = offline
            .paths
            .iter()
            .flat_map(|file| file.copies.iter().map(move |entry| (file, entry)))
            .filter(|(_, entry)| entry.archived)
            .collect();
        assert_eq!(archived.len(), 1);
        let (file, entry) = archived[0];
        assert_eq!(entry.path, selected);
        assert!(entry.name.is_none());
        assert_eq!(
            file.target
                .catalog_with(selected.clone(), true)?
                .copies
                .len(),
            1
        );
        assert_eq!(file.target.review(&selected)?.text, "archived edits");

        assert!(!file.target.set_archived(selected.clone(), false)?.archived);
        assert!(!file.target.set_archived(selected.clone(), false)?.archived);
        assert!(recovery.read(&selected, None).is_ok());
        assert_eq!(recovery.catalog()?.copies.len(), 2);
        assert_eq!(working_metadata(&selected)?.modified()?, modified);
        assert_eq!(fs::read_to_string(&selected)?, "archived edits");
        assert_eq!(fs::read(legacy.path().join(ORIGINAL_FILE))?, original);
        assert!(
            list_offline(data.path())?
                .paths
                .iter()
                .flat_map(|f| &f.copies)
                .all(|entry| !entry.archived)
        );
        Ok(())
    }

    #[test]
    fn groups_live_copies_by_path_and_keeps_the_newest_modification_time() -> Result<()> {
        let data = tempfile::tempdir()?;
        let peer = peer(22, "SHA256:host")?;
        let target = "/etc/app [雪].conf";
        let other = "/app.conf";
        let (_old, old) = save(data.path(), &peer, target)?;
        let (_other, different) = save(data.path(), &peer, other)?;
        let (_latest, latest) = save(data.path(), &peer, target)?;
        let start = SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000);
        for (offset, path) in [&old, &different, &latest].into_iter().enumerate() {
            fs::OpenOptions::new()
                .write(true)
                .open(path)?
                .set_modified(start + Duration::from_secs(offset as u64))?;
        }
        let files = list(data.path(), &peer)?;
        assert_eq!(
            paths(&files),
            [
                (target, Some(start + Duration::from_secs(2))),
                (other, Some(start + Duration::from_secs(1)))
            ]
        );
        fs::remove_file(latest)?;
        let files = list(data.path(), &peer)?;
        assert_eq!(
            paths(&files),
            [
                (other, Some(start + Duration::from_secs(1))),
                (target, Some(start))
            ]
        );
        assert!(!files.scan_limited);
        Ok(())
    }

    #[test]
    fn keeps_registered_paths_past_the_default_visible_limit() -> Result<()> {
        let data = tempfile::tempdir()?;
        let peer = peer(22, "SHA256:host")?;
        let drafts = (0..65)
            .map(|index| save(data.path(), &peer, &format!("/work/{index}.txt")))
            .collect::<Result<Vec<_>>>()?;
        let files = list(data.path(), &peer)?;
        assert_eq!(files.paths.len(), drafts.len());
        assert!(!files.scan_limited);
        Ok(())
    }

    #[test]
    fn local_catalog_uses_only_registered_copies_for_the_verified_peer_and_path() -> Result<()> {
        let data = tempfile::tempdir()?;
        let original = peer(22, "SHA256:host")?;
        let remote = "/etc/file.txt";
        let (draft, copy) = save(data.path(), &original, remote)?;
        let (_different, foreign) = save(data.path(), &original, "/other/file.txt")?;
        let separate = peer(22, "SHA256:separate-host")?;
        let (_other_peer, other_copy) = save(data.path(), &separate, remote)?;
        fs::remove_file(draft.path().join(ORIGINAL_FILE))?;

        let target = LocalTarget::new(data.path(), &original, remote)?;
        let catalog = target.catalog()?;
        assert_eq!(catalog.copies.len(), 1);
        assert_eq!(catalog.copies[0].path, copy);
        assert_eq!(catalog.copies[0].action, CopyAction::Local);
        assert!(!catalog.copies[0].label.contains("Remote file changed"));
        assert!(target.validate(&copy).is_ok());
        assert!(target.validate(&foreign).is_err());
        assert!(target.validate(&other_copy).is_err());

        fs::remove_file(draft.path().join(RECOVERY_RECORD))?;
        assert!(target.validate(&copy).is_err());
        assert!(target.catalog()?.copies.is_empty());
        Ok(())
    }

    #[test]
    fn local_review_checks_the_original_and_compares_the_saved_bytes() -> Result<()> {
        let data = tempfile::tempdir()?;
        let peer = peer(22, "SHA256:host")?;
        let remote = "/file.txt";
        let original = "\u{feff}same text\r\nold line\r\n";
        let recovery = Recovery::new(data.path(), &peer, remote, "file.txt", original)?;
        let (draft, copy) = recovery.create("same text\nnew line\n", CopyFormat::Editor)?;
        let target = LocalTarget::new(data.path(), &peer, remote)?;
        let review = target.review(&copy)?;
        assert_eq!(review.text, "same text\nnew line\n");
        let diff = review.difference.expect("working copy comparison");
        assert_eq!(
            diff.changes
                .iter()
                .map(|change| change.text.as_str())
                .collect::<Vec<_>>(),
            [
                "[UTF-8 BOM] same text [CRLF]",
                "old line [CRLF]",
                "same text [LF]",
                "new line [LF]",
            ]
        );

        fs::write(&copy, original)?;
        assert!(
            target
                .review(&copy)?
                .difference
                .expect("working copy comparison")
                .changes
                .is_empty()
        );
        let baseline = draft.path().join(ORIGINAL_FILE);
        fs::write(&baseline, "different original")?;
        let altered = target.review(&copy)?;
        assert_eq!(altered.text, original);
        assert!(
            altered
                .difference
                .is_err_and(|error| error.contains("does not match"))
        );
        fs::remove_file(baseline)?;
        let missing = target.review(&copy)?;
        assert_eq!(missing.text, original);
        assert!(
            missing
                .difference
                .is_err_and(|error| error.contains("unavailable"))
        );
        assert!(target.validate(&copy).is_ok());
        assert_eq!(fs::read_to_string(&copy)?, original);
        Ok(())
    }

    #[test]
    fn comparison_uses_the_review_snapshot_until_refreshed_even_without_the_original() -> Result<()>
    {
        let data = tempfile::tempdir()?;
        let endpoint = peer(22, "SHA256:host")?;
        let remote = "/work/file.txt";
        let (_baseline, baseline) = save(data.path(), &endpoint, remote)?;
        let (draft, copy) = save(data.path(), &endpoint, remote)?;
        let foreign = peer(22, "SHA256:different")?;
        let (_different, different) = save(data.path(), &foreign, remote)?;
        let old = "\u{feff}same\r\nold line\r\n";
        let new = "same\nnew line\n";
        fs::write(&baseline, old)?;
        let target = LocalTarget::new(data.path(), &endpoint, remote)?;
        let old_review = target.review(&copy)?;
        assert_eq!(old_review.text, "modified");
        fs::write(&copy, new)?;
        fs::remove_file(draft.path().join(ORIGINAL_FILE))?;

        let old_comparison = target.compare(&baseline, &copy, &old_review)?;
        assert!(
            old_comparison
                .difference
                .changes
                .iter()
                .any(|line| line.text.contains("modified"))
        );
        assert!(
            old_comparison
                .difference
                .changes
                .iter()
                .all(|line| !line.text.contains("new line"))
        );
        let (entry, review) = target.refresh_review(&copy, false)?;
        assert_eq!(entry.path, copy);
        assert_eq!(review.text, new);
        assert!(review.difference.is_err());
        let comparison = target.compare(&baseline, &copy, &review)?;
        assert_eq!(
            comparison
                .difference
                .changes
                .iter()
                .map(|change| change.text.as_str())
                .collect::<Vec<_>>(),
            [
                "[UTF-8 BOM] same [CRLF]",
                "old line [CRLF]",
                "same [LF]",
                "new line [LF]"
            ]
        );
        assert_eq!(fs::read_to_string(&baseline)?, old);
        assert_eq!(fs::read_to_string(&copy)?, new);
        assert!(target.compare(&copy, &copy, &review).is_err());
        assert!(target.compare(&different, &copy, &review).is_err());
        assert!(target.refresh_review(&different, false).is_err());

        fs::write(&baseline, new)?;
        assert!(
            target
                .compare(&baseline, &copy, &review)?
                .difference
                .changes
                .is_empty()
        );
        fs::write(&baseline, b"invalid\0text")?;
        assert!(target.compare(&baseline, &copy, &review).is_err());
        assert!(!comparison.difference.changes.is_empty());
        Ok(())
    }

    #[test]
    fn offline_merge_uses_both_compared_snapshots_and_registers_the_reviewed_result() -> Result<()>
    {
        let data = tempfile::tempdir()?;
        let endpoint = peer(22, "SHA256:host")?;
        let remote = "/work/file.txt";
        let original = "\u{feff}first\r\nsecond\nthird\r\n";
        let create = |original, text| -> Result<(tempfile::TempDir, PathBuf)> {
            let recovery = Recovery::new(data.path(), &endpoint, remote, "file.txt", original)?;
            let (draft, path) = recovery.create(text, CopyFormat::Editor)?;
            recovery
                .index
                .as_ref()
                .unwrap()
                .publish(&recovery.record.target_sha256, draft.path())?;
            Ok((draft, path))
        };
        let (_first, selected) = create(original, "selected first\nsecond\nthird\n")?;
        let (_second, other) = create(original, "first\nsecond\ncomparison third\n")?;
        let (_stale, stale) = create("older original\n", "old draft\n")?;
        let identity = index_directory(data.path(), &endpoint)?.join(PEER_FILE);
        fs::remove_file(&identity)?;
        let files = list_offline(data.path())?;
        let target = &files.paths[0].target;
        assert!(files.paths[0].origin.is_none());
        let selected_review = target.review(&selected)?;
        assert!(
            target
                .compare(&stale, &selected, &selected_review)?
                .plan_merge(&selected_review)
                .is_err()
        );

        let comparison = target.compare(&other, &selected, &selected_review)?;
        fs::write(&selected, "unreviewed selected edit")?;
        fs::write(&other, "unreviewed comparison edit")?;
        let merge = comparison.plan_merge(&selected_review)?;
        assert!(merge.plan.conflicts.is_empty());
        let review = merge.review(merge.plan.render(&[])?)?;
        let expected = "\u{feff}selected first\r\nsecond\ncomparison third\r\n";
        assert_eq!(review.text, expected);
        fs::write(&selected, "edited again after review")?;
        let (saved, catalog) = target.save_merge(&merge, &review)?;
        assert_eq!(catalog.copies.len(), 4);
        assert_ne!(saved.path, selected);
        assert_ne!(saved.path, other);
        assert_eq!(fs::read_to_string(&saved.path)?, expected);
        assert_eq!(fs::read_to_string(&selected)?, "edited again after review");
        assert_eq!(fs::read_to_string(&other)?, "unreviewed comparison edit");
        assert!(!identity.exists());
        let files = list_offline(data.path())?;
        let persisted = &files.paths[0].target;
        assert_eq!(persisted.review(&saved.path)?.text, expected);

        fs::write(&other, "first\nsecond\ncomparison third\n")?;
        fs::write(&selected, "first\nsecond\nselected third\n")?;
        let (_, changed) = persisted.refresh_review(&selected, false)?;
        let conflict = persisted
            .compare(&other, &selected, &changed)?
            .plan_merge(&changed)?;
        assert_eq!(conflict.plan.conflicts.len(), 1);
        assert!(conflict.plan.render(&[None]).is_err());
        let choice = crate::app::text_diff::Side::Draft;
        let review = conflict.review(conflict.plan.render(&[Some(choice)])?)?;
        assert!(review.text.contains("selected third"));
        assert!(!review.text.contains("comparison third"));
        Ok(())
    }

    #[test]
    fn offline_merge_keeps_an_imported_format_change_beside_a_legacy_editor_edit() -> Result<()> {
        let data = tempfile::tempdir()?;
        let endpoint = peer(22, "SHA256:host")?;
        let remote = "/work/file.txt";
        let original = "first\nsecond\r\nthird\r\n";
        let imported = "\u{feff}first\r\nsecond\r\nthird\r\n";
        let edited = "first\nsecond\nnew third\n";
        let recovery = Recovery::new(data.path(), &endpoint, remote, "file.txt", original)?;
        let Update::Reviewed {
            copy: imported_path,
            ..
        } = recovery.import(imported)?
        else {
            panic!("expected a reviewed import");
        };
        let (editor_folder, editor_path) = recovery.create(edited, CopyFormat::Editor)?;
        recovery
            .index
            .as_ref()
            .unwrap()
            .publish(&recovery.record.target_sha256, editor_folder.path())?;

        let target = list_offline(data.path())?.paths.remove(0).target;
        let imported_review = target.review(&imported_path)?;
        let editor_review = target.review(&editor_path)?;
        assert_eq!(imported_review.text, imported);
        assert_eq!(editor_review.text, edited);
        for (other, selected, review) in [
            (&imported_path, &editor_path, &editor_review),
            (&editor_path, &imported_path, &imported_review),
        ] {
            let merge = target
                .compare(other, selected, review)?
                .plan_merge(review)?;
            assert!(merge.plan.conflicts.is_empty());
            assert_eq!(
                merge.plan.render(&[])?,
                "\u{feff}first\r\nsecond\r\nnew third\r\n"
            );
        }
        Ok(())
    }

    #[test]
    fn editing_without_the_captured_original_keeps_the_existing_lineage() -> Result<()> {
        let data = tempfile::tempdir()?;
        let endpoint = peer(22, "SHA256:host")?;
        let remote = "/work/file.txt";
        let (draft, copy) = save(data.path(), &endpoint, remote)?;
        let (_other_draft, other) = save(data.path(), &endpoint, remote)?;
        let initial = "\u{feff}first\r\nsecond\nthird\r\n";
        let expected = "\u{feff}first\r\nnew second\nthird\r\n";
        fs::write(&copy, initial)?;
        fs::remove_file(draft.path().join(ORIGINAL_FILE))?;

        let target = list_offline(data.path())?.paths.remove(0).target;
        let source = target.edit_source(&copy)?;
        assert_eq!(source.text, initial);
        assert!(target.save_edit(&source, initial.into()).is_err());
        let mut editor = TextDraft::new(&source.text);
        editor.edit("first\rnew second\rthird\r");
        let (entry, catalog, review) = target.save_edit(&source, editor.contents())?;
        assert_eq!(catalog.copies.len(), 3);
        assert_ne!(entry.path, copy);
        assert_eq!(review.text, expected);
        assert!(review.difference.is_err());
        assert_eq!(fs::read_to_string(&entry.path)?, expected);
        assert_eq!(fs::read_to_string(&copy)?, initial);
        assert!(
            target
                .compare(&other, &entry.path, &review)?
                .plan_merge(&review)
                .is_ok()
        );
        Ok(())
    }

    #[test]
    fn ssh_review_preserves_the_selected_snapshot_and_the_live_baseline() -> Result<()> {
        let data = tempfile::tempdir()?;
        let endpoint = peer(22, "SHA256:host")?;
        let path = "/deploy.txt";
        let original = "\u{feff}header\r\nold entry\nold tail\r\n";
        let snapshot = "\u{feff}header\r\nsaved entry\nold tail\r\n";
        let current = "\u{feff}header\r\nold entry\ncurrent tail\r\n";
        let recovery = Recovery::new(data.path(), &endpoint, path, "deploy.txt", original)?;
        let (draft, copy) = recovery.create(snapshot, CopyFormat::Editor)?;
        let target = LocalTarget::new(data.path(), &endpoint, path)?;
        let reviewed = target.review(&copy)?;
        fs::write(&copy, "edited after local review")?;
        fs::remove_file(draft.path().join(ORIGINAL_FILE))?;

        let Update::Refreshed {
            current: live,
            review,
        } = reviewed.review_on_ssh(current.into())?
        else {
            bail!("Expected independent local and remote changes to merge");
        };
        assert_eq!(live, current);
        assert!(review.merged);
        assert_eq!(
            review.draft.contents(),
            "\u{feff}header\r\nsaved entry\ncurrent tail\r\n"
        );
        let conflict = original.replace("old entry", "live entry");
        let Update::Conflicts { current, plan } = reviewed.review_on_ssh(conflict.clone())? else {
            bail!("Expected overlapping changes to require a choice");
        };
        assert_eq!(current, conflict);
        assert_eq!(plan.conflicts.len(), 1);
        assert!(plan.conflicts[0].draft.contains("saved entry"));
        assert!(plan.conflicts[0].remote.contains("live entry"));

        fs::write(&copy, snapshot)?;
        let missing = target.review(&copy)?;
        assert!(missing.review_on_ssh(conflict).is_err());
        let Update::Refreshed { current, review } = missing.review_on_ssh(original.into())? else {
            bail!("A matching original hash allows review without a saved baseline file");
        };
        assert_eq!(current, original);
        assert!(!review.merged);
        assert_eq!(review.draft.contents(), snapshot);
        Ok(())
    }

    #[test]
    fn requires_the_authenticating_peer_and_ignores_mismatched_or_unindexed_records() -> Result<()>
    {
        let data = tempfile::tempdir()?;
        let original = peer(22, "SHA256:original")?;
        let changed = peer(22, "SHA256:changed")?;
        assert_eq!(split_remote_file("/root.txt"), Some(("/", "root.txt")));
        assert!(split_remote_file("/var/../file.txt").is_none());
        assert!(split_remote_file("/var//file.txt").is_none());
        assert!(split_remote_file("/var/..").is_none());
        let (_folder, _copy) = save(data.path(), &original, "/var/file.txt")?;
        let legacy = Recovery::new(data.path(), &original, "/legacy", "legacy", "original")?;
        let (_legacy, _copy) =
            legacy.create("older working copy without index", CopyFormat::Editor)?;
        assert_eq!(list(data.path(), &original)?.paths.len(), 1);
        for separate in [changed, peer(2222, "SHA256:original")?] {
            let directory = index_directory(data.path(), &separate)?;
            fs::create_dir_all(&directory)?;
            let marker = marker(data.path(), &original)?;
            fs::copy(&marker, directory.join(marker.file_name().unwrap()))?;
            assert!(list(data.path(), &separate)?.paths.is_empty());
        }
        let marker = marker(data.path(), &original)?;
        let mut record: Record = serde_json::from_str(&fs::read_to_string(&marker)?)?;
        record.path = "/other/file.txt".into();
        fs::write(marker, serde_json::to_vec(&record)?)?;
        assert!(list(data.path(), &original)?.paths.is_empty());
        Ok(())
    }

    #[test]
    fn offline_index_distinguishes_hosts_with_the_same_remote_path() -> Result<()> {
        let data = tempfile::tempdir()?;
        let first = peer(22, "SHA256:first")?;
        let second = peer(22, "SHA256:second")?;
        let remote = "/etc/file.txt";
        let (_a, copy_a) = save(data.path(), &first, remote)?;
        let (_b, copy_b) = save(data.path(), &second, remote)?;
        let files = list_offline(data.path())?;
        assert_eq!(files.paths.len(), 2);
        let find = |peer: &BookmarkPeer| {
            files
                .paths
                .iter()
                .find(|file| file.origin.as_deref() == Some(&peer.destination_label()))
                .unwrap()
        };
        let file_a = find(&first);
        assert_eq!(file_a.path, remote);
        assert_eq!(file_a.target.catalog()?.copies[0].path, copy_a);
        assert!(file_a.target.validate(&copy_b).is_err());
        let file_b = find(&second);
        assert_eq!(file_b.path, remote);
        assert_eq!(file_b.target.catalog()?.copies[0].path, copy_b);
        assert!(file_b.target.validate(&copy_a).is_err());
        Ok(())
    }

    #[test]
    fn offline_legacy_markers_recover_without_guessing_the_hostname() -> Result<()> {
        let data = tempfile::tempdir()?;
        let first = peer(22, "SHA256:first")?;
        let foreign = peer(22, "SHA256:foreign")?;
        let remote = "/var/file.txt";
        let (folder, copy) = save(data.path(), &first, remote)?;
        let identity = index_directory(data.path(), &first)?.join(PEER_FILE);
        fs::remove_file(&identity)?;

        for _ in 0..2 {
            let files = list_offline(data.path())?;
            assert_eq!(files.paths.len(), 1);
            let file = &files.paths[0];
            assert_eq!(file.path, remote);
            assert!(file.origin.is_none());
            let review = file.target.review(&copy)?;
            assert_eq!(review.text, "modified");
            assert!(!review.difference.unwrap().changes.is_empty());
            // A foreign descriptor cannot attach its SSH identity to this marker.
            fs::write(&identity, serde_json::to_vec(&foreign)?)?;
        }

        let connected = list(data.path(), &first)?;
        assert_eq!(connected.paths.len(), 1);
        assert_eq!(
            list_offline(data.path())?.paths[0].origin.as_deref(),
            Some(first.destination_label().as_str()),
        );

        fs::remove_file(identity)?;
        fs::remove_file(folder.path().join(RECOVERY_RECORD))?;
        assert!(list_offline(data.path())?.paths.is_empty());
        Ok(())
    }
}
