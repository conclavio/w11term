use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs::File,
    io::{Read, Write},
    iter, path,
};
use w11term::sftp::valid_comparison_file_path;

const FORMAT: &str = "w11term-sftp-folder-check-policy";
const VERSION: u32 = 1;
const MAX_POLICY_BYTES: u64 = 1024 * 1024;

#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct SourcePolicy {
    pub root: Option<String>,
    pub destination: Option<String>,
}

impl SourcePolicy {
    fn is_empty(&self) -> bool {
        self.root.is_none() && self.destination.is_none()
    }
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Criteria {
    pub max_changed_paths: usize,
    pub path_prefixes: BTreeSet<String>,
    pub exclude_path_prefixes: BTreeSet<String>,
    pub require_matching_sha256: BTreeSet<String>,
    #[serde(skip_serializing_if = "SourcePolicy::is_empty")]
    pub reference: SourcePolicy,
    #[serde(skip_serializing_if = "SourcePolicy::is_empty")]
    pub current: SourcePolicy,
}

impl Criteria {
    fn set_option(&mut self, flag: &str, value: &str) -> Result<()> {
        match flag {
            "--max-changed-paths" => {
                self.max_changed_paths = value
                    .parse()
                    .with_context(|| format!("{flag} needs a whole number of paths"))?;
            }
            "--path-prefix" => {
                self.path_prefixes.insert(value.to_owned());
            }
            "--exclude-path-prefix" => {
                self.exclude_path_prefixes.insert(value.to_owned());
            }
            "--require-matching-sha256" => {
                self.require_matching_sha256.insert(value.to_owned());
            }
            "--reference-root" => self.reference.root = Some(value.to_owned()),
            "--current-root" => self.current.root = Some(value.to_owned()),
            "--reference-destination" => self.reference.destination = Some(value.to_owned()),
            "--current-destination" => self.current.destination = Some(value.to_owned()),
            _ => bail!("Unknown option {flag}"),
        }
        Ok(())
    }

    fn validate(&self) -> Result<()> {
        for path in self
            .path_prefixes
            .iter()
            .chain(&self.exclude_path_prefixes)
            .chain(&self.require_matching_sha256)
        {
            ensure!(
                valid_comparison_file_path(path),
                "{path:?} must be a relative SFTP path"
            );
        }
        for path in &self.require_matching_sha256 {
            ensure!(
                self.includes(path),
                "Required SHA-256 path {path:?} falls outside the selected scope"
            );
        }
        for source in [&self.reference, &self.current] {
            for label in source.root.iter().chain(&source.destination) {
                ensure!(
                    !label.is_empty() && !label.contains('\0'),
                    "A source expectation needs a nonempty root or destination"
                );
            }
        }
        Ok(())
    }

    pub(super) fn includes(&self, path: &str) -> bool {
        (self.path_prefixes.is_empty()
            || path_prefixes(path).any(|prefix| self.path_prefixes.contains(prefix)))
            && !path_prefixes(path).any(|prefix| self.exclude_path_prefixes.contains(prefix))
    }
}

pub(super) fn path_prefixes(path: &str) -> impl Iterator<Item = &str> {
    path.match_indices('/')
        .map(move |(index, _)| &path[..index])
        .chain(iter::once(path))
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Policy {
    format: String,
    schema_version: u32,
    criteria: Criteria,
}

impl Policy {
    fn open(file: &str) -> Result<Criteria> {
        let path = path::absolute(file)?;
        let context = || format!("Reading folder check policy {}", path.display());
        let file = File::open(&path).with_context(context)?;
        ensure!(file.metadata()?.is_file(), "Choose a regular policy file");
        let mut bytes = Vec::new();
        file.take(MAX_POLICY_BYTES + 1)
            .read_to_end(&mut bytes)
            .with_context(context)?;
        ensure!(
            bytes.len() as u64 <= MAX_POLICY_BYTES,
            "Folder check policy exceeds 1 MiB"
        );
        let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
        let policy: Self =
            serde_json::from_slice(bytes).context("Invalid folder check policy JSON")?;
        ensure!(
            policy.format == FORMAT,
            "Unrecognized folder check policy format"
        );
        ensure!(
            policy.schema_version == VERSION,
            "Unsupported folder check policy version {}",
            policy.schema_version
        );
        policy.criteria.validate()?;
        Ok(policy.criteria)
    }

    pub(super) fn write(criteria: Criteria, mut output: &mut dyn Write) -> std::io::Result<()> {
        let policy = Self {
            format: FORMAT.into(),
            schema_version: VERSION,
            criteria,
        };
        serde_json::to_writer_pretty(&mut output, &policy)?;
        writeln!(output)
    }
}

pub(super) struct Options<'a> {
    pub output_file: Option<&'a str>,
    policy_file: Option<&'a str>,
    criteria: Criteria,
}

impl<'a> Options<'a> {
    pub(super) fn parse(args: &'a [String]) -> Result<Self> {
        let mut output_file = None;
        let mut policy_file = None;
        let mut criteria = Criteria::default();
        let mut inline = false;
        let mut seen = BTreeSet::new();
        let mut args = args.iter().map(String::as_str);
        while let Some(flag) = args.next() {
            let value = args
                .next()
                .with_context(|| format!("{flag} needs a value"))?;
            if !matches!(
                flag,
                "--path-prefix" | "--exclude-path-prefix" | "--require-matching-sha256"
            ) {
                ensure!(seen.insert(flag), "{flag} can only be set once");
            }
            match flag {
                "--output-file" => {
                    ensure!(!value.is_empty(), "{flag} needs a path");
                    output_file = Some(value);
                }
                "--policy" => {
                    ensure!(!value.is_empty(), "{flag} needs a path");
                    policy_file = Some(value);
                }
                _ => {
                    criteria.set_option(flag, value)?;
                    inline = true;
                }
            }
        }
        ensure!(
            policy_file.is_none() || !inline,
            "Use --policy by itself or specify criteria as options"
        );
        Ok(Self {
            output_file,
            policy_file,
            criteria,
        })
    }

    pub(super) fn check_criteria(self) -> Result<Criteria> {
        if let Some(file) = self.policy_file {
            Policy::open(file)
        } else {
            self.criteria.validate()?;
            Ok(self.criteria)
        }
    }

    pub(super) fn save(self, output: &mut dyn Write) -> std::io::Result<()> {
        Policy::write(self.criteria, output)
    }

    pub(super) fn validate_for_save(&self) -> Result<()> {
        ensure!(
            self.policy_file.is_none(),
            "Provide criteria options to save a policy"
        );
        self.criteria.validate()
    }
}
