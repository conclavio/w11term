//! Read a small, on-demand preview from the original pane. A keyed component
//! owns the request so moving to a different hit retires the previous reply.
use super::*;
use crate::app::log_text;
use w11term::search::ContextLine;

const UNAVAILABLE: &str = "Surrounding lines unavailable. Press F5 to refresh.";
const SIZES: [(u8, &str); 4] = [
    (0, "Matching line only"),
    (1, "1 line on each side"),
    (2, "2 lines on each side"),
    (5, "5 lines on each side"),
];

fn next_radius(current: u8) -> u8 {
    let index = SIZES
        .iter()
        .position(|&(size, _)| size == current)
        .unwrap_or(0);
    SIZES[(index + 1) % SIZES.len()].0
}

#[derive(Clone)]
struct Input {
    app: LocalSender<Message>,
    epoch: u64,
    pane: u64,
    radius: u8,
    sender: mpsc::UnboundedSender<Command>,
    anchor: PaneSearchAnchor,
    matched_text: Option<String>,
    reference: Option<pane_text::ReferenceTarget>,
}

impl PartialEq for Input {
    fn eq(&self, other: &Self) -> bool {
        self.reference == other.reference && self.same_query(other)
    }
}

impl Input {
    fn same_query(&self, other: &Self) -> bool {
        // The parent keys this component by search epoch, pane and occurrence.
        self.sender.same_channel(&other.sender)
            && self.radius == other.radius
            && self.anchor.index() == other.anchor.index()
            && self.anchor.start() == other.anchor.start()
    }
}

type Lines = Result<Arc<[ContextLine]>, &'static str>;

fn snapshot_text(lines: &[ContextLine]) -> String {
    lines
        .iter()
        .map(|line| line.text.as_str())
        .collect::<Vec<_>>()
        .join("\r\n")
}

struct Preview {
    source: Input,
    request: u64,
    _stop: oneshot::Sender<()>,
    lines: Option<Lines>,
}

impl Component for Preview {
    type Input = Input;
    type Message = (u64, Lines);

    fn create(input: &Input, ctx: &ComponentContext<Self>) -> Self {
        let (stop, cancelled) = oneshot::channel();
        let request = NEXT_QUERY.fetch_add(1, Ordering::Relaxed);
        let anchor = input.anchor.clone();
        let sender = input.sender.clone();
        let radius = input.radius;
        ctx.spawn_background_with_rejection(
            move |_| {
                let lines = wait_for_query(
                    async move {
                        // Coalesce held arrows before asking a terminal worker for text.
                        tokio::time::sleep(Duration::from_millis(45)).await;
                        let (reply, response) = oneshot::channel();
                        sender
                            .send(Command::SearchPreviewContext {
                                anchor,
                                radius,
                                reply,
                            })
                            .ok()?;
                        tokio::time::timeout(PANE_TIMEOUT, response)
                            .await
                            .ok()?
                            .ok()
                    },
                    Some(cancelled),
                )
                .flatten()
                .unwrap_or(Err(UNAVAILABLE))
                .map(Arc::from);
                (request, lines)
            },
            (request, Err(UNAVAILABLE)),
        );
        Self {
            source: input.clone(),
            request,
            _stop: stop,
            lines: None,
        }
    }

    fn input_changed(&mut self, input: &Input, ctx: &ComponentContext<Self>) {
        // Pinning updates the menu without fetching new lines behind the user's back.
        if !self.source.same_query(input) {
            *self = Self::create(input, ctx);
        }
    }

    fn update(&mut self, (request, lines): Self::Message, _: &ComponentContext<Self>) {
        if request == self.request {
            self.lines = Some(lines);
        }
    }

