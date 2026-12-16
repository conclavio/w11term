use super::*;
use w11term::{pane_layout::Axis, workspace::SavedLayout};

pub(super) fn controls(
    model: &Model,
    context: &ViewContext<TerminalApp>,
    send: impl Fn(Operation) -> Message + Clone + 'static,
) -> View {
    let steps = path(&model.tab.layout, model.index);
    if steps.is_empty() {
        return View::empty();
    }
    let depth = model.divider.unwrap_or(steps.len() - 1);
    let divider = &steps[depth];
    let enabled = model.error().is_none();
    let send_resize = send.clone();
    let send_depth = send.clone();
    let icon = |name: &str, glyph: &str, change: Change| {
        let send = send.clone();
        title_tools::button(name)
            .is_enabled(enabled)
            .on_click(context.callback(move |_| send(Operation::Resize(depth, change.clone()))))
            .content(FontIcon::new().glyph(glyph))
            .tooltip_with(title_tools::below(name))
    };
    let (side, axis) = match divider.axis {
        Axis::Columns => ("Left", "Left pane width"),
        Axis::Rows => ("Top", "Top pane height"),
    };
    let percentage = divider.ratio * 100.0;
    let picker = if steps.len() > 1 {
        StackPanel::new().keyed_children([KeyedView::new(
            format!("divider-{:p}-{}", Arc::as_ptr(&model.ticket), side),
            ComboBox::new()
                .automation_name("Divider to edit")
                .is_enabled(enabled)
                .items_source(
                    steps
                        .iter()
                        .enumerate()
                        .map(|(depth, step)| step.label(depth)),
                )
                .selected_index(Some(depth))
                .on_selection_changed(
                    context.callback(move |index| send_depth(Operation::ChooseDivider(index))),
                ),
        )])
    } else {
        View::empty()
    };
    StackPanel::new().spacing(4.0).children((
        picker,
        Grid::new()
            .columns([GridLength::Pixel(88.0), GridLength::STAR, GridLength::Auto])
            .column_spacing(8.0)
            .children((
                TextBlock::new()
                    .text(format!("{side} {percentage:.0}%"))
                    .vertical_alignment(VerticalAlignment::Center),
                Slider::new()
                    .grid_column(1)
                    .automation_name(axis)
                    .minimum(1.0)
                    .maximum(99.0)
                    .step_frequency(1.0)
                    .value(percentage.clamp(1.0, 99.0))
                    .is_enabled(enabled)
                    .on_value_changed(context.callback(move |value| {
                        send_resize(Operation::Resize(depth, Change::Percent(value)))
                    })),
                StackPanel::new()
                    .grid_column(2)
                    .orientation(Orientation::Horizontal)
                    .children((
                        title_tools::button("Make panes equal")
                            .width(56.0)
                            .is_enabled(enabled)
                            .on_click(context.callback({
                                let send = send.clone();
                                move |_| send(Operation::Resize(depth, Change::Equal))
                            }))
                            .content("50/50")
                            .tooltip_with(title_tools::below("Make panes equal")),
                        icon("Rotate split", "\u{e7ad}", Change::Rotate),
                    )),
            )),
    ))
}

pub(super) struct Divider {
    pub(super) axis: Axis,
    /// The left or top share, independent of which pane is selected.
    pub(super) ratio: f64,
    /// The selected pane lies on the right or bottom of this split.
    pub(super) second: bool,
}

impl Divider {
    pub(super) fn label(&self, depth: usize) -> String {
        let level = if depth == 0 {
            "Outer".to_owned()
        } else {
            format!("Inner {depth}")
        };
        let sides = match self.axis {
            Axis::Columns => "Left / right",
            Axis::Rows => "Top / bottom",
        };
        format!("{level} · {sides}")
    }
}

#[derive(Clone)]
pub(super) enum Change {
    Rotate,
    Equal,
    Percent(f64),
}

/// Follow the same leaf order as SavedLayout::panes, from the outer split in.
pub(super) fn path(mut layout: &SavedLayout, mut pane_index: usize) -> Vec<Divider> {
    let mut result = Vec::new();
    while let SavedLayout::Split {
        axis,
        ratio,
        first,
        second,
    } = layout
    {
        let n = first.pane_count();
        let on_second = pane_index >= n;
        result.push(Divider {
            axis: *axis,
            ratio: *ratio,
            second: on_second,
        });
        layout = if on_second {
            pane_index -= n;
            second
        } else {
            first
        };
    }
    if pane_index != 0 {
        result.clear();
    }
    result
}

