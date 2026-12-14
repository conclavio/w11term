//! Bound the plot and the native picker to one page of recorded CPU IDs.
//! The window can contain gaps and CPUs that were only briefly online.
use super::*;

const COUNT: usize = 8;
const STRIDE: f32 = 18.;
const TOP: f32 = HEADER + 3.;

pub(super) fn page(ids: &[u32], core: u32) -> Option<&[u32]> {
    let start = ids.binary_search(&core).ok()? / COUNT * COUNT;
    Some(&ids[start..ids.len().min(start + COUNT)])
}

struct Row {
    id: u32,
    values: [Option<u8>; SLOTS],
}

pub(super) struct Page {
    rows: Vec<Row>,
    focus: usize,
    host: [Option<u8>; SLOTS],
}

impl Page {
    pub(super) fn new(input: &Input) -> Option<Self> {
        Self::for_core(&input.window, &input.cores, input.sources.core?)
    }

    pub(super) fn for_core(window: &Window, ids: &[u32], core: u32) -> Option<Self> {
        let ids = page(ids, core)?;
        Some(Self {
            rows: ids
                .iter()
                .map(|&id| Row {
                    id,
                    values: window.series(|slot| slot.cores.get(&id).copied()),
                })
                .collect(),
            focus: ids.binary_search(&core).ok()?,
            host: window.series(|slot| slot.total),
        })
    }

    pub(super) fn height(&self) -> f32 {
        TOP + self.rows.len() as f32 * STRIDE + 3.
    }

    pub(super) fn row_at(&self, y: f64) -> Option<usize> {
        let row = (y - f64::from(TOP)) / f64::from(STRIDE);
        (0.0..self.rows.len() as f64)
            .contains(&row)
            .then_some(row as usize)
    }

    pub(super) fn core_at(&self, y: f64) -> Option<u32> {
        Some(self.rows[self.row_at(y)?].id)
    }

    fn reading(&self, row: usize, index: usize) -> String {
        let row = &self.rows[row];
        let percent = |v: Option<u8>| v.map_or_else(|| "–".to_owned(), |v| format!("{v}%"));
        format!(
            "CPU {} · {} · Host {}",
            row.id,
            percent(row.values[index]),
            percent(self.host[index])
        )
    }

    pub(super) fn draw(
        &self,
        ctx: &DrawingSession<'_>,
        scene: &Scene,
        format: &TextFormat,
    ) -> windows_canvas::Result<()> {
        let (selected, baseline, _) = scene.markers();
        let width = scene.widths[CORE_BAND];
        let step = (width - LEFT) / SLOTS as f32;
        let cell = (step - 1.).max(step * 0.5);
        let x = |col: usize| LEFT + col as f32 * step;
        let brush = ctx.create_solid_brush(ColorF::WHITE)?;
        let focus = scene.hover_row.unwrap_or(self.focus);
        let column = scene.hover.unwrap_or(selected);
        ctx.draw_text(
            &self.reading(focus, column),
            format,
            &Rect::from_xywh(4., 0., width - 4., HEADER),
            &brush,
        );
        for (i, row) in self.rows.iter().enumerate() {
            let top = TOP + STRIDE * i as f32;
            brush.set_color(if i == focus {
                ColorF::WHITE
            } else {
                rgb(167, 188, 205)
            });
            let id = if row.id < 10000 {
                row.id.to_string()
            } else {
                format!("…{:03}", row.id % 1000)
            };
            ctx.draw_text(
                &id,
                format,
                &Rect::from_xywh(4., top, LEFT - 4., STRIDE),
                &brush,
            );
            for (j, value) in row.values.iter().enumerate() {
                let rect = Rect::from_xywh(x(j), top, cell, STRIDE - 2.);
                if let Some(v) = value {
                    brush.set_color(match v {
                        0 => rgb(47, 63, 81),
                        1..=24 => rgb(47, 100, 135),
                        25..=49 => rgb(50, 148, 161),
                        50..=74 => rgb(100, 201, 174),
                        75..=89 => rgb(243, 193, 95),
                        _ => rgb(255, 128, 90),
                    });
                    ctx.fill_rect(&rect, &brush);
                } else {
                    let size = step.min(2.);
                    brush.set_color(rgb(132, 149, 167));
                    ctx.fill_rect(
                        &Rect::from_xywh(
                            x(j) + (step - size) / 2.,
                            top + STRIDE / 2. - 2.,
                            size,
                            2.,
                        ),
                        &brush,
                    );
                }
                if j == column && i == focus {
                    brush.set_color(ColorF::WHITE);
                    ctx.draw_rect(&rect, &brush, 1.);
                }
            }
        }
        if let Some(i) = baseline {
            brush.set_color(rgb(255, 207, 118));
            ctx.fill_rect(&Rect::from_xywh(x(i), HEADER, cell, 2.), &brush);
        }
        brush.set_color(ColorF::WHITE);
        ctx.fill_rect(
            &Rect::from_xywh(x(selected), self.height() - 3., cell, 2.),
            &brush,
        );
        Ok(())
    }
}

