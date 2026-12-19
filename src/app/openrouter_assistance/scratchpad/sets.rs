//! Local check sets never bind to an SSH destination. Loading is an edit to the
//! current review, with the same capacity, destination and Run checks as typing.
use super::*;
use std::path::PathBuf;
use w11term::saved_check_sets::{CheckSet, Library};

#[cfg(test)]
mod tests;
mod view;

#[derive(Clone)]
pub enum Action {
    Open(Vec<Arc<str>>),
    Close,
    Search(String),
    Preview(usize, String),
    Browse,
    StartSave,
    StartEdit,
    Change(usize, String),
    AddCheck,
    MoveUp(usize),
    DropCheck(usize),
    Update(CheckSet),
    Name(String),
    Save(String),
    Load,
    Remove,
    ConfirmRemove,
    Restore,
}

#[derive(Default)]
pub(super) struct State {
    pub(super) picker: Option<Picker>,
    restore: Option<Restore>,
}

struct Restore {
    commands: Vec<Arc<str>>,
    previous: [Option<Arc<str>>; ReviewedCheck::MAX_GROUP],
    loaded: Vec<Arc<str>>,
}

pub(super) struct Picker {
    library: Library,
    query: String,
    page: Page,
    notice: Option<String>,
}

enum Page {
    Browse,
    Save(String),
    Edit(usize, CheckSet),
    Preview(usize),
    Remove(usize),
}

impl Picker {
    fn matches(&self) -> Vec<usize> {
        let query = Query::names_and_details(&self.query);
        let mut hits = self
            .library
            .entries()
            .iter()
            .enumerate()
            .filter_map(|(index, set)| {
                let fields = std::iter::once((set.name.as_str(), true))
                    .chain(set.commands.iter().map(|c| (c.as_str(), false)));
                Some((query.rank_text_fields(fields)?, index))
            })
            .collect::<Vec<_>>();
        hits.sort_by_key(|(rank, _)| *rank);
        hits.into_iter().map(|(_, index)| index).collect()
    }

    fn saved(&mut self, updated: anyhow::Result<Library>, success: String) {
        match updated {
            Ok(library) => {
                self.library = library;
                self.query.clear();
                self.page = Page::Browse;
                self.notice = Some(success);
            }
            Err(error) => self.notice = Some(format!("{error:#}")),
        }
    }
}

impl Draft {
    fn can_restore_set(&self) -> bool {
        self.sets
            .restore
            .as_ref()
            .is_some_and(|old| choices::same_commands(&old.loaded, &self.commands))
    }

