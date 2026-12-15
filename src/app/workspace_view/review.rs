use super::*;
use std::fmt::Write as _;
pub(super) use w11term::diagnostic_text::approval_text as visible_text;
use w11term::pane_layout::Axis;

pub(super) fn changes(saved: &Workspace, replacement: &Workspace) -> String {
    let mut lines = Vec::new();
    if saved.active_tab != replacement.active_tab {
        lines.push(format!(
            "Opening tab changes from {} to {}",
            saved.active_tab + 1,
            replacement.active_tab + 1
        ));
    }
    for index in 0..saved.tabs.len().max(replacement.tabs.len()) {
        let change = match (saved.tabs.get(index), replacement.tabs.get(index)) {
            (Some(before), Some(after)) if before == after => continue,
            (Some(_), Some(_)) => "changed",
            (Some(_), None) => "removed",
            (None, Some(_)) => "added",
            (None, None) => unreachable!("iterating existing tab positions"),
        };
        lines.push(format!("Tab position {} · {change}", index + 1));
    }
    if lines.is_empty() {
        "The layouts match".to_owned()
    } else {
        lines.join("\n")
    }
}

pub(super) fn summarize(workspace: &Workspace) -> String {
    let mut summary = String::new();
    for (index, tab) in workspace.tabs.iter().enumerate() {
        if index != 0 {
            summary.push('\n');
        }
        append_tab(
            &mut summary,
            tab,
            index,
            index == workspace.active_tab,
            None,
        );
    }
    summary
}

pub(super) fn selected_tab(index: usize, launch: &WorkspaceLaunch) -> String {
    let mut summary = String::new();
    append_tab(
        &mut summary,
        &launch.layout.tabs[0],
        index,
        false,
        Some(&launch.sources),
    );
    summary
}

fn append_tab(
    summary: &mut String,
    tab: &w11term::workspace::WorkspaceTab,
    index: usize,
    selected: bool,
    sources: Option<&BTreeMap<u64, Source>>,
) {
    let _ = write!(summary, "Tab {}", index + 1);
    if let Some(title) = &tab.title {
        let _ = write!(summary, " · {}", visible_text(title.as_str()));
    }
    if selected {
        summary.push_str(" · Selected on open");
    }
    if tab.pinned {
        summary.push_str(" · Pinned");
    }
    if let Some(color) = tab.tab_color {
        let _ = write!(summary, " · Tab color {}", color.label());
    }
    summary.push('\n');
    append_layout(summary, &tab.layout, tab.focused, 2, "", sources);
}

fn append_layout(
    summary: &mut String,
    layout: &SavedLayout,
    focused: u64,
    indent: usize,
    placement: &str,
    sources: Option<&BTreeMap<u64, Source>>,
) {
    let _ = write!(summary, "{:indent$}{placement}", "");
    match layout {
        SavedLayout::Leaf(pane) => {
            let _ = write!(summary, "Pane {}", pane.slot);
            if let Some(name) = &pane.pane_name {
                let _ = write!(summary, " · {}", visible_text(name.as_str()));
            }
            let _ = write!(summary, " · {}", visible_text(&describe(&pane.source)));
            if pane.source.profile_name().is_some()
                && let Some(Source::Ssh(ssh)) = sources.and_then(|map| map.get(&pane.slot))
            {
                let _ = write!(summary, " · {}", visible_text(&address(ssh)));
            }
            if pane.slot == focused {
                summary.push_str(" · Focused pane");
            }
            if let Some(size) = pane.font_size {
                let _ = write!(summary, " · Text size {size}");
            }
            summary.push('\n');
        }
        SavedLayout::Split {
            axis,
            ratio,
            first,
            second,
        } => {
            let (split, first_share, first_position, second_position) = match axis {
                Axis::Columns => ("Side by side", "left", "Left · ", "Right · "),
                Axis::Rows => ("Stacked", "top", "Top · ", "Bottom · "),
            };
            let _ = writeln!(summary, "{split} · {:.1}% {first_share}", ratio * 100.0);
            append_layout(summary, first, focused, indent + 2, first_position, sources);
            append_layout(
                summary,
                second,
                focused,
                indent + 2,
                second_position,
                sources,
            );
        }
    }
}

pub(super) fn address(ssh: &SshOptions) -> String {
    let user = if ssh.user.contains(':') {
        "SSH user"
    } else {
        &ssh.user
    };
    host_groups::ssh_address(user, &ssh.host, ssh.port)
}

