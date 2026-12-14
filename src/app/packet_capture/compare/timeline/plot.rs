//! A shared cursor and a range preview for the two elapsed charts. Pointer
//! motion repaints the canvases without rebuilding the diagnostics drawer.
use super::*;
use std::{cell::RefCell, rc::Rc};
use windows_canvas::{
    Canvas, ColorF, DrawingSession, Invalidator, ParagraphAlignment, Rect, TextFormat, WordWrapping,
};

mod gesture;
use gesture::{Event, Gesture};

const HEADER: f32 = 21.;
const HEIGHT: f32 = 69.;

pub(super) fn view(
    comparison: &Comparison,
    selected: RangeInclusive<usize>,
    idle: bool,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    View::component::<Charts>(Input {
        revision: comparison.revision.clone(),
        model: comparison.model.clone(),
        selected,
        idle,
        sender: ctx.sender(),
    })
}

#[derive(Clone)]
struct Input {
    revision: Arc<()>,
    model: Arc<PacketCaptureComparison>,
    selected: RangeInclusive<usize>,
    idle: bool,
    sender: LocalSender<Message>,
}

impl PartialEq for Input {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.revision, &other.revision)
            && self.selected == other.selected
            && self.idle == other.idle
    }
}

struct Scene {
    model: Arc<PacketCaptureComparison>,
    selected: RangeInclusive<usize>,
    widths: [f32; 2],
    gesture: Gesture,
    peak: u32,
}

struct Charts {
    revision: Arc<()>,
    scene: Rc<RefCell<Scene>>,
    redraw: Rc<[Invalidator; 2]>,
    canvases: [View; 2],
}

impl Component for Charts {
    type Input = Input;
    type Message = ();

    fn create(input: &Input, _: &ComponentContext<Self>) -> Self {
        let peak = input
            .model
            .timeline
            .iter()
            .flat_map(|timeline| &timeline.buckets)
            .flat_map(|row| [row.before, row.after])
            .flatten()
            .map(|counts| counts.packets)
            .max()
            .unwrap_or(1)
            .max(1);
        let scene = Rc::new(RefCell::new(Scene {
            model: input.model.clone(),
            selected: input.selected.clone(),
            widths: [0.; 2],
            gesture: Gesture::default(),
            peak,
        }));
        let redraw: Rc<[Invalidator; 2]> = Rc::default();
        let canvases = std::array::from_fn(|side| {
            let scene = scene.clone();
            let format = RefCell::new(None);
            Canvas::invalidated(&redraw[side], move |ctx| {
                let mut state = scene.borrow_mut();
                if state.widths[side] != ctx.width {
                    state.widths[side] = ctx.width;
                    state.gesture = Gesture::default();
                }
                let mut format = format.borrow_mut();
                let font = match &*format {
                    Some(font) => font,
                    None => format.insert(
                        TextFormat::new("Segoe UI", 12.)?
                            .with_paragraph_alignment(ParagraphAlignment::Center)
                            .with_word_wrapping(WordWrapping::NoWrap),
                    ),
                };
                state.draw(ctx, side, font)
            })
            .on_error(|error| log::warn!("Drawing packet comparison: {error:?}"))
            .into()
        });
        Self {
            revision: input.revision.clone(),
            scene,
            redraw,
            canvases,
        }
    }

    fn input_changed(&mut self, input: &Input, ctx: &ComponentContext<Self>) {
        if !Arc::ptr_eq(&self.revision, &input.revision) {
            *self = Self::create(input, ctx);
            return;
        }
        {
            let mut state = self.scene.borrow_mut();
            state.selected = input.selected.clone();
            state.gesture = Gesture::default();
        }
        for canvas in self.redraw.iter() {
            canvas.invalidate();
        }
    }

    fn view(&self, input: &Input, _: &mut ViewContext<Self>) -> View {
        let caption = |label: &str, stamped: u32, total: u32| {
            TextBlock::new()
                .text(format!(
                    "{label} · {stamped} of {total} packets timestamped"
                ))
                .text_wrapping(TextWrapping::Wrap)
        };
        let model = &input.model;
        StackPanel::new().spacing(5.).children((
            caption(
                "Before",
                model.before.timestamped_packets,
                model.before.packets,
            ),
            self.chart(input, 0),
            caption(
                "After",
                model.after.timestamped_packets,
                model.after.packets,
            ),
            self.chart(input, 1),
            TextBlock::new()
                .font_size(12.)
                .foreground(Color::rgb(177, 182, 191))
                .text_wrapping(TextWrapping::Wrap)
                .text("Click an interval or drag across either chart. Dots mark missing coverage."),
        ))
    }
}