    pub(super) fn edit_sets(
        &mut self,
        owner: Arc<()>,
        action: Action,
        capacity: usize,
        path: impl FnOnce() -> anyhow::Result<PathBuf>,
    ) {
        if !Arc::ptr_eq(&owner, &self.ticket) {
            return;
        }
        let can_save = matches!(action, Action::StartSave) && self.problem().is_none();
        let can_restore = matches!(action, Action::Restore) && self.can_restore_set();
        let Some(picker) = &mut self.sets.picker else {
            if let Action::Open(commands) = action
                && choices::same_commands(&commands, &self.commands)
            {
                let mut notice = None;
                let library = path()
                    .and_then(|path| Library::load(&path))
                    .unwrap_or_else(|err| {
                        notice = Some(format!("{err:#}"));
                        Library::default()
                    });
                self.sets.picker = Some(Picker {
                    library,
                    query: String::new(),
                    page: Page::Browse,
                    notice,
                });
                self.ticket = Arc::new(());
            }
            return;
        };
        match (&mut picker.page, action) {
            (_, Action::Close) => self.sets.picker = None,
            (_, Action::Browse) => {
                picker.page = Page::Browse;
                picker.notice = None;
            }
            (Page::Browse, Action::Search(query)) => {
                picker.query = query;
                return;
            }
            (Page::Browse, Action::Preview(index, query)) => {
                if picker.query != query || !picker.matches().contains(&index) {
                    return;
                }
                picker.page = Page::Preview(index);
                picker.notice = None;
            }
            (Page::Browse, Action::StartSave) if can_save => {
                picker.page = Page::Save(String::new());
                picker.notice = None;
            }
            (Page::Save(name), Action::Name(value)) => {
                *name = value;
                picker.notice = None;
                return;
            }
            (Page::Save(name), Action::Save(offered)) if *name == offered => {
                let set = CheckSet {
                    name: offered,
                    commands: self.commands.iter().map(ToString::to_string).collect(),
                };
                let result = path().and_then(|path| Library::update(&path, None, Some(set)));
                picker.saved(result, "Check set saved on this device.".into());
            }
            (Page::Preview(index), Action::StartEdit) => {
                picker.page = Page::Edit(*index, picker.library.entries()[*index].clone());
                picker.notice = None;
            }
            (Page::Edit(_, edited), Action::Name(name)) => {
                edited.name = name;
                picker.notice = None;
                return;
            }
            (Page::Edit(_, edited), Action::Change(i, value)) => {
                if let Some(line) = edited.commands.get_mut(i) {
                    *line = value.replace("\r\n", "\n").replace('\r', "\n");
                    picker.notice = None;
                }
                return;
            }
            (Page::Edit(_, edited), Action::AddCheck)
                if edited.commands.len() < ReviewedCheck::MAX_GROUP =>
            {
                edited.commands.push(String::new());
                picker.notice = None;
            }
            (Page::Edit(_, edited), Action::MoveUp(i)) if i > 0 && i < edited.commands.len() => {
                edited.commands.swap(i - 1, i);
                picker.notice = None;
            }
            (Page::Edit(_, edited), Action::DropCheck(i))
                if edited.commands.len() > 1 && i < edited.commands.len() =>
            {
                edited.commands.remove(i);
                picker.notice = None;
            }
            (Page::Edit(index, edited), Action::Update(offered)) if *edited == offered => {
                let original = &picker.library.entries()[*index];
                let updated =
                    path().and_then(|path| Library::update(&path, Some(original), Some(offered)));
                picker.saved(
                    updated,
                    "Check set updated. Your current review is unchanged.".into(),
                );
            }
            (Page::Preview(index), Action::Remove) => {
                picker.page = Page::Remove(*index);
                picker.notice = None;
            }
            (Page::Remove(index), Action::ConfirmRemove) => {
                let set = &picker.library.entries()[*index];
                let result = path().and_then(|path| Library::update(&path, Some(set), None));
                picker.saved(result, "Check set removed.".into());
            }
            (Page::Preview(index), Action::Load) => {
                let set = &picker.library.entries()[*index];
                if set.commands.len() > capacity {
                    return;
                }
                match path().and_then(|path| Library::load(&path)) {
                    Ok(latest) if latest.entries().contains(set) => {
                        let loaded: Vec<Arc<str>> =
                            set.commands.iter().map(|s| Arc::from(s.as_str())).collect();
                        self.sets.restore = Some(Restore {
                            commands: std::mem::replace(&mut self.commands, loaded.clone()),
                            previous: std::mem::take(&mut self.previous),
                            loaded,
                        });
                        self.sets.picker = None;
                    }
                    Ok(latest) => {
                        picker.library = latest;
                        picker.page = Page::Browse;
                        picker.notice = Some(
                            "That check set changed. Review the current version before loading."
                                .into(),
                        );
                    }
                    Err(error) => picker.notice = Some(format!("{error:#}")),
                }
            }
            (Page::Browse, Action::Restore) if can_restore => {
                let old = self.sets.restore.take().unwrap();
                self.commands = old.commands;
                self.previous = old.previous;
                self.sets.picker = None;
            }
            _ => return,
        }
        // A queued click from the previous screen must not approve a later preview.
        self.ticket = Arc::new(());
    }
}