pub(super) fn describe(source: &SavedSource) -> String {
    match source {
        SavedSource::SavedProfile(name) => format!("SSH profile {name}"),
        SavedSource::Discovery(name) => format!("Browse SSH sessions on {name}"),
        SavedSource::HerdrDiscovery(name) => format!("Browse Herdr terminals on {name}"),
        SavedSource::Local { name, shell } => {
            let mut text = name
                .as_ref()
                .map_or_else(String::new, |name| format!("{name} · "));
            let _ = write!(text, "Run {}", shell.executable.display());
            if !shell.args.is_empty() {
                let _ = write!(text, " with arguments {:?}", shell.args);
            }
            if let Some(directory) = &shell.cwd {
                let _ = write!(text, " in {}", directory.display());
            }
            text
        }
        SavedSource::Demo => "Terminal lab".into(),
        SavedSource::Replay(path) => format!("Replay {}", path.display()),
        SavedSource::TimedReplay(path) => format!("Replay with timing {}", path.display()),
        SavedSource::PausedReplay(path) => format!("Open paused replay {}", path.display()),
        SavedSource::ViewRecording(path) => format!("View recording {}", path.display()),
        SavedSource::Ssh(ssh) => address(ssh),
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
        SavedSource::Durable {
            connection,
            session,
        } => {
            let backend = match session.backend {
                w11term::durable::Backend::Zmx => "zmx",
                w11term::durable::Backend::Tmux => "tmux",
                w11term::durable::Backend::Herdr => "Herdr",
            };
            format!(
                "Reattach {backend} session {} · {}",
                session.name,
                describe(connection)
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use w11term::pane_layout::Layout;

    #[test]
    fn layout_details_include_nested_placement_focus_and_startup_commands() {
        let layout = Layout::Split {
            axis: Axis::Columns,
            ratio: 0.375,
            first: Box::new(Layout::Leaf(1)),
            second: Box::new(Layout::Split {
                axis: Axis::Rows,
                ratio: 0.5,
                first: Box::new(Layout::Leaf(2)),
                second: Box::new(Layout::Leaf(3)),
            }),
        };
        let ssh = serde_json::from_value(serde_json::json!({
            "host": "example.test", "user": "ops", "auth": "none"
        }))
        .unwrap();
        let mut workspace = Workspace::capture_panes([(&layout, 2)], 0, |pane| {
            Ok(if pane == 2 {
                (
                    SavedSource::Startup {
                        connection: Box::new(SavedSource::SavedProfile("Build SSH".into())),
                        launch: SshStartup::new(&ssh, "/srv/build".into(), "make watch".into())?,
                    },
                    Some("Build output".to_owned().try_into().unwrap()),
                    Some(17.0),
                )
            } else {
                (SavedSource::Demo, None, None)
            })
        })
        .unwrap();
        workspace.tabs[0].title = Some("Operations".to_owned().try_into().unwrap());
        workspace.tabs[0].pinned = true;

        let details = summarize(&workspace);
        assert!(details.contains("Tab 1 · Operations · Selected on open · Pinned"));
        assert!(details.contains("  Side by side · 37.5% left\n    Left · Pane 1"));
        assert!(details.contains("    Right · Stacked · 50.0% top\n      Top · Pane 2"));
        assert!(details.contains(
            "Build output · SSH profile Build SSH · Directory /srv/build · Startup command make watch · Focused pane · Text size 17"
        ));
        assert!(details.contains("      Bottom · Pane 3"));
    }

    #[test]
    fn layout_review_visibly_escapes_unicode_separators_and_format_characters() {
        let ssh = serde_json::from_value(serde_json::json!({
            "host": "example.test", "user": "ops", "auth": "none"
        }))
        .unwrap();
        let mut workspace = Workspace::capture_panes([(&Layout::Leaf(1), 1)], 0, |_| {
            Ok((
                SavedSource::Startup {
                    connection: Box::new(SavedSource::SavedProfile("Build SSH".into())),
                    launch: SshStartup::new(
                        &ssh,
                        "/srv/build".into(),
                        "printf\t'hello\u{200d}\u{e0061}'".into(),
                    )?,
                },
                Some("Pane\u{2029}details".to_owned().try_into().unwrap()),
                None,
            ))
        })
        .unwrap();
        workspace.tabs[0].title = Some("Tab\u{2028}details".to_owned().try_into().unwrap());

        let details = summarize(&workspace);
        assert!(details.contains(r"Tab\u{2028}details"));
        assert!(details.contains(r"Pane\u{2029}details"));
        assert!(details.contains(r"Startup command printf\t'hello\u{200d}\u{e0061}'"));
        assert_eq!(details.lines().count(), 2);
    }

    #[test]
    fn replacement_reports_changed_positions_even_with_matching_counts() {
        let mut original =
            Workspace::capture([(&Layout::Leaf(1), 1)], 0, |_| Ok(SavedSource::Demo)).unwrap();
        assert_eq!(changes(&original, &original), "The layouts match");
        let mut replacement = original.clone();
        replacement.tabs[0].layout = SavedLayout::Leaf(SavedPane {
            slot: 1,
            source: SavedSource::SavedProfile("Replacement SSH".into()),
            pane_name: None,
            font_size: None,
        });
        assert_eq!(changes(&original, &replacement), "Tab position 1 · changed");
        original.tabs.push(original.tabs[0].clone());
        original.active_tab = 1;
        assert_eq!(
            changes(&original, &replacement),
            "Opening tab changes from 2 to 1\nTab position 1 · changed\nTab position 2 · removed"
        );
        assert_eq!(
            changes(&replacement, &original),
            "Opening tab changes from 1 to 2\nTab position 1 · changed\nTab position 2 · added"
        );
    }
}
