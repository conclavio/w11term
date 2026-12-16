use super::*;
use w11term::sftp::{UtilityTool, normalize_sha256};

pub(super) struct Downloads {
    architecture: UtilityArchitecture,
    needed: Vec<Needed>,
}

struct Needed {
    name: String,
    index: usize,
    sha256: String,
    download: UtilityDownload,
}

impl Review {
    pub(super) fn downloads(&self, command: Option<&str>, ticket: &Arc<()>) -> Option<Downloads> {
        if !Arc::ptr_eq(&self.ticket, ticket)
            || self.ready
            || (command.is_none() && self.manifest_sha256.is_none())
            || self.current.conflict
            || !self.bin_matches_active
            || self.bin_directory_plan.blocked_at.is_some()
            || self.managed_directory_plan.blocked_at.is_some()
            || (self.current.version.is_some() && !self.supports_atomic_replace)
            || self.tools.iter().any(|tool| tool.launcher == "conflict")
        {
            return None;
        }
        let architecture = self.host.architecture;
        let mut needed = Vec::new();
        for tool in &self.tools {
            if tool.retained.is_some() || tool.selected_build.is_some() {
                continue;
            }
            if command.is_some_and(|name| name != tool.name) {
                return None;
            }
            // Require a path forward for every unresolved command. Pick just the
            // first candidate, in the same order as the compatibility review.
            let (index, build) = tool.builds.iter().enumerate().find(|(_, build)| {
                build.architecture == architecture
                    && build.status == "invalid"
                    && build.download_needed
                    && build.download.is_some()
            })?;
            needed.push(Needed {
                name: tool.name.clone(),
                index,
                sha256: build.sha256.clone(),
                download: build.download.clone()?,
            });
        }
        (!needed.is_empty()).then_some(Downloads {
            architecture,
            needed,
        })
    }
}

impl Downloads {
    pub(super) fn describe(
        &self,
        fields: &mut Vec<KeyedView>,
        command: Option<&str>,
        architecture: &str,
    ) {
        let mut detail = |key: String, text: String| {
            fields.push(KeyedView::new(
                key,
                TextBlock::new()
                    .text(text)
                    .text_wrapping(TextWrapping::Wrap),
            ));
        };
        let count = self.needed.len();
        detail(
            "awaiting-build".into(),
            if command.is_some() {
                format!("Download the pinned {architecture} build to continue")
            } else {
                format!("Missing Linux builds · {count} for {architecture}")
            },
        );
        detail(
            "cache-only".into(),
            "Download to Windows and review again on SSH. Installation is a separate step.".into(),
        );
        for build in &self.needed {
            let name = &build.name;
            if command.is_none() {
                detail(format!("download-name-{name}"), name.clone());
            }
            detail(
                format!("download-source-{name}"),
                build.download.url().to_owned(),
            );
            if let UtilityDownload::TarGz {
                member,
                archive_sha256,
                ..
            }
            | UtilityDownload::Zip {
                member,
                archive_sha256,
                ..
            } = &build.download
            {
                detail(
                    format!("download-archive-{name}"),
                    format!(
                        "Archive member {member}\nArchive SHA-256 {}",
                        archive_sha256.trim()
                    ),
                );
            }
            detail(
                format!("download-pin-{name}"),
                format!("SHA-256 {}", build.sha256),
            );
        }
    }

    // Reports are sorted by command name. Rebind indices and pins to the
    // original manifest, never using a server-provided URL for a request.
    fn selected_bundle(&self, source: &UtilityBundle) -> Result<UtilityBundle, String> {
        let mut tools = Vec::with_capacity(self.needed.len());
        for needed in &self.needed {
            let build = source
                .tools
                .iter()
                .find(|tool| tool.name == needed.name)
                .and_then(|tool| tool.builds.get(needed.index))
                .filter(|build| {
                    build.architecture == self.architecture
                        && build.download.as_ref() == Some(&needed.download)
                        && normalize_sha256(&build.sha256).is_ok_and(|pin| pin == needed.sha256)
                })
                .ok_or_else(|| {
                    format!(
                        "The reviewed download for {} changed. Review the bundle again.",
                        needed.name
                    )
                })?;
            tools.push(UtilityTool {
                name: needed.name.clone(),
                builds: vec![build.clone()],
            });
        }
        Ok(UtilityBundle {
            tools,
            version: source.version,
            name: source.name.clone(),
            bin_directory: source.bin_directory.clone(),
        })
    }

