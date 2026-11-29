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
        diagnostics::safe_text(&format!("{name} · {address}"))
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
                let caption = diagnostics::safe_text(&format!(
                    "{} · {} {}{availability}",
                    source,
                    row.panes,
                    if row.panes == 1 { "pane" } else { "panes" }
                ));
                let mut alternatives = Self::alternatives(row).peekable();
                let picker: View = if alternatives.peek().is_some() {
                    let selected = target
                        .and_then(|target| Self::alternatives(row).position(|name| name == target))
                        .map_or(0, |index| index + 1);
                    let generation = self.generation.clone();
                    ComboBox::new()
                        .automation_name(diagnostics::safe_text(&format!(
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
                    )),
                )
            })
            .collect()
    }
}
