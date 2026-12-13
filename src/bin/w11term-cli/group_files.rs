use super::offline::write_report;
#[path = "group_files/live.rs"]
pub(super) mod live;
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{collections::BTreeSet, io::Write, path, process::ExitCode};
use w11term::sftp::{
    TransferCancel,
    group_file_report::{FileChange, MAX_HOSTS, Report},
    local_sha256, normalize_sha256, validate_group_upload_path,
};

pub(super) const VERB: &str = "check-ssh-group-files";
pub(super) const HELP: &str = concat!(
    "w11term-cli check-ssh-group-files REPORT [--expected-sha256 DIGEST | --local-file PATH | --baseline REPORT] ",
    "[--require-address USER@HOST:PORT]... [--exact-roster] [--require-path PATH] [--require-unchanged] [--output-file PATH]\n",
    "--exact-roster requires exactly one report row for each named address and no others.\n",
    "Check each host against its saved file, one digest or the other hosts. Reads local files only.\n",
    "Exit 0 for a complete match, 2 for a difference, 1 for invalid or incomplete evidence."
);

#[derive(Default)]
struct Options<'a> {
    output: Option<&'a str>,
    digest: Option<String>,
    local: Option<&'a str>,
    baseline: Option<&'a str>,
    remote: Option<&'a str>,
    required: BTreeSet<&'a str>,
    exact_roster: bool,
    unchanged: bool,
}

impl<'a> Options<'a> {
    fn parse(args: &'a [String]) -> Result<Self> {
        let mut options = Self::default();
        let mut args = args.iter().map(String::as_str);
        while let Some(flag) = args.next() {
            if flag == "--exact-roster" {
                ensure!(!options.exact_roster, "Repeated --exact-roster");
                options.exact_roster = true;
                continue;
            }
            if flag == "--require-unchanged" && !options.unchanged {
                options.unchanged = true;
                continue;
            }
            let value = args
                .next()
                .filter(|text| !text.is_empty() && !text.starts_with("--"))
                .with_context(|| format!("Expected an option and value. {HELP}"))?;
            match flag {
                "--expected-sha256" if options.digest.is_none() => {
                    options.digest = Some(normalize_sha256(value)?)
                }
                "--local-file" if options.local.is_none() => options.local = Some(value),
                "--baseline" if options.baseline.is_none() => options.baseline = Some(value),
                "--require-path" if options.remote.is_none() => {
                    ensure!(
                        value.starts_with('/'),
                        "Provide an absolute remote file path"
                    );
                    validate_group_upload_path(value)?;
                    options.remote = Some(value);
                }
                "--require-address" => {
                    ensure!(
                        options.required.len() < MAX_HOSTS
                            && !value.chars().any(char::is_control)
                            && !value.trim().is_empty()
                            && options.required.insert(value),
                        "Invalid, repeated or excessive required address"
                    );
                }
                "--output-file" if options.output.is_none() => options.output = Some(value),
                _ => bail!("Unknown or repeated option. {HELP}"),
            }
        }
        ensure!(
            [options.digest.as_deref(), options.local, options.baseline]
                .into_iter()
                .flatten()
                .count()
                <= 1,
            "Choose only one of --expected-sha256, --local-file or --baseline"
        );
        ensure!(
            !options.exact_roster || options.required.len() >= 2,
            "--exact-roster requires at least two distinct --require-address values"
        );
        Ok(options)
    }

    fn validate_roster(&self, report: &Report) -> Result<()> {
        if self.exact_roster {
            let addresses: BTreeSet<_> = report
                .hosts
                .iter()
                .map(|host| host.address.as_str())
                .collect();
            ensure!(
                report.hosts.len() == self.required.len() && addresses == self.required,
                "The report must contain exactly one host per required SSH address and no other hosts"
            );
        }
        Ok(())
    }
}

pub(super) fn check(args: &[String], stdout: &mut dyn Write) -> Result<ExitCode> {
    let (input, args) = args.split_first().context(HELP)?;
    let options = Options::parse(args)?;
    let report = Report::open(&path::absolute(input)?)?;
    let expectation = expectation(&options, report.expected_sha256.as_deref())?;
    let (result, code) = evaluate(report, &options, &expectation)?;
    write_verdict(result, code, options.output, stdout)
}

