//! Shared timeline for one recording or two aligned recordings. Pointer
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

#[derive(Clone)]
pub(super) enum Source {
    Local(Arc<LocalPacketCapture>),
    Compared(Arc<()>, Arc<PacketCaptureComparison>),
}

impl Source {
    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Local(a), Self::Local(b)) => Arc::ptr_eq(a, b),
            (Self::Compared(a, _), Self::Compared(b, _)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }

    fn pick(&self, range: RangeInclusive<usize>) -> Action {
        match self {
            Self::Local(capture) => {
                Action::LocalTimeline(capture.clone(), timeline::Change::Pick(range))
            }
            Self::Compared(revision, _) => {
                Action::Comparison(revision.clone(), compare::Change::PickTimeline(range))
            }
        }
    }

    fn label(&self, side: usize, range: &RangeInclusive<usize>) -> String {
        match self {
            Self::Local(capture) => {
                let width = capture
                    .summary
                    .timeline
                    .as_ref()
                    .map_or(0, |t| t.bucket_width_ns());
                let start = seconds_text(width * *range.start() as u128);
                if range.start() == range.end() {
                    format!("Packet timeline chart · selected +{start} s")
                } else {
                    format!(
                        "Packet timeline chart · selected +{start} to +{} s",
                        seconds_text(width * (*range.end() + 1) as u128)
                    )
                }
            }
            Self::Compared(..) => format!("{} packet timeline chart", ["Before", "After"][side]),
        }
    }

    fn bins(&self) -> Vec<[Option<u32>; 2]> {
        match self {
            Self::Local(capture) => capture
                .summary
                .timeline
                .iter()
                .flat_map(|t| t.buckets())
                .map(|counts| [Some(counts.packets), None])
                .collect(),
            Self::Compared(_, model) => model
                .timeline
                .iter()
                .flat_map(|t| &t.buckets)
                .map(|row| [row.before, row.after].map(|counts| counts.map(|v| v.packets)))
                .collect(),
        }
    }

    fn readout(&self, side: usize, range: RangeInclusive<usize>) -> Option<(String, String)> {
        let (time, totals) = match self {
            Self::Local(capture) => {
                let chart = capture.summary.timeline.as_ref()?;
                let origin = chart.start_unix_ns()?;
                let reading = chart.selection(Some(range))?;
                (
                    reading.bounds.start - origin..reading.bounds.end - origin,
                    Some((reading.totals, false)),
                )
            }
            Self::Compared(_, model) => {
                let chart = model.timeline.as_ref()?;
                let time = chart.offset_range(range.clone())?;
                let bins = range.end() - range.start() + 1;
                (
                    time,
                    chart
                        .observe_range(side, range)
                        .map(|row| (row.totals, row.covered_buckets < bins)),
                )
            }
        };
        let count = totals.map_or_else(
            || "No coverage".to_string(),
            |(total, partial)| {
                let suffix = if partial { " · partial" } else { "" };
                format!("{} pkt · {} B{suffix}", total.packets, total.captured_bytes)
            },
        );
        Some((compare::interval_label(time), count))
    }
}

pub(super) fn view(
    source: Source,
    selected: RangeInclusive<usize>,
    idle: bool,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    View::component::<Charts>(Input {
        source,
        selected,
        idle,
        sender: ctx.sender(),
    })
}

#[derive(Clone)]
struct Input {
    source: Source,
    selected: RangeInclusive<usize>,
    idle: bool,
    sender: LocalSender<Message>,
}

impl PartialEq for Input {
    fn eq(&self, other: &Self) -> bool {
        self.source.same(&other.source)
            && self.selected == other.selected
            && self.idle == other.idle
    }
}

struct Scene {
    source: Source,
    bins: Vec<[Option<u32>; 2]>,
    selected: RangeInclusive<usize>,
    widths: [f32; 2],
    gesture: Gesture,
    peak: u32,
}

struct Charts {
    scene: Rc<RefCell<Scene>>,
    redraw: Rc<[Invalidator; 2]>,
    canvases: [View; 2],
}

impl Component for Charts {
    type Input = Input;
    type Message = ();

    fn create(input: &Input, _: &ComponentContext<Self>) -> Self {
        let bins = input.source.bins();
        let peak = bins
            .iter()
            .flatten()
            .flatten()
            .copied()
            .max()
            .unwrap_or(1)
            .max(1);
        let scene = Rc::new(RefCell::new(Scene {
            source: input.source.clone(),
            bins,
            selected: input.selected.clone(),
            widths: [0.; 2],
            gesture: Gesture::default(),
            peak,
        }));
        let redraw: Rc<[Invalidator; 2]> = Rc::default();
        let canvases = std::array::from_fn(|side| {
            if side != 0 && matches!(input.source, Source::Local(_)) {
                return View::empty();
            }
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
            .on_error(|error| log::warn!("Drawing packet timeline: {error:?}"))
            .into()
        });
        Self {
            scene,
            redraw,
            canvases,
        }
    }

    fn input_changed(&mut self, input: &Input, ctx: &ComponentContext<Self>) {
        if !self.scene.borrow().source.same(&input.source) {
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
        let Source::Compared(_, model) = &input.source else {
            return self.chart(input, 0);
        };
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
            let source = input.source.clone();
            let sender = input.sender.clone();
            let count = scene.borrow().bins.len();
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
                    sender.send(message(source.pick(range)));
                }
            }
        };
        let (press, motion, leave, release, cancel, lost) =
            (route(), route(), route(), route(), route(), route());
        Border::new()
            .height(f64::from(HEIGHT))
            .background(Color::rgb(25, 28, 33))
            .automation_name(input.source.label(side, &input.selected))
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
        let width = self.widths[side];
        if width <= 2. || self.bins.is_empty() {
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
        let Some((time, count)) = self.source.readout(side, display.clone()) else {
            return Ok(());
        };
        let label = format!("{time}  ·  {count}");
        let step = width / self.bins.len() as f32;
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
        for (index, row) in self.bins.iter().enumerate() {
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
            match row[side] {
                Some(value) if value > 0 => {
                    let height = (value as f32 / self.peak as f32 * (HEIGHT - HEADER - 7.)).max(1.);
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