fn busiest(window: &Window, index: usize) -> Option<(u32, u8)> {
    let (_, slot) = window.intervals().nth(index)?;
    slot?
        .cores
        .iter()
        .max_by_key(|&(_, v)| v)
        .map(|(&id, &v)| (id, v))
}

fn change(visit: &Arc<()>, id: Option<u32>) -> Message {
    Message::Health(Action::SavedHistorySource(
        visit.clone(),
        ChartSource::Core(id),
    ))
}

fn control(
    input: &Input,
    label: &'static str,
    glyph: &'static str,
    column: i32,
    target: Option<u32>,
    enabled: bool,
) -> View {
    let visit = input.visit.clone();
    title_tools::button(label)
        .grid_column(column)
        .width(30.)
        .height(30.)
        .is_enabled(enabled)
        .on_click(input.sender.callback(move |_| change(&visit, target)))
        .content(
            FontIcon::new()
                .glyph(glyph)
                .tooltip_with(title_tools::below(label)),
        )
}

impl Timeline {
    pub(super) fn core_view(&self, input: &Input) -> View {
        let Some(&first) = input.cores.first() else {
            return View::empty();
        };
        let state = self.scene.borrow();
        let Some(page) = &state.cores else {
            let (id, label) = busiest(&input.window, input.selected).map_or_else(
                || (first, "CPU cores · No sample".to_owned()),
                |(id, v)| (id, format!("Busiest core · CPU {id} at {v}%")),
            );
            return Grid::new()
                .columns([GridLength::Auto, GridLength::STAR])
                .column_spacing(4.)
                .children((
                    control(input, "Show CPU cores", "\u{e70d}", 0, Some(id), true),
                    caption(&label)
                        .grid_column(1)
                        .vertical_alignment(VerticalAlignment::Center),
                ));
        };
        let start = input.cores.binary_search(&page.rows[0].id).unwrap();
        let prev = start.checked_sub(COUNT).map(|i| input.cores[i]);
        let next = input.cores.get(start + COUNT).copied();
        let ids: Vec<_> = page.rows.iter().map(|r| r.id).collect();
        let names = ids.iter().map(|id| format!("CPU {id}")).collect::<Vec<_>>();
        let visit = input.visit.clone();
        let focus = page.focus;
        let selector: View = if ids.len() == 1 {
            caption(&names[0])
                .vertical_alignment(VerticalAlignment::Center)
                .into()
        } else {
            ComboBox::new()
                .automation_name("Timeline CPU")
                .horizontal_alignment(HorizontalAlignment::Stretch)
                .items_source(names)
                .selected_index(Some(focus))
                .on_selection_changed(input.sender.callback(move |index: Option<usize>| {
                    index
                        .filter(|&i| i != focus)
                        .and_then(|i| ids.get(i))
                        .map_or(Message::ControlIdle, |&id| change(&visit, Some(id)))
                }))
                .into()
        };
        let label = format!("CPU core history · {}", page.reading(focus, input.selected));
        let paged = input.cores.len() > COUNT;
        StackPanel::new().spacing(3.).children((
            Grid::new()
                .columns([
                    GridLength::Auto,
                    GridLength::STAR,
                    GridLength::Auto,
                    GridLength::Auto,
                ])
                .column_spacing(3.)
                .children((
                    control(input, "Hide CPU cores", "\u{e70e}", 0, None, true),
                    Border::new().grid_column(1).content(selector),
                    if paged {
                        control(
                            input,
                            "Previous CPU group",
                            "\u{e76b}",
                            2,
                            prev,
                            prev.is_some(),
                        )
                    } else {
                        View::empty()
                    },
                    if paged {
                        control(input, "Next CPU group", "\u{e76c}", 3, next, next.is_some())
                    } else {
                        View::empty()
                    },
                )),
            self.chart(input, CORE_BAND, &label),
            caption("Amber ≥75% · Orange ≥90% · Dot = no sample"),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sparse_pages_preserve_real_ids_and_reject_hits_outside_visible_rows() {
        let ids = [0, 1, 4, 7, 12, 16, 17, 22, 99, u32::MAX];
        let window = History::default().window();
        assert_eq!(page(&ids, 7), Some(&ids[..COUNT]));
        assert_eq!(page(&ids, 21), None);
        let current = Page::for_core(&window, &ids, u32::MAX).unwrap();
        assert_eq!(current.focus, 1);
        assert_eq!(current.core_at(f64::NAN), None);
        assert_eq!(current.core_at(f64::from(TOP) - 0.1), None);
        assert_eq!(current.core_at(f64::from(TOP)), Some(99));
        assert_eq!(current.core_at(f64::from(TOP + STRIDE)), Some(u32::MAX));
        assert_eq!(current.core_at(f64::from(TOP + 2. * STRIDE)), None);
        let mut sources = Sources::busiest(&window, &[], &[]);
        assert!(!sources.shows_core(&ids, 99));
        sources.choose(ChartSource::Core(Some(99)), &ids, 0, 0);
        sources.choose(ChartSource::Core(Some(23)), &ids, 0, 0);
        assert_eq!(sources.core, Some(99));
        assert!(!sources.shows_core(&ids, 22));
        assert!(sources.shows_core(&ids, u32::MAX));
        sources.choose(ChartSource::Core(None), &ids, 0, 0);
        assert!(!sources.shows_core(&ids, u32::MAX));
    }

    #[test]
    fn each_core_and_the_host_can_be_idle_missing_or_busy_independently() {
        let mut history = History::default();
        let now = Instant::now();
        let memory = MemoryUsage {
            ram: None,
            swap: None,
        };
        history.advance(now, 100);
        history.add(Some(22), [(0, 0), (7, 99)].into_iter(), memory);
        history.advance(now + POLL * 2, 110);
        history.add(None, [(0, 0)].into_iter(), memory);
        let window = history.window();
        let current = Page::for_core(&window, &[0, 7], 7).unwrap();
        assert_eq!(busiest(&window, SLOTS - 3), Some((7, 99)));
        assert_eq!(busiest(&window, SLOTS - 2), None);
        assert_eq!(busiest(&window, SLOTS - 1), Some((0, 0)));
        assert_eq!(current.reading(1, SLOTS - 3), "CPU 7 · 99% · Host 22%");
        assert_eq!(current.reading(1, SLOTS - 2), "CPU 7 · – · Host –");
        assert_eq!(current.reading(0, SLOTS - 1), "CPU 0 · 0% · Host –");
        assert_eq!(current.reading(1, SLOTS - 1), "CPU 7 · – · Host –");
    }
}
