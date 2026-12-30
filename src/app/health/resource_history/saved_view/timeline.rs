//! Synchronized plots for a frozen history. Moving the pointer invalidates
//! only the charts. A click selects an interval and a drag compares a range.
use super::*;
use std::{cell::RefCell, rc::Rc};
use windows_canvas::{
    Canvas, ColorF, DrawingSession, Invalidator, ParagraphAlignment, Rect, TextFormat, WordWrapping,
};

mod cores;
mod gesture;
use gesture::Event;
pub use gesture::Pick;
mod stalls;
mod throughput;
pub use stalls::Stalls;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChartSource {
    Core(Option<u32>),
    Stalls(Option<Stalls>),
    Network(usize),
    Disk(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Sources {
    pub(super) core: Option<u32>,
    pub(super) stalls: Option<Stalls>,
    pub(super) link: Option<usize>,
    pub(super) disk: Option<usize>,
}

impl Sources {
    pub(super) fn shows_core(&self, cores: &[u32], id: u32) -> bool {
        self.core
            .and_then(|core| cores::page(cores, core))
            .is_some_and(|page| page.contains(&id))
    }

    pub(super) fn choose(
        &mut self,
        source: ChartSource,
        cores: &[u32],
        links: usize,
        disks: usize,
    ) {
        match source {
            ChartSource::Core(id) if id.is_none_or(|id| cores.binary_search(&id).is_ok()) => {
                self.core = id
            }
            ChartSource::Stalls(resource) => self.stalls = resource,
            ChartSource::Network(i) if i < links => self.link = Some(i),
            ChartSource::Disk(i) if i < disks => self.disk = Some(i),
            _ => (),
        }
    }
}

const STALL_BAND: usize = 3;
const ERROR_BAND: usize = STALL_BAND + 1;
const DROP_BAND: usize = ERROR_BAND + 1;
const CORE_BAND: usize = DROP_BAND + 1;
const BANDS: usize = CORE_BAND + 1;
const LABEL: &str = "CPU and RAM interval history";
const LEFT: f32 = 36.0;
const HEADER: f32 = 20.0;
const ROW: f32 = 24.0;
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Measure {
    Percent,
    Count,
    BytesPerSecond,
    Pressure,
}

struct Plot {
    labels: &'static [&'static str],
    colors: [[u8; 3]; 2],
    values: [[Option<u64>; 2]; SLOTS],
    peak: u64,
    measure: Measure,
}

impl Plot {
    fn utilization(window: &Window) -> Self {
        Self {
            labels: &["CPU", "RAM"],
            colors: [[137, 195, 240], [93, 212, 178]],
            values: window
                .series(|s| Some([s.total.map(u64::from), s.memory.ram.map(u64::from)]))
                .map(|point| point.unwrap_or_default()),
            peak: 100,
            measure: Measure::Percent,
        }
    }

    fn rates(
        labels: &'static [&'static str; 2],
        colors: [[u8; 3]; 2],
        rates: [Option<(u64, u64)>; SLOTS],
    ) -> Self {
        Self::pair(labels, colors, rates, Measure::BytesPerSecond)
    }

    fn pair(
        labels: &'static [&'static str; 2],
        colors: [[u8; 3]; 2],
        points: [Option<(u64, u64)>; SLOTS],
        measure: Measure,
    ) -> Self {
        let values = points.map(|point| point.map(|(a, b)| [Some(a), Some(b)]).unwrap_or_default());
        let peak = values
            .iter()
            .flatten()
            .flatten()
            .copied()
            .max()
            .unwrap_or(0);
        Self {
            labels,
            colors,
            values,
            peak,
            measure,
        }
    }

    fn readings(&self, index: usize, separator: &str) -> String {
        self.labels
            .iter()
            .zip(self.values[index])
            .map(|(label, value)| {
                let value = match value {
                    None => "–".into(),
                    Some(n) => match self.measure {
                        Measure::Percent => format!("{n}%"),
                        Measure::Count => n.to_string(),
                        Measure::BytesPerSecond => format!("{}/s", bytes(n)),
                        Measure::Pressure => pressure_percent(n),
                    },
                };
                format!("{label} {value}")
            })
            .collect::<Vec<_>>()
            .join(separator)
    }

    fn readout(&self, time: &str, index: usize, width: f32) -> String {
        let readings = self.readings(index, "    ");
        let text = format!("{time}    {readings}");
        // On narrow sidebars the common timestamp is already above the CPU plot.
        if self.measure != Measure::Percent && text.chars().count() as f32 * 6.5 > width {
            readings
        } else {
            text
        }
    }

    fn canvas_height(&self) -> f32 {
        HEADER + ROW * self.labels.len() as f32 + 4.0
    }

    fn height(&self, value: u64) -> f32 {
        if value == 0 {
            return 1.;
        }
        (value as f32 / self.peak.max(1) as f32 * (ROW - 4.)).clamp(2., ROW - 4.)
    }
}

