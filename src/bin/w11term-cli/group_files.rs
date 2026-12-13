use super::offline::write_report;
#[path = "group_files/live.rs"]
pub(super) mod live;
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{collections::BTreeSet, io::Write, path, process::ExitCode};
use w11term::sftp::{
    TransferCancel,
    group_file_report::{MAX_HOSTS, Report},
    local_sha256, normalize_sha256, validate_group_upload_path,
};

pub(super) const VERB: &str = "check-ssh-group-files";
pub(super) const HELP: &str = concat!(
    "w11term-cli check-ssh-group-files REPORT [--expected-sha256 DIGEST | --local-file PATH] ",
    "[--require-address USER@HOST:PORT]... [--require-path PATH] [--require-unchanged] [--output-file PATH]\n",
    "Check every captured host offline. Use the supplied or recorded digest, or require all files to agree.\n",
    "Exit 0 for a complete match, 2 for a difference, 1 for invalid or incomplete evidence."
);

#[derive(Default)]
struct Options<'a> {
    output: Option<&'a str>,
    digest: Option<String>,
    local: Option<&'a str>,
    remote: Option<&'a str>,
    required: BTreeSet<&'a str>,
    unchanged: bool,
}

impl<'a> Options<'a> {
    fn parse(args: &'a [String]) -> Result<Self> {
        let mut options = Self::default();
        let mut args = args.iter().map(String::as_str);
        while let Some(flag) = args.next() {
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
            options.digest.is_none() || options.local.is_none(),
            "Choose either --expected-sha256 or --local-file"
        );
        Ok(options)
    }
}

pub(super) fn check(args: &[String], stdout: &mut dyn Write) -> Result<ExitCode> {
    let (input, args) = args.split_first().context(HELP)?;
    let options = Options::parse(args)?;
    let report = Report::open(&path::absolute(input)?)?;
    let expectation = expectation(&options, report.expected_sha256.as_deref())?;
    write_verdict(report, options, expectation, stdout)
}

fn expectation(
    options: &Options<'_>,
    recorded: Option<&str>,
) -> Result<(Option<String>, &'static str)> {
    Ok(if let Some(file) = options.local {
        (
            Some(local_sha256(
                &path::absolute(file)?,
                &TransferCancel::default(),
            )?),
            "local_file",
        )
    } else if let Some(digest) = &options.digest {
        (Some(digest.clone()), "argument")
    } else if let Some(digest) = recorded {
        (Some(digest.to_owned()), "report")
    } else {
        (None, "host_agreement")
    })
}

fn write_verdict(
    report: Report,
    options: Options<'_>,
    (expected, source): (Option<String>, &'static str),
    stdout: &mut dyn Write,
) -> Result<ExitCode> {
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
        .map(|host| {
            let current = host.current.as_ref();
            if let Some(file) = current {
                versions.insert(file);
            }
            let matches = current
                .zip(expected.as_ref())
                .map(|(file, digest)| file.sha256 == *digest);
            let unchanged = current
                .zip(host.first.as_ref())
                .map(|(after, before)| before == after);
            incomplete |= current.is_none() || (options.unchanged && unchanged.is_none());
            failed |= matches == Some(false) || (options.unchanged && unchanged == Some(false));
            json!({
                "pane_id": host.pane_id,
                "address": host.address,
                "sha256": current.map(|file| &file.sha256),
                "bytes": current.map(|file| file.bytes),
                "matches_expected": matches,
                "unchanged": unchanged,
            })
        })
        .collect();
    failed |= versions.len() > 1;
    let (status, code) = if !path_matches {
        ("inconclusive", ExitCode::FAILURE)
    } else if failed {
        ("failed", ExitCode::from(2))
    } else if incomplete {
        ("inconclusive", ExitCode::FAILURE)
    } else {
        ("passed", ExitCode::SUCCESS)
    };
    let result = json!({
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
    write_report(stdout, options.output, |output| {
        serde_json::to_writer_pretty(&mut *output, &result)?;
        writeln!(output)
    })?;
    Ok(code)
}
