//! The path row opens ancestors of the canonical SFTP path. Labels are for
//! display only. Navigation always resolves the depth against the live listing.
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

fn choices(path: &str) -> Vec<(usize, String)> {
    parents(path)
        .filter(|(up, folder, _)| *up <= NEAREST || *folder == "/")
        .map(|(up, folder, _)| {
            let label = match folder.char_indices().rev().nth(58) {
                Some((offset, _)) => format!("…{}", &folder[offset..]),
                None => folder.to_owned(),
            };
            (up, format!("Up {up} · {label}"))
        })
        .collect()
}

impl FileDrawer {
    pub(super) fn folder_path_view(&self, pane: u64, context: &ViewContext<TerminalApp>) -> View {
        let folder = self.directory.as_deref().unwrap_or(".");
        let text = TextBlock::new()
            .vertical_alignment(VerticalAlignment::Center)
            .text(folder)
            .text_trimming(TextTrimming::CharacterEllipsis);
        let choices = choices(folder);
        if choices.is_empty() {
            return text.tooltip_with(title_tools::below(folder));
        }
        let items = choices
            .iter()
            .map(|(up, label)| MenuItem::item(format!("ancestor-{up}"), label.clone()))
            .collect::<Vec<_>>();
        let generation = self.generation;
        let revision = self.listing_revision;
        // Keep the complete path as a text element for assistive technology.
        // A single subtle button covers the row, including its chevron.
        Grid::new().children((
            text.margin(Thickness::new(4.0, 0.0, 26.0, 0.0)),
            Button::new()
                .automation_name("Parent folders")
                .style(ButtonStyle::Subtle)
                .min_width(0.0)
                .height(30.0)
                .padding(Thickness::xy(6.0, 0.0))
                .horizontal_alignment(HorizontalAlignment::Stretch)
                .horizontal_content_alignment(HorizontalAlignment::Right)
                .is_enabled(!self.busy() && generation != 0)
                .content(TextBlock::new().text("▾").font_size(15.0).tooltip_with(
                    title_tools::below(format!("{folder}\nJump to a parent folder")),
                ))
                .menu(Menu::new(
                    items,
                    context.callback(move |name: String| {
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