struct Scene {
    sampled: [bool; SLOTS],
    drag: Option<gesture::Drag>,
    times: Vec<String>,
    plots: [Option<Plot>; CORE_BAND],
    widths: [f32; BANDS],
    cores: Option<cores::Page>,
    hover_row: Option<usize>,
    selected: usize,
    baseline: Option<usize>,
    full_range: bool,
    hover: Option<usize>,
}

pub(super) fn view(
    loaded: &Loaded,
    inspection: Inspection,
    visit: &Arc<()>,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    View::component::<Timeline>(Input {
        window: loaded.doc.window.clone(),
        cores: loaded.cores.clone(),
        links: loaded.links.clone(),
        disks: loaded.disks.clone(),
        sources: loaded.sources,
        visit: visit.clone(),
        selected: inspection.selected,
        baseline: inspection.baseline,
        full_range: inspection.full_range,
        sender: ctx.sender(),
    })
}

#[derive(Clone)]
struct Input {
    window: Window,
    cores: Arc<[u32]>,
    links: Arc<[network::InterfaceId]>,
    disks: Arc<[disk::Device]>,
    sources: Sources,
    visit: Arc<()>,
    selected: usize,
    baseline: Option<usize>,
    full_range: bool,
    sender: LocalSender<Message>,
}

impl PartialEq for Input {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.visit, &other.visit)
            && self.selected == other.selected
            && self.baseline == other.baseline
            && self.full_range == other.full_range
            && self.sources == other.sources
    }
}

struct Timeline {
    visit: Arc<()>,
    sources: Sources,
    link_names: Vec<String>,
    disk_names: Vec<String>,
    stalls: Vec<Stalls>,
    scene: Rc<RefCell<Scene>>,
    invalidators: Rc<[Invalidator; BANDS]>,
    canvases: [View; BANDS],
}

impl Component for Timeline {
    type Input = Input;
    type Message = ();
    fn create(input: &Input, _: &ComponentContext<Self>) -> Self {
        let times = input
            .window
            .intervals()
            .map(|(age, slot)| {
                slot.and_then(|s| s.last_sampled_at).map_or_else(
                    || {
                        if age == 0 {
                            "Latest · No sample".into()
                        } else {
                            format!("−{age} s · No sample")
                        }
                    },
                    |time| {
                        time.with_timezone(&chrono::Local)
                            .format("%H:%M:%S")
                            .to_string()
                    },
                )
            })
            .collect();
        let [errors, drops] = throughput::packet_plots(input);
        let scene = Rc::new(RefCell::new(Scene {
            sampled: input.window.series(|_| Some(())).map(|slot| slot.is_some()),
            drag: None,
            times,
            plots: [
                Some(Plot::utilization(&input.window)),
                throughput::network_plot(input),
                throughput::disk_plot(input),
                stalls::plot(input),
                errors,
                drops,
            ],
            widths: [0.; BANDS],
            cores: cores::Page::new(input),
            hover_row: None,
            selected: input.selected,
            baseline: input.baseline,
            full_range: input.full_range,
            hover: None,
        }));
        let invalidators: Rc<[Invalidator; BANDS]> = Rc::default();
        let stalls = stalls::available(&input.window);
        let canvases = std::array::from_fn(|band| {
            let empty = match band {
                CORE_BAND => input.cores.is_empty(),
                STALL_BAND => stalls.is_empty(),
                ERROR_BAND | DROP_BAND => input.links.is_empty(),
                _ => scene.borrow().plots[band].is_none(),
            };
            if empty {
                return View::empty();
            }
            let painting = scene.clone();
            let format = RefCell::new(None);
            Canvas::invalidated(&invalidators[band], move |ctx| {
                let mut scene = painting.borrow_mut();
                scene.widths[band] = ctx.width;
                let mut format = format.borrow_mut();
                let format = match &*format {
                    Some(format) => format,
                    None => format.insert(
                        TextFormat::new("Segoe UI", 12.0)?
                            .with_paragraph_alignment(ParagraphAlignment::Center)
                            .with_word_wrapping(WordWrapping::NoWrap),
                    ),
                };
                draw(ctx, &scene, band, format)
            })
            .on_error(|error| log::warn!("Drawing SSH Health history: {error:?}"))
            .into()
        });
        Self {
            visit: input.visit.clone(),
            sources: input.sources,
            link_names: input.links.iter().map(throughput::link_name).collect(),
            disk_names: input.disks.iter().map(throughput::disk_name).collect(),
            stalls,
            scene,
            invalidators,
            canvases,
        }
    }

