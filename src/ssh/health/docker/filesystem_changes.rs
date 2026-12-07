use super::{ContainerId, Target, triage};
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use std::{
    io::{Read, Seek, Write},
    time::Duration,
};
use tokio::io::AsyncWriteExt;
use tokio::sync::oneshot;

const PROBE: &str = include_str!("filesystem_changes.sh");
const DEADLINE: Duration = Duration::from_secs(12);
const MAX_OUTPUT: usize = 1024 * 1024;
const MAX_HEADER_BYTES: usize = 8 * 1024;
const MAX_CHANGES: usize = 16_384;
const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_ARCHIVE_BYTES: usize = MAX_FILE_BYTES as usize + 128 * 1024;
const COPY_DEADLINE: Duration = Duration::from_secs(45);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum FilesystemChangeKind {
    Added,
    Modified,
    Deleted,
}

impl FilesystemChangeKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Added => "Added",
            Self::Modified => "Modified",
            Self::Deleted => "Deleted",
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct ContainerFilesystemChange {
    pub path: String,
    pub kind: FilesystemChangeKind,
}

impl ContainerFilesystemChange {
    pub fn export_name(&self) -> Option<&str> {
        if self.kind == FilesystemChangeKind::Deleted {
            return None;
        }
        file_name(&self.path)
    }
}

impl Target {
    pub fn container_filesystem_changes_blocking(
        self,
        id: ContainerId,
        cancel: oneshot::Receiver<()>,
    ) -> Result<Vec<ContainerFilesystemChange>> {
        let bytes = self.read_blocking(
            "SSH Docker filesystem changes",
            triage::DiagnosticCommand::with_input(command(&id), request(&id)),
            DEADLINE,
            MAX_OUTPUT,
            cancel,
        )?;
        parse(&bytes)
    }

    pub fn copy_container_file_blocking(
        self,
        id: &ContainerId,
        path: &str,
        output: &mut impl Write,
    ) -> Result<()> {
        let expected = file_name(path).context("Choose an absolute container file path")?;
        let command = format!("{} {}", command(id), triage::quote(path));
        let mut archive = crate::ssh::NETWORK.block_on(async {
            let mut spool = tokio::fs::File::from_std(
                tempfile::tempfile().context("Staging the Docker archive")?,
            );
            self.read_on_connection_into(
                "SSH Docker file copy",
                command,
                COPY_DEADLINE,
                MAX_ARCHIVE_BYTES,
                false,
                &mut spool,
            )
            .await?;
            spool.flush().await.context("Flushing the Docker archive")?;
            Ok::<_, anyhow::Error>(spool.into_std().await)
        })?;
        archive.rewind()?;
        write_file(archive, expected, output)
    }
}

fn file_name(path: &str) -> Option<&str> {
    let relative = path.strip_prefix('/')?;
    if path.contains('\0')
        || relative
            .split('/')
            .any(|part| matches!(part, "" | "." | ".."))
    {
        return None;
    }
    relative.rsplit('/').next()
}

fn write_file(archive: impl Read, expected: &str, output: &mut impl Write) -> Result<()> {
    let mut archive = tar::Archive::new(archive);
    archive.set_ignore_zeros(true);
    let mut entries = archive
        .entries()
        .context("Reading the Docker file archive")?;
    let mut entry = entries
        .next()
        .context("Docker returned an empty archive")??;
    ensure!(
        entry.header().entry_type().is_file(),
        "Choose a regular container file"
    );
    ensure!(
        entry.path_bytes().as_ref() == expected.as_bytes(),
        "Docker returned a different container file"
    );
    let size = entry.size();
    ensure!(
        size <= MAX_FILE_BYTES,
        "Container files are limited to 64 MiB"
    );
    ensure!(
        std::io::copy(&mut entry, output).context("Writing the container file")? == size,
        "Docker returned an incomplete container file"
    );
    ensure!(
        entries.next().transpose()?.is_none(),
        "Docker returned more than one archive entry"
    );
    Ok(())
}

