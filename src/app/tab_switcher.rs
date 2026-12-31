//! The switch order stays fixed while the trigger is held. Resolve the
//! current pane and strip position by group each time we draw a visible row.
use super::*;
use crate::input::SwitchJump;
use std::ops::Range;

pub(super) enum WindowSwitcher {
    Tabs(TabSwitcher),
    Splits(split_map::SplitMap),
}

impl WindowSwitcher {
    pub(super) fn reconcile<T>(&mut self, tabs: &Tabs<T>) -> bool {
        match self {
            Self::Tabs(s) => s.reconcile(tabs),
            Self::Splits(map) => map.valid(tabs),
        }
    }
}

impl TerminalApp {
    pub(super) fn jump_switcher(&mut self, jump: SwitchJump) {
        if let Some(WindowSwitcher::Splits(map)) = &mut self.switcher {
            map.jump(jump);
        } else {
            let capacity = Layout::for_window(self).capacity;
            if let Some(WindowSwitcher::Tabs(s)) = &mut self.switcher {
                s.jump(jump, capacity, &self.tabs);
            }
        }
    }
}

pub(super) struct TabSwitcher {
    groups: Vec<TabId>,
    index: usize,
    number: Option<NumberEntry>,
}

struct NumberEntry {
    before: TabId,
    digits: String,
    matched: bool,
}

impl NumberEntry {
    fn resolve<T>(&self, tabs: &Tabs<T>) -> Option<TabId> {
        let number = self.digits.parse::<usize>().ok()?;
        tabs.group_at(number.checked_sub(1)?)
    }
}

impl TabSwitcher {
    pub(super) fn open<T>(tabs: &Tabs<T>, mode: TabSwitcherMode, recent: &[TabId]) -> Option<Self> {
        let active = tabs.active_group_id()?;
        let mut groups: Vec<_> = tabs.headers().iter().map(|tab| tab.group_id()).collect();
        if mode == TabSwitcherMode::Mru {
            groups.sort_by_cached_key(|group| {
                recent.iter().position(|g| g == group).unwrap_or(usize::MAX)
            });
        }
        let index = groups.iter().position(|&id| id == active)?;
        Some(Self {
            groups,
            index,
            number: None,
        })
    }

    fn selected(&self) -> TabId {
        self.groups[self.index]
    }

    /// An invalid number never commits the last highlighted row. Recheck
    /// the strip in case another tab moved or closed before key release.
    pub(super) fn target<T>(&self, tabs: &Tabs<T>) -> Option<TabId> {
        let selected = self.selected();
        if let Some(number) = &self.number
            && (!number.matched || number.resolve(tabs) != Some(selected))
        {
            return None;
        }
        Some(selected)
    }

    pub(super) fn contains(&self, group: TabId) -> bool {
        self.groups.contains(&group)
    }

    pub(super) fn step(&mut self, delta: isize) {
        self.number = None;
        self.index = (self.index as isize + delta).rem_euclid(self.groups.len() as isize) as usize;
    }

    fn jump<T>(&mut self, jump: SwitchJump, capacity: usize, tabs: &Tabs<T>) {
        let last = self.groups.len() - 1;
        self.index = match jump {
            SwitchJump::First => 0,
            SwitchJump::Last => last,
            SwitchJump::PageUp => self.index.saturating_sub(capacity),
            SwitchJump::PageDown => (self.index + capacity).min(last),
            SwitchJump::Digit(digit) => return self.edit_number(Some(digit), tabs),
            SwitchJump::Backspace => return self.edit_number(None, tabs),
        };
        self.number = None;
    }

    fn edit_number<T>(&mut self, digit: Option<u8>, tabs: &Tabs<T>) {
        let before = self.selected();
        let number = self.number.get_or_insert_with(|| NumberEntry {
            before,
            digits: String::new(),
            matched: false,
        });
        if let Some(digit) = digit {
            if number.digits.len() >= 20 {
                return;
            }
            number.digits.push(char::from(b'0' + digit));
        } else {
            number.digits.pop();
        }
        if number.digits.is_empty() {
            if let Some(index) = self.groups.iter().position(|&id| id == number.before) {
                self.index = index;
            }
            self.number = None;
            return;
        }
        let index = number
            .resolve(tabs)
            .and_then(|group| self.groups.iter().position(|&id| id == group));
        number.matched = index.is_some();
        if let Some(index) = index {
            self.index = index;
        }
    }