    fn view(&self, input: &Input, _: &mut ViewContext<Self>) -> View {
        // Keep the size control usable even if a long neighboring line
        // makes the initial request exceed the preview byte limit.
        let epoch = input.epoch;
        let radius = input.radius;
        let menu = Menu::new(
            SIZES.map(|(size, label)| {
                if size == radius {
                    MenuItem::disabled(label, format!("✓ {label}"))
                } else {
                    MenuItem::item(label, label)
                }
            }),
            input.app.callback(move |choice: String| {
                SIZES
                    .iter()
                    .find(|(_, label)| *label == choice)
                    .map_or(Message::ControlIdle, |&(size, _)| {
                        Message::PaneText(Action::ContextSize(epoch, size))
                    })
            }),
        );
        let size = title_tools::button("Surrounding line count")
            .grid_column(1)
            .vertical_alignment(VerticalAlignment::Top)
            .min_width(46.0)
            .height(32.0)
            .content(TextBlock::new().text(format!("±{radius} ▾")).tooltip_with(
                title_tools::below("Lines on each side of the match · Shift+F4"),
            ))
            .menu(menu);
        Grid::new()
            .columns([GridLength::STAR, GridLength::Auto])
            .column_spacing(4.0)
            .children((self.body(input), size))
    }
}

impl Preview {
    fn body(&self, input: &Input) -> View {
        let lines = match &self.lines {
            None => return TextBlock::new().text("Loading surrounding lines…").into(),
            Some(Err(reason)) => {
                return TextBlock::new()
                    .text(*reason)
                    .text_wrapping(TextWrapping::Wrap)
                    .into();
            }
            Some(Ok(lines)) => lines,
        };
        let selected = lines
            .iter()
            .find(|line| !line.occurrences.is_empty())
            .map(|line| line.row as usize);
        let rows = lines.iter().map(|line| {
            let focus = if line.occurrences.is_empty() {
                None
            } else {
                input
                    .matched_text
                    .as_deref()
                    .and_then(|text| line.text.find(text))
            };
            (
                line.row as usize,
                log_text::preview(line.text.as_str().into(), focus),
            )
        });
        let content = ScrollViewer::new()
            .horizontal_scroll_bar_visibility(ScrollBarVisibility::Auto)
            .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto)
            .content(log_text::numbered_view(
                "Surrounding lines",
                "pane-search-context",
                rows,
                selected,
            ));
        // Capture exactly the masked snapshot behind the preview. The pane
        // may have produced more output by the time the button is pressed.
        let snapshot = Arc::clone(lines);
        let (epoch, pane, index) = (input.epoch, input.pane, input.anchor.index());
        let radius = input.radius;
        let action = move |comparison| {
            Message::PaneText(Action::Context(
                epoch,
                ContextAction {
                    pane,
                    index,
                    radius,
                    text: snapshot_text(&snapshot),
                    comparison,
                },
            ))
        };
        let copy_action = action.clone();
        let copy = title_tools::button("Copy surrounding lines")
            .grid_column(1)
            .vertical_alignment(VerticalAlignment::Top)
            .width(32.0)
            .height(32.0)
            .on_click(input.app.callback(move |_| copy_action(None)))
            .content(FontIcon::new().glyph("\u{e8c8}"))
            .tooltip_with(title_tools::below(
                "Copy full surrounding lines without line numbers",
            ));
        let reference = input.reference;
        let compare = title_tools::button("Compare surrounding lines")
            .grid_column(2)
            .vertical_alignment(VerticalAlignment::Top)
            .width(32.0)
            .height(32.0)
            .is_enabled(reference.is_some())
            .content(FontIcon::new().glyph("\u{e8ab}"))
            .tooltip_with(title_tools::below("Pin or compare these surrounding lines"))
            .menu(Menu::new(
                pane_text::excerpt_items(reference),
                input.app.callback(move |choice: String| {
                    let Some(target) = reference else {
                        return Message::ControlIdle;
                    };
                    let operation = match choice.as_str() {
                        pane_text::PIN_EXCERPT => pane_text::ExcerptAction::Pin,
                        pane_text::COMPARE_EXCERPT => pane_text::ExcerptAction::Compare,
                        _ => return Message::ControlIdle,
                    };
                    action(Some((target, operation)))
                }),
            ));
        Grid::new()
            .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
            .column_spacing(4.0)
            .children((content, copy, compare))
    }
}

