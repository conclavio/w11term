//! Pick a pane from the current split tree without moving focus during preview.
use super::*;
use crate::input::SwitchJump;
use w11term::{diagnostic_text::approval_text_preview, pane_layout::Layout};

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Mode {
    Focus,
    Swap,
}

pub(super) struct SplitMap {
    mode: Mode,
    ticket: Arc<()>,
    group: TabId,
    revision: u64,
    focus: TabId,
    layout: Layout,
    order: Vec<TabId>,
    // Keep the pre-number highlight so deleting the last digit restores it.
    index: usize,
    digits: String,
}

impl SplitMap {
    pub(super) fn open<T>(tabs: &Tabs<T>) -> Option<Self> {
        let group = tabs.active_group_id()?;
        let focus = tabs.active_id()?;
        let layout @ Layout::Split { .. } = tabs.active_layout()? else {
            return None;
        };
        let order = layout.leaves();
        let index = order.iter().position(|&id| id == focus)?;
        Some(Self {
            mode: Mode::Focus,
            ticket: Arc::new(()),
            group,
            revision: tabs.layout_revision(group)?,
            focus,
            layout: layout.clone(),
            order,
            index,
            digits: String::new(),
        })
    }

    pub(super) fn for_swap<T>(tabs: &Tabs<T>) -> Option<Self> {
        if tabs.zoomed() {
            return None;
        }
        Some(Self {
            mode: Mode::Swap,
            ..Self::open(tabs)?
        })
    }

    pub(super) fn mode(&self) -> Mode {
        self.mode
    }

    pub(super) fn destination(&self) -> Option<TabId> {
        self.target()
            .filter(|&id| self.mode != Mode::Swap || id != self.focus)
    }

    // A divider can be moved and restored before a queued click arrives.
    pub(super) fn valid<T>(&self, tabs: &Tabs<T>) -> bool {
        tabs.active_group_id() == Some(self.group)
            && (self.mode != Mode::Swap || !tabs.zoomed())
            && tabs.active_id() == Some(self.focus)
            && tabs.layout_revision(self.group) == Some(self.revision)
            && tabs.active_layout() == Some(&self.layout)
    }

    pub(super) fn clicked(&self, ticket: &Arc<()>, id: TabId) -> bool {
        Arc::ptr_eq(ticket, &self.ticket)
            && self.order.contains(&id)
            && (self.mode != Mode::Swap || id != self.focus)
    }

    fn highlighted(&self) -> Option<usize> {
        if self.digits.is_empty() {
            return Some(self.index);
        }
        let index = self.digits.parse::<usize>().ok()?.checked_sub(1)?;
        (index < self.order.len()).then_some(index)
    }

    pub(super) fn target(&self) -> Option<TabId> {
        self.highlighted().map(|index| self.order[index])
    }

    pub(super) fn step(&mut self, delta: isize) {
        let count = self.order.len();
        let offset = delta.rem_euclid(count as isize) as usize;
        self.index = (self.highlighted().unwrap_or(self.index) + offset) % count;
        self.digits.clear();
    }

    pub(super) fn preview_neighbor(&mut self, direction: Direction) {
        let current = self.highlighted().unwrap_or(self.index);
        if let Some(id) = self.layout.neighbor(self.order[current], direction)
            && let Some(index) = self.order.iter().position(|&candidate| candidate == id)
        {
            self.index = index;
            self.digits.clear();
        }
    }

    pub(super) fn jump(&mut self, jump: SwitchJump) {
        match jump {
            SwitchJump::Digit(digit) => {
                if digit < 10 && self.digits.len() < 20 {
                    self.digits.push(char::from(b'0' + digit));
                }
            }
            SwitchJump::Backspace => {
                self.digits.pop();
            }
            // The whole map is a single page.
            SwitchJump::First | SwitchJump::PageUp => {
                self.index = 0;
                self.digits.clear();
            }
            SwitchJump::Last | SwitchJump::PageDown => {
                self.index = self.order.len() - 1;
                self.digits.clear();
            }
        }
    }

