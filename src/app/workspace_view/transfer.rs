use super::*;
use crate::workspace_window::shortcut;
use std::{borrow::Cow, path::PathBuf};
use w11term::workspace::{
    WorkspaceFile, WorkspaceIdentity, WorkspaceImport, WorkspaceImportRestriction,
};

#[derive(Default)]
pub(super) struct State {
    pending: Option<Arc<()>>,
    pub(super) review: Option<ImportDraft>,
}

impl State {
    pub(super) fn pending(&self) -> bool {
        self.pending.is_some()
    }
}

pub struct ImportDraft {
    path: PathBuf,
    name: String,
    layout: Workspace,
    summary: String,
    restrictions: Vec<WorkspaceImportRestriction>,
    profiles: Option<Result<import_profiles::Draft, String>>,
}

impl ImportDraft {
    fn open(path: PathBuf, profiles_path: &Path) -> anyhow::Result<Self> {
        let WorkspaceImport {
            name,
            layout,
            restrictions,
        } = WorkspaceFile::open_for_import(&path)?;
        let summary = review::summarize(&layout);
        let profiles = layout.referenced_ssh_profiles().next().is_some().then(|| {
            import_profiles::Draft::load(&layout, profiles_path)
                .map_err(|error| format!("{error:#}"))
        });
        Ok(Self {
            path,
            name,
            layout,
            summary,
            restrictions,
            profiles,
        })
    }

    fn mapped_layout(&self) -> anyhow::Result<Cow<'_, Workspace>> {
        match &self.profiles {
            Some(Ok(review)) => review.mapped_layout(&self.layout),
            _ => Ok(Cow::Borrowed(&self.layout)),
        }
    }

    fn reviewed_layout(&self, profiles_path: &Path) -> anyhow::Result<Cow<'_, Workspace>> {
        if let Some(review) = &self.profiles {
            let review = review.as_ref().map_err(|error| {
                anyhow::anyhow!("Could not review SSH profiles. Refresh SSH profiles. {error}")
            })?;
            review.check_current(profiles_path)?;
        }
        self.mapped_layout()
    }

    fn refresh_summary(&mut self) -> anyhow::Result<()> {
        self.summary = review::summarize(self.mapped_layout()?.as_ref());
        Ok(())
    }

    fn refresh_profiles(&mut self, path: &Path) -> anyhow::Result<()> {
        match self.profiles.as_mut() {
            Some(Ok(review)) => review.refresh(&self.layout, path)?,
            Some(review) => *review = Ok(import_profiles::Draft::load(&self.layout, path)?),
            None => return Ok(()),
        }
        self.refresh_summary()
    }
}

pub enum Action {
    Import,
    ImportFile(PathBuf),
    Export,
    CreateShortcut,
    Name(String),
    SelectProfile(Arc<()>, String, Option<usize>),
    RefreshProfiles,
    Save,
    Cancel,
    Finished(Arc<()>, Result<Option<Outcome>, String>),
}

pub enum Outcome {
    Import(ImportDraft),
    Export(PathBuf),
    Shortcut(PathBuf),
}

enum Transfer {
    Import(PathBuf),
    Export(WorkspaceFile),
    Shortcut {
        filename: String,
        profiles: PathBuf,
        identity: WorkspaceIdentity,
    },
}

enum Location {
    Provided(PathBuf),
    Dialog(usize, file_picker::Purpose),
}

