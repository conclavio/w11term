use super::*;

const GAP: f64 = 4.0;
const MAX_WIDTH: f64 = 460.0;
// Four stacked pane targets and three gutters.
const MAX_HEIGHT: f64 = 148.0;

pub(super) fn icon(preset: Preset) -> PathIcon {
    let path = match preset {
        Preset::Equal(Arrangement::Grid) => {
            "M0,0 H8 V7 H0 Z M10,0 H18 V7 H10 Z M0,9 H8 V16 H0 Z M10,9 H18 V16 H10 Z"
        }
        Preset::Equal(Arrangement::Columns) => {
            "M0,0 H5 V16 H0 Z M7,0 H11 V16 H7 Z M13,0 H18 V16 H13 Z"
        }
        Preset::Equal(Arrangement::Rows) => "M0,0 H18 V4 H0 Z M0,6 H18 V10 H0 Z M0,12 H18 V16 H0 Z",
        Preset::Main(Axis::Columns) => "M0,0 H10 V16 H0 Z M12,0 H18 V7 H12 Z M12,9 H18 V16 H12 Z",
        Preset::Main(Axis::Rows) => "M0,0 H18 V9 H0 Z M0,11 H8 V16 H0 Z M10,11 H18 V16 H10 Z",
    };
    PathIcon::new().data(path).width(18.0).height(16.0)
}

/// Reserve a usable button for every leaf without distorting divider positions.
/// Each child must fit in its fraction of the space left after the gutter.
fn minimum_size(layout: &SavedLayout) -> (f64, f64) {
    match layout {
        SavedLayout::Leaf(_) => (48.0, 34.0),
        SavedLayout::Split {
            axis,
            ratio,
            first,
            second,
        } => {
            let (w1, h1) = minimum_size(first);
            let (w2, h2) = minimum_size(second);
            let span = |a: f64, b: f64| GAP + (a / *ratio).max(b / (1.0 - ratio));
            match axis {
                Axis::Columns => (span(w1, w2), h1.max(h2)),
                Axis::Rows => (w1.max(w2), span(h1, h2)),
            }
        }
    }
}

fn bounds(layout: &SavedLayout) -> Option<(f64, f64)> {
    if matches!(layout, SavedLayout::Leaf(_)) {
        return None;
    }
    let (width, height) = minimum_size(layout);
    (width <= MAX_WIDTH && height <= MAX_HEIGHT).then_some((width, height.max(56.0)))
}

fn branch(layout: &SavedLayout, leaf: &mut impl FnMut(&SavedPane) -> View) -> View {
    match layout {
        SavedLayout::Leaf(pane) => leaf(pane),
        SavedLayout::Split {
            axis,
            ratio,
            first,
            second,
        } => {
            let tracks = [GridLength::Star(*ratio), GridLength::Star(1.0 - ratio)];
            let first = branch(first, leaf);
            let second = branch(second, leaf);
            match axis {
                Axis::Columns => Grid::new()
                    .columns(tracks)
                    .column_spacing(GAP)
                    .children((first, Border::new().grid_column(1).content(second))),
                Axis::Rows => Grid::new()
                    .rows(tracks)
                    .row_spacing(GAP)
                    .children((first, Border::new().grid_row(1).content(second))),
            }
        }
    }
}

pub(super) fn view(model: &Model, select: impl Fn(usize) -> Callback<()>) -> View {
    let layout = &model.tab.layout;
    if matches!(layout, SavedLayout::Leaf(_)) {
        return View::empty();
    }
    let Some((width, height)) = bounds(layout) else {
        return TextBlock::new()
            .text("Too little room to preview every pane. Small panes may be hard to see on restore. Use the pane list or try 50/50 on a divider.")
            .text_wrapping(TextWrapping::Wrap)
            .into();
    };
    let enabled = model.error().is_none();
    let mut next = 0;
    Border::new()
        .min_width(width)
        .max_width(MAX_WIDTH)
        .height(height)
        .content(branch(layout, &mut |pane| {
            let index = next;
            next += 1;
            let number = index + 1;
            Button::new()
                .automation_name(format!("Select pane {number}"))
                .horizontal_alignment(HorizontalAlignment::Stretch)
                .vertical_alignment(VerticalAlignment::Stretch)
                .padding(0.0)
                .style(if index == model.index {
                    ButtonStyle::Accent
                } else {
                    ButtonStyle::Default
                })
                .is_enabled(enabled)
                .on_click(select(index))
                .content(number.to_string())
                .tooltip_with(title_tools::below(label(index, pane)))
        }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pane(slot: u64) -> SavedLayout {
        SavedLayout::Leaf(SavedPane {
            slot,
            pane_name: None,
            source: SavedSource::Demo,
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

    #[test]
    fn geometry_accounts_for_nested_gutters_and_extreme_ratios() {
        let pair = split(Axis::Rows, 0.5, pane(1), pane(2));
        let nested = split(Axis::Columns, 0.25, pair.clone(), pane(3));
        assert_eq!(bounds(&nested), Some((196.0, 72.0)));
        assert!(bounds(&pane(1)).is_none());
        let four = split(
            Axis::Rows,
            0.5,
            pair,
            split(Axis::Rows, 0.5, pane(3), pane(4)),
        );
        assert_eq!(bounds(&four), Some((48.0, 148.0)));
        assert!(bounds(&split(Axis::Rows, 0.8, four, pane(5))).is_none());
        assert!(bounds(&split(Axis::Columns, 0.9, pane(1), pane(2))).is_none());
        assert!(bounds(&split(Axis::Rows, 0.2, pane(1), pane(2))).is_none());
    }

    #[test]
    fn button_positions_follow_the_picker_even_after_panes_change_slots() {
        let left = split(Axis::Rows, 0.5, pane(8), pane(3));
        let right = split(Axis::Columns, 0.7, pane(15), pane(4));
        let layout = split(Axis::Columns, 0.5, left, right);
        let mut slots = Vec::new();
        let _ = branch(&layout, &mut |pane| {
            slots.push(pane.slot);
            View::empty()
        });
        assert_eq!(
            slots,
            layout.panes().map(|pane| pane.slot).collect::<Vec<_>>()
        );
        assert_eq!(slots, [8, 3, 15, 4]);
    }
}
