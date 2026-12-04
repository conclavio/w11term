use super::Limits;
use crate::ssh::health::saved::read_bounded;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    io::{self, BufWriter, Write},
    path::Path,
};

const KIND: &str = "w11term-ssh-group-health-policy";
const VERSION: u32 = 1;
const MAX_BYTES: u64 = 64 * 1024;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Policy {
    kind: String,
    schema_version: u32,
    limits: Limits,
}

impl Limits {
    pub fn load_policy(path: &Path) -> Result<Self> {
        let data = read_bounded(path, MAX_BYTES, "SSH group Health policy exceeds 64 KiB")?;
        let policy: Policy =
            serde_json::from_slice(&data).context("Invalid SSH group Health policy")?;
        ensure!(
            policy.kind == KIND && policy.schema_version == VERSION,
            "Expected a version 1 SSH group Health policy"
        );
        policy.limits.validate()?;
        Ok(policy.limits)
    }

    pub fn write_policy(&self, output: impl Write) -> io::Result<()> {
        self.validate().map_err(io::Error::other)?;
        let policy = Policy {
            kind: KIND.into(),
            schema_version: VERSION,
            limits: *self,
        };
        let mut output = BufWriter::new(output);
        serde_json::to_writer_pretty(&mut output, &policy)?;
        writeln!(output)?;
        output.flush()
    }
}