impl Picker {
    pub(super) fn surrounding_lines(
        &self,
        app: &TerminalApp,
        row: &Row,
        ctx: &ViewContext<TerminalApp>,
    ) -> KeyedView {
        let key = format!(
            "context-{}-{}-{}",
            self.text.epoch,
            row.pane,
            row.anchor.index()
        );
        let local = row.window == app.registry.window_id();
        let sender = self
            .text
            .range
            .as_ref()
            .filter(|range| range.still_in_scope(row.pane))
            .filter(|range| !local || app.scoped_text_target(row.pane, range, true).is_some())
            .and_then(|_| app.registry.pane_input_in_window(row.window, row.pane));
        let Some(sender) = sender else {
            return KeyedView::new(key, TextBlock::new().text(UNAVAILABLE));
        };
        let height = (Self::text_page_size(app) as f64 * 40.0 - 40.0).clamp(48.0, 280.0);
        KeyedView::new(
            key,
            Border::new()
                .max_height(height)
                .padding(8.0)
                .corner_radius(5.0)
                .background(Color::rgb(25, 27, 32))
                .content(View::component::<Preview>(Input {
                    app: ctx.sender(),
                    epoch: self.text.epoch,
                    pane: row.pane,
                    radius: self.text.context_radius,
                    sender,
                    anchor: row.anchor.clone(),
                    matched_text: row.matched_text().map(str::to_owned),
                    reference: app.pane_text.excerpt_target(),
                })),
        )
    }
}

impl TerminalApp {
    pub(in crate::app) fn resize_text_context(
        &mut self,
        size: Option<u8>,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(picker) = self
            .picker
            .as_mut()
            .filter(|p| p.mode == Mode::Text && !p.text.revealing)
        else {
            return;
        };
        if picker.text.task.is_some()
            || picker.text_selection().is_none()
            || (size.is_some() && picker.text.context_from.is_none())
        {
            return;
        }
        picker.text.context_radius =
            size.unwrap_or_else(|| next_radius(picker.text.context_radius));
        picker.text.context_from.get_or_insert(ContextOrigin::List);
        picker.text.copy_notice = None;
        self.focus_picker_input(0, ctx);
    }

    pub(in crate::app) fn toggle_text_context(&mut self, ctx: &ComponentContext<Self>) {
        if self.close_text_context(ctx) {
            return;
        }
        let Some(picker) = self.picker.as_mut().filter(|p| p.mode == Mode::Text) else {
            return;
        };
        if picker.text.task.is_none() && picker.text_selection().is_some() {
            picker.text.context_from = Some(ContextOrigin::List);
            picker.text.copy_notice = None;
            self.focus_picker_input(0, ctx);
        }
    }

    pub(in crate::app::pane_picker) fn close_text_context(
        &mut self,
        ctx: &ComponentContext<Self>,
    ) -> bool {
        if let Some(picker) = self.picker.as_mut()
            && picker.mode == Mode::Text
            && !picker.text.revealing
            && let Some(origin) = picker.text.context_from.take()
        {
            if origin == ContextOrigin::Find && picker.text.scope == Scope::Pane {
                // Direct F4 skipped the list. Return to the unchanged Find bar.
                self.close_picker(ctx);
            } else {
                picker.text.copy_notice = None;
                self.focus_picker_input(0, ctx);
            }
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyboard_cycles_every_context_size_from_the_default() {
        let mut size = 2;
        for expected in [5, 0, 1, 2] {
            size = next_radius(size);
            assert_eq!(size, expected);
        }
    }

    #[test]
    fn copy_and_comparison_keep_blank_and_full_lines_without_preview_gutters() {
        let long = "λ".repeat(log_text::DISPLAY_COLUMNS + 20);
        let lines = [" first ", "", long.as_str(), ""]
            .into_iter()
            .enumerate()
            .map(|(i, text)| ContextLine {
                row: i as isize + 40,
                last_row: i as isize + 40,
                text: text.to_owned(),
                occurrences: vec![i + 1],
            })
            .collect::<Vec<_>>();
        assert_eq!(snapshot_text(&lines), format!(" first \r\n\r\n{long}\r\n"));
    }
}