    /// Drop closed groups. Losing the selected group cancels the switch
    /// instead of sending a modifier release to whichever tab took its place.
    pub(super) fn reconcile<T>(&mut self, tabs: &Tabs<T>) -> bool {
        let selected = self.selected();
        if tabs.group_focus(selected).is_none() {
            return false;
        }
        self.groups.retain(|id| tabs.group_focus(*id).is_some());
        self.index = self.groups.iter().position(|&id| id == selected).unwrap();
        if let Some(number) = &mut self.number {
            number.matched &= number.resolve(tabs) == Some(selected);
        }
        true
    }

    fn visible(&self, capacity: usize) -> Range<usize> {
        let page = self.index / capacity;
        let first = (page * capacity).min(self.groups.len().saturating_sub(capacity));
        first..(first + capacity).min(self.groups.len())
    }

    pub(super) fn view(
        &self,
        app: &TerminalApp,
        search_tabs: &[command_palette::SearchTab],
        connections: &BTreeMap<TabId, String>,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let layout = Layout::for_window(app);
        let headers = app.tabs.headers();
        let target = self.target(&app.tabs);
        let rows = self.visible(layout.capacity).filter_map(|index| {
            let group = self.groups[index];
            let (position, header) = headers
                .iter()
                .enumerate()
                .find(|(_, tab)| tab.group_id() == group)?;
            let entry = search_tabs.get(position).filter(|tab| tab.group == group)?;
            let title = entry.title.as_str();
            let (caption, detail) = switcher_labels(
                title,
                entry.activity.as_ref(),
                tab_title::switcher_detail(&header.value, title),
                connections.get(&group).map(String::as_str),
                layout.details,
            );
            let selected = target == Some(group);
            let name = format!("Tab {} · {title}", position + 1);
            let mut button = Button::new()
                .automation_name(&name)
                .height(layout.row_height)
                .padding(4.0)
                .horizontal_alignment(HorizontalAlignment::Stretch)
                .horizontal_content_alignment(HorizontalAlignment::Stretch)
                .style(if selected {
                    ButtonStyle::Accent
                } else {
                    ButtonStyle::Subtle
                })
                .on_click(ctx.callback(move |_| Message::PickTab(group)));
            if selected {
                button = button.automation_item_status("Selected");
            }
            let tooltip = if let Some(text) = &detail {
                button = button.automation_help_text(text);
                format!("{name}\n{text}")
            } else {
                name
            };
            let subtitle = detail
                .filter(|_| layout.details)
                .map_or_else(View::empty, |text| {
                    TextBlock::new()
                        .font_size(12.0)
                        .text(text)
                        .text_trimming(TextTrimming::CharacterEllipsis)
                        .into()
                });
            let content = Grid::new()
                .columns([GridLength::Auto, GridLength::STAR])
                .children((
                    TextBlock::new()
                        .min_width(38.0 * layout.scale)
                        .vertical_alignment(VerticalAlignment::Center)
                        .text((position + 1).to_string()),
                    StackPanel::new()
                        .grid_column(1)
                        .vertical_alignment(VerticalAlignment::Center)
                        .children((
                            TextBlock::new()
                                .text(caption)
                                .text_trimming(TextTrimming::CharacterEllipsis),
                            subtitle,
                        )),
                ));
            Some(KeyedView::new(
                group.to_string(),
                button
                    .content(content)
                    .tooltip_with(title_tools::below(tooltip)),
            ))
        });
        let status = match &self.number {
            Some(number) if target.is_some() => format!("Tab {}", number.digits),
            Some(number) => format!("No tab {}", number.digits),
            None => format!("{} of {}", self.index + 1, self.groups.len()),
        };
        let heading = Grid::new()
            .columns([GridLength::STAR, GridLength::Auto])
            .children((
                TextBlock::new().text("Switch tab"),
                TextBlock::new().grid_column(1).text(status),
            ));
        Border::new()
            .grid_row(1)
            .horizontal_alignment(HorizontalAlignment::Center)
            .vertical_alignment(VerticalAlignment::Top)
            .width((app.width - 32.0).clamp(120.0, 540.0))
            .margin(12.0)
            .padding(10.0)
            .corner_radius(8.0)
            .background(Color::rgb(40, 42, 48))
            .content(
                StackPanel::new()
                    .spacing(8.0)
                    .children((heading, StackPanel::new().spacing(2.0).keyed_children(rows))),
            )
    }
}