    pub(super) fn view(&self, app: &TerminalApp, ctx: &ViewContext<TerminalApp>) -> View {
        if !self.valid(&app.tabs) {
            return View::empty();
        }
        let scale = app
            .text_size
            .as_ref()
            .and_then(text_size::Monitor::current)
            .unwrap_or(1.0);
        let width = (app.width - 56.0).clamp(1.0, 720.0);
        let height = (app.window_height - 112.0 - 56.0 * scale).clamp(1.0, 400.0);
        let highlight = self.highlighted();
        let swapping = self.mode == Mode::Swap;
        let status = match highlight {
            Some(index) => format!("Split {} of {}", index + 1, self.order.len()),
            None => format!("No split {}", self.digits),
        };
        let heading = Grid::new()
            .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
            .column_spacing(10.0)
            .children((
                TextBlock::new()
                    .text(if swapping {
                        "Swap with split visually"
                    } else {
                        "Choose split visually"
                    })
                    .vertical_alignment(VerticalAlignment::Center)
                    .font_weight(FontWeight::SEMI_BOLD)
                    .text_trimming(TextTrimming::CharacterEllipsis),
                TextBlock::new()
                    .grid_column(1)
                    .vertical_alignment(VerticalAlignment::Center)
                    .text(status),
                title_tools::button(if swapping {
                    "Cancel split swap"
                } else {
                    "Cancel split selection"
                })
                .grid_column(2)
                .on_click(ctx.callback(|_| Message::Shortcut(Shortcut::CancelTab)))
                .content(FontIcon::new().glyph("\u{e711}"))
                .tooltip_with(title_tools::below("Cancel · Esc")),
            ));

        let mut number = 0;
        let mut preview = format!("Enter a number from 1 to {}", self.order.len());
        let grid = diagram(&self.layout, [width, height], &mut |id, [w, h]| {
            number += 1;
            let selected = highlight == Some(number - 1);
            let source = swapping && id == self.focus;
            let Some(entry) = app.tabs.get(id) else {
                return View::empty();
            };
            let title = approval_text_preview(
                entry
                    .pane_name()
                    .map_or(entry.label.as_str(), |name| name.as_str()),
                128,
            );
            let ticket = self.ticket.clone();
            let mut button = Button::new()
                .automation_name(format!("Split {number} · {title}"))
                .style(if selected {
                    ButtonStyle::Accent
                } else {
                    ButtonStyle::Default
                })
                .automation_id(format!("split-map-{number}"))
                .is_enabled(!source)
                .min_width(0.0)
                .min_height(0.0)
                .margin(2.0)
                .padding(2.0)
                .horizontal_alignment(HorizontalAlignment::Stretch)
                .vertical_alignment(VerticalAlignment::Stretch)
                .horizontal_content_alignment(HorizontalAlignment::Stretch)
                .on_click(ctx.callback(move |_| Message::ChooseSplit(ticket.clone(), id)));
            let mut detail = title.clone();
            if let Page::Terminal(live) = &entry.page
                && let Some(destination) = tab_title::pane_destination(live, &title, false)
            {
                button = button.automation_help_text(&destination);
                detail = format!("{title} · {destination}");
            }
            if selected {
                button = button.automation_item_status("Selected");
                if source {
                    preview = format!("{detail} · Choose another split");
                } else {
                    preview.clone_from(&detail);
                }
            }
            let roomy = h >= 68.0 * scale && w >= 72.0 * scale;
            let caption = if roomy {
                TextBlock::new()
                    .text(title)
                    .horizontal_alignment(HorizontalAlignment::Center)
                    .text_trimming(TextTrimming::CharacterEllipsis)
                    .into()
            } else {
                View::empty()
            };
            button
                .content(
                    StackPanel::new().spacing(2.0).children((
                        TextBlock::new()
                            .text(number.to_string())
                            .font_size(if roomy { 24.0 } else { 14.0 })
                            .font_weight(FontWeight::SEMI_BOLD)
                            .horizontal_alignment(HorizontalAlignment::Center),
                        caption,
                    )),
                )
                .tooltip_with(title_tools::below(format!("Split {number} · {detail}")))
        });

        Border::new()
            .grid_row_span(2)
            .background(Color::argb(112, 0, 0, 0))
            .content(
                Border::new()
                    .vertical_alignment(VerticalAlignment::Center)
                    .horizontal_alignment(HorizontalAlignment::Center)
                    .width(width + 24.0)
                    .padding(12.0)
                    .corner_radius(8.0)
                    .background(Color::rgb(40, 42, 48))
                    .content(StackPanel::new().spacing(8.0).children((
                        heading,
                        Border::new().height(height).content(grid),
                        TextBlock::new()
                            .text(preview)
                            .text_trimming(TextTrimming::CharacterEllipsis),
                        TextBlock::new()
                            .text(if swapping {
                                "Arrows to move  ·  Tab to cycle  ·  Type a number  ·  Enter to swap  ·  Esc to cancel"
                            } else {
                                "Arrows to move  ·  Tab to cycle  ·  Type a number  ·  Enter to focus  ·  Esc to cancel"
                            })
                            .font_size(12.0)
                            .opacity(0.78)
                            .text_trimming(TextTrimming::CharacterEllipsis),
                    ))),
            )
    }
}