    fn input_changed(&mut self, input: &Input, ctx: &ComponentContext<Self>) {
        if !Arc::ptr_eq(&self.visit, &input.visit) {
            *self = Self::create(input, ctx);
            return;
        }
        {
            let mut state = self.scene.borrow_mut();
            state.drag = None;
            state.selected = input.selected;
            state.baseline = input.baseline;
            state.full_range = input.full_range;
            state.hover = None;
            state.hover_row = None;
            if self.sources.core != input.sources.core {
                state.cores = cores::Page::new(input);
            }
            if self.sources.stalls != input.sources.stalls {
                state.plots[STALL_BAND] = stalls::plot(input);
            }
            if self.sources.link != input.sources.link {
                state.plots[1] = throughput::network_plot(input);
                let [errors, drops] = throughput::packet_plots(input);
                state.plots[ERROR_BAND] = errors;
                state.plots[DROP_BAND] = drops;
            }
            if self.sources.disk != input.sources.disk {
                state.plots[2] = throughput::disk_plot(input);
            }
            self.sources = input.sources;
        }
        for paint in self.invalidators.iter() {
            paint.invalidate();
        }
    }

    fn view(&self, input: &Input, _: &mut ViewContext<Self>) -> View {
        let rates = |band: usize,
                     kind: &str,
                     names: &[String],
                     index: usize,
                     picker: &str,
                     choose: fn(usize) -> ChartSource| {
            let state = self.scene.borrow();
            let Some(plot) = &state.plots[band] else {
                return View::empty();
            };
            let values = plot.readings(input.selected, " · ");
            let label = format!("{kind} interval history · {} · {values}", names[index]);
            StackPanel::new().spacing(3.).children((
                throughput::picker(input, names, picker, index, choose),
                self.chart(input, band, &label),
            ))
        };
        let packets = |band: usize, name: &str| {
            let state = self.scene.borrow();
            let Some(plot) = &state.plots[band] else {
                return View::empty();
            };
            let readings = plot.readings(input.selected, " · ");
            let label = format!("{name} interval history · {readings}");
            StackPanel::new().spacing(3.).children((
                caption(&format!("{name} · Peak increase per sample")),
                self.chart(input, band, &label),
            ))
        };
        StackPanel::new().spacing(5.).children((
            self.chart(input, 0, LABEL),
            self.core_view(input),
            self.stall_view(input),
            input.sources.link.map_or_else(View::empty, |i| {
                rates(
                    1,
                    "Network",
                    &self.link_names,
                    i,
                    "Timeline network interface",
                    ChartSource::Network,
                )
            }),
            packets(ERROR_BAND, "Packet errors"),
            packets(DROP_BAND, "Packet drops"),
            input.sources.disk.map_or_else(View::empty, |i| {
                rates(
                    2,
                    "Disk",
                    &self.disk_names,
                    i,
                    "Timeline disk device",
                    ChartSource::Disk,
                )
            }),
        ))
    }
}

