use super::{SavedLayout, SavedSource, Workspace, WorkspaceLaunch};
use anyhow::{Context, Result};
use std::path::Path;

/// Transient restore options. These never change the saved catalog.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WorkspaceSelection {
    pub tab_index: Option<usize>,
    pub skip_ssh_commands: bool,
}

impl WorkspaceSelection {
    pub fn is_full(self) -> bool {
        self == Self::default()
    }

    pub fn resolve(self, layout: Workspace, profiles: &Path) -> Result<WorkspaceLaunch> {
        let layout = match self.tab_index {
            Some(index) => layout.only_tab(index)?,
            None => layout,
        };
        // Validate every selected SSH destination before removing its recipe.
        let mut launch = WorkspaceLaunch::resolve(layout, profiles)?;
        if self.skip_ssh_commands {
            launch.skip_ssh_commands();
        }
        Ok(launch)
    }
}

impl Workspace {
    /// Keep the saved slots and focus. Other tabs need no profile lookup.
    pub fn only_tab(&self, index: usize) -> Result<Self> {
        let tab = self.tabs.get(index).with_context(|| {
            format!(
                "No saved tab at index {index} in a workspace with {} tabs",
                self.tabs.len()
            )
        })?;
        Ok(Self {
            active_tab: 0,
            tabs: vec![tab.clone()],
        })
    }
}

impl WorkspaceLaunch {
    pub fn skip_ssh_commands(&mut self) {
        for tab in &mut self.layout.tabs {
            without_commands(&mut tab.layout);
        }
    }
}

/// Transform only the resolved copy. Directory-only launches are ordinary
/// interactive shells. Without a directory the profile supplies the shell.
fn without_commands(layout: &mut SavedLayout) {
    match layout {
        SavedLayout::Split { first, second, .. } => {
            without_commands(first);
            without_commands(second);
        }
        SavedLayout::Leaf(pane) => {
            if let SavedSource::Startup { connection, launch } = &mut pane.source {
                if launch.directory.is_empty() {
                    pane.source = (**connection).clone();
                } else {
                    launch.command.clear();
                }
            }
        }
    }
}
