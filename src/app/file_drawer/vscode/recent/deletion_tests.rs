use super::*;
use std::os::windows::fs::OpenOptionsExt;
use std::process::Command;
use windows::Win32::Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE};

const REMOTE: &str = "/work/settings.conf";

fn fixture_peer(fingerprint: &str) -> Result<BookmarkPeer> {
    Ok(serde_json::from_value(serde_json::json!({
        "host": "server",
        "user": "alice",
        "port": 22,
        "fingerprint": fingerprint,
    }))?)
}

fn indexed_target(data: &Path, peer: &BookmarkPeer) -> Result<Arc<LocalTarget>> {
    list(data, peer)?
        .paths
        .into_iter()
        .find(|entry| entry.path == REMOTE)
        .map(|entry| entry.target)
        .context("Expected the indexed fixture copy")
}

fn draft_directory(copy: &Path) -> &Path {
    copy.parent()
        .and_then(Path::parent)
        .expect("copy is under the draft's work directory")
}

fn copy_index_marker(
    data: &Path,
    peer: &BookmarkPeer,
    target: &LocalTarget,
    copy: &Path,
) -> Result<PathBuf> {
    let draft = draft_directory(copy)
        .file_name()
        .and_then(OsStr::to_str)
        .context("Expected a named fixture draft")?;
    Ok(index_directory(data, peer)?.join(marker_name(&target.digest, draft)))
}

struct ArchivedFixture {
    _data: tempfile::TempDir,
    target: Arc<LocalTarget>,
    copy: PathBuf,
    marker: PathBuf,
}

impl ArchivedFixture {
    fn new() -> Result<Self> {
        let data = tempfile::tempdir()?;
        let peer = fixture_peer("SHA256:fixture")?;
        let recovery = Recovery::new(data.path(), &peer, REMOTE, "settings.conf", "original")?;
        let copy = recovery.save_local_copy("archived changes")?;
        let target = indexed_target(data.path(), &peer)?;
        target.set_archived(copy.clone(), true)?;
        let marker = copy_index_marker(data.path(), &peer, &target, &copy)?;
        Ok(Self {
            _data: data,
            target,
            copy,
            marker,
        })
    }

    fn snapshot(&self) -> Result<Vec<Vec<u8>>> {
        let draft = draft_directory(&self.copy);
        [
            self.copy.clone(),
            draft.join(ORIGINAL_FILE),
            draft.join(RECOVERY_RECORD),
            draft.join(ARCHIVE_MARKER),
            self.marker.clone(),
        ]
        .iter()
        .map(|path| Ok(fs::read(path)?))
        .collect()
    }
}

#[test]
fn deleting_a_deployment_preserves_other_versions_and_exports() -> Result<()> {
    let data = tempfile::tempdir()?;
    let peer = fixture_peer("SHA256:fixture")?;
    let other_peer = fixture_peer("SHA256:other-fixture")?;
    let recovery = Recovery::new(data.path(), &peer, REMOTE, "settings.conf", "original")?;
    let other = Recovery::new(
        data.path(),
        &other_peer,
        REMOTE,
        "settings.conf",
        "other baseline",
    )?;
    let deployed = "exact deployed bytes\r\n";
    recovery.prepare_deployment(deployed)?.confirm()?;
    let sibling = recovery.save_local_copy("active sibling")?;
    let foreign = other.save_local_copy("archived elsewhere")?;
    let target = indexed_target(data.path(), &peer)?;
    let other_target = indexed_target(data.path(), &other_peer)?;
    let selected = target
        .match_deployment(deployed)?
        .newest
        .context("Expected the confirmed fixture deployment")?
        .path;
    assert!(target.set_archived(selected.clone(), true)?.archived);
    assert!(other_target.set_archived(foreign.clone(), true)?.archived);
    let selected_marker = copy_index_marker(data.path(), &peer, &target, &selected)?;
    let sibling_marker = copy_index_marker(data.path(), &peer, &target, &sibling)?;
    let foreign_marker = copy_index_marker(data.path(), &other_peer, &other_target, &foreign)?;
    let draft = draft_directory(&selected);
    assert!(draft.join(ARCHIVE_MARKER).is_file());
    assert!(deployment::receipt(draft)?.is_some());
    assert!(selected_marker.is_file());

    let export = data.path().join("exported-settings.conf");
    w11term::sftp::export_editor_text(&target.review(&selected)?.text, &export)?;
    let sibling_index = fs::read(&sibling_marker)?;
    let foreign_index = fs::read(&foreign_marker)?;
    assert!(target.delete_archived(&sibling).is_err());
    assert!(target.delete_archived(&foreign).is_err());
    target.delete_archived(&selected)?;

    assert!(!draft.try_exists()?);
    assert!(!selected_marker.try_exists()?);
    assert_eq!(fs::read(&sibling)?, b"active sibling");
    assert_eq!(fs::read(&foreign)?, b"archived elsewhere");
    assert_eq!(fs::read(&export)?, deployed.as_bytes());
    assert_eq!(fs::read(sibling_marker)?, sibling_index);
    assert_eq!(fs::read(foreign_marker)?, foreign_index);
    let catalog = list_offline(data.path())?;
    let entries: Vec<_> = catalog.paths.iter().flat_map(|file| &file.copies).collect();
    assert_eq!(entries.len(), 2);
    assert!(
        entries
            .iter()
            .any(|entry| entry.path == sibling && !entry.archived)
    );
    assert!(
        entries
            .iter()
            .any(|entry| entry.path == foreign && entry.archived)
    );
    Ok(())
}