// Keep the accessibility name and number stable as reports change. The
// tooltip and help text include the full status even on a single-line row.
fn switcher_labels(
    title: &str,
    activity: Option<&taskbar::Activity>,
    mut detail: Option<String>,
    connection: Option<&str>,
    detailed: bool,
) -> (String, Option<String>) {
    if let Some(activity) = activity {
        detail = Some(ssh_status::with_destination(&activity.label, detail));
    }
    if let Some(connection) = connection {
        detail = Some(ssh_status::with_destination(connection, detail));
    }
    let caption = match activity {
        Some(activity) if !detailed => format!("{} {title}", tab_caption::activity_badge(activity)),
        _ => title.to_owned(),
    };
    (caption, detail)
}

struct Layout {
    scale: f64,
    capacity: usize,
    row_height: f64,
    details: bool,
}

impl Layout {
    fn for_window(app: &TerminalApp) -> Self {
        let scale = app
            .text_size
            .as_ref()
            .and_then(text_size::Monitor::current)
            .unwrap_or(1.0);
        Self::new(app.window_height, scale)
    }

    fn new(window_height: f64, scale: f64) -> Self {
        // Dimensions are already in DIPs. Account separately for Windows
        // accessibility text scaling, including the single-line heading.
        let available = window_height - 116.0 - 22.0 * scale;
        let detailed = 14.0 + 40.0 * scale;
        let details = available >= 3.0 * (detailed + 2.0);
        let row_height = if details {
            detailed
        } else {
            14.0 + 21.0 * scale
        };
        let capacity = (available / (row_height + 2.0)).clamp(1.0, 8.0) as usize;
        Self {
            scale,
            capacity,
            row_height,
            details,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activity_keeps_the_destination_and_shows_a_badge_in_short_windows() {
        let activity = taskbar::Activity {
            kind: taskbar::ActivityKind::Error,
            label: "Reply interrupted".into(),
        };
        assert_eq!(
            switcher_labels("Review", Some(&activity), None, None, false),
            ("! Review".into(), Some("Reply interrupted".into())),
        );
        let paused = taskbar::Activity {
            kind: taskbar::ActivityKind::Paused,
            label: "Paused 68%".into(),
        };
        assert_eq!(
            switcher_labels(
                "Build",
                Some(&paused),
                Some("ops@build".into()),
                Some("SSH sign-in required"),
                true
            ),
            (
                "Build".into(),
                Some("SSH sign-in required · Paused 68% · ops@build".into())
            ),
        );
        assert_eq!(
            switcher_labels("Done · host", None, None, None, false),
            ("Done · host".into(), None),
        );
    }

    #[test]
    fn a_full_page_always_contains_the_selected_tab_including_on_wrap() {
        let mut switcher = TabSwitcher {
            groups: (1..=37).collect(),
            index: 0,
            number: None,
        };
        for (height, scale) in [(140.0, 2.0), (350.0, 1.5), (540.0, 1.0), (1600.0, 1.0)] {
            let layout = Layout::new(height, scale);
            for _ in 0..37 {
                switcher.step(-1);
                let rows = switcher.visible(layout.capacity);
                assert!(rows.contains(&switcher.index));
                assert_eq!(rows.len(), layout.capacity);
                assert!(rows.end <= switcher.groups.len());
            }
            assert_eq!(switcher.selected(), 1);
        }
        assert!(Layout::new(500.0, 1.0).details);
        assert!(!Layout::new(300.0, 1.5).details);
    }

    #[test]
    fn jumps_follow_the_live_page_size_and_stop_at_the_ends_of_recent_order() {
        let mut switcher = TabSwitcher {
            groups: (1..=16).rev().collect(),
            index: 1,
            number: None,
        };
        for (jump, capacity, selected) in [
            (SwitchJump::PageDown, 8, 7),
            (SwitchJump::PageDown, 3, 4),
            (SwitchJump::PageDown, 8, 1),
            (SwitchJump::PageDown, 8, 1),
            (SwitchJump::PageUp, 2, 3),
            (SwitchJump::First, 5, 16),
            (SwitchJump::PageUp, 5, 16),
            (SwitchJump::Last, 5, 1),
        ] {
            switcher.jump(jump, capacity, &Tabs::<()>::default());
            assert_eq!(switcher.selected(), selected);
            assert!(switcher.visible(capacity).contains(&switcher.index));
        }
    }

    #[test]
    fn numbers_follow_strip_positions_across_pages_even_in_recent_order() {
        let mut tabs = Tabs::default();
        let ids: Vec<_> = (0..12).map(|_| tabs.insert("Shell")).collect();
        let recent: Vec<_> = ids.iter().copied().rev().collect();
        let mut switcher = TabSwitcher::open(&tabs, TabSwitcherMode::Mru, &recent).unwrap();
        switcher.step(1);
        assert_eq!(switcher.target(&tabs), Some(ids[10]));
        switcher.jump(SwitchJump::Digit(1), 3, &tabs);
        assert!(switcher.visible(3).contains(&11));
        assert_eq!(switcher.target(&tabs), Some(ids[0]));
        switcher.jump(SwitchJump::Digit(0), 3, &tabs);
        assert!(switcher.visible(3).contains(&2));
        assert_eq!(switcher.target(&tabs), Some(ids[9]));
        assert_eq!(tabs.active_group_id(), Some(ids[11]));
        switcher.jump(SwitchJump::Digit(9), 3, &tabs);
        assert_eq!(switcher.target(&tabs), None);
        switcher.jump(SwitchJump::Backspace, 3, &tabs);
        assert_eq!(switcher.target(&tabs), Some(ids[9]));
        switcher.jump(SwitchJump::Backspace, 3, &tabs);
        switcher.jump(SwitchJump::Backspace, 3, &tabs);
        assert_eq!(switcher.target(&tabs), Some(ids[10]));
        switcher.jump(SwitchJump::Digit(0), 3, &tabs);
        assert_eq!(switcher.target(&tabs), None);
        switcher.step(1);
        assert_eq!(switcher.target(&tabs), Some(ids[9]));
        switcher.jump(SwitchJump::Digit(8), 3, &tabs);
        switcher.jump(SwitchJump::First, 3, &tabs);
        assert_eq!(switcher.target(&tabs), Some(ids[11]));
    }

    #[test]
    fn changed_positions_and_new_tabs_cannot_take_a_pending_number() {
        let mut tabs = Tabs::default();
        let first = tabs.insert("First");
        let second = tabs.insert("Second");
        let mut switcher = TabSwitcher::open(&tabs, TabSwitcherMode::Mru, &[]).unwrap();
        switcher.jump(SwitchJump::Digit(1), 2, &tabs);
        assert_eq!(switcher.target(&tabs), Some(first));
        tabs.reorder(&[second, first]);
        assert_eq!(switcher.target(&tabs), None);
        assert!(switcher.reconcile(&tabs));
        tabs.reorder(&[first, second]);
        assert_eq!(switcher.target(&tabs), None);
        switcher.jump(SwitchJump::Backspace, 2, &tabs);
        tabs.insert("New");
        switcher.jump(SwitchJump::Digit(3), 2, &tabs);
        assert_eq!(switcher.target(&tabs), None);
        for _ in 0..50 {
            switcher.jump(SwitchJump::Digit(9), 2, &tabs);
            assert_eq!(switcher.target(&tabs), None);
        }
    }

    #[test]
    fn recent_order_tracks_groups_through_reorder_and_cancels_if_the_target_disappears() {
        let mut tabs = Tabs::default();
        let first = tabs.insert("First");
        let second = tabs.insert("Second");
        let third = tabs.insert("Third");
        let mut switcher =
            TabSwitcher::open(&tabs, TabSwitcherMode::Mru, &[third, first, second]).unwrap();
        switcher.step(1);
        assert_eq!(switcher.selected(), first);
        tabs.reorder(&[second, third, first]);
        tabs.remove_group(third);
        let new = tabs.insert("New");
        assert!(switcher.reconcile(&tabs));
        assert_eq!(switcher.selected(), first);
        assert!(!switcher.contains(new));
        switcher.step(1);
        assert_eq!(switcher.selected(), second);
        tabs.remove_group(second);
        assert!(!switcher.reconcile(&tabs));
    }
}