fn command(id: &ContainerId) -> String {
    format!(
        "/bin/sh -c {} w11term-docker-filesystem {}",
        triage::quote(PROBE),
        id.full(),
    )
}

fn request(id: &ContainerId) -> String {
    format!(
        "GET /containers/{}/changes HTTP/1.0\r\nHost: docker\r\nConnection: close\r\n\r\n",
        id.full()
    )
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct WireChange {
    path: String,
    kind: u8,
}

#[derive(Deserialize)]
struct WireError {
    message: String,
}

fn parse(bytes: &[u8]) -> Result<Vec<ContainerFilesystemChange>> {
    let body = response_body(bytes)?;
    let rows: Option<Vec<WireChange>> =
        serde_json::from_slice(body).context("Invalid Docker filesystem change records")?;
    let rows = rows.unwrap_or_default();
    ensure!(
        rows.len() <= MAX_CHANGES,
        "Docker reported too many filesystem changes"
    );
    let mut changes = Vec::with_capacity(rows.len());
    for row in rows {
        ensure!(
            !row.path.is_empty(),
            "Docker reported an empty filesystem change path"
        );
        let kind = match row.kind {
            0 => FilesystemChangeKind::Modified,
            1 => FilesystemChangeKind::Added,
            2 => FilesystemChangeKind::Deleted,
            _ => bail!("Docker reported an unknown filesystem change type"),
        };
        changes.push(ContainerFilesystemChange {
            path: row.path,
            kind,
        });
    }
    changes.sort_unstable_by(|left, right| {
        left.path
            .cmp(&right.path)
            .then_with(|| left.kind.cmp(&right.kind))
    });
    Ok(changes)
}

fn response_body(bytes: &[u8]) -> Result<&[u8]> {
    // This is one close-delimited HTTP/1.0 request, with no compression or
    // pipelining. Go's HTTP server also supplies a length for small replies.
    let end = bytes[..bytes.len().min(MAX_HEADER_BYTES)]
        .windows(4)
        .position(|bytes| bytes == b"\r\n\r\n")
        .context("Missing Docker Engine response headers")?;
    let header =
        std::str::from_utf8(&bytes[..end]).context("Invalid Docker Engine response headers")?;
    let body = &bytes[end + 4..];
    let mut lines = header.split("\r\n");
    let mut status = lines
        .next()
        .context("Missing Docker Engine status")?
        .split_whitespace();
    ensure!(
        matches!(status.next(), Some("HTTP/1.0" | "HTTP/1.1")),
        "Invalid Docker Engine response protocol"
    );
    let status = status
        .next()
        .context("Missing Docker Engine status")?
        .parse::<u16>()
        .context("Invalid Docker Engine status")?;
    let mut length = None;
    for header in lines {
        let (name, value) = header
            .split_once(':')
            .context("Invalid Docker Engine response header")?;
        ensure!(
            !name.eq_ignore_ascii_case("transfer-encoding"),
            "Unexpected Docker Engine transfer encoding"
        );
        if name.eq_ignore_ascii_case("content-length") {
            ensure!(length.is_none(), "Duplicate Docker Engine response length");
            length = Some(
                value
                    .trim()
                    .parse::<usize>()
                    .context("Invalid Docker Engine response length")?,
            );
        }
    }
    ensure!(
        length.is_none_or(|length| length == body.len()),
        "Incomplete Docker Engine response"
    );
    if status != 200 {
        if let Ok(error) = serde_json::from_slice::<WireError>(body) {
            let message: String = error.message.chars().take(512).collect();
            bail!("Docker Engine HTTP {status}: {message}");
        }
        bail!("Docker Engine HTTP {status}");
    }
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn archive(entries: &[(&str, tar::EntryType, &[u8])]) -> Vec<u8> {
        let mut archive = tar::Builder::new(Vec::new());
        for (path, kind, bytes) in entries {
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(*kind);
            header.set_size(bytes.len() as u64);
            if kind.is_symlink() {
                header.set_link_name("elsewhere").unwrap();
            }
            archive.append_data(&mut header, path, *bytes).unwrap();
        }
        archive.into_inner().unwrap()
    }

    #[test]
    fn copies_only_the_selected_regular_file_and_preserves_binary_bytes() -> Result<()> {
        let name = "new file\nD forged";
        let bytes = b"w\0z\n";
        assert_eq!(file_name("/data/new file\nD forged"), Some(name));
        for invalid in [
            "",
            "relative",
            "/",
            "/data/",
            "/data/../file",
            "/data/./file",
            "/data//file",
            "/bad\0path",
        ] {
            assert!(file_name(invalid).is_none(), "{invalid:?}");
        }
        let tar = archive(&[(name, tar::EntryType::Regular, bytes)]);
        let mut output = Vec::new();
        write_file(&tar[..], name, &mut output)?;
        assert_eq!(output, bytes);
        assert!(write_file(&tar[..], "different name", &mut Vec::new()).is_err());
        assert!(write_file(&tar[..513], name, &mut Vec::new()).is_err());
        let with_extra = archive(&[
            (name, tar::EntryType::Regular, bytes),
            ("second", tar::EntryType::Regular, b"second"),
        ]);
        assert!(write_file(&with_extra[..], name, &mut Vec::new()).is_err());
        for kind in [tar::EntryType::Symlink, tar::EntryType::Directory] {
            let tar = archive(&[(name, kind, b"")]);
            let mut output = Vec::new();
            assert!(write_file(&tar[..], name, &mut output).is_err());
            assert!(output.is_empty());
        }
        Ok(())
    }

    #[test]
    fn parses_all_change_kinds_and_preserves_line_breaks_in_paths() -> Result<()> {
        let body = br#"[{"Path":"/new file\nD fake path","Kind":1},{"Path":"/fixture-obsolete","Kind":2},{"Path":"/fixture-base","Kind":0}]"#;
        let mut reply =
            b"HTTP/1.0 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n"
                .to_vec();
        reply.extend(body);
        let changes = parse(&reply)?;
        assert_eq!(
            changes
                .iter()
                .map(|row| (&*row.path, row.kind))
                .collect::<Vec<_>>(),
            [
                ("/fixture-base", FilesystemChangeKind::Modified),
                ("/fixture-obsolete", FilesystemChangeKind::Deleted),
                ("/new file\nD fake path", FilesystemChangeKind::Added),
            ],
        );
        assert!(parse(b"HTTP/1.0 200 OK\r\nContent-Length: 4\r\n\r\nnull")?.is_empty());
        assert!(parse(b"HTTP/1.0 200 OK\r\nContent-Length: 2\r\n\r\n[]")?.is_empty());
        Ok(())
    }

    #[test]
    fn refuses_incomplete_or_unsupported_engine_replies() {
        for bytes in [
            &b"[]"[..],
            b"HTTP/1.0 200 OK\r\nContent-Length: 3\r\n\r\n[]",
            b"HTTP/1.0 200 OK\r\nContent-Length: 2\r\ncontent-length: 2\r\n\r\n[]",
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\n[]\r\n0\r\n\r\n",
            b"HTTP/1.0 200 OK\r\n\r\n[{\"Path\":\"/tmp/unsupported\",\"Kind\":7}]",
        ] {
            assert!(parse(bytes).is_err());
        }
        let error = parse(b"HTTP/1.0 404 Not Found\r\n\r\n{\"message\":\"No such container\"}")
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            "Docker Engine HTTP 404: No such container"
        );
    }

    #[test]
    fn requests_one_read_only_endpoint_and_checks_the_container_identity_twice() -> Result<()> {
        let id = ContainerId::parse("b".repeat(64))?;
        let shell = command(&id);
        assert!(shell.ends_with(&format!(" w11term-docker-filesystem {}", id.full())));
        assert_eq!(
            request(&id),
            format!(
                "GET /containers/{}/changes HTTP/1.0\r\nHost: docker\r\nConnection: close\r\n\r\n",
                id.full()
            ),
        );
        assert!(shell.contains("docker system dial-stdio"));
        assert_eq!(PROBE.matches("verify_container \"$1\"").count(), 2);
        assert!(!shell.contains(".Config"));
        Ok(())
    }
}