impl TerminalApp {
    pub(super) fn workspace_transfer(
        &mut self,
        id: TabId,
        action: Action,
        context: &ComponentContext<Self>,
    ) {
        let owner = self.keyboard.hwnd().map(|window| window.0 as usize);
        let profiles = self.store.path().to_owned();
        let window = if matches!(action, Action::CreateShortcut) {
            self.shortcut_window_options()
        } else {
            Default::default()
        };
        let Some(page) = self.workspace_page_mut(id) else {
            return;
        };
        let (action, path) = match action {
            Action::Name(name) => {
                if let Some(draft) = &mut page.transfer.review {
                    draft.name = name;
                    page.status.clear();
                }
                return;
            }
            Action::SelectProfile(generation, name, index) => {
                if let Some(draft) = &mut page.transfer.review
                    && let Some(Ok(review)) = &mut draft.profiles
                    && review.select(&generation, name, index)
                {
                    page.status = draft
                        .refresh_summary()
                        .err()
                        .map_or_else(String::new, |err| format!("{err:#}"));
                }
                return;
            }
            Action::RefreshProfiles => {
                if let Some(draft) = &mut page.transfer.review {
                    page.status = draft
                        .refresh_profiles(&profiles)
                        .err()
                        .map_or_else(String::new, |err| format!("{err:#}"));
                }
                return;
            }
            Action::Save => {
                let Some(draft) = &page.transfer.review else {
                    return;
                };
                let name = draft.name.trim().to_owned();
                let result = (|| -> anyhow::Result<search::Metadata> {
                    let layout = draft.reviewed_layout(&profiles)?;
                    let identity =
                        WorkspaceStore::open()?
                            .save_checked(&name, &layout, None, |identity| Ok(identity.clone()))?;
                    Ok(search::Metadata::new(identity, &layout))
                })();
                match result {
                    Ok(metadata) => {
                        page.workspaces.insert(name.clone(), metadata);
                        page.transfer.review = None;
                        page.query.clear();
                        page.status = format!("Imported workspace {name}");
                    }
                    Err(error) => page.status = format!("{error:#}"),
                }
                return;
            }
            Action::Cancel => {
                page.transfer.review = None;
                page.status.clear();
                return;
            }
            Action::Finished(ticket, result) => {
                if page
                    .transfer
                    .pending
                    .take_if(|active| Arc::ptr_eq(active, &ticket))
                    .is_some()
                {
                    page.status = match result {
                        Ok(Some(Outcome::Import(draft))) => {
                            page.transfer.review = Some(draft);
                            String::new()
                        }
                        Ok(Some(Outcome::Export(path))) => {
                            format!("Exported workspace to {}", path.display())
                        }
                        Ok(Some(Outcome::Shortcut(path))) => {
                            format!("Saved Windows shortcut to {}", path.display())
                        }
                        Ok(None) => String::new(),
                        Err(error) => error,
                    };
                }
                return;
            }
            Action::Import | Action::ImportFile(_) if page.editor.is_some() => return,
            Action::Import => (Transfer::Import(profiles), None),
            Action::ImportFile(path) => (Transfer::Import(profiles), Some(path)),
            Action::Export => {
                let Some(file) = page.editor.as_ref().and_then(manage::Panel::export_file) else {
                    return;
                };
                (Transfer::Export(file), None)
            }
            Action::CreateShortcut => {
                let Some((name, identity)) = page
                    .editor
                    .as_ref()
                    .and_then(manage::Panel::saved_workspace)
                else {
                    return;
                };
                (
                    Transfer::Shortcut {
                        filename: shortcut::filename(name),
                        profiles,
                        identity: identity.clone(),
                    },
                    None,
                )
            }
        };
        if page.transfer.pending() || page.switching || page.transfer.review.is_some() {
            return;
        }
        let (location, status) = if let Some(path) = path {
            (Location::Provided(path), "Reading workspace file…")
        } else {
            let Some(owner) = owner else { return };
            let (purpose, status) = match &action {
                Transfer::Import(_) => (
                    file_picker::Purpose::WorkspaceFile { save: false },
                    "Choosing a workspace file…",
                ),
                Transfer::Export(_) => (
                    file_picker::Purpose::WorkspaceFile { save: true },
                    "Choosing a workspace destination…",
                ),
                Transfer::Shortcut { filename, .. } => (
                    file_picker::Purpose::WindowsShortcut(filename.clone(), window),
                    "Choosing where to save the Windows shortcut…",
                ),
            };
            (Location::Dialog(owner, purpose), status)
        };
        let ticket = Arc::new(());
        page.transfer.pending = Some(ticket.clone());
        page.status = status.into();
        let rejected = Message::Workspace(WorkspaceAction::Transfer(
            id,
            Action::Finished(
                ticket.clone(),
                Err("Workspace file worker unavailable".into()),
            ),
        ));
        context.spawn_background_with_rejection(
            move |scope| {
                let result = (|| -> anyhow::Result<_> {
                    let (path, window) = match location {
                        Location::Provided(path) => (path, Default::default()),
                        Location::Dialog(owner, purpose) => {
                            let Some(selection) = file_picker::pick(owner, purpose)? else {
                                return Ok(None);
                            };
                            (selection.path, selection.shortcut)
                        }
                    };
                    if scope.is_cancelled() {
                        return Ok(None);
                    }
                    Ok(Some(match action {
                        Transfer::Import(profiles_path) => {
                            Outcome::Import(ImportDraft::open(path, &profiles_path)?)
                        }
                        Transfer::Export(document) => {
                            document.export(&path)?;
                            Outcome::Export(path)
                        }
                        Transfer::Shortcut {
                            profiles, identity, ..
                        } => {
                            shortcut::save(&path, &profiles, &identity, &window)?;
                            Outcome::Shortcut(path)
                        }
                    }))
                })()
                .map_err(|error| format!("{error:#}"));
                Message::Workspace(WorkspaceAction::Transfer(
                    id,
                    Action::Finished(ticket, result),
                ))
            },
            rejected,
        );
    }
}

