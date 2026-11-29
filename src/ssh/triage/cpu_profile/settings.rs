use super::{
    CpuCallGraph, CpuProfileCaptureReport, CpuProfileOptions, launch::CpuLaunchOptions,
    report::Target, validate_sampling,
};
use crate::ssh::triage::capture_settings;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;

const MAX_SETTINGS_KIB: u64 = 64;

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "mode", rename_all = "kebab-case", deny_unknown_fields)]
pub enum CpuCaptureSettings {
    Process {
        seconds: u8,
        frequency: u8,
        call_graph: CpuCallGraph,
    },
    Command(CpuLaunchOptions),
}

impl CpuCaptureSettings {
    fn validate(&self) -> Result<()> {
        match self {
            Self::Process {
                seconds, frequency, ..
            } => validate_sampling(*seconds, *frequency),
            Self::Command(options) => options.validate(),
        }
    }

    pub fn load_settings(path: &Path) -> Result<Self> {
        let settings = capture_settings::load::<Self>(path, "CPU capture", MAX_SETTINGS_KIB)?;
        settings.validate()?;
        Ok(settings)
    }

    pub fn settings_json(&self) -> Result<String> {
        self.validate()?;
        capture_settings::json(self)
    }

    pub fn save_settings(&self, path: &Path) -> Result<()> {
        crate::transcript::save(path, &self.settings_json()?, false)
            .context("Saving new CPU capture settings")
    }
}

impl From<&CpuProfileCaptureReport> for CpuCaptureSettings {
    fn from(report: &CpuProfileCaptureReport) -> Self {
        match &report.reviewed.target {
            Target::Process { options, .. } => (*options).into(),
            Target::Command { options, .. } => Self::Command(options.clone()),
        }
    }
}

impl From<CpuProfileOptions> for CpuCaptureSettings {
    fn from(options: CpuProfileOptions) -> Self {
        Self::Process {
            seconds: options.seconds,
            frequency: options.frequency,
            call_graph: options.call_graph,
        }
    }
}