// Traverse the same left/top-first order as Layout::leaves. Only labels
// depend on the estimated cell size. Star sizing preserves the real ratios.
fn diagram(tree: &Layout, size: [f64; 2], tile: &mut impl FnMut(TabId, [f64; 2]) -> View) -> View {
    match tree {
        Layout::Leaf(id) => tile(*id, size),
        Layout::Split {
            axis,
            ratio,
            first,
            second,
        } => {
            let columns = *axis == Axis::Columns;
            let dimension = usize::from(!columns);
            let mut a = size;
            let mut b = size;
            a[dimension] *= *ratio;
            b[dimension] *= 1.0 - ratio;
            let first = diagram(first, a, tile);
            let second = diagram(second, b, tile);
            let tracks = [GridLength::Star(*ratio), GridLength::Star(1.0 - ratio)];
            if columns {
                Grid::new()
                    .columns(tracks)
                    .children((first, Border::new().grid_column(1).content(second)))
            } else {
                Grid::new()
                    .rows(tracks)
                    .children((first, Border::new().grid_row(1).content(second)))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrows_follow_shared_edges_from_the_preview_without_changing_focus() {
        let mut tabs = Tabs::default();
        let left = tabs.insert(());
        let upper = tabs.split(left, (), Axis::Columns).unwrap();
        let lower = tabs.split(upper, (), Axis::Rows).unwrap();
        assert!(tabs.set_ratio(&[true], 0.3125));
        let mut map = SplitMap::open(&tabs).unwrap();
        assert_eq!(map.target(), Some(lower));
        map.preview_neighbor(Direction::Left);
        assert_eq!(map.target(), Some(left));
        map.preview_neighbor(Direction::Down);
        assert_eq!(map.target(), Some(left));
        map.preview_neighbor(Direction::Right);
        assert_eq!(map.target(), Some(lower));
        map.preview_neighbor(Direction::Up);
        assert_eq!(map.target(), Some(upper));
        map.preview_neighbor(Direction::Right);
        assert_eq!(map.target(), Some(upper));
        map.jump(SwitchJump::Digit(1));
        map.preview_neighbor(Direction::Right);
        assert_eq!(map.target(), Some(lower));
        assert!(map.digits.is_empty());
        map.step(1);
        assert_eq!(map.target(), Some(left));
        assert_eq!(tabs.active_id(), Some(lower));
    }

    #[test]
    fn swap_map_requires_another_visible_split_and_rejects_stale_clicks() {
        let mut tabs = Tabs::default();
        let left = tabs.insert(());
        let right = tabs.split(left, (), Axis::Columns).unwrap();
        let mut map = SplitMap::for_swap(&tabs).unwrap();
        assert_eq!(map.target(), Some(right));
        assert_eq!(map.destination(), None);
        assert!(!map.clicked(&map.ticket, right));
        assert!(map.clicked(&map.ticket, left));
        assert!(!map.clicked(&Arc::new(()), left));
        map.jump(SwitchJump::Digit(1));
        assert_eq!(map.destination(), Some(left));
        assert_eq!(tabs.active_id(), Some(right));
        assert!(tabs.toggle_zoom());
        assert!(!map.valid(&tabs));
        assert!(SplitMap::for_swap(&tabs).is_none());
        assert!(SplitMap::open(&tabs).is_some());
    }

    #[test]
    fn the_map_shows_all_splits_in_layout_order_while_zoomed() {
        let mut tabs = Tabs::default();
        assert!(SplitMap::open(&tabs).is_none());
        let left = tabs.insert(());
        assert!(SplitMap::open(&tabs).is_none());
        let right = tabs.split(left, (), Axis::Columns).unwrap();
        let lower = tabs.split(left, (), Axis::Rows).unwrap();
        assert!(tabs.set_ratio(&[], 0.375));
        assert!(tabs.toggle_zoom());
        let mut map = SplitMap::open(&tabs).unwrap();
        let mut cells = Vec::new();
        let _ = diagram(&map.layout, [800.0, 400.0], &mut |id, size| {
            cells.push((id, size));
            View::empty()
        });
        assert_eq!(
            cells,
            [
                (left, [300.0, 200.0]),
                (lower, [300.0, 200.0]),
                (right, [500.0, 400.0])
            ]
        );
        assert_eq!(map.target(), Some(lower));
        map.step(1);
        assert_eq!(map.target(), Some(right));
        map.step(1);
        assert_eq!(map.target(), Some(left));
        map.step(-1);
        assert_eq!(map.target(), Some(right));
        map.jump(SwitchJump::First);
        assert_eq!(map.target(), Some(left));
        map.jump(SwitchJump::Last);
        assert_eq!(map.target(), Some(right));
        assert_eq!(tabs.active_id(), Some(lower));
        assert!(tabs.zoomed() && map.valid(&tabs));
    }

    #[test]
    fn a_bad_number_has_no_enter_target_and_backspace_restores_the_preview() {
        let mut tabs = Tabs::default();
        let first = tabs.insert(());
        let mut last = first;
        for _ in 1..10 {
            last = tabs.split(last, (), Axis::Rows).unwrap();
        }
        tabs.select(first);
        let mut map = SplitMap::open(&tabs).unwrap();
        map.step(1);
        let second = map.target().unwrap();
        map.jump(SwitchJump::Digit(1));
        assert_eq!(map.target(), Some(first));
        map.jump(SwitchJump::Digit(0));
        assert_eq!(map.target(), Some(last));
        map.jump(SwitchJump::Digit(1));
        assert_eq!(map.target(), None);
        map.jump(SwitchJump::Backspace);
        assert_eq!(map.target(), Some(last));
        map.jump(SwitchJump::Backspace);
        map.jump(SwitchJump::Backspace);
        assert_eq!(map.target(), Some(second));
        map.jump(SwitchJump::Digit(0));
        assert_eq!(map.target(), None);
        map.jump(SwitchJump::Digit(1));
        map.step(-1);
        assert_eq!(map.target(), Some(last));
        assert_eq!(tabs.active_id(), Some(first));
    }

    #[test]
    fn queued_clicks_cannot_cross_maps_tabs_or_a_reverted_layout_edit() {
        let mut tabs = Tabs::default();
        let sibling = tabs.insert(());
        let a = tabs.insert(());
        let b = tabs.split(a, (), Axis::Columns).unwrap();
        let map = SplitMap::open(&tabs).unwrap();
        assert!(map.clicked(&map.ticket, a));
        assert!(!map.clicked(&map.ticket, sibling));
        assert!(!SplitMap::open(&tabs).unwrap().clicked(&map.ticket, a));

        tabs.select(sibling);
        assert!(!map.valid(&tabs));
        tabs.select(a);
        assert!(!map.valid(&tabs));
        tabs.select(b);
        let current = SplitMap::open(&tabs).unwrap();
        assert!(tabs.set_ratio(&[], 0.375));
        assert!(!current.valid(&tabs));
        assert!(tabs.set_ratio(&[], 0.5));
        assert!(!current.valid(&tabs));
        let fresh = SplitMap::open(&tabs).unwrap();
        assert_eq!(tabs.remove(a), Some(()));
        assert!(!fresh.valid(&tabs));
    }
}
