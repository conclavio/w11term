use super::*;
use std::borrow::Cow;
use w11term::workspace::ProfileReference;

pub(super) struct Draft {
    references: Vec<ProfileReference>,
    profiles: BTreeMap<String, SshOptions>,
    selected: BTreeMap<String, String>,
    generation: Arc<()>,
}

impl Draft {
    pub(super) fn load(layout: &Workspace, path: &Path) -> anyhow::Result<Self> {
        let profiles = ProfileStore::new(path.to_owned())?.load()?;
        let references = layout.profile_references(&profiles)?;
        Ok(Self {
            references,
            profiles,
            selected: BTreeMap::new(),
            generation: Arc::new(()),
        })
    }

    pub(super) fn refresh(&mut self, layout: &Workspace, path: &Path) -> anyhow::Result<()> {
        let mut new = Self::load(layout, path)?;
        new.selected = std::mem::take(&mut self.selected);
        new.selected.retain(|source, target| {
            self.profiles.get(target) == new.profiles.get(target)
                && new
                    .references
                    .iter()
                    .any(|row| &row.name == source && row.replacements.contains(target))
        });
        *self = new;
        Ok(())
    }

    pub(super) fn select(
        &mut self,
        generation: &Arc<()>,
        source: String,
        index: Option<usize>,
    ) -> bool {
        if !Arc::ptr_eq(&self.generation, generation) {
            return false;
        }
        let (Some(index), Some(row)) =
            (index, self.references.iter().find(|row| row.name == source))
        else {
            return false;
        };
        let target = if let Some(offset) = index.checked_sub(1) {
            let Some(target) = Self::alternatives(row).nth(offset) else {
                return false;
            };
            Some(target)
        } else {
            None
        };
        if self.selected.get(&source).map(String::as_str) == target {
            return false;
        }
        if let Some(target) = target {
            self.selected.insert(source, target.to_owned());
        } else {
            self.selected.remove(&source);
        }
        true
    }

    pub(super) fn check_current(&self, path: &Path) -> anyhow::Result<()> {
        let profiles = ProfileStore::new(path.to_owned())?.load()?;
        for row in &self.references {
            let name = self.selected.get(&row.name).unwrap_or(&row.name);
            anyhow::ensure!(
                self.profiles.get(name) == profiles.get(name),
                "SSH profile {name} changed. Refresh SSH profiles and review the selection before saving."
            );
        }
        Ok(())
    }

    pub(super) fn mapped_layout<'a>(
        &self,
        layout: &'a Workspace,
    ) -> anyhow::Result<Cow<'a, Workspace>> {
        if self.selected.is_empty() {
            return Ok(Cow::Borrowed(layout));
        }
        let (layout, _) = layout
            .clone()
            .remap_ssh_profiles(&self.selected, &self.profiles)?;
        Ok(Cow::Owned(layout))
    }

    fn alternatives(row: &ProfileReference) -> impl Iterator<Item = &str> {
        row.replacements
            .iter()
            .filter(|name| name.as_str() != row.name)
            .map(String::as_str)
    }

    fn label(&self, name: &str) -> String {
        let ssh = &self.profiles[name];
        let address = host_groups::ssh_address(&ssh.user, &ssh.host, ssh.port);
        review::visible_text(&format!("{name} · {address}"))
    }

    pub(super) fn rows(&self, id: TabId, context: &ViewContext<TerminalApp>) -> Vec<KeyedView> {
        self.references
            .iter()
            .map(|row| {
                let source = row.name.clone();
                let target = self.selected.get(&source);
                let compatible = row.replacements.contains(&source);
                let keep = if compatible {
                    format!("Keep {}", self.label(&source))
                } else {
                    "Keep reference for later".into()
                };
                let availability = if target.is_some() || compatible {
                    ""
                } else if self.profiles.contains_key(&source) {
                    " · Incompatible profile"
                } else {
                    " · Missing profile"
                };
                let caption = review::visible_text(&format!(
                    "{} · {} {}{availability}",
                    source,
                    row.panes,
                    if row.panes == 1 { "pane" } else { "panes" }
                ));
                let details = target
                    .or_else(|| compatible.then_some(&source))
                    .map(|target| profile_details(&self.profiles[target]))
                    .filter(|details| !details.is_empty())
                    .map_or_else(View::empty, |details| {
                        TextBlock::new()
                            .text(details)
                            .text_wrapping(TextWrapping::Wrap)
                            .into()
                    });
                let mut alternatives = Self::alternatives(row).peekable();
                let picker: View = if alternatives.peek().is_some() {
                    let selected = target
                        .and_then(|target| Self::alternatives(row).position(|name| name == target))
                        .map_or(0, |index| index + 1);
                    let generation = self.generation.clone();
                    ComboBox::new()
                        .automation_name(review::visible_text(&format!(
                            "Imported SSH profile {source}"
                        )))
                        .items_source(
                            std::iter::once(keep).chain(alternatives.map(|name| self.label(name))),
                        )
                        .selected_index(Some(selected))
                        .max_width(595.0)
                        .on_selection_changed(context.callback(move |index| {
                            Message::Workspace(WorkspaceAction::Transfer(
                                id,
                                transfer::Action::SelectProfile(
                                    generation.clone(),
                                    source.clone(),
                                    index,
                                ),
                            ))
                        }))
                        .into()
                } else {
                    TextBlock::new()
                        .text(if compatible {
                            keep
                        } else {
                            "No compatible saved SSH profiles".into()
                        })
                        .text_wrapping(TextWrapping::Wrap)
                        .into()
                };
                KeyedView::new(
                    // Native selection indices belong to the options in this snapshot.
                    format!(
                        "import-profile-{:p}-{}",
                        Arc::as_ptr(&self.generation),
                        row.name
                    ),
                    StackPanel::new().spacing(4.0).children((
                        TextBlock::new()
                            .text(caption)
                            .text_wrapping(TextWrapping::Wrap),
                        picker,
                        details,
                    )),
                )
            })
            .collect()
    }
}

