use super::*;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::io::{self, Write};

// Copy the captured inputs at invocation. Hashing text and serialization run
// in the export worker. Never serialize the UI, raw snapshots or error strings.
pub(super) struct Export {
    path: String,
    mode: Mode,
    completed_at: Arc<str>,
    expected: Option<String>,
    versions: usize,
    first: Option<Baseline>,
    rows: Vec<Row>,
}

struct Row {
    host: Offer,
    version: Option<usize>,
    file: Option<Snapshot>,
    matches: Option<bool>,
    change: Option<Change>,
}

impl PageState {
    pub(super) fn capture_export(&self) -> Option<Export> {
        let report = self.report.as_ref()?;
        if self.reading.is_some() || report.verify.pending() {
            return None;
        }
        Some(Export::capture(
            &self.hosts,
            self.path.clone(),
            self.mode,
            report,
        ))
    }
}

impl Export {
    pub(super) fn capture(hosts: &[Offer], path: String, mode: Mode, report: &Report) -> Self {
        let rows = hosts
            .iter()
            .enumerate()
            .map(|(index, host)| Row {
                host: host.clone(),
                version: report.rows[index].as_ref().ok().map(|version| version + 1),
                file: report.snapshot(index).cloned(),
                matches: report.matches_expected(index),
                change: report
                    .history
                    .as_ref()
                    .map(|history| history.changes[index]),
            })
            .collect();
        Export {
            path,
            mode,
            completed_at: report.completed_at.clone(),
            expected: report.verify.expected().map(str::to_owned),
            versions: report.versions.len(),
            first: report.history.as_ref().map(|history| history.first.clone()),
            rows,
        }
    }
}

fn fingerprint(file: &Snapshot) -> Value {
    let digest = match file {
        Snapshot::Text(text) => format!(
            "{:x}",
            bytes::Bytes::copy_from_slice(&Sha256::digest(text.as_bytes()))
        ),
        Snapshot::Hash { digest, .. } => digest.to_string(),
    };
    json!({ "bytes": file.bytes(), "sha256": digest })
}

impl Export {
    pub(super) fn write_json(self, mut output: impl Write) -> io::Result<()> {
        serde_json::to_writer_pretty(&mut output, &self.document())?;
        output.write_all(b"\n")
    }

    pub(super) fn document(self) -> Value {
        let mut readable = 0;
        let hosts: Vec<_> = self
            .rows
            .into_iter()
            .enumerate()
            .map(|(index, row)| {
                let status = if row.file.is_some() {
                    readable += 1;
                    "readable"
                } else {
                    "unavailable"
                };
                let first = self
                    .first
                    .as_ref()
                    .and_then(|first| first.files[index].as_ref());
                json!({
                    "pane_id": row.host.pane,
                    "display_name": row.host.name,
                    "address": row.host.address,
                    "reviewed_generation": row.host.generation,
                    "status": status,
                    "version": row.version,
                    "current": row.file.as_ref().map(fingerprint),
                    "matches_expected": row.matches,
                    "first": first.map(fingerprint),
                    "change": row.change.map(|change| match change {
                        Change::Same => "unchanged",
                        Change::Changed => "changed",
                        Change::Lost => "lost",
                        Change::Recovered => "recovered",
                        Change::Unavailable => "unavailable",
                    }),
                })
            })
            .collect();
        json!({
            "schema_version": 1,
            "kind": "ssh-group-file-comparison",
            "remote_path": self.path,
            "mode": match self.mode { Mode::Text => "text", Mode::Sha256 => "sha256" },
            "completed_at": self.completed_at.as_ref(),
            "first_completed_at": self.first.as_ref().map(|first| first.completed_at.as_ref()),
            "expected_sha256": self.expected,
            "counts": {
                "hosts": hosts.len(),
                "readable": readable,
                "unavailable": hosts.len() - readable,
                "versions": self.versions,
            },
            "hosts": hosts,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exports_all_rows_using_exact_bytes_without_exporting_text_or_read_errors() {
        let original = Report::from_reads(vec![Ok("abc".into()), Ok("old secret".into())]);
        let mut report =
            Report::from_reads(vec![Ok("abc".into()), Err("private error content".into())])
                .compare_to_first(Some(original.baseline()));
        report.show = Show::Unavailable;
        let mut page = PageState {
            hosts: (1..=2)
                .map(|pane| Offer {
                    pane,
                    generation: Some(17),
                    name: format!("Host {pane}"),
                    address: format!("dev@server-{pane}:22"),
                })
                .collect(),
            mode: Mode::Text,
            path: "/etc/app.conf".into(),
            report: Some(report),
            notice: None,
            reading: None,
        };
        let captured = page.capture_export().unwrap();
        page.report = None;
        let mut bytes = Vec::new();
        captured.write_json(&mut bytes).unwrap();
        let text = String::from_utf8(bytes).unwrap();
        w11term::sftp::group_file_report::Report::parse(text.as_bytes()).unwrap();
        for sensitive in ["\"abc\"", "old secret", "private error content"] {
            assert!(!text.contains(sensitive));
        }
        let data: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(
            data["counts"],
            json!({"hosts":2, "readable":1, "unavailable":1, "versions":1})
        );
        let rows = data["hosts"].as_array().unwrap();
        assert_eq!(
            rows[0]["current"]["sha256"],
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(rows[0]["current"], rows[0]["first"]);
        assert_eq!(rows[1]["first"]["bytes"], 10);
        assert!(rows[1]["current"].is_null());
        assert_eq!(rows[1]["change"], "lost");
    }
}
