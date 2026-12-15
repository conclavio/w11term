use super::*;
use w11term::{
    pane_layout::{Arrangement, Axis},
    workspace::WorkspaceTab,
};

mod diagram;
mod divider;
mod model;
pub(super) use model::Model;

#[derive(Clone)]
pub(super) struct Change(Arc<()>, Operation);

#[derive(Clone, Copy, PartialEq)]
enum Preset {
    Equal(Arrangement),
    Main(Axis),
}

#[derive(Clone)]
enum Operation {
    Select(Option<usize>),
    Name(String),
    Earlier,
    Later,
    Remove,
    Focus,
    Arrange(Preset),
    ChooseDivider(Option<usize>),
    Resize(usize, divider::Change),
    Apply,
    Cancel,
}

impl Draft {
    pub(super) fn update_panes(&mut self, Change(ticket, operation): Change) -> Outcome {
        let Some(model) = &mut self.panes else {
            return Outcome::Ignored;
        };
        if !Arc::ptr_eq(&ticket, &model.ticket) {
            return Outcome::Ignored;
        }
        match operation {
            Operation::Select(Some(index)) if index != model.index => model.select(index),
            Operation::Name(name) if name != model.name => model.set_name(name),
            Operation::Select(_) | Operation::Name(_) => return Outcome::Ignored,
            Operation::Earlier => model.move_up(),
            Operation::Later => model.move_down(),
            Operation::Remove => model.remove(),
            Operation::Focus => model.make_focused(),
            Operation::Arrange(preset) => {
                if model.error().is_some() {
                    return Outcome::Ignored;
                }
                let slot = model.current().slot;
                let changed = match preset {
                    Preset::Equal(shape) => model.tab.layout.arrange(shape),
                    Preset::Main(axis) => model.tab.layout.arrange_main(slot, axis),
                };
                if !changed {
                    return Outcome::Ignored;
                }
                if matches!(preset, Preset::Main(_)) {
                    model.index = 0;
                }
                // The selected leaf and startup focus keep their identities.
                // Divider paths and pending slider callbacks belong to the old tree.
                model.divider = None;
                model.ticket = Arc::new(());
            }
            Operation::ChooseDivider(Some(depth)) if model.error().is_none() => {
                let path = divider::path(&model.tab.layout, model.index);
                if depth >= path.len() || depth == model.divider.unwrap_or(path.len() - 1) {
                    return Outcome::Ignored;
                }
                model.divider = Some(depth);
                model.ticket = Arc::new(());
            }
            Operation::ChooseDivider(_) => return Outcome::Ignored,
            Operation::Resize(depth, change) => {
                if model.error().is_some()
                    || !divider::update(&mut model.tab.layout, model.index, depth, change)
                {
                    return Outcome::Ignored;
                }
            }
            Operation::Apply if model.error().is_some() => return Outcome::Ignored,
            Operation::Apply | Operation::Cancel => {
                let model = self.panes.take().expect("editing this tab");
                if matches!(operation, Operation::Apply) {
                    self.layout.tabs[self.index] = model.tab;
                }
                self.ticket = Arc::new(());
            }
        }
        Outcome::Changed
    }
}

fn label(index: usize, pane: &SavedPane) -> String {
    let title = pane
        .pane_name
        .as_ref()
        .map(|name| name.as_str())
        .or_else(|| pane.source.profile_name());
    let mut label = format!("Pane {}", index + 1);
    if let Some(title) = title {
        label.push_str(" · ");
        label.push_str(&review::visible_text(title));
    }
    label
}

/// Position along the selected branch, with the pane's share of each split.
fn position(tab: &WorkspaceTab, index: usize) -> String {
    let mut path = vec![];
    for step in divider::path(&tab.layout, index) {
        let name = match (step.axis, step.second) {
            (Axis::Columns, false) => "Left",
            (Axis::Columns, true) => "Right",
            (Axis::Rows, false) => "Top",
            (Axis::Rows, true) => "Bottom",
        };
        let share = if step.second {
            1.0 - step.ratio
        } else {
            step.ratio
        };
        path.push(format!("{name} {:.0}%", share * 100.0));
    }
    if path.is_empty() {
        "Only pane".into()
    } else {
        path.join(" → ")
    }
}