enum Expectation {
    Agreement,
    Digest(String, &'static str),
    Baseline(Box<Report>),
}

fn expectation(options: &Options<'_>, recorded: Option<&str>) -> Result<Expectation> {
    Ok(if let Some(file) = options.baseline {
        Expectation::Baseline(Box::new(Report::open(&path::absolute(file)?)?))
    } else if let Some(file) = options.local {
        Expectation::Digest(
            local_sha256(&path::absolute(file)?, &TransferCancel::default())?,
            "local_file",
        )
    } else if let Some(digest) = &options.digest {
        Expectation::Digest(digest.clone(), "argument")
    } else if let Some(digest) = recorded {
        Expectation::Digest(digest.to_owned(), "report")
    } else {
        Expectation::Agreement
    })
}

fn evaluate(
    report: Report,
    options: &Options<'_>,
    expectation: &Expectation,
) -> Result<(Value, ExitCode)> {
    options.validate_roster(&report)?;
    let (expected, source, baseline) = match expectation {
        Expectation::Digest(digest, source) => (Some(digest.as_str()), *source, None),
        Expectation::Agreement => (None, "host_agreement", None),
        Expectation::Baseline(saved) => {
            let addresses = report
                .hosts
                .iter()
                .map(|host| host.address.clone())
                .collect::<Vec<_>>();
            let previous = saved.baseline_for(&report.remote_path, &addresses)?;
            (None, "baseline", Some(previous))
        }
    };
    let present: BTreeSet<_> = report
        .hosts
        .iter()
        .map(|host| host.address.as_str())
        .collect();
    let missing: Vec<_> = options.required.difference(&present).copied().collect();
    let path_matches = options
        .remote
        .is_none_or(|required| required == report.remote_path);
    let mut incomplete = !missing.is_empty() || !path_matches;
    let mut versions = BTreeSet::new();
    let mut failed = false;
    let hosts: Vec<Value> = report
        .hosts
        .iter()
        .enumerate()
        .map(|(index, host)| {
            let current = host.current.as_ref();
            if let Some(file) = current {
                versions.insert(file);
            }
            let prior = baseline
                .as_ref()
                .and_then(|saved| saved.files[index].as_ref());
            let change = baseline.as_ref().map(|_| {
                FileChange::between(
                    prior,
                    current.map(|file| (file.bytes, file.sha256.as_str())),
                )
            });
            let matches = match change {
                Some(FileChange::Same) => Some(true),
                Some(FileChange::Changed) => Some(false),
                Some(_) => {
                    incomplete = true;
                    None
                }
                None => current
                    .zip(expected)
                    .map(|(file, digest)| file.sha256 == digest),
            };
            let unchanged = current
                .zip(host.first.as_ref())
                .map(|(after, before)| before == after);
            incomplete |= current.is_none() || (options.unchanged && unchanged.is_none());
            failed |= matches == Some(false) || (options.unchanged && unchanged == Some(false));
            let mut row = json!({
                "pane_id": host.pane_id,
                "address": host.address,
                "sha256": current.map(|file| &file.sha256),
                "bytes": current.map(|file| file.bytes),
                "matches_expected": matches,
                "unchanged": unchanged,
            });
            if let Some(change) = change {
                row["baseline_sha256"] = json!(prior.map(|file| &file.sha256));
                row["baseline_bytes"] = json!(prior.map(|file| file.bytes));
                row["change_since_baseline"] = json!(change.name());
            }
            row
        })
        .collect();
    failed |= baseline.is_none() && versions.len() > 1;
    let (status, code) = if !path_matches {
        ("inconclusive", ExitCode::FAILURE)
    } else if failed {
        ("failed", ExitCode::from(2))
    } else if incomplete {
        ("inconclusive", ExitCode::FAILURE)
    } else {
        ("passed", ExitCode::SUCCESS)
    };
    let mut result = json!({
        "schema_version": 1,
        "status": status,
        "complete": !incomplete,
        "remote_path": report.remote_path,
        "required_path": options.remote,
        "path_matches": path_matches,
        "completed_at": report.completed_at,
        "first_completed_at": report.first_completed_at,
        "require_unchanged": options.unchanged,
        "missing_addresses": missing,
        "expected_sha256": expected,
        "expectation_source": source,
        "versions": versions.len(),
        "hosts": hosts,
    });
    if let Some(saved) = baseline {
        result["baseline_completed_at"] = json!(saved.completed_at);
    }
    if options.exact_roster {
        result["exact_roster"] = json!(true);
        result["required_addresses"] = json!(options.required);
    }
    Ok((result, code))
}

fn write_verdict(
    result: Value,
    code: ExitCode,
    destination: Option<&str>,
    stdout: &mut dyn Write,
) -> Result<ExitCode> {
    write_report(stdout, destination, |output| {
        serde_json::to_writer_pretty(&mut *output, &result)?;
        writeln!(output)
    })?;
    Ok(code)
}
