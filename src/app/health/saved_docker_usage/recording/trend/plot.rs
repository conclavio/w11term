use super::*;

const HEIGHT: f64 = 64.0;

pub(super) fn view(points: &[Point<'_>], selected: usize, metric: Sort) -> View {
    let floor = match metric {
        Sort::Cpu | Sort::MemoryLimit => 10_000,
        Sort::Memory => 1,
    };
    let ceiling = points
        .iter()
        .filter_map(|point| point.value(metric))
        .max()
        .unwrap_or(0)
        .max(floor);
    let cells = points.iter().enumerate().map(|(index, point)| {
        let value = point.value(metric);
        let mut label = point.label(metric);
        if let Some(sampled_at) = point.sampled_at() {
            label.push_str(" · ");
            label.push_str(&local_time(sampled_at));
        }
        let selected = index == selected;
        if selected {
            label.push_str(" · Selected");
        }
        let [normal, highlighted] = match (&point.state, value) {
            (ReadingState::Gap(_), _) => [Color::rgb(65, 46, 30), Color::rgb(110, 77, 44)],
            (ReadingState::Absent { .. }, _) => [Color::rgb(26, 26, 28), Color::rgb(53, 56, 66)],
            (ReadingState::Present { .. }, None) => {
                [Color::rgb(38, 44, 58), Color::rgb(66, 76, 98)]
            }
            (ReadingState::Present { .. }, Some(_)) => {
                [Color::rgb(48, 48, 52), Color::rgb(78, 81, 94)]
            }
        };
        let cell = Border::new()
            .grid_column(index as i32)
            .background(if selected { highlighted } else { normal })
            .automation_name(&label);
        let cell = if let Some(value) = value {
            let height = if value == 0 {
                1.0
            } else {
                (value as f64 / ceiling as f64 * HEIGHT).max(2.0)
            };
            cell.content(
                Border::new()
                    .vertical_alignment(VerticalAlignment::Bottom)
                    .height(height)
                    .background(if selected {
                        Color::rgb(197, 226, 255)
                    } else {
                        Color::rgb(96, 165, 230)
                    }),
            )
        } else {
            cell.into()
        };
        KeyedView::new(
            point.offset.to_string(),
            cell.tooltip_with(title_tools::below(label)),
        )
    });
    Grid::new()
        .columns([GridLength::Auto, GridLength::STAR])
        .column_spacing(8.0)
        .children((
            Grid::new()
                .rows([GridLength::STAR, GridLength::STAR])
                .children((
                    caption(&format_value(metric, ceiling))
                        .vertical_alignment(VerticalAlignment::Top),
                    caption(&format_value(metric, 0))
                        .grid_row(1)
                        .vertical_alignment(VerticalAlignment::Bottom),
                )),
            Border::new()
                .grid_column(1)
                .height(HEIGHT)
                .automation_name("Docker usage trend chart")
                .content(
                    Grid::new()
                        .columns((0..points.len()).map(|_| GridLength::STAR))
                        .column_spacing(1.0)
                        .keyed_children(cells),
                ),
        ))
}
