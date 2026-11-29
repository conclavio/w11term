use super::*;
use crate::workspace_window::shortcut;
use std::{fmt::Write as _, path::PathBuf};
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
}

pub enum Action {
    Import,
    Export,
    CreateShortcut,
    Name(String),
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
    Import,
    Export(WorkspaceFile),
    Shortcut {
        filename: String,
        profiles: PathBuf,
        identity: WorkspaceIdentity,
    },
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
        let action = match action {
            Action::Name(name) => {
                if let Some(draft) = &mut page.transfer.review {
                    draft.name = name;
                    page.status.clear();
                }
                return;
            }
            Action::Save => {
                let Some(draft) = &page.transfer.review else {
                    return;
                };
                let name = draft.name.trim().to_owned();
                match WorkspaceStore::open()
                    .and_then(|store| store.save_checked(&name, &draft.layout, None, |_| Ok(())))
                {
                    Ok(()) => {
                        page.transfer.review = None;
                        page.insert_saved_name(&name);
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
            Action::Import => Transfer::Import,
            Action::Export => {
                let Some(file) = page.editor.as_ref().and_then(manage::Editor::export_file) else {
                    return;
                };
                Transfer::Export(file)
            }
            Action::CreateShortcut => {
                let Some((name, identity)) =
                    page.editor.as_ref().and_then(manage::Editor::shortcut)
                else {
                    return;
                };
                Transfer::Shortcut {
                    filename: shortcut::filename(name),
                    profiles,
                    identity: identity.clone(),
                }
            }
        };
        let Some(owner) = owner else { return };
        if page.transfer.pending() || page.switching || page.transfer.review.is_some() {
            return;
        }
        let (purpose, status) = match &action {
            Transfer::Import => (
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
                    let Some(selection) = file_picker::pick(owner, purpose)? else {
                        return Ok(None);
                    };
                    if scope.is_cancelled() {
                        return Ok(None);
                    }
                    let path = selection.path;
                    Ok(Some(match action {
                        Transfer::Import => {
                            let WorkspaceFile { name, layout, .. } = WorkspaceFile::open(&path)?;
                            let summary = summarize(&layout);
                            Outcome::Import(ImportDraft {
                                path,
                                name,
                                layout,
                                summary,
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
        let mut remaining = vec![&tab.layout];
        while let Some(layout) = remaining.pop() {
            match layout {
                SavedLayout::Leaf(pane) => {
                    if let Some(name) = &pane.pane_name {
                        let _ = write!(summary, "{} · ", diagnostics::safe_text(name.as_str()));
                    }
                    let _ = writeln!(
                        summary,
                        "{}",
                        diagnostics::safe_text(&describe(&pane.source))
                    );
                }
                SavedLayout::Split { first, second, .. } => {
                    remaining.extend([second.as_ref(), first.as_ref()])
                }
            }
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