fn profile_details(profile: &SshOptions) -> String {
    fn endpoint(label: &str, address: String, pin: Option<&str>, alias: Option<&str>) -> String {
        use std::fmt::Write as _;
        let mut line = format!("{label} {address}");
        if let Some(alias) = alias {
            let _ = write!(line, " · Host-key alias {alias}");
        }
        if let Some(pin) = pin {
            let _ = write!(line, " · Host-key pin {pin}");
        }
        review::visible_text(&line)
    }

    let mut lines = profile
        .proxy_jump
        .iter()
        .map(|hop| {
            endpoint(
                "Jump host",
                host_groups::ssh_address(&hop.user, &hop.host, hop.port),
                hop.host_key.as_deref(),
                hop.host_key_alias.as_deref(),
            )
        })
        .collect::<Vec<_>>();
    if profile.host_key.is_some() || profile.host_key_alias.is_some() {
        lines.push(endpoint(
            "Destination",
            host_groups::ssh_address(&profile.user, &profile.host, profile.port),
            profile.host_key.as_deref(),
            profile.host_key_alias.as_deref(),
        ));
    }
    if profile.dotfiles.is_some() {
        lines.push("Uses this profile’s approved dotfile sync".into());
    }
    if profile.tool_bundle.is_some() {
        lines.push("Uses this profile’s approved SSH tool sync".into());
    }
    for forward in &profile.local_forwards {
        if forward.start_on_connect {
            let (local, remote) = forward.ports();
            lines.push(format!("Starts local forward {local} → remote {remote}"));
        }
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_review_shows_the_local_route_pins_and_automatic_forwards() {
        let profile = serde_json::from_value(serde_json::json!({
            "host": "app.example.test", "user": "ops", "auth": "none",
            "host_key_alias": "app-production", "host_key": "SHA256:destination",
            "proxy_jump": [{
                "host": "bastion.example.test", "user": "ops", "port": 2222,
                "auth": "none", "host_key": "SHA256:bastion"
            }],
            "local_forwards": [
                {"local_port": 8000, "remote_port": 80, "start_on_connect": true},
                {"local_port": 8443, "remote_port": 443}
            ]
        }))
        .unwrap();

        assert_eq!(
            profile_details(&profile),
            "Jump host ops@bastion.example.test:2222 · Host-key pin SHA256:bastion\n\
             Destination ops@app.example.test:22 · Host-key alias app-production · Host-key pin SHA256:destination\n\
             Starts local forward 8000 → remote 80"
        );
    }
}
