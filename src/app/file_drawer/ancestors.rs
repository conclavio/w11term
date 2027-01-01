//! The path menu uses the current listing for navigation and shell arguments.
//! Never parse an abbreviated label back into a remote path.
use super::*;

const NEAREST: usize = 12;

fn parents(path: &str) -> impl Iterator<Item = (usize, &str, &str)> {
    let path = w11term::profiles::bookmark_directory(path).unwrap_or("");
    path.rmatch_indices('/')
        .enumerate()
        .filter_map(move |(i, (cut, _))| {
            let child = path[cut + 1..]
                .split('/')
                .next()
                .filter(|name| !name.is_empty())?;
            Some((i + 1, &path[..cut.max(1)], child))
        })
}

pub(super) fn target(path: &str, levels: usize) -> Option<(&str, &str)> {
    parents(path)
        .find(|(up, _, _)| *up == levels)
        .map(|(_, folder, child)| (folder, child))
}

pub(super) fn display_tail(value: &str, keep: usize) -> String {
    let value = w11term::diagnostic_text::approval_text(value);
    match value.char_indices().rev().nth(keep) {
        Some((offset, ch)) => format!("…{}", &value[offset + ch.len_utf8()..]),
        None => value,
    }
}

fn choices(path: &str) -> Vec<(usize, String)> {
    parents(path)
        .filter(|(up, folder, _)| *up <= NEAREST || *folder == "/")
        .map(|(up, folder, _)| {
            let label = display_tail(folder, 58);
            (up, format!("Up {up} · {label}"))
        })
        .collect()
}

