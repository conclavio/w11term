//! A single demand-drawn CPU/RAM plot for a frozen history. Pointer inspection
//! stays inside the chart. Only a click changes the interval in the report.
use super::*;
use std::{cell::RefCell, rc::Rc};
use windows_canvas::{
    Canvas, ColorF, DrawingSession, Invalidator, ParagraphAlignment, Rect, TextFormat, WordWrapping,
};

const LABEL: &str = "CPU and RAM interval history";
const LEFT: f32 = 36.0;
const HEADER: f32 = 20.0;
const ROW: f32 = 24.0;
const HEIGHT: f32 = HEADER + 2.0 * ROW + 4.0;

struct Point {
    time: String,
    cpu: Option<u8>,
    ram: Option<u8>,
}

impl Point {
    fn readout(&self) -> String {
        let percent = |value: Option<u8>| value.map_or_else(|| "–".into(), |v| format!("{v}%"));
        format!(
            "{}    CPU {}    RAM {}",
            self.time,
            percent(self.cpu),
            percent(self.ram)
        )
    }
}

struct Scene {
    points: Vec<Point>,
    width: f32,
    selected: usize,
    baseline: Option<usize>,
    hover: Option<usize>,
}

pub(super) fn view(
    window: &Window,
    inspection: Inspection,
    visit: &Arc<()>,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    View::component::<Timeline>(Input {
        window: window.clone(),
        visit: visit.clone(),
        selected: inspection.selected,
        baseline: inspection.baseline,
        sender: ctx.sender(),
    })
}

#[derive(Clone)]
struct Input {
    window: Window,
    visit: Arc<()>,
    selected: usize,
    baseline: Option<usize>,
    sender: LocalSender<Message>,
}

impl PartialEq for Input {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.visit, &other.visit)
            && self.selected == other.selected
            && self.baseline == other.baseline
    }
}

struct Timeline {
    visit: Arc<()>,
    scene: Rc<RefCell<Scene>>,
    invalidator: Invalidator,
    canvas: View,
}

impl Component for Timeline {
    type Input = Input;
    type Message = ();
    fn create(input: &Input, _: &ComponentContext<Self>) -> Self {
        let points = input
            .window
            .intervals()
            .map(|(age, slot)| {
                let time = slot.and_then(|s| s.last_sampled_at).map_or_else(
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
                );
                Point {
                    time,
                    cpu: slot.and_then(|s| s.total),
                    ram: slot.and_then(|s| s.memory.ram),
                }
            })
            .collect();
        let scene = Rc::new(RefCell::new(Scene {
            points,
            width: 0.0,
            selected: input.selected,
            baseline: input.baseline,
            hover: None,
        }));
        let painting = scene.clone();
        let invalidator = Invalidator::default();
        let format = RefCell::new(None);
        let canvas = Canvas::invalidated(&invalidator, move |ctx| {
            let mut scene = painting.borrow_mut();
            scene.width = ctx.width;
            let mut format = format.borrow_mut();
            let format = match &*format {
                Some(format) => format,
                None => format.insert(
                    TextFormat::new("Segoe UI", 12.0)?
                        .with_paragraph_alignment(ParagraphAlignment::Center)
                        .with_word_wrapping(WordWrapping::NoWrap),
                ),
            };
            draw(ctx, &scene, format)
        })
        .on_error(|error| log::warn!("Drawing SSH Health history: {error:?}"))
        .into();
        Self {
            visit: input.visit.clone(),
            scene,
            invalidator,
            canvas,
        }
    }

    fn input_changed(&mut self, input: &Input, ctx: &ComponentContext<Self>) {
        if !Arc::ptr_eq(&self.visit, &input.visit) {
            *self = Self::create(input, ctx);
            return;
        }
        {
            let mut state = self.scene.borrow_mut();
            state.selected = input.selected;
            state.baseline = input.baseline;
            state.hover = None;
        }
        self.invalidator.invalidate();
    }

    fn view(&self, input: &Input, _: &mut ViewContext<Self>) -> View {
        let inspect = || {
            let scene = self.scene.clone();
            let redraw = self.invalidator.clone();
            move |x: Option<f64>| {
                let mut state = scene.borrow_mut();
                let index = x.and_then(|x| hit(state.width, x));
                if state.hover != index {
                    state.hover = index;
                    drop(state);
                    redraw.invalidate();
                }
            }
        };
        let hover = inspect();
        let exit = inspect();
        let scene = self.scene.clone();
        let visit = input.visit.clone();
        Border::new()
            .height(f64::from(HEIGHT))
            .background(Color::rgb(25, 28, 33))
            .automation_name(LABEL)
            .on_pointer_moved(move |p: PointerEventInfo| hover(Some(p.x)))
            .on_pointer_exited(move |_| exit(None))
            .on_pointer_pressed(input.sender.callback(move |p: PointerEventInfo| {
                if p.is_left_button_pressed
                    && p.y >= f64::from(HEADER)
                    && let Some(index) = hit(scene.borrow().width, p.x)
                {
                    return Message::Health(Action::SavedHistoryInterval(visit.clone(), index));
                }
                Message::ControlIdle
            }))
            .content(self.canvas.clone())
    }
}