impl Charts {
    fn chart(&self, input: &Input, side: usize) -> View {
        let route = || {
            let scene = self.scene.clone();
            let redraw = self.redraw.clone();
            let revision = input.revision.clone();
            let sender = input.sender.clone();
            let count = input.model.timeline.as_ref().map_or(0, |t| t.buckets.len());
            let idle = input.idle;
            move |event| {
                if !idle {
                    return;
                }
                let (changed, range) = {
                    let mut state = scene.borrow_mut();
                    let width = state.widths[side];
                    state.gesture.pointer(side, width, count, event)
                };
                if changed {
                    for canvas in redraw.iter() {
                        canvas.invalidate();
                    }
                }
                if let Some(range) = range {
                    sender.send(message(Action::Comparison(
                        revision.clone(),
                        Change::PickTimeline(range),
                    )));
                }
            }
        };
        let (press, motion, leave, release, cancel, lost) =
            (route(), route(), route(), route(), route(), route());
        Border::new()
            .height(f64::from(HEIGHT))
            .background(Color::rgb(25, 28, 33))
            .automation_name(format!("{} packet timeline chart", SIDE_LABELS[side]))
            .capture_pointer_on_press(input.idle)
            .on_pointer_pressed(move |p: PointerEventInfo| press(Event::Press(p)))
            .on_pointer_moved(move |p: PointerEventInfo| motion(Event::Move(p)))
            .on_pointer_exited(move |_| leave(Event::Leave))
            .on_pointer_released(move |p: PointerEventInfo| release(Event::Release(p)))
            .on_pointer_capture_lost(move || lost(Event::Cancel))
            .on_pointer_canceled(move || cancel(Event::Cancel))
            .content(self.canvases[side].clone())
    }
}

fn rgb(r: u8, g: u8, b: u8) -> ColorF {
    ColorF::new(
        f32::from(r) / 255.,
        f32::from(g) / 255.,
        f32::from(b) / 255.,
        1.,
    )
}

impl Scene {
    fn draw(
        &self,
        ctx: &DrawingSession<'_>,
        side: usize,
        font: &TextFormat,
    ) -> windows_canvas::Result<()> {
        ctx.clear(rgb(25, 28, 33));
        let Some(chart) = &self.model.timeline else {
            return Ok(());
        };
        let width = self.widths[side];
        if width <= 2. || chart.buckets.is_empty() {
            return Ok(());
        }
        let preview = self.gesture.preview();
        let selected = preview.as_ref().unwrap_or(&self.selected);
        let read = self
            .gesture
            .hover
            .filter(|_| preview.is_none())
            .map(|index| index..=index);
        let display = read.as_ref().unwrap_or(selected);
        let Some(time) = chart.offset_range(display.clone()) else {
            return Ok(());
        };
        let observed = chart.observe_range(side, display.clone());
        let count = match observed {
            None => "No coverage".to_string(),
            Some(record) => {
                let total = record.totals;
                let mut value = format!("{} pkt · {} B", total.packets, total.captured_bytes);
                if record.covered_buckets <= display.end() - display.start() {
                    value.push_str(" · partial");
                }
                value
            }
        };
        let time = interval_label(time);
        let label = format!("{time}  ·  {count}");
        let step = width / chart.buckets.len() as f32;
        let color = [rgb(109, 184, 246), rgb(111, 205, 169)][side];
        let brush = ctx.create_solid_brush(color)?;
        let header = if label.chars().count() as f32 * 6.6 > width {
            &count
        } else {
            &label
        };
        ctx.draw_text(
            header,
            font,
            &Rect::from_xywh(2., 0., width - 2., HEADER),
            &brush,
        );
        let bar = (step - 1.).max(step * 0.55);
        for (index, row) in chart.buckets.iter().enumerate() {
            let left = step * index as f32;
            let cursor = self.gesture.hover == Some(index);
            if selected.contains(&index) || cursor {
                brush.set_color(if cursor {
                    rgb(66, 79, 95)
                } else {
                    rgb(45, 57, 70)
                });
                ctx.fill_rect(
                    &Rect::from_xywh(left, HEADER, step, HEIGHT - HEADER),
                    &brush,
                );
            }
            match row.observation(side) {
                Some(value) if value.packets > 0 => {
                    let height =
                        (value.packets as f32 / self.peak as f32 * (HEIGHT - HEADER - 7.)).max(1.);
                    brush.set_color(color);
                    ctx.fill_rect(
                        &Rect::from_xywh(left, HEIGHT - 4. - height, bar, height),
                        &brush,
                    );
                }
                None => {
                    let dot = bar.min(2.5);
                    brush.set_color(rgb(143, 152, 166));
                    ctx.fill_rect(
                        &Rect::from_xywh(left + (bar - dot) / 2., (HEADER + HEIGHT) / 2., dot, 2.5),
                        &brush,
                    );
                }
                _ => (),
            }
            if cursor {
                brush.set_color(ColorF::WHITE);
                ctx.fill_rect(&Rect::from_xywh(left, HEADER, bar, 2.), &brush);
            }
        }
        let start = *selected.start() as f32 * step;
        let length = (selected.end() - selected.start() + 1) as f32 * step;
        brush.set_color(if preview.is_some() {
            rgb(250, 200, 116)
        } else {
            color
        });
        ctx.fill_rect(&Rect::from_xywh(start, HEIGHT - 2., length, 2.), &brush);
        Ok(())
    }
}