pub(super) fn update(
    mut layout: &mut SavedLayout,
    pane_index: usize,
    depth: usize,
    change: Change,
) -> bool {
    let steps = path(layout, pane_index);
    if depth >= steps.len() {
        return false;
    }
    for step in &steps[..depth] {
        let SavedLayout::Split { first, second, .. } = layout else {
            return false;
        };
        layout = if step.second { second } else { first };
    }
    let SavedLayout::Split { axis, ratio, .. } = layout else {
        return false;
    };
    let share = match change {
        Change::Rotate => {
            *axis = match *axis {
                Axis::Columns => Axis::Rows,
                Axis::Rows => Axis::Columns,
            };
            return true;
        }
        Change::Equal => 0.5,
        Change::Percent(value) if (1.0..=99.0).contains(&value) => value / 100.0,
        Change::Percent(_) => return false,
    };
    if (*ratio - share).abs() <= f64::EPSILON {
        return false;
    }
    *ratio = share;
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use w11term::workspace::{SavedPane, SavedSource};

    fn leaf(slot: u64) -> SavedLayout {
        SavedLayout::Leaf(SavedPane {
            slot,
            source: SavedSource::SavedProfile(format!("SSH {slot}")),
            pane_name: None,
            font_size: None,
        })
    }

    fn split(axis: Axis, ratio: f64, first: SavedLayout, second: SavedLayout) -> SavedLayout {
        SavedLayout::Split {
            axis,
            ratio,
            first: Box::new(first),
            second: Box::new(second),
        }
    }

    fn desk(inner: Axis, ratio: f64) -> SavedLayout {
        split(
            Axis::Columns,
            0.4,
            split(Axis::Rows, 0.7, leaf(1), leaf(2)),
            split(
                Axis::Rows,
                0.2,
                leaf(8),
                split(inner, ratio, leaf(12), leaf(16)),
            ),
        )
    }

    #[test]
    fn nested_edits_keep_the_entire_recipe_except_the_target_divider() {
        let mut layout = desk(Axis::Columns, 0.75);
        let steps = path(&layout, 3);
        assert_eq!(steps.len(), 3);
        assert!(steps[0].second && steps[1].second && !steps[2].second);
        assert_eq!(steps[0].label(0), "Outer · Left / right");
        assert_eq!(steps[1].label(1), "Inner 1 · Top / bottom");
        assert_eq!(steps[2].label(2), "Inner 2 · Left / right");
        assert!(update(&mut layout, 4, 2, Change::Percent(37.5)));
        assert_eq!(layout, desk(Axis::Columns, 0.375));
        assert_eq!(path(&layout, 4)[2].label(2), steps[2].label(2));
        assert!(update(&mut layout, 3, 2, Change::Rotate));
        assert_eq!(layout, desk(Axis::Rows, 0.375));
        assert!(update(&mut layout, 4, 2, Change::Equal));
        assert_eq!(layout, desk(Axis::Rows, 0.5));
        assert!(!update(&mut layout, 3, 2, Change::Equal));
        assert!(update(&mut layout, 3, 0, Change::Rotate));
        assert_eq!(path(&layout, 0)[0].axis, Axis::Rows);
        assert!(update(&mut layout, 0, 0, Change::Rotate));
        assert_eq!(layout, desk(Axis::Rows, 0.5));
    }

    #[test]
    fn invalid_targets_percentages_and_unchanged_values_do_nothing() {
        let mut only = leaf(4);
        assert!(path(&only, 0).is_empty());
        assert!(!update(&mut only, 0, 0, Change::Rotate));
        let mut layout = desk(Axis::Rows, 0.3);
        assert!(path(&layout, 5).is_empty());
        assert!(!update(&mut layout, 5, 0, Change::Rotate));
        assert!(!update(&mut layout, 1, 2, Change::Equal));
        for value in [0.99, 99.01, f64::INFINITY, f64::NAN, 30.0] {
            assert!(!update(&mut layout, 4, 2, Change::Percent(value)));
        }
        assert_eq!(layout, desk(Axis::Rows, 0.3));
        for value in [1.0, 99.0] {
            assert!(update(&mut layout, 1, 1, Change::Percent(value)));
            assert_eq!(path(&layout, 0)[1].ratio, value / 100.0);
        }
    }
}