    pub(super) fn fetch(
        &self,
        source: &UtilityBundle,
        progress: &tool_download::Progress,
        cancelled: impl Fn() -> bool,
    ) -> Result<(), String> {
        let selected = self.selected_bundle(source)?;
        fetch_tool_bundle_with_progress(
            &selected,
            Some(self.architecture),
            || cancelled() || progress.cancel.is_cancelled(),
            |current, total, name, arch| progress.preparing(current, total, name, arch),
        )
        .map_err(|error| format!("Downloading the reviewed Linux builds: {error:#}"))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture() -> (Review, UtilityBundle) {
        let mut source = builtin_tool_bundle("rg").unwrap();
        let rg = &mut source.tools[0];
        rg.builds
            .sort_by_key(|build| build.architecture == UtilityArchitecture::X86_64);
        let mut alternative = rg.builds[1].clone();
        alternative.sha256 = "a".repeat(64);
        rg.builds.push(alternative);
        source
            .tools
            .extend(builtin_tool_bundle("jq").unwrap().tools);
        let mut tools = serde_json::to_value(&source.tools).unwrap();
        for tool in tools.as_array_mut().unwrap().iter_mut() {
            tool["destination"] = json!("bin");
            tool["launcher"] = json!("missing");
            for build in tool["builds"].as_array_mut().unwrap() {
                build["status"] = json!("invalid");
                build["download_needed"] = json!(true);
            }
        }
        tools.as_array_mut().unwrap().reverse();
        let mut review: Review = serde_json::from_value(json!({
            "bundle": source.name, "host": {"architecture": "x86_64", "home": "/"},
            "bin_directory": "/.local/bin", "path_status": "present",
            "ready": false, "tools": tools, "current": {"conflict": false},
            "bin_directory_plan": {}, "managed_directory_plan": {},
            "bin_matches_active": true, "supports_atomic_replace": true
        }))
        .unwrap();
        review.manifest_sha256 = Some("pinned".into());
        (review, source)
    }

    #[test]
    fn downloads_one_candidate_per_unresolved_tool_for_the_host() {
        let (mut review, source) = fixture();
        let plan = review.downloads(None, &review.ticket).unwrap();
        let selected = plan.selected_bundle(&source).unwrap();
        assert_eq!(selected.tools.len(), 2);
        assert_eq!(selected.tools[0].name, "jq");
        assert_eq!(
            selected.tools[1].builds,
            [source.tools[0].builds[1].clone()]
        );
        assert!(selected.tools.iter().all(|tool| tool.builds.len() == 1
            && tool.builds[0].architecture == UtilityArchitecture::X86_64));
        assert!(review.downloads(Some("rg"), &review.ticket).is_none());
        review.tools[0].selected_build = Some(0);
        assert_eq!(
            review.downloads(None, &review.ticket).unwrap().needed.len(),
            1
        );
        review.tools[1].retained = Some(Retained {
            sha256: "kept".into(),
        });
        assert!(review.downloads(None, &review.ticket).is_none());
    }

    #[test]
    fn only_the_current_unblocked_review_can_request_recoverable_downloads() {
        let (mut review, _) = fixture();
        assert!(review.downloads(None, &Arc::new(())).is_none());
        review.current.conflict = true;
        assert!(review.downloads(None, &review.ticket).is_none());
        review.current.conflict = false;
        review.tools[0].builds[0].download_needed = false;
        assert!(review.downloads(None, &review.ticket).is_none());
        review.tools.remove(0);
        review.manifest_sha256 = None;
        assert!(review.downloads(None, &review.ticket).is_none());
        assert!(review.downloads(Some("rg"), &review.ticket).is_some());
        review.tools[0].launcher = "conflict".into();
        assert!(review.downloads(Some("rg"), &review.ticket).is_none());
    }

    #[test]
    fn source_must_still_match_reviewed_executable_archive_and_url() {
        let (review, source) = fixture();
        let plan = review.downloads(None, &review.ticket).unwrap();
        for field in ["sha256", "member", "archive_sha256", "url"] {
            let mut changed = serde_json::to_value(&source).unwrap();
            let build = &mut changed["tools"][0]["builds"][1];
            if field == "sha256" {
                build[field] = json!("b".repeat(64));
            } else {
                build["download"][field] = json!("changed");
            }
            assert!(
                plan.selected_bundle(&serde_json::from_value(changed).unwrap())
                    .is_err()
            );
        }
    }
}
