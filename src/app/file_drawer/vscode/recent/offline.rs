use super::*;
use std::collections::HashMap;

const MAX_PEERS: usize = 1024;
const MAX_OFFLINE_RECORDS: usize = 4096;
const MAX_LEGACY_ENTRIES: usize = 8192;

pub(in crate::app::file_drawer) fn list_offline(data: &Path) -> Result<Files> {
    let work = data.join("editor-work");
    let index = work.join("recent");
    let metadata = match fs::symlink_metadata(&index) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Files::default()),
        Err(error) => return Err(error).context("Reading the working-copy index"),
    };
    ensure!(
        regular_directory(&work) && metadata.is_dir() && !reparse_point(&metadata),
        "Invalid working-copy index directory"
    );
    let mut paths = BTreeMap::new();
    let mut legacy = None;
    let mut remaining = MAX_OFFLINE_RECORDS;
    let mut scan_limited = false;
    for (count, entry) in fs::read_dir(index)?.enumerate() {
        if count == MAX_PEERS || remaining == 0 {
            scan_limited = true;
            break;
        }
        let Ok(entry) = entry else { continue };
        let directory = entry.path();
        if !entry.file_name().to_str().is_some_and(digest_name) || !regular_directory(&directory) {
            continue;
        }
        let peer = read_peer(data, &directory).ok();
        if peer.is_none() && legacy.is_none() {
            let (targets, limited) = legacy_targets(&work)?;
            legacy = Some(targets);
            scan_limited |= limited;
        }
        let origin: Option<Arc<str>> = peer.as_ref().map(|peer| peer.destination_label().into());
        let limited = visit_markers(&directory, &mut remaining, |marker| {
            let file = read_record(marker).and_then(|record| {
                let target = if let Some(peer) = &peer {
                    LocalTarget::new(data, peer, &record.path)?
                } else {
                    let (_, name) =
                        split_remote_file(&record.path).context("Invalid indexed remote path")?;
                    let digest = marker
                        .file_name()
                        .and_then(|name| legacy.as_ref()?.get(name))
                        .context("No registered draft matches the legacy working-copy index")?;
                    LocalTarget::from_digest(data, digest.clone(), name)
                };
                indexed_file(record, marker, target, origin.clone())
            });
            if let Ok(file) = file {
                insert_file(&mut paths, file);
            }
        })?;
        scan_limited |= limited;
    }
    Ok(sorted_files(paths, scan_limited))
}

fn digest_name(name: &str) -> bool {
    name.len() == 64
        && name
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
}

// A version-one marker's filename binds the exact target digest and draft
// directory, even when the digest's SSH endpoint is no longer available.
fn legacy_targets(work: &Path) -> Result<(HashMap<std::ffi::OsString, String>, bool)> {
    let mut remaining = MAX_LEGACY_ENTRIES;
    let mut targets = HashMap::new();
    for entry in fs::read_dir(work)? {
        if remaining == 0 {
            return Ok((targets, true));
        }
        remaining -= 1;
        let Ok(entry) = entry else { continue };
        let Ok(digest) = entry.file_name().into_string() else {
            continue;
        };
        let directory = entry.path();
        if !digest_name(&digest) || !regular_directory(&directory) {
            continue;
        }
        let Ok(drafts) = fs::read_dir(directory) else {
            continue;
        };
        for draft in drafts {
            if remaining == 0 {
                return Ok((targets, true));
            }
            remaining -= 1;
            let Ok(draft) = draft else { continue };
            let name = draft.file_name();
            if let Some(name) = name.to_str().filter(|name| draft_name(name))
                && regular_directory(&draft.path())
            {
                targets.insert(marker_name(&digest, name).into(), digest.clone());
            }
        }
    }
    Ok((targets, false))
}