impl Model {
    pub(super) fn view(
        &self,
        id: TabId,
        draft: &Draft,
        status: &str,
        context: &ViewContext<TerminalApp>,
    ) -> View {
        if let Some(form) = &self.launch {
            return form.view(id, draft.ticket.clone(), status, context);
        }
        let tab_ticket = draft.ticket.clone();
        let pane_ticket = self.ticket.clone();
        let dispatch = move |op| {
            Message::Workspace(WorkspaceAction::Manage(
                id,
                Action::EditTabs(Command(
                    tab_ticket.clone(),
                    Edit::Pane(Change(pane_ticket.clone(), op)),
                )),
            ))
        };
        let click = |op: Operation| {
            let send = dispatch.clone();
            context.callback(move |_| send(op.clone()))
        };
        let valid = self.error().is_none();
        let profile_action = |name: &str, glyph: &str, target| {
            let command = Command(draft.ticket.clone(), Edit::Pick(target));
            title_tools::button(name)
                .is_enabled(valid)
                .on_click(context.callback(move |_| {
                    Message::Workspace(WorkspaceAction::Manage(
                        id,
                        Action::EditTabs(command.clone()),
                    ))
                }))
                .content(FontIcon::new().glyph(glyph))
                .tooltip_with(title_tools::below(name))
        };
        let icon = |name: &str, glyph: &str, enabled: bool, op| {
            title_tools::button(name)
                .is_enabled(enabled && valid)
                .on_click(click(op))
                .content(FontIcon::new().glyph(glyph))
                .tooltip_with(title_tools::below(name))
        };
        let select = dispatch.clone();
        let input = dispatch.clone();
        let tab = &self.tab;
        let original = &draft.layout.tabs[draft.index];
        let pane = self.current();
        let count = tab.layout.pane_count();
        let focused = pane.slot == tab.focused;
        let presets = [
            (Preset::Equal(Arrangement::Grid), "Arrange panes in a grid"),
            (
                Preset::Equal(Arrangement::Columns),
                "Arrange panes in columns",
            ),
            (Preset::Equal(Arrangement::Rows), "Arrange panes in rows"),
            (
                Preset::Main(Axis::Columns),
                "Make selected pane main on left",
            ),
            (Preset::Main(Axis::Rows), "Make selected pane main on top"),
        ];
        let arrangements = StackPanel::new()
            .grid_column(1)
            .orientation(Orientation::Horizontal)
            .keyed_children(
                presets
                    .into_iter()
                    .filter(|(preset, _)| {
                        count > 1 && (count > 2 || *preset != Preset::Equal(Arrangement::Grid))
                    })
                    .map(|(preset, name)| {
                        KeyedView::new(
                            name,
                            title_tools::button(name)
                                .is_enabled(valid)
                                .on_click(click(Operation::Arrange(preset)))
                                .content(diagram::icon(preset))
                                .tooltip_with(title_tools::below(name)),
                        )
                    }),
            );
        let mut location = position(tab, self.index);
        if focused {
            location.push_str(" · Focused on open");
        }
        let picker = StackPanel::new().keyed_children([KeyedView::new(
            format!(
                "panes-{:p}-{}",
                Arc::as_ptr(&self.ticket),
                label(self.index, pane)
            ),
            ComboBox::new()
                .automation_name("Pane to edit")
                .horizontal_alignment(HorizontalAlignment::Stretch)
                .is_enabled(valid)
                .items_source(
                    tab.layout
                        .panes()
                        .enumerate()
                        .map(|(i, pane)| label(i, pane)),
                )
                .selected_index(Some(self.index))
                .on_selection_changed(
                    context.callback(move |index| select(Operation::Select(index))),
                ),
        )]);
        let hint = self.error().unwrap_or_else(|| {
            if !status.is_empty() {
                review::visible_text(status)
            } else if count < original.layout.pane_count() {
                "Removing a pane expands its neighbor. Cancel to discard changes to this tab’s panes.".into()
            } else {
                "Apply to return to the tab editor. Save tab changes writes the layout.".into()
            }
        });
        ScrollViewer::new().content(
            StackPanel::new()
                .margin(24.0)
                .spacing(12.0)
                .max_width(610.0)
                .horizontal_alignment(HorizontalAlignment::Left)
                .children((
                    Grid::new()
                        .columns([GridLength::STAR, GridLength::Auto])
                        .column_spacing(8.0)
                        .children((
                            TextBlock::new()
                                .vertical_alignment(VerticalAlignment::Center)
                                .font_size(24.0)
                                .text(format!("Edit panes · Tab {}", draft.index + 1))
                                .text_wrapping(TextWrapping::Wrap),
                            arrangements,
                        )),
                    Grid::new()
                        .columns([GridLength::STAR, GridLength::Auto])
                        .column_spacing(8.0)
                        .children((
                            picker,
                            StackPanel::new()
                                .grid_column(1)
                                .orientation(Orientation::Horizontal)
                                .children((
                                    icon(
                                        "Move pane earlier",
                                        "\u{e74a}",
                                        self.index > 0,
                                        Operation::Earlier,
                                    ),
                                    icon(
                                        "Move pane later",
                                        "\u{e74b}",
                                        self.index + 1 < count,
                                        Operation::Later,
                                    ),
                                    profile_action(
                                        "Split pane from profile",
                                        "\u{e710}",
                                        profile::Target::Split(self.ticket.clone()),
                                    ),
                                    profile_action(
                                        "Replace pane from profile",
                                        "\u{e8ab}",
                                        profile::Target::Replace(self.ticket.clone()),
                                    ),
                                    icon(
                                        "Remove pane from layout",
                                        "\u{e74d}",
                                        count > 1,
                                        Operation::Remove,
                                    ),
                                )),
                        )),
                    launch::source_row(id, draft, self, context),
                    divider::controls(self, context, dispatch.clone()),
                    diagram::view(self, |index| click(Operation::Select(Some(index)))),
                    Grid::new()
                        .columns([GridLength::STAR, GridLength::Auto])
                        .column_spacing(8.0)
                        .children((
                            TextBlock::new()
                                .text(location)
                                .vertical_alignment(VerticalAlignment::Center)
                                .text_wrapping(TextWrapping::Wrap),
                            Button::new()
                                .grid_column(1)
                                .is_enabled(valid && !focused)
                                .on_click(click(Operation::Focus))
                                .content("Focus on open"),
                        )),
                    StackPanel::new().spacing(4.0).children((
                        TextBlock::new().text("Pane name"),
                        TextBox::new()
                            .automation_name("Saved pane name")
                            .text(&self.name)
                            .placeholder_text("Use the automatic name")
                            .on_text_changed(
                                context.callback(move |name| input(Operation::Name(name))),
                            ),
                    )),
                    TextBlock::new()
                        .text(hint)
                        .text_wrapping(TextWrapping::Wrap),
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(8.0)
                        .children((
                            Button::new()
                                .style(ButtonStyle::Accent)
                                .is_enabled(valid && self.dirty(original))
                                .on_click(click(Operation::Apply))
                                .content("Apply pane changes"),
                            Button::new()
                                .on_click(click(Operation::Cancel))
                                .content("Cancel"),
                        )),
                )),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use w11term::pane_layout::Layout;

    #[test]
    fn promoting_a_saved_pane_keeps_its_edits_and_leaves_the_startup_pane_alone() {
        let mut tree = Layout::Leaf(1);
        assert!(tree.split(1, 2, Axis::Columns));
        assert!(tree.split(2, 3, Axis::Columns));
        let layout = Workspace::capture([(&tree, 1)], 0, |_| Ok(SavedSource::Demo)).unwrap();
        let mut draft = Draft::new(&layout);
        let mut model = Model::new(&layout.tabs[0]);
        model.select(2);
        model.divider = Some(1);
        model.set_name("bad\tname".into());
        let old = model.ticket.clone();
        draft.panes = Some(Box::new(model));
        let operation = Operation::Arrange(Preset::Main(Axis::Columns));
        let arrange = |ticket| Change(ticket, operation.clone());
        assert!(matches!(
            draft.update_panes(arrange(old.clone())),
            Outcome::Ignored
        ));
        draft.panes.as_mut().unwrap().set_name("Journal".into());
        assert!(matches!(
            draft.update_panes(arrange(old.clone())),
            Outcome::Changed
        ));
        let model = draft.panes.as_ref().unwrap();
        let active = model.ticket.clone();
        assert_eq!(model.index, 0);
        assert_eq!(model.current().slot, 3);
        assert_eq!(model.name, "Journal");
        assert_eq!(model.tab.focused, 1);
        assert_eq!(model.divider, None);
        assert_eq!(position(&model.tab, model.index), "Left 60%");
        assert!(matches!(
            draft.update_panes(arrange(active.clone())),
            Outcome::Ignored
        ));
        assert!(matches!(
            draft.update_panes(Change(old, Operation::Select(Some(2)))),
            Outcome::Ignored
        ));
        assert_eq!(draft.layout, layout);
        assert!(matches!(
            draft.update_panes(Change(active, Operation::Apply)),
            Outcome::Changed
        ));
        let tab = &draft.layout.tabs[0];
        assert_eq!(tab.focused, 1);
        assert_eq!(
            tab.layout.panes().map(|p| p.slot).collect::<Vec<_>>(),
            [3, 1, 2]
        );
        assert_eq!(
            tab.layout
                .panes()
                .next()
                .unwrap()
                .pane_name
                .as_ref()
                .unwrap()
                .as_str(),
            "Journal"
        );
    }

    #[test]
    fn arranging_retires_old_dividers_without_changing_selection_or_initial_focus() {
        let mut tree = Layout::Leaf(1);
        assert!(tree.split(1, 2, Axis::Rows));
        assert!(tree.split(2, 3, Axis::Rows));
        let layout = Workspace::capture([(&tree, 1)], 0, |_| Ok(SavedSource::Demo)).unwrap();
        let mut draft = Draft::new(&layout);
        let mut model = Model::new(&layout.tabs[0]);
        model.select(2);
        model.divider = Some(1);
        model.set_name("bad\tname".into());
        let old = model.ticket.clone();
        draft.panes = Some(Box::new(model));
        let arrange = || {
            Change(
                old.clone(),
                Operation::Arrange(Preset::Equal(Arrangement::Grid)),
            )
        };
        assert!(matches!(draft.update_panes(arrange()), Outcome::Ignored));
        draft.panes.as_mut().unwrap().set_name("Worker".into());
        assert!(matches!(draft.update_panes(arrange()), Outcome::Changed));
        let model = draft.panes.as_ref().unwrap();
        let current = model.ticket.clone();
        assert!(!Arc::ptr_eq(&old, &current));
        assert_eq!(model.divider, None);
        assert_eq!(model.current().slot, 3);
        assert_eq!(model.tab.focused, 1);
        assert_eq!(model.name, "Worker");
        assert_eq!(position(&model.tab, model.index), "Bottom 50%");
        assert!(matches!(
            draft.update_panes(Change(old, Operation::Resize(0, divider::Change::Rotate))),
            Outcome::Ignored
        ));
        assert_eq!(draft.layout, layout);
        assert!(matches!(
            draft.update_panes(Change(current, Operation::Apply)),
            Outcome::Changed
        ));
        assert_eq!(position(&draft.layout.tabs[0], 0), "Top 50% → Left 50%");
    }
}
