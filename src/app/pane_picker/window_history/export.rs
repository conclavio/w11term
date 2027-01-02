use super::*;
use directory_split::DirectorySource;
use serde::Serialize;
use std::{
    collections::HashMap,
    io::{self, BufWriter, Write},
};

#[derive(Serialize)]
struct HistoryExport {
    schema_version: u8,
    all_windows: bool,
    query: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    folder_filter: Option<FolderFilter>,
    status: CommandStatus,
    order: &'static str,
    search_mode: &'static str,
    include_output: bool,
    output_only: bool,
    expired_results: usize,
    commands: Vec<Capture>,
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum FolderFilter {
    Local { path: String },
    Wsl { path: String, distribution: String },
    Ssh { path: String, ssh: Endpoint },
}

impl From<&here::Folder> for FolderFilter {
    fn from(folder: &here::Folder) -> Self {
        let path = folder.path.display().into_owned();
        match &folder.source {
            DirectorySource::Local => Self::Local { path },
            DirectorySource::Wsl(distribution) => Self::Wsl {
                path,
                distribution: distribution.clone(),
            },
            DirectorySource::Ssh { user, host, port } => Self::Ssh {
                path,
                ssh: Endpoint {
                    user: user.clone(),
                    host: host.clone(),
                    port: *port,
                },
            },
        }
    }
}

#[derive(Serialize)]
struct Capture {
    pane: Pane,
    id: u64,
    connection_generation: u64,
    command: Option<String>,
    reported_directory: Option<String>,
    exit_code: Option<i32>,
    started_unix_ms: Option<u64>,
    finished_unix_ms: u64,
    duration_ms: Option<u64>,
    output_available: bool,
    matched_output: bool,
}

#[derive(Clone, Serialize)]
struct Pane {
    id: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    window_id: Option<u64>,
    label: String,
    profile: Option<String>,
    ssh: Option<Endpoint>,
}

#[derive(Clone, Serialize)]
struct Endpoint {
    user: String,
    host: String,
    port: u16,
}

impl HistoryExport {
    fn capture(app: &TerminalApp, picker: &Picker) -> Self {
        let options = picker.window_history.options;
        let filter = app.history_filter(&picker.query, options);
        let mut result = Self {
            schema_version: 1,
            all_windows: options.all_windows,
            query: picker.query.clone(),
            folder_filter: picker
                .window_history
                .folder
                .as_deref()
                .map(FolderFilter::from),
            status: options.status,
            order: match options.order {
                HistoryOrder::Newest => "newest",
                HistoryOrder::Slowest => "slowest",
            },
            search_mode: if options.fuzzy { "fuzzy" } else { "literal" },
            include_output: options.searches_output() || picker.history_output_only(),
            output_only: picker.history_output_only(),
            expired_results: 0,
            commands: Vec::with_capacity(picker.commands.rows.len()),
        };
        let mut panes = HashMap::new();
        for row in &picker.commands.rows {
            let command_palette::CommandId::OpenWindowCommand(target, hit) = &row.id else {
                continue;
            };
            // A visible result may predate a login change or a change to cwd:here.
            // Check the current scope against the exact frame used for export.
            let Some(filter) = filter.as_ref().filter(|filter| {
                (target.window.is_none() || options.all_windows)
                    && filter.includes_login(target.pane)
            }) else {
                result.expired_results += 1;
                continue;
            };
            let pane = panes
                .entry((target.pane, target.window))
                .or_insert_with(|| pane_snapshot(app, *target));
            let Some((pane, frame, source)) = pane else {
                result.expired_results += 1;
                continue;
            };
            let Some(command) = frame.command_for_link(target.link).filter(|command| {
                filter.includes_directory(source, command.reported_directory.as_deref())
            }) else {
                result.expired_results += 1;
                continue;
            };
            let mut pane = pane.clone();
            if options.all_windows {
                pane.window_id
                    .get_or_insert_with(|| app.registry.window_id());
            }
            result.commands.push(Capture {
                pane,
                id: command.id,
                connection_generation: target.link.generation,
                command: command.command.clone(),
                reported_directory: command.reported_directory.as_deref().map(str::to_owned),
                exit_code: command.exit_code,
                started_unix_ms: command.timing.started_unix_ms,
                finished_unix_ms: command.timing.finished_unix_ms,
                duration_ms: command.timing.duration_ms,
                output_available: command.output.is_ok(),
                matched_output: hit.is_some(),
            });
        }
        result
    }