impl FileDrawer {
    pub(super) fn folder_path_view(
        &self,
        pane: u64,
        selected: Option<&ListedEntry>,
        context: &ViewContext<TerminalApp>,
    ) -> View {
        let folder = self.directory.as_deref().unwrap_or(".");
        let text = TextBlock::new()
            .vertical_alignment(VerticalAlignment::Center)
            .text(folder)
            .text_trimming(TextTrimming::CharacterEllipsis);
        let choices = choices(folder);
        let mut items = choices
            .iter()
            .map(|(up, label)| MenuItem::item(format!("ancestor-{up}"), label.clone()))
            .collect::<Vec<_>>();
        let mut history = Vec::new();
        for forward in [false, true] {
            let visits = self.history.destinations(forward);
            if visits.is_empty() {
                continue;
            }
            if history.is_empty() && !items.is_empty() {
                if items.len() > 7 {
                    items = vec![MenuItem::submenu("parents", "Parent folders", items)];
                }
                items.push(MenuItem::separator("visits"));
            }
            const GROUP: usize = 8;
            let verb = if forward { "Forward" } else { "Back" };
            for (page, group) in visits.chunks(GROUP).enumerate() {
                let key = format!("history-{verb}-{page}");
                let first = page * GROUP + 1;
                let title = if visits.len() > GROUP {
                    format!("{verb} {first}–{}", first + group.len() - 1)
                } else {
                    format!("{verb} history")
                };
                let entries = group
                    .iter()
                    .enumerate()
                    .map(|(i, (label, _))| MenuItem::item(format!("{key}-{i}"), label.clone()));
                items.push(MenuItem::submenu(key.clone(), title, entries));
            }
            history.extend(visits);
        }
        if self.directory.is_none() {
            return text.tooltip_with(title_tools::below(folder));
        }
        const DIRECTORY: &str = "Current folder";
        const SELECTED: &str = "Selected entry";
        const APPEND_FOLDER: &str = "Append current folder";
        const APPEND_SELECTED: &str = "Append selected entry";
        if !items.is_empty() {
            items.push(MenuItem::separator("before-copy"));
        }
        let mut copies = vec![MenuItem::item("copy-folder", DIRECTORY)];
        let mut drafts = vec![MenuItem::item("draft-folder", APPEND_FOLDER)];
        let marks = self.marks_revision;
        let mut draft_marked = None;
        let marked = if let Some(entries) = &self.marked_downloads {
            let label = format!("Marked entries ({})", entries.len());
            let append = format!("Append marked entries ({})", entries.len());
            drafts.push(command_menu_item(
                "draft-marked",
                append.clone(),
                !entries.is_empty(),
            ));
            draft_marked = Some(append);
            copies.push(command_menu_item(
                "copy-marked",
                label.clone(),
                !entries.is_empty(),
            ));
            Some(label)
        } else {
            drafts.push(command_menu_item(
                "draft-entry",
                APPEND_SELECTED,
                selected.is_some(),
            ));
            copies.push(command_menu_item(
                "copy-entry",
                SELECTED,
                selected.is_some(),
            ));
            None
        };
        items.push(MenuItem::submenu("copy-shell", "Copy for shell", copies));
        items.push(MenuItem::submenu("draft", "Command draft", drafts));
        let selected = selected.cloned();
        let generation = self.generation;
        let revision = self.listing_revision;
        // Keep the complete path as a text element for assistive technology.
        // A single subtle button covers the row, including its chevron.
        Grid::new().children((
            text.margin(Thickness::new(4.0, 0.0, 26.0, 0.0)),
            Button::new()
                .automation_name("Folder navigation")
                .style(ButtonStyle::Subtle)
                .min_width(0.0)
                .height(30.0)
                .padding(Thickness::xy(6.0, 0.0))
                .horizontal_alignment(HorizontalAlignment::Stretch)
                .horizontal_content_alignment(HorizontalAlignment::Right)
                .is_enabled(!self.busy() && generation != 0)
                .content(TextBlock::new().text("▾").font_size(15.0).tooltip_with(
                    title_tools::below(format!(
                        "{folder}\nNavigate folders, copy paths, or add them to a command draft"
                    )),
                ))
                .menu(Menu::new(
                    items,
                    context.callback(move |name: String| {
                        let shell_copy = |entry| {
                            Message::Files(FileAction::CopyPath(
                                pane,
                                generation,
                                revision,
                                entry,
                                PathFormat::Shell,
                            ))
                        };
                        let append = |paths| {
                            Message::Files(FileAction::AppendPaths(
                                pane, generation, revision, paths,
                            ))
                        };
                        if name == APPEND_SELECTED
                            && let Some(entry) = &selected
                        {
                            return append(DraftPaths::Selected(entry.clone()));
                        }
                        match name.as_str() {
                            APPEND_FOLDER => return append(DraftPaths::Folder),
                            _ if draft_marked.as_ref() == Some(&name) => {
                                return append(DraftPaths::Marked(marks));
                            }
                            DIRECTORY => return shell_copy(None),
                            SELECTED if selected.is_some() => return shell_copy(selected.clone()),
                            _ if marked.as_ref() == Some(&name) => {
                                return Message::Files(FileAction::CopyMarkedArguments(
                                    pane, generation, revision, marks,
                                ));
                            }
                            _ => {}
                        }
                        if let Some((_, direction)) =
                            history.iter().find(|(label, _)| *label == name)
                        {
                            return Message::Files(FileAction::History(
                                pane, generation, revision, *direction,
                            ));
                        }
                        let Some((levels, _)) = choices.iter().find(|(_, label)| *label == name)
                        else {
                            return Message::ControlIdle;
                        };
                        Message::Files(FileAction::Browse(
                            pane,
                            generation,
                            revision,
                            FolderNavigation::Ancestor(*levels),
                        ))
                    }),
                )),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_literal_and_targets_retain_the_child_to_select() {
        let path = "/srv/Pilot's $Logs [2026]/雪/reports/";
        assert_eq!(
            target(path, 1),
            Some(("/srv/Pilot's $Logs [2026]/雪", "reports"))
        );
        assert_eq!(target(path, 2), Some(("/srv/Pilot's $Logs [2026]", "雪")));
        assert_eq!(target(path, 4), Some(("/", "srv")));
        assert_eq!(target(path, 0), None);
        assert_eq!(target(path, 5), None);
        for invalid in [".", "/", "/a/../x", "a/b", "//a", "/a//b", "/a\nb/c"] {
            assert!(choices(invalid).is_empty());
            assert_eq!(target(invalid, 1), None);
        }
    }

    #[test]
    fn deep_paths_keep_root_and_bound_labels_without_changing_the_destination() {
        let parent = "/雪".repeat(1000);
        let path = format!("{parent}/target");
        let rows = choices(&path);
        assert_eq!(rows.len(), NEAREST + 1);
        assert!(rows.iter().all(|(_, name)| name.chars().count() < 80));
        assert_eq!(target(&path, rows[0].0), Some((parent.as_str(), "target")));
        assert_eq!(rows.last().unwrap().0, 1001);
        assert_eq!(target(&path, 1001), Some(("/", "雪")));
    }
}
