use super::*;

const HEIGHT: f64 = 64.0;

pub(super) fn view(points: &[Point<'_>], selected: usize, metric: Sort) -> View {
    view_with_scale(
        points,
        selected,
        metric,
        ceiling(&[points], metric),
        "Docker usage trend chart",
    )
}

pub(super) fn ceiling(tracks: &[&[Point<'_>]], metric: Sort) -> u64 {
    let floor = match metric {
        Sort::Cpu | Sort::MemoryLimit => 10_000,
        Sort::Memory => 1,
    };
    tracks
        .iter()
        .flat_map(|track| track.iter())
        .filter_map(|point| point.value(metric))
        .max()
        .unwrap_or(0)
        .max(floor)
}

pub(super) fn view_with_scale(
    points: &[Point<'_>],
    selected: usize,
    metric: Sort,
    ceiling: u64,
    automation_name: &'static str,
) -> View {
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
            (ReadingState::Outside, _) => [Color::rgb(17, 18, 22), Color::rgb(40, 43, 58)],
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
            point.offset().to_string(),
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
                .automation_name(automation_name)
                .content(
                    Grid::new()
                        .columns((0..points.len()).map(|_| GridLength::STAR))
                        .column_spacing(1.0)
                        .keyed_children(cells),
                ),
        ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use w11term::ssh::health::saved::docker_usage::Reading;

    #[test]
    fn chart_ceiling_includes_both_recordings_and_ignores_unscheduled_slots() {
        fn captured(row: &Row) -> ReadingState<'_> {
            ReadingState::Present {
                sampled_at: "2026-11-01T01:30:06.950-08:00",
                row,
            }
        }

        let measured = |cpu| Row {
            id: "a".repeat(64),
            name: "worker".into(),
            usage: Some(Reading {
                cpu_basis_points: Some(cpu),
                memory_used_bytes: None,
                memory_limit_basis_points: None,
                memory_display: String::new(),
                network_display: String::new(),
                block_io_display: String::new(),
                tasks: None,
            }),
        };
        let low = measured(4_000);
        let high = measured(25_000);
        let before = [
            Point {
                offset: 0,
                state: captured(&low),
            },
            Point::outside(5),
        ];
        let after = [
            Point::outside(0),
            Point {
                offset: 5,
                state: captured(&high),
            },
        ];
        assert_eq!(ceiling(&[&before], Sort::Cpu), 10_000);
        assert_eq!(ceiling(&[&before, &after], Sort::Cpu), 25_000);
        assert_eq!(before[1].status(Sort::Cpu), "Outside this recording");
        assert!(before[1].sampled_at().is_none());
    }
}