    fn write_json(&self, file: &mut std::fs::File) -> io::Result<()> {
        let mut output = BufWriter::new(file);
        serde_json::to_writer_pretty(&mut output, self)?;
        output.write_all(b"\n")?;
        output.flush()
    }
}

fn pane_snapshot(
    app: &TerminalApp,
    Selection { pane, window, .. }: Selection,
) -> Option<(Pane, Arc<Snapshot>, DirectorySource)> {
    if let Some(id) = window {
        let capture = app.sibling_history_source(id, pane)?.capture;
        let ssh = match &capture.source {
            DirectorySource::Ssh { user, host, port } => Some(Endpoint {
                user: user.clone(),
                host: host.clone(),
                port: *port,
            }),
            _ => None,
        };
        return Some((
            Pane {
                id: pane,
                window_id: Some(id),
                label: capture.label,
                profile: capture.profile,
                ssh,
            },
            capture.frame,
            capture.source,
        ));
    }
    let tab = app.tabs.get(app.tab_for_pane(pane)?)?;
    let Page::Terminal(live) = &tab.page else {
        return None;
    };
    let ssh = match &live.source {
        Source::Ssh(ssh) => Some(Endpoint {
            user: ssh.user.clone(),
            host: ssh.host.clone(),
            port: ssh.port,
        }),
        _ => None,
    };
    Some((
        Pane {
            id: pane,
            window_id: None,
            label: tab
                .pane_name()
                .map_or_else(|| tab.label.clone(), |title| title.as_str().to_owned()),
            profile: tab.profile_name().map(str::to_owned),
            ssh,
        },
        live.session.frames.load(),
        DirectorySource::from_source(&live.source)?,
    ))
}

impl Picker {
    pub(in crate::app) fn history_export_button(
        &self,
        app: &TerminalApp,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let launch = self.launch.clone();
        title_tools::button("Save results as JSON…")
            .is_enabled(app.export.pending.is_none() && !self.commands.rows.is_empty())
            .on_click(ctx.callback(move |_| Message::WindowHistory(Action::Save(launch.clone()))))
            .content(FontIcon::new().glyph("\u{e74e}"))
            .tooltip_with(title_tools::below("Save history results · Ctrl+S"))
    }
}

impl TerminalApp {
    pub(in crate::app) fn save_window_history(&mut self, ctx: &ComponentContext<Self>) {
        if self.export.pending.is_some() {
            return;
        }
        let Some(picker) = self.picker.as_ref().filter(|picker| {
            picker.mode == Mode::Commands(command_palette::Search::CommandHistory)
                && !picker.editing_history()
                && !picker.commands.rows.is_empty()
        }) else {
            return;
        };
        let snapshot = HistoryExport::capture(self, picker);
        self.begin_text_export(
            text_export::Subject::WindowCommandHistory,
            move |file| snapshot.write_json(file),
            ctx,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use directory_split::Directory;
    use serde_json::json;

    #[test]
    fn history_export_keeps_the_query_and_only_includes_a_pinned_folder() {
        let encode = |folder: Option<here::Folder>| {
            serde_json::to_value(HistoryExport {
                schema_version: 1,
                all_windows: true,
                query: "out:build".into(),
                folder_filter: folder.as_ref().map(FolderFilter::from),
                status: CommandStatus::All,
                order: "newest",
                search_mode: "literal",
                include_output: true,
                output_only: true,
                expired_results: 0,
                commands: Vec::new(),
            })
            .unwrap()
        };
        assert!(encode(None).get("folder_filter").is_none());
        let ssh = encode(Some(here::Folder {
            source: DirectorySource::Ssh {
                user: "dev".into(),
                host: "example.org".into(),
                port: 2222,
            },
            path: Directory::Ssh("/srv/Build Logs".into()),
        }));
        assert_eq!(ssh["query"], "out:build");
        assert_eq!(
            ssh["folder_filter"],
            json!({
                "kind": "ssh", "path": "/srv/Build Logs",
                "ssh": {"user": "dev", "host": "example.org", "port": 2222}
            })
        );
        let wsl = encode(Some(here::Folder {
            source: DirectorySource::Wsl("Ubuntu".into()),
            path: Directory::Wsl("/home/dev".into()),
        }));
        assert_eq!(
            wsl["folder_filter"],
            json!({"kind":"wsl", "path":"/home/dev", "distribution":"Ubuntu"})
        );
        let local = encode(Some(here::Folder {
            source: DirectorySource::Local,
            path: Directory::Local(r"C:\Build Logs".into()),
        }));
        assert_eq!(
            local["folder_filter"],
            json!({"kind":"local", "path":r"C:\Build Logs"})
        );
    }
}