#[test]
fn deleting_an_archived_copy_refuses_extra_entries_and_hard_links() -> Result<()> {
    let fixture = ArchivedFixture::new()?;
    let before = fixture.snapshot()?;
    let draft = draft_directory(&fixture.copy);
    for extra in [
        draft.join("keep-draft-note.txt"),
        fixture.copy.with_file_name("keep-editor-note.txt"),
    ] {
        fs::write(&extra, "unrelated fixture data")?;
        assert!(fixture.target.delete_archived(&fixture.copy).is_err());
        assert_eq!(fixture.snapshot()?, before);
        assert_eq!(fs::read_to_string(&extra)?, "unrelated fixture data");
        fs::remove_file(extra)?;
    }
    let link = draft
        .parent()
        .context("Expected a target directory")?
        .join("other-hard-link.txt");
    fs::hard_link(&fixture.copy, &link)?;
    assert!(fixture.target.delete_archived(&fixture.copy).is_err());
    assert_eq!(fixture.snapshot()?, before);
    assert_eq!(fs::read(&link)?, b"archived changes");
    Ok(())
}

#[test]
fn deleting_an_archived_copy_refuses_a_junction_in_place_of_work() -> Result<()> {
    let fixture = ArchivedFixture::new()?;
    let before = fixture.snapshot()?;
    let draft = draft_directory(&fixture.copy);
    let work = draft.join(WORK_DIRECTORY);
    let outside = draft
        .parent()
        .context("Expected a target directory")?
        .join("fixture-outside");
    fs::rename(&work, &outside)?;
    // NTFS junction creation does not require the Windows symlink privilege.
    let junction = Command::new("cmd.exe")
        .args([
            "/d",
            "/c",
            "mklink",
            "/j",
            WORK_DIRECTORY,
            r"..\fixture-outside",
        ])
        .current_dir(draft)
        .output()?;
    ensure!(
        junction.status.success(),
        "Creating the temporary fixture junction failed: {}{}",
        String::from_utf8_lossy(&junction.stdout),
        String::from_utf8_lossy(&junction.stderr)
    );
    assert!(reparse_point(&fs::symlink_metadata(&work)?));
    assert!(fixture.target.delete_archived(&fixture.copy).is_err());
    assert!(reparse_point(&fs::symlink_metadata(&work)?));
    assert_eq!(
        fs::read(outside.join(fixture.copy.file_name().unwrap()))?,
        b"archived changes"
    );
    fs::remove_dir(&work)?;
    fs::rename(outside, work)?;
    assert_eq!(fixture.snapshot()?, before);
    Ok(())
}

#[test]
fn deleting_an_archived_copy_leaves_all_assets_when_work_or_index_is_busy() -> Result<()> {
    let fixture = ArchivedFixture::new()?;
    let before = fixture.snapshot()?;
    for path in [&fixture.copy, &fixture.marker] {
        let busy = fs::OpenOptions::new()
            .read(true)
            .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE).0)
            .open(path)?;
        let refused = fixture.target.delete_archived(&fixture.copy);
        drop(busy);
        assert!(refused.is_err(), "accepted blocked path {}", path.display());
        assert_eq!(fixture.snapshot()?, before);
    }
    fixture.target.delete_archived(&fixture.copy)?;
    assert!(!draft_directory(&fixture.copy).try_exists()?);
    assert!(!fixture.marker.try_exists()?);
    Ok(())
}