fn hit(width: f32, x: f64) -> Option<usize> {
    let x = x as f32;
    if !(LEFT..width).contains(&x) {
        return None;
    }
    Some((((x - LEFT) / (width - LEFT) * SLOTS as f32) as usize).min(SLOTS - 1))
}

fn draw(
    ctx: &DrawingSession<'_>,
    scene: &Scene,
    format: &TextFormat,
) -> windows_canvas::Result<()> {
    let rgb =
        |r: u8, g: u8, b: u8| ColorF::new(r as f32 / 255., g as f32 / 255., b as f32 / 255., 1.);
    ctx.clear(rgb(25, 28, 33));
    if scene.width <= LEFT {
        return Ok(());
    }
    let brush = ctx.create_solid_brush(ColorF::WHITE)?;
    let highlight = scene.hover.unwrap_or(scene.selected);
    ctx.draw_text(
        &scene.points[highlight].readout(),
        format,
        &Rect::from_xywh(4., 0., scene.width - 4., HEADER),
        &brush,
    );
    let cpu = rgb(137, 195, 240);
    let ram = rgb(93, 212, 178);
    for (label, color, top) in [("CPU", cpu, HEADER), ("RAM", ram, HEADER + ROW)] {
        brush.set_color(color);
        ctx.draw_text(
            label,
            format,
            &Rect::from_xywh(4., top, LEFT - 4., ROW),
            &brush,
        );
    }
    let step = (scene.width - LEFT) / SLOTS as f32;
    for (i, point) in scene.points.iter().enumerate() {
        let left = LEFT + step * i as f32;
        let rect =
            |y: f32, height: f32| Rect::from_xywh(left, y, (step - 1.).max(step * 0.5), height);
        if i == highlight || i == scene.selected {
            brush.set_color(rgb(52, 63, 76));
            ctx.fill_rect(&rect(HEADER, ROW * 2.), &brush);
        }
        for (metric, color, top) in [(point.cpu, cpu, HEADER), (point.ram, ram, HEADER + ROW)] {
            if let Some(value) = metric {
                let height = (f32::from(value) * (ROW - 4.) / 100.)
                    .clamp(if value == 0 { 1. } else { 2. }, ROW - 4.);
                brush.set_color(color);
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
        if scene.baseline == Some(i) {
            brush.set_color(rgb(255, 207, 118));
            ctx.fill_rect(&rect(HEADER, 2.), &brush);
        }
        if i == scene.selected {
            brush.set_color(ColorF::WHITE);
            ctx.fill_rect(&rect(HEIGHT - 3., 2.), &brush);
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
        let scene = Scene {
            width: 276.,
            points: (0..SLOTS)
                .map(|index| Point {
                    time: "12:34:00".into(),
                    cpu: (index != 1).then_some(100),
                    ram: (index != 1).then_some(if index == 0 { 0 } else { 75 }),
                })
                .collect(),
            selected: SLOTS - 1,
            baseline: Some(0),
            hover: Some(1),
        };
        assert!(scene.points[0].readout().contains("RAM 0%"));
        assert!(scene.points[1].readout().contains("RAM –"));
        let device = windows_canvas::GpuDevice::new_or_warp().unwrap();
        let target = device.create_render_target(414, 108).unwrap();
        let format = TextFormat::new("Segoe UI", 12.).unwrap();
        target
            .draw(|ctx| {
                crate::native_drawing::NativeDrawing::new(ctx)?.set_dpi(144.);
                draw(ctx, &scene, &format)
            })
            .unwrap();
        let pixels = target.read_pixels().unwrap();
        let rgb = |x: usize, y: usize| {
            let i = (y * 414 + x) * 4;
            [pixels[i + 2], pixels[i + 1], pixels[i]]
        };
        assert_eq!(rgb(60, 31), [255, 207, 118]);
        assert_eq!(rgb(60, 42), [137, 195, 240]);
        assert_eq!(rgb(60, 87), [25, 28, 33]);
        assert_eq!(rgb(60, 98), [93, 212, 178]);
        assert_eq!(rgb(76, 49), [132, 149, 167]);
        assert_eq!(rgb(76, 85), [132, 149, 167]);
        assert_eq!(rgb(405, 42), [137, 195, 240]);
        assert_eq!(rgb(405, 87), [93, 212, 178]);
        assert_eq!(rgb(405, 105), [255, 255, 255]);
    }
}
