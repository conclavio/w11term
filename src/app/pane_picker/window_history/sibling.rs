//! Resolve a sibling pane on demand. Neither a result row nor a preview
//! keeps a frame store alive after its owning window closes.
use super::*;
use command_history::WindowCapture;
use directory_split::DirectorySource;

pub(in crate::app) struct Sibling {
    pub(in crate::app) capture: WindowCapture,
    pub(in crate::app) group: TabId,
    pub(in crate::app) shell: command_reference::ManualShell,
    pub(super) frames: FrameStore,
}

impl WindowHistoryReturn {
    pub(in crate::app) fn sibling(&self) -> Option<Selection> {
        let target = self.selection.0;
        (self.options.all_windows && target.window.is_some()).then_some(target)
    }
}

impl SearchPane {
    fn history_source(&self, window: u64, title: &str) -> Option<Sibling> {
        let source = self.directory_source.as_ref()?;
        if self.source.blocked || self.source.prompts.current().is_some() {
            return None;
        }
        let frame = self.source.frames.load();
        if frame.command_history.is_empty()
            || !pane_text::readable(&frame, self.events.shell_generation()?)
        {
            return None;
        }
        let pane = self.pane();
        let label = self.choice.pane_name.as_ref().unwrap_or(&self.choice.label);
        let ssh = match source {
            DirectorySource::Ssh { user, host, port } => {
                Some((user.as_str(), host.as_str(), *port))
            }
            _ => None,
        };
        let address = ssh.map(|(user, host, port)| format!("{user}@{host}:{port}"));
        let position = format!("{title} · Pane {pane}");
        let summary = format!("{label} · {} · {position}", self.choice.destination);
        let origin = format!(
            "{title} · {}",
            command_history::picker_origin(pane, ssh, label)
        );
        Some(Sibling {
            group: self.choice.group,
            frames: self.source.frames.clone(),
            shell: self.shell,
            capture: WindowCapture {
                window: Some(window),
                pane,
                source: source.clone(),
                label: label.clone(),
                profile: self.choice.profile.clone(),
                address,
                position,
                summary,
                origin,
                frame,
            },
        })
    }
}

impl TerminalApp {
    // Ctrl+Enter may pin a reference before any preview tab exists. A pin
    // identifies one generation and command, never a copy of its output.
    pub(in crate::app) fn sibling_capture_source(
        &self,
        capture: OutputCapture,
    ) -> Option<WindowCapture> {
        let selected = self
            .picker
            .as_ref()
            .and_then(Picker::selected_window_command)
            .map(|(target, _)| target)
            .filter(|target| target.pane == capture.pane && target.link == capture.link);
        if let Some(target) = selected {
            return Some(self.sibling_command(target)?.capture);
        }
        if let Some(target) = self.sibling_history_preview(capture.pane) {
            return Some(self.sibling_command(target)?.capture);
        }
        if self.history_reference != Some(capture) {
            return None;
        }
        let owner = self
            .sibling_pane_search_entries()
            .into_iter()
            .find(|owner| {
                owner
                    .entries
                    .iter()
                    .any(|entry| entry.pane() == capture.pane)
            })?;
        Some(
            self.sibling_history_source(owner.window, capture.pane)?
                .capture,
        )
    }

    // The worker may finish after a pane moved or started a prompt. Check
    // each sibling's current snapshot once before publishing its matches.
    pub(super) fn validate_sibling_results(&self, picker: &Picker, report: &mut Report) {
        let options = picker.window_history.options;
        if !options.all_windows {
            return;
        }
        let filter = Here::command_query(&picker.query, options.fuzzy)
            .0
            .filter(self);
        let mut panes = BTreeMap::new();
        report.rows.retain(|row| {
            let command_palette::CommandId::OpenWindowCommand(target, _) = row.id else {
                return false;
            };
            let Some(window) = target.window else {
                return true;
            };
            let Some(filter) = &filter else {
                return false;
            };
            if !filter.includes_login(target.pane) {
                return false;
            }
            let source = panes.entry((window, target.pane)).or_insert_with(|| {
                self.sibling_history_source(window, target.pane)
                    .map(|source| source.capture)
            });
            source.as_ref().is_some_and(|source| {
                source
                    .frame
                    .command_for_link(target.link)
                    .is_some_and(|command| {
                        filter.includes_directory(
                            &source.source,
                            command.reported_directory.as_deref(),
                        )
                    })
            })
        });
    }

    pub(in crate::app) fn append_sibling_history(
        &self,
        captures: &mut Vec<WindowCapture>,
        filter: &PaneFilter,
    ) {
        for owner in self.sibling_pane_search_entries() {
            let title = tab_windows::window_label(owner.window, owner.name.as_ref());
            for entry in owner.entries.iter() {
                let pane = entry.pane();
                if filter.includes_login(pane)
                    && self
                        .registry
                        .pane_input_in_window(owner.window, pane)
                        .is_some()
                    && let Some(source) = entry.history_source(owner.window, &title)
                {
                    captures.push(source.capture);
                }
            }
        }
    }

    pub(in crate::app) fn sibling_history_source(&self, window: u64, pane: u64) -> Option<Sibling> {
        self.registry.pane_input_in_window(window, pane)?;
        let owner = self
            .sibling_pane_search_entries()
            .into_iter()
            .find(|owner| owner.window == window)?;
        let entry = owner.entries.iter().find(|entry| entry.pane() == pane)?;
        entry.history_source(
            window,
            &tab_windows::window_label(window, owner.name.as_ref()),
        )
    }

    pub(in crate::app) fn sibling_command(&self, target: Selection) -> Option<Sibling> {
        let source = self.sibling_history_source(target.window?, target.pane)?;
        source.capture.frame.command_for_link(target.link)?;
        Some(source)
    }

    pub(super) fn history_manual(&self, target: Selection) -> Option<command_reference::Lookup> {
        if target.window.is_none() {
            return self.captured_reference_query(target.pane, target.link);
        }
        let source = self.sibling_command(target)?;
        let entry = source.capture.frame.command_for_link(target.link)?;
        self.history_lookup_for_shell(entry.command.as_deref()?, source.shell)
    }
}
