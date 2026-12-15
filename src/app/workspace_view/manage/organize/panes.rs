use super::*;
use w11term::{pane_layout::Axis, workspace::WorkspaceTab};

mod diagram;
mod divider;
mod model;
pub(super) use model::Model;

#[derive(Clone)]
pub(super) struct Change(Arc<()>, Operation);

#[derive(Clone)]
enum Operation {
    Select(Option<usize>),
    Name(String),
    Earlier,
    Later,
    Remove,
    Focus,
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
                    TextBlock::new()
                        .font_size(24.0)
                        .text(format!("Edit panes · Tab {}", draft.index + 1))
                        .text_wrapping(TextWrapping::Wrap),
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