pub(super) fn view(
    id: TabId,
    draft: &ImportDraft,
    status: &str,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let profiles = if let Some(review) = &draft.profiles {
        let rows = match review {
            Ok(review) => review.rows(id, ctx),
            Err(error) => vec![KeyedView::new(
                "profiles-error",
                TextBlock::new()
                    .text(format!(
                        "Could not load SSH profiles. {}",
                        review::visible_text(error)
                    ))
                    .text_wrapping(TextWrapping::Wrap),
            )],
        };
        StackPanel::new().spacing(8.0).children((
            TextBlock::new().text("SSH profiles").font_size(18.0),
            StackPanel::new().spacing(8.0).keyed_children(rows),
            Button::new()
                .horizontal_alignment(HorizontalAlignment::Left)
                .on_click(ctx.callback(move |_| {
                    Message::Workspace(WorkspaceAction::Transfer(id, Action::RefreshProfiles))
                }))
                .content("Refresh SSH profiles"),
        ))
    } else {
        View::empty()
    };
    let restrictions = if draft.restrictions.is_empty() {
        View::empty()
    } else {
        TextBlock::new()
            .text(
                draft
                    .restrictions
                    .iter()
                    .map(|item| item.message())
                    .collect::<Vec<_>>()
                    .join("\n"),
            )
            .text_wrapping(TextWrapping::Wrap)
            .into()
    };
    let visible_name = review::visible_text(&draft.name);
    let name_preview = if visible_name == draft.name {
        View::empty()
    } else {
        TextBlock::new()
            .text(format!(
                "Name with invisible characters shown · {visible_name}"
            ))
            .text_wrapping(TextWrapping::Wrap)
            .into()
    };
    ScrollViewer::new().content(
        StackPanel::new()
            .margin(24.0)
            .spacing(10.0)
            .max_width(720.0)
            .horizontal_alignment(HorizontalAlignment::Left)
            .children((
                TextBlock::new()
                    .text("Review imported workspace")
                    .font_size(24.0),
                TextBlock::new()
                    .text(review::visible_text(&draft.path.to_string_lossy()))
                    .text_wrapping(TextWrapping::Wrap),
                TextBox::new()
                    .automation_name("Imported workspace name")
                    .text(&draft.name)
                    .on_text_changed(ctx.callback(move |name| {
                        Message::Workspace(WorkspaceAction::Transfer(id, Action::Name(name)))
                    })),
                name_preview,
                TextBlock::new().text(format!(
                    "{} tabs · {} panes",
                    draft.layout.tabs.len(),
                    draft.layout.pane_count()
                )),
                restrictions,
                profiles,
                TextBlock::new()
                    .text(&draft.summary)
                    .text_wrapping(TextWrapping::Wrap)
                    .is_text_selection_enabled(true),
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(8.0)
                    .children((
                        Button::new()
                            .on_click(ctx.callback(move |_| {
                                Message::Workspace(WorkspaceAction::Transfer(id, Action::Cancel))
                            }))
                            .content("Cancel"),
                        Button::new()
                            .is_enabled(
                                !draft.name.trim().is_empty()
                                    && !draft.profiles.as_ref().is_some_and(Result::is_err),
                            )
                            .on_click(ctx.callback(move |_| {
                                Message::Workspace(WorkspaceAction::Transfer(id, Action::Save))
                            }))
                            .content("Save imported workspace"),
                    )),
                TextBlock::new()
                    .text(review::visible_text(status))
                    .text_wrapping(TextWrapping::Wrap),
            )),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use w11term::pane_layout::Layout;

    #[test]
    fn import_draft_reviews_projected_inline_ssh_options_and_keeps_the_file() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("workspace.json");
        let profiles = directory.path().join("profiles.json");
        let ssh: SshOptions = serde_json::from_value(serde_json::json!({
            "host": "example.test", "user": "ops", "auth": "agent"
        }))
        .unwrap();
        let layout = Workspace::capture([(&Layout::Leaf(1), 1)], 0, |_| {
            Ok(SavedSource::Ssh(Box::new(ssh.clone())))
        })
        .unwrap();
        WorkspaceFile::new("SSH workspace".into(), layout)
            .export(&path)
            .unwrap();
        let original = std::fs::read(&path).unwrap();

        let draft = ImportDraft::open(path.clone(), &profiles).unwrap();
        assert!(draft.summary.contains("ops@example.test:22"));
        assert!(!draft.restrictions.is_empty());
        let layout = draft.reviewed_layout(&profiles).unwrap();
        let source = &layout.tabs[0].layout.panes().next().unwrap().source;
        assert!(
            matches!(source, SavedSource::Ssh(ssh) if !matches!(ssh.authentication, Authentication::Agent))
        );
        assert_eq!(std::fs::read(path).unwrap(), original);
    }

    #[test]
    fn malformed_local_profile_catalog_requires_refresh_before_import_can_save() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("workspace.json");
        let profiles = directory.path().join("profiles.json");
        let layout = Workspace::capture([(&Layout::Leaf(1), 1)], 0, |_| {
            Ok(SavedSource::SavedProfile("Saved SSH".into()))
        })
        .unwrap();
        WorkspaceFile::new("SSH workspace".into(), layout)
            .export(&path)
            .unwrap();
        std::fs::write(&profiles, "invalid profile catalog").unwrap();

        let mut draft = ImportDraft::open(path, &profiles).unwrap();
        assert!(draft.summary.contains("SSH profile Saved SSH"));
        assert!(draft.reviewed_layout(&profiles).is_err());

        std::fs::write(
            &profiles,
            r#"{"profiles":{"Saved SSH":{"host":"example.test","user":"ops","auth":"none"}}}"#,
        )
        .unwrap();
        draft.refresh_profiles(&profiles).unwrap();
        assert!(draft.reviewed_layout(&profiles).is_ok());
    }
}
