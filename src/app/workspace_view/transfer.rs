use super::*;
use crate::workspace_window::shortcut;
use std::{borrow::Cow, fmt::Write as _, path::PathBuf};
use w11term::workspace::{WorkspaceFile, WorkspaceIdentity};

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
    profiles: Option<Result<import_profiles::Draft, String>>,
}

impl ImportDraft {
    fn mapped_layout(&self) -> anyhow::Result<Cow<'_, Workspace>> {
        match &self.profiles {
            Some(Ok(review)) => review.mapped_layout(&self.layout),
            _ => Ok(Cow::Borrowed(&self.layout)),
        }
    }

    fn refresh_summary(&mut self) -> anyhow::Result<()> {
        self.summary = summarize(self.mapped_layout()?.as_ref());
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
                    if let Some(Ok(review)) = &draft.profiles {
                        review.check_current(&profiles)?;
                    }
                    let layout = draft.mapped_layout()?;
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
            Action::Import => (Transfer::Import(profiles), None),
            Action::ImportFile(path) => (Transfer::Import(profiles), Some(path)),
            Action::Export => {
                let Some(file) = page.editor.as_ref().and_then(manage::Editor::export_file) else {
                    return;
                };
                (Transfer::Export(file), None)
            }
            Action::CreateShortcut => {
                let Some((name, identity)) = page
                    .editor
                    .as_ref()
                    .and_then(manage::Editor::saved_workspace)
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
                    file_picker::Purpose::WorkspaceShortcut(filename.clone()),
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
                    let path = match location {
                        Location::Provided(path) => path,
                        Location::Dialog(owner, purpose) => {
                            let Some(selection) = file_picker::pick(owner, purpose)? else {
                                return Ok(None);
                            };
                            selection.path
                        }
                    };
                    if scope.is_cancelled() {
                        return Ok(None);
                    }
                    Ok(Some(match action {
                        Transfer::Import(profiles_path) => {
                            let WorkspaceFile { name, layout, .. } = WorkspaceFile::open(&path)?;
                            let summary = summarize(&layout);
                            let profiles =
                                layout.referenced_ssh_profiles().next().is_some().then(|| {
                                    import_profiles::Draft::load(&layout, &profiles_path)
                                        .map_err(|error| format!("{error:#}"))
                                });
                            Outcome::Import(ImportDraft {
                                path,
                                name,
                                layout,
                                summary,
                                profiles,
                            })
                        }
                        Transfer::Export(document) => {
                            document.export(&path)?;
                            Outcome::Export(path)
                        }
                        Transfer::Shortcut {
                            profiles, identity, ..
                        } => {
                            shortcut::save(&path, &profiles, &identity)?;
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

fn summarize(workspace: &Workspace) -> String {
    let mut summary = String::new();
    for (index, tab) in workspace.tabs.iter().enumerate() {
        if index != 0 {
            summary.push('\n');
        }
        let _ = write!(summary, "Tab {}", index + 1);
        if let Some(title) = &tab.title {
            let _ = write!(summary, " · {}", diagnostics::safe_text(title.as_str()));
        }
        summary.push('\n');
        for pane in tab.layout.panes() {
            if let Some(name) = &pane.pane_name {
                let _ = write!(summary, "{} · ", diagnostics::safe_text(name.as_str()));
            }
            let _ = writeln!(
                summary,
                "{}",
                diagnostics::safe_text(&describe(&pane.source))
            );
        }
    }
    summary
}

fn describe(source: &SavedSource) -> String {
    match source {
        SavedSource::SavedProfile(name) => format!("SSH profile {name}"),
        SavedSource::Discovery(name) => format!("Browse SSH sessions on {name}"),
        SavedSource::HerdrDiscovery(name) => format!("Browse Herdr terminals on {name}"),
        SavedSource::Local { shell, .. } => {
            let mut text = format!("Run {}", shell.executable.display());
            if !shell.args.is_empty() {
                let _ = write!(text, " with arguments {:?}", shell.args);
            }
            if let Some(directory) = &shell.cwd {
                let _ = write!(text, " in {}", directory.display());
            }
            text
        }
        SavedSource::Demo => "Terminal lab".into(),
        SavedSource::Replay(path)
        | SavedSource::TimedReplay(path)
        | SavedSource::PausedReplay(path) => {
            format!("Replay {}", path.display())
        }
        SavedSource::ViewRecording(path) => format!("View recording {}", path.display()),
        SavedSource::Ssh(ssh) => host_groups::ssh_address(&ssh.user, &ssh.host, ssh.port),
        SavedSource::Startup { connection, launch } => {
            let mut text = describe(connection);
            if !launch.directory.is_empty() {
                let _ = write!(text, " · Directory {}", launch.directory);
            }
            if !launch.command.is_empty() {
                let _ = write!(text, " · Startup command {}", launch.command);
            }
            text
        }
        SavedSource::Durable { connection, .. } => {
            format!("Reattach saved session · {}", describe(connection))
        }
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
                    .text(format!("Could not load SSH profiles. {error}"))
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
                    .text(diagnostics::safe_text(&draft.path.to_string_lossy()))
                    .text_wrapping(TextWrapping::Wrap),
                TextBox::new()
                    .automation_name("Imported workspace name")
                    .text(&draft.name)
                    .on_text_changed(ctx.callback(move |name| {
                        Message::Workspace(WorkspaceAction::Transfer(id, Action::Name(name)))
                    })),
                TextBlock::new().text(format!(
                    "{} tabs · {} panes",
                    draft.layout.tabs.len(),
                    draft.layout.pane_count()
                )),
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
                            .is_enabled(!draft.name.trim().is_empty())
                            .on_click(ctx.callback(move |_| {
                                Message::Workspace(WorkspaceAction::Transfer(id, Action::Save))
                            }))
                            .content("Save imported workspace"),
                    )),
                TextBlock::new()
                    .text(status)
                    .text_wrapping(TextWrapping::Wrap),
            )),
    )
}
