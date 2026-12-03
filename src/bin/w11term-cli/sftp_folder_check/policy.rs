use anyhow::{Context, Result, bail, ensure};
use std::{collections::BTreeSet, io::Write, path};
use w11term::sftp::folder_check::{Criteria, open_policy, write_policy};

fn set_option(criteria: &mut Criteria, flag: &str, value: &str) -> Result<()> {
    match flag {
        "--max-changed-paths" => {
            criteria.max_changed_paths = value
                .parse()
                .with_context(|| format!("{flag} needs a whole number of paths"))?;
        }
        "--path-prefix" => {
            criteria.path_prefixes.insert(value.to_owned());
        }
        "--exclude-path-prefix" => {
            criteria.exclude_path_prefixes.insert(value.to_owned());
        }
        "--require-matching-sha256" => {
            criteria.require_matching_sha256.insert(value.to_owned());
        }
        "--reference-root" => criteria.reference.root = Some(value.to_owned()),
        "--current-root" => criteria.current.root = Some(value.to_owned()),
        "--reference-destination" => criteria.reference.destination = Some(value.to_owned()),
        "--current-destination" => criteria.current.destination = Some(value.to_owned()),
        _ => bail!("Unknown option {flag}"),
    }
    Ok(())
}

pub(super) struct Options<'a> {
    pub output_file: Option<&'a str>,
    policy_file: Option<&'a str>,
    criteria: Criteria,
    inline: bool,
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
                    set_option(&mut criteria, flag, value)?;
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
            inline,
        })
    }

    pub(super) fn check_criteria(self, recorded: Option<&Criteria>) -> Result<Criteria> {
        if let Some(file) = self.policy_file {
            open_policy(&path::absolute(file)?)
        } else if !self.inline
            && let Some(criteria) = recorded
        {
            Ok(criteria.clone())
        } else {
            self.criteria.validate()?;
            Ok(self.criteria)
        }
    }

    pub(super) fn save(self, output: &mut dyn Write) -> std::io::Result<()> {
        write_policy(self.criteria, output)
    }

    pub(super) fn validate_for_save(&self) -> Result<()> {
        ensure!(
            self.policy_file.is_none(),
            "Provide criteria options to save a policy"
        );
        self.criteria.validate()
    }
}
