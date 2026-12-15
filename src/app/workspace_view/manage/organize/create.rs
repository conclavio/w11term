use super::*;
use std::path::Path;
use w11term::pane_layout::Layout;

/// Only existing layouts have an identity. New layouts require the name
/// to remain free all the way through the store's write lock.
#[derive(Clone, Copy)]
pub(in super::super) enum Base<'a> {
    Saved(&'a str, &'a WorkspaceEntry),
    New(&'a str, &'a Workspace),
}

impl Base<'_> {
    pub(super) fn layout(&self) -> &Workspace {
        match self {
            Self::Saved(_, entry) => &entry.layout,
            Self::New(_, layout) => layout,
        }
    }

    pub(super) fn name_error(&self, index: &search::Index) -> Option<String> {
        let Self::New(name, _) = self else {
            return None;
        };
        let name = name.trim();
        if name.is_empty() {
            return Some("Enter a name for the new workspace.".into());
        }
        if index.contains_key(name) {
            return Some("That workspace already exists. Choose another name.".into());
        }
        w11term::workspace::validate_name(name)
            .err()
            .map(|error| error.to_string())
    }

    pub(super) fn save(&self, draft: &Draft, store: &WorkspaceStore) -> anyhow::Result<()> {
        match self {
            Self::Saved(name, entry) => draft.save(store, name, entry),
            Self::New(name, _) => {
                if let Some(error) = draft.error() {
                    anyhow::bail!(error);
                }
                store.save_checked(name.trim(), &draft.layout, None, |_| Ok(()))
            }
        }
    }
}

pub(in crate::app::workspace_view) struct Creation(Stage);

enum Stage {
    Choosing(Arc<()>, Box<profile::Picker>),
    Building {
        name: String,
        initial: Workspace,
        draft: Draft,
    },
}

impl Creation {
    pub(super) fn draft_mut(&mut self) -> Option<&mut Draft> {
        match &mut self.0 {
            Stage::Choosing(..) => None,
            Stage::Building { draft, .. } => Some(draft),
        }
    }

    fn start(path: &Path, counts: BTreeMap<String, usize>) -> anyhow::Result<Self> {
        let picker = profile::Picker::load(profile::Target::First, path, counts)?;
        Ok(Self(Stage::Choosing(Arc::new(()), Box::new(picker))))
    }

    pub(in super::super) fn changed(&self) -> bool {
        match &self.0 {
            Stage::Choosing(_, picker) => picker.has_selection(),
            Stage::Building { .. } => true,
        }
    }

    fn update(
        &mut self,
        command: Command,
        profiles: &Path,
        counts: BTreeMap<String, usize>,
    ) -> anyhow::Result<Outcome> {
        match &mut self.0 {
            Stage::Choosing(ticket, picker) => {
                let Command(origin, Edit::Profile(event)) = command else {
                    return Ok(Outcome::Ignored);
                };
                if !Arc::ptr_eq(&origin, ticket) {
                    return Ok(Outcome::Ignored);
                }
                match event {
                    profile::Event::Cancel => Ok(Outcome::Cancel),
                    profile::Event::Confirm(name, None) => {
                        let Some(source) = picker.first_source(profiles, &name)? else {
                            return Ok(Outcome::Ignored);
                        };
                        let initial =
                            Workspace::capture([(&Layout::Leaf(1), 1)], 0, |_| Ok(source.clone()))?;
                        self.0 = Stage::Building {
                            name: String::new(),
                            draft: Draft::new(&initial),
                            initial,
                        };
                        Ok(Outcome::Changed)
                    }
                    other => Ok(picker.edit(other)),
                }
            }
            Stage::Building {
                name,
                initial,
                draft,
            } => {
                if let Command(ticket, Edit::NewName(value)) = &command {
                    if Arc::ptr_eq(ticket, &draft.ticket)
                        && value != name
                        && draft.picker.is_none()
                        && draft.panes.is_none()
                    {
                        name.clone_from(value);
                        return Ok(Outcome::Changed);
                    }
                    return Ok(Outcome::Ignored);
                }
                draft.update(command, Base::New(name, initial), profiles, counts)
            }
        }
    }

    pub(in super::super) fn view(
        &self,
        id: TabId,
        page: &WorkspacePage,
        context: &ViewContext<TerminalApp>,
    ) -> View {
        match &self.0 {
            Stage::Choosing(ticket, picker) => {
                picker.view(id, ticket.clone(), None, &page.status, context)
            }
            Stage::Building {
                name,
                initial,
                draft,
            } => draft.view(id, Base::New(name, initial), page, context),
        }
    }
}

impl WorkspacePage {
    pub(in super::super) fn create_layout(
        &mut self,
        action: Action,
        profiles: &Path,
        counts: BTreeMap<String, usize>,
    ) {
        match (&mut self.editor, action) {
            (None, Action::New)
                if !self.switching
                    && !self.transfer.pending()
                    && self.transfer.review.is_none()
                    && self.replacement.is_none()
                    && self.startup.is_none() =>
            {
                match Creation::start(profiles, counts) {
                    Ok(creation) => {
                        self.editor = Some(Panel::New(creation));
                        self.status.clear();
                    }
                    Err(error) => self.status = format!("{error:#}"),
                }
            }
            (Some(Panel::New(creation)), Action::EditTabs(command)) => {
                match creation.update(command, profiles, counts) {
                    Ok(Outcome::Ignored) => {}
                    Ok(Outcome::Changed) => self.status.clear(),
                    Ok(Outcome::Cancel) => {
                        self.editor = None;
                        self.reload_workspaces();
                    }
                    Ok(Outcome::Saved) => {
                        let Stage::Building { name, .. } = &creation.0 else {
                            unreachable!()
                        };
                        let message = format!("Created workspace {}", name.trim());
                        self.editor = None;
                        self.query.clear();
                        self.reload_workspaces();
                        if self.status.is_empty() {
                            self.status = message;
                        }
                    }
                    Err(error) => self.status = format!("{error:#}"),
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_layout_cannot_replace_a_concurrent_save_and_can_be_renamed() {
        let temp = tempfile::tempdir().unwrap();
        let store = WorkspaceStore::new(temp.path().join("workspaces.json"));
        let initial =
            Workspace::capture([(&Layout::Leaf(1), 1)], 0, |_| Ok(SavedSource::Demo)).unwrap();
        let mut draft = Draft::new(&initial);
        draft
            .layout
            .add_profile_tab(SavedSource::SavedProfile("Build".into()))
            .unwrap();
        let base = Base::New("Desk", &initial);
        assert!(base.name_error(&search::Index::default()).is_none());
        store.save("Desk", &initial).unwrap();
        let concurrent = store.entry("Desk").unwrap();
        assert!(base.save(&draft, &store).is_err());
        assert_eq!(store.entry("Desk").unwrap(), concurrent);
        Base::New(" Desk copy ", &initial)
            .save(&draft, &store)
            .unwrap();
        let saved = store.entry("Desk copy").unwrap();
        assert_ne!(saved.identity, concurrent.identity);
        assert_eq!(saved.layout, draft.layout);
    }
}
