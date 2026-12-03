use super::*;
use std::{collections::BTreeMap, ffi::OsStr};

const VERSION: u8 = 1;
const MAX_RECORDS: usize = 1024;

#[derive(Serialize, Deserialize)]
struct Record {
    version: u8,
    path: String,
    draft: String,
}

pub(super) struct Registration {
    directory: PathBuf,
    path: String,
}

#[derive(Default)]
pub struct Files {
    pub paths: Vec<(String, Option<SystemTime>)>,
    pub scan_limited: bool,
}

pub(in crate::app::file_drawer) struct LocalTarget {
    directory: PathBuf,
    digest: String,
    filename: String,
}

pub struct LocalReview {
    pub(in crate::app::file_drawer) text: String,
    pub(in crate::app::file_drawer) difference: Result<Difference, String>,
}

impl LocalTarget {
    pub(in crate::app::file_drawer) fn new(
        data: &Path,
        peer: &BookmarkPeer,
        remote: &str,
    ) -> Result<Self> {
        let (_, name) = split_remote_file(remote).context("Invalid remote working-copy path")?;
        let digest = target_digest(peer, remote)?;
        Ok(Self {
            directory: data.join("editor-work").join(&digest),
            digest,
            filename: working_name(name),
        })
    }

    pub(in crate::app::file_drawer) fn catalog(&self) -> Result<Catalog> {
        catalog(&self.directory, &self.digest, &self.filename, None)
    }

    pub(in crate::app::file_drawer) fn review(&self, path: &Path) -> Result<LocalReview> {
        let (draft, record) = self.validate(path)?;
        let text = w11term::sftp::local_preview_text(path, &TransferCancel::default())?;
        let difference = read_original(draft, &record)
            .map(|original| Difference::compare_files(&original, &text))
            .map_err(|error| format!("{error:#}"));
        Ok(LocalReview { text, difference })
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
            file_picker::Purpose::SaveEditorCopy(self.filename.clone()),
        )?
        else {
            return Ok(None);
        };
        self.validate(source)?;
        w11term::sftp::export_editor_copy(source, &selection.path)?;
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
            regular_directory(&self.directory)
                && path
                    .file_name()
                    .is_some_and(|name| name == self.filename.as_str()),
            "Choose a registered copy for this SSH file"
        );
        Ok((
            draft,
            registered_record(draft, &self.digest, &self.filename)?,
        ))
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
        }))
    }

    pub(super) fn publish(&self, target: &str, folder: &Path) -> Result<()> {
        let draft = folder
            .file_name()
            .and_then(OsStr::to_str)
            .filter(|name| draft_name(name))
            .context("Invalid working-copy folder name")?;
        fs::create_dir_all(&self.directory)?;
        ensure!(
            regular_directory(&self.directory),
            "Invalid working-copy index directory"
        );
        let record = Record {
            version: VERSION,
            path: self.path.clone(),
            draft: draft.into(),
        };
        let path = self.directory.join(marker_name(target, draft));
        let mut temporary = tempfile::NamedTempFile::new_in(&self.directory)?;
        serde_json::to_writer(temporary.as_file_mut(), &record)?;
        temporary.as_file().sync_all()?;
        temporary.persist(path)?;
        Ok(())
    }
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
    let mut scan_limited = false;
    for (index, entry) in fs::read_dir(directory)?.enumerate() {
        if index == MAX_RECORDS {
            scan_limited = true;
            break;
        }
        let Ok(entry) = entry else { continue };
        if let Ok((path, time)) = indexed_file(data, peer, &entry.path()) {
            let newest = paths.entry(path).or_insert(time);
            *newest = (*newest).max(time);
        }
    }
    let mut paths: Vec<_> = paths.into_iter().collect();
    paths.sort_unstable_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    Ok(Files {
        paths,
        scan_limited,
    })
}

fn indexed_file(
    data: &Path,
    peer: &BookmarkPeer,
    marker: &Path,
) -> Result<(String, Option<SystemTime>)> {
    let text = w11term::sftp::local_preview_text(marker, &TransferCancel::default())?;
    let record: Record = serde_json::from_str(&text)?;
    let (_, name) = split_remote_file(&record.path).context("Invalid indexed remote path")?;
    let target = target_digest(peer, &record.path)?;
    ensure!(
        record.version == VERSION
            && draft_name(&record.draft)
            && marker
                .file_name()
                .is_some_and(|name| name == marker_name(&target, &record.draft).as_str()),
        "Invalid working-copy index record"
    );
    let directory = data.join("editor-work").join(&target);
    ensure!(
        regular_directory(&directory),
        "Missing working-copy directory"
    );
    let draft = directory.join(&record.draft);
    let record_for_copy = registered_record(&draft, &target, &working_name(name))?;
    let meta = fs::symlink_metadata(draft.join(WORK_DIRECTORY).join(record_for_copy.filename))?;
    ensure!(
        meta.is_file() && !reparse_point(&meta),
        "Missing regular working copy"
    );
    Ok((record.path, meta.modified().ok()))
}

fn index_directory(data: &Path, peer: &BookmarkPeer) -> Result<PathBuf> {
    let digest = sha256(&serde_json::to_vec(peer)?);
    Ok(data.join("editor-work").join("recent").join(digest))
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
        let (folder, copy) = recovery.create("modified")?;
        recovery
            .index
            .as_ref()
            .unwrap()
            .publish(&recovery.record.target_sha256, folder.path())?;
        Ok((folder, copy))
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
            files.paths,
            [
                (target.into(), Some(start + Duration::from_secs(2))),
                (other.into(), Some(start + Duration::from_secs(1)))
            ]
        );
        fs::remove_file(latest)?;
        let files = list(data.path(), &peer)?;
        assert_eq!(
            files.paths,
            [
                (other.into(), Some(start + Duration::from_secs(1))),
                (target.into(), Some(start))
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
        let (draft, copy) = recovery.create("same text\nnew line\n")?;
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
        let (_legacy, _copy) = legacy.create("older working copy without index")?;
        assert_eq!(list(data.path(), &original)?.paths.len(), 1);
        for separate in [changed, peer(2222, "SHA256:original")?] {
            let directory = index_directory(data.path(), &separate)?;
            fs::create_dir_all(&directory)?;
            let marker = fs::read_dir(index_directory(data.path(), &original)?)?
                .next()
                .unwrap()?;
            fs::copy(marker.path(), directory.join(marker.file_name()))?;
            assert!(list(data.path(), &separate)?.paths.is_empty());
        }
        let marker = fs::read_dir(index_directory(data.path(), &original)?)?
            .next()
            .unwrap()?
            .path();
        let mut record: Record = serde_json::from_str(&fs::read_to_string(&marker)?)?;
        record.path = "/other/file.txt".into();
        fs::write(marker, serde_json::to_vec(&record)?)?;
        assert!(list(data.path(), &original)?.paths.is_empty());
        Ok(())
    }
}