impl Timeline {
    fn chart(&self, input: &Input, band: usize, label: &str) -> View {
        let route = || {
            let scene = self.scene.clone();
            let redraw = self.invalidators.clone();
            let visit = input.visit.clone();
            let sender = input.sender.clone();
            move |event| {
                let (changed, pick) = scene.borrow_mut().pointer(band, event);
                if changed {
                    for paint in redraw.iter() {
                        paint.invalidate();
                    }
                }
                if let Some(pick) = pick {
                    sender.send(Message::Health(Action::SavedHistoryInterval(
                        visit.clone(),
                        pick,
                    )));
                }
            }
        };
        let press = route();
        let hover = route();
        let exit = route();
        let release = route();
        let lost = route();
        let cancel = route();
        let scene = self.scene.clone();
        let height = if band == CORE_BAND {
            scene.borrow().cores.as_ref().unwrap().height()
        } else {
            scene.borrow().plots[band].as_ref().unwrap().canvas_height()
        };
        Border::new()
            .height(f64::from(height))
            .background(Color::rgb(25, 28, 33))
            .automation_name(label)
            .capture_pointer_on_press(true)
            .on_pointer_pressed(move |p: PointerEventInfo| press(Event::Press(p)))
            .on_pointer_moved(move |p: PointerEventInfo| hover(Event::Move(p)))
            .on_pointer_exited(move |_| exit(Event::Leave))
            .on_pointer_released(move |p: PointerEventInfo| release(Event::Release(p)))
            .on_pointer_capture_lost(move || lost(Event::Cancel))
            .on_pointer_canceled(move || cancel(Event::Cancel))
            .content(self.canvases[band].clone())
    }
}

fn hit(width: f32, x: f64) -> Option<usize> {
    let x = x as f32;
    if !(LEFT..width).contains(&x) {
        return None;
    }
    Some((((x - LEFT) / (width - LEFT) * SLOTS as f32) as usize).min(SLOTS - 1))
}

fn rgb(r: u8, g: u8, b: u8) -> ColorF {
    ColorF::new(r as f32 / 255., g as f32 / 255., b as f32 / 255., 1.)
}

fn draw(
    ctx: &DrawingSession<'_>,
    scene: &Scene,
    band: usize,
    format: &TextFormat,
) -> windows_canvas::Result<()> {
    ctx.clear(rgb(25, 28, 33));
    let width = scene.widths[band];
    if width <= LEFT {
        return Ok(());
    }
    let (selected, baseline, full_range) = scene.markers();
    if full_range && let Some(base) = baseline {
        let step = (width - LEFT) / SLOTS as f32;
        let start = base.min(selected);
        let count = base.abs_diff(selected) + 1;
        let rail = ctx.create_solid_brush(rgb(185, 145, 80))?;
        ctx.fill_rect(
            &Rect::from_xywh(
                LEFT + start as f32 * step,
                HEADER - 1.5,
                count as f32 * step,
                1.5,
            ),
            &rail,
        );
    }
    if band == CORE_BAND {
        if let Some(page) = &scene.cores {
            page.draw(ctx, scene, format)?;
        }
        return Ok(());
    }
    let Some(plot) = &scene.plots[band] else {
        return Ok(());
    };
    let brush = ctx.create_solid_brush(ColorF::WHITE)?;
    let highlight = scene.hover.unwrap_or(selected);
    ctx.draw_text(
        &plot.readout(&scene.times[highlight], highlight, width),
        format,
        &Rect::from_xywh(4., 0., width - 4., HEADER),
        &brush,
    );
    let colors = plot.colors.map(|[r, g, b]| rgb(r, g, b));
    for (i, label) in plot.labels.iter().enumerate() {
        let top = HEADER + ROW * i as f32;
        brush.set_color(colors[i]);
        ctx.draw_text(
            label,
            format,
            &Rect::from_xywh(4., top, LEFT - 4., ROW),
            &brush,
        );
    }
    let step = (width - LEFT) / SLOTS as f32;
    for (i, point) in plot.values.iter().enumerate() {
        let left = LEFT + step * i as f32;
        let rect =
            |y: f32, height: f32| Rect::from_xywh(left, y, (step - 1.).max(step * 0.5), height);
        if i == highlight || i == selected {
            brush.set_color(rgb(52, 63, 76));
            ctx.fill_rect(&rect(HEADER, ROW * plot.labels.len() as f32), &brush);
        }
        for (row, &metric) in point.iter().take(plot.labels.len()).enumerate() {
            let top = HEADER + ROW * row as f32;
            if let Some(value) = metric {
                let height = plot.height(value);
                brush.set_color(colors[row]);
                ctx.fill_rect(&rect(top + ROW - 2. - height, height), &brush);
            } else {
                let size = step.min(2.);
                brush.set_color(rgb(132, 149, 167));
                ctx.fill_rect(
                    &Rect::from_xywh(left + (step - size) / 2., top + ROW / 2., size, 2.),
                    &brush,
                );
            }
        }
        if baseline == Some(i) {
            brush.set_color(rgb(255, 207, 118));
            ctx.fill_rect(&rect(HEADER, 2.), &brush);
        }
        if i == selected {
            brush.set_color(ColorF::WHITE);
            ctx.fill_rect(&rect(plot.canvas_height() - 3., 2.), &brush);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chart_pointer_tracks_the_same_interval_across_sizes() {
        for width in [180.0, 276.0, 509.5, 900.0] {
            let step = (width - LEFT) / SLOTS as f32;
            for index in 0..SLOTS {
                let x = LEFT + (index as f32 + 0.5) * step;
                assert_eq!(hit(width, f64::from(x)), Some(index));
            }
            assert_eq!(hit(width, f64::from(LEFT)), Some(0));
            assert_eq!(hit(width, f64::from(width)), None);
            assert_eq!(hit(width, 12.), None);
        }
        assert_eq!(hit(0., 0.), None);
        assert_eq!(hit(300., f64::NAN), None);
    }

    #[test]
    fn paints_aligned_peaks_zero_gaps_and_both_interval_markers_at_150_percent() {
        use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
        struct Apartment;
        impl Drop for Apartment {
            fn drop(&mut self) {
                unsafe { CoUninitialize() };
            }
        }
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok() }.unwrap();
        let _apartment = Apartment;
        let rates =
            std::array::from_fn(|i| (i != 1).then_some((4096, if i == 0 { 0 } else { 3072 })));
        let mut scene = Scene {
            sampled: rates.map(|r| r.is_some()),
            drag: None,
            times: vec!["12:34:00".into(); SLOTS],
            widths: [276.; BANDS],
            cores: None,
            hover_row: None,
            plots: [
                Some(Plot {
                    labels: &["CPU", "RAM"],
                    colors: [[137, 195, 240], [93, 212, 178]],
                    values: std::array::from_fn(|i| {
                        [
                            (i != 1).then_some(100),
                            (i != 1).then_some(if i == 0 { 0 } else { 75 }),
                        ]
                    }),
                    peak: 100,
                    measure: Measure::Percent,
                }),
                Some(Plot::rates(
                    &["RX", "TX"],
                    [[119, 199, 254], [255, 190, 110]],
                    rates,
                )),
                Some(Plot::rates(
                    &["Read", "Write"],
                    [[172, 161, 245], [102, 213, 194]],
                    rates,
                )),
                Some(Plot {
                    labels: &["Some", "Full"],
                    colors: stalls::COLORS,
                    values: std::array::from_fn(|i| {
                        [
                            (i != 1).then_some(975),
                            (i != 1).then_some(if i == 0 { 0 } else { 790 }),
                        ]
                    }),
                    peak: 975,
                    measure: Measure::Pressure,
                }),
                Some(Plot::pair(
                    &["RX", "TX"],
                    throughput::LINK_COLORS,
                    rates,
                    Measure::Count,
                )),
                Some(Plot::pair(
                    &["RX", "TX"],
                    throughput::LINK_COLORS,
                    rates,
                    Measure::Count,
                )),
            ],
            selected: SLOTS - 1,
            baseline: Some(0),
            full_range: true,
            hover: Some(1),
        };
        assert!(
            scene.plots[0]
                .as_ref()
                .unwrap()
                .readout("12:34:00", 0, 276.)
                .contains("RAM 0%")
        );
        assert!(
            scene.plots[0]
                .as_ref()
                .unwrap()
                .readout("12:34:00", 1, 276.)
                .contains("RAM –")
        );
        let device = windows_canvas::GpuDevice::new_or_warp().unwrap();
        let target = device.create_render_target(414, 108).unwrap();
        let format = TextFormat::new("Segoe UI", 12.).unwrap();
        for (band, plot) in scene.plots.iter().enumerate() {
            let [first, second] = plot.as_ref().unwrap().colors;
            target
                .draw(|ctx| {
                    crate::native_drawing::NativeDrawing::new(ctx)?.set_dpi(144.);
                    draw(ctx, &scene, band, &format)
                })
                .unwrap();
            let pixels = target.read_pixels().unwrap();
            let rgb = |x: usize, y: usize| {
                let i = (y * 414 + x) * 4;
                [pixels[i + 2], pixels[i + 1], pixels[i]]
            };
            assert_eq!(rgb(204, 29), [185, 145, 80]);
            assert_eq!(rgb(60, 31), [255, 207, 118]);
            assert_eq!(rgb(60, 42), first);
            assert_eq!(rgb(60, 87), [25, 28, 33]);
            assert_eq!(rgb(60, 98), second);
            assert_eq!(rgb(76, 49), [132, 149, 167]);
            assert_eq!(rgb(76, 85), [132, 149, 167]);
            assert_eq!(rgb(405, 42), first);
            assert_eq!(rgb(405, 87), second);
            assert_eq!(rgb(405, 105), [255, 255, 255]);
        }

        let mut history = History::default();
        history.advance(Instant::now(), 100);
        history.add(
            Some(22),
            [(0, 0), (7, 99)].into_iter(),
            MemoryUsage {
                ram: None,
                swap: None,
            },
        );
        scene.cores = cores::Page::for_core(&history.window(), &[0, 7], 7);
        scene.hover_row = Some(0);
        let target = device.create_render_target(414, 93).unwrap();
        target
            .draw(|ctx| {
                crate::native_drawing::NativeDrawing::new(ctx)?.set_dpi(144.);
                draw(ctx, &scene, CORE_BAND, &format)
            })
            .unwrap();
        let pixels = target.read_pixels().unwrap();
        let rgb = |x: usize, y: usize| {
            let i = (y * 414 + x) * 4;
            [pixels[i + 2], pixels[i + 1], pixels[i]]
        };
        assert_eq!(rgb(60, 31), [255, 207, 118]);
        assert_eq!(rgb(76, 46), [132, 149, 167]);
        assert_eq!(rgb(405, 46), [47, 63, 81]);
        assert_eq!(rgb(405, 73), [255, 128, 90]);
        assert_eq!(rgb(405, 90), [255, 255, 255]);

        // Start on CPU 0, then pass over CPU 7. Preview the same span on a
        // different plot before committing anything to the report.
        let start = PointerEventInfo {
            x: 61.,
            y: 30.,
            capture_succeeded: true,
            is_left_button_pressed: true,
            ..Default::default()
        };
        let end = PointerEventInfo {
            x: 161.,
            y: 50.,
            ..start
        };
        assert_eq!(scene.pointer(CORE_BAND, Event::Press(start)), (true, None));
        assert_eq!(scene.pointer(CORE_BAND, Event::Move(end)), (true, None));
        assert_eq!(scene.hover_row, Some(0));
        let target = device.create_render_target(414, 108).unwrap();
        target
            .draw(|ctx| {
                crate::native_drawing::NativeDrawing::new(ctx)?.set_dpi(144.);
                draw(ctx, &scene, STALL_BAND, &format)
            })
            .unwrap();
        let pixels = target.read_pixels().unwrap();
        let rgb = |x: usize, y: usize| {
            let i = (y * 414 + x) * 4;
            [pixels[i + 2], pixels[i + 1], pixels[i]]
        };
        assert_eq!(rgb(90, 31), [255, 207, 118]);
        assert_eq!(rgb(204, 29), [185, 145, 80]);
        assert_eq!(rgb(300, 29), [25, 28, 33]);
        assert_eq!(rgb(240, 105), [255, 255, 255]);
        let end = PointerEventInfo {
            is_left_button_pressed: false,
            ..end
        };
        let pick = scene.pointer(CORE_BAND, Event::Release(end)).1.unwrap();
        assert_eq!((pick.core, pick.index), (Some(0), 12));
    }
}
