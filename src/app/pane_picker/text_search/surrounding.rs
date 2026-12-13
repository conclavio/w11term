//! Read a small, on-demand preview from the original pane. A keyed component
//! owns the request so moving to a different hit retires the previous reply.
use super::*;
use crate::app::log_text;
use w11term::search::ContextLine;

const UNAVAILABLE: &str = "Surrounding lines unavailable. Press F5 to refresh.";

#[derive(Clone)]
struct Input {
    sender: mpsc::UnboundedSender<Command>,
    anchor: PaneSearchAnchor,
    matched_text: Option<String>,
}

impl PartialEq for Input {
    fn eq(&self, other: &Self) -> bool {
        // The parent keys this component by search epoch, pane and occurrence.
        self.sender.same_channel(&other.sender)
            && self.anchor.index() == other.anchor.index()
            && self.anchor.start() == other.anchor.start()
    }
}

type Lines = Result<Vec<ContextLine>, &'static str>;

struct Preview {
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
        ctx.spawn_background_with_rejection(
            move |_| {
                let lines = wait_for_query(
                    async move {
                        // Coalesce held arrows before asking a terminal worker for text.
                        tokio::time::sleep(Duration::from_millis(45)).await;
                        let (reply, response) = oneshot::channel();
                        sender
                            .send(Command::SearchPreviewContext { anchor, reply })
                            .ok()?;
                        tokio::time::timeout(PANE_TIMEOUT, response)
                            .await
                            .ok()?
                            .ok()
                    },
                    Some(cancelled),
                )
                .flatten()
                .unwrap_or(Err(UNAVAILABLE));
                (request, lines)
            },
            (request, Err(UNAVAILABLE)),
        );
        Self {
            request,
            _stop: stop,
            lines: None,
        }
    }

    fn input_changed(&mut self, input: &Input, ctx: &ComponentContext<Self>) {
        *self = Self::create(input, ctx);
    }

    fn update(&mut self, (request, lines): Self::Message, _: &ComponentContext<Self>) {
        if request == self.request {
            self.lines = Some(lines);
        }
    }

    fn view(&self, input: &Input, _: &mut ViewContext<Self>) -> View {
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
        ScrollViewer::new()
            .horizontal_scroll_bar_visibility(ScrollBarVisibility::Auto)
            .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto)
            .content(log_text::numbered_view(
                "Surrounding lines",
                "pane-search-context",
                rows,
                selected,
            ))
    }
}

impl Picker {
    pub(super) fn surrounding_lines(&self, app: &TerminalApp, row: &Row) -> KeyedView {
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
        let height = (Self::text_page_size(app) as f64 * 40.0 - 40.0).clamp(48.0, 190.0);
        KeyedView::new(
            key,
            Border::new()
                .max_height(height)
                .padding(8.0)
                .corner_radius(5.0)
                .background(Color::rgb(25, 27, 32))
                .content(View::component::<Preview>(Input {
                    sender,
                    anchor: row.anchor.clone(),
                    matched_text: row.matched_text().map(str::to_owned),
                })),
        )
    }
}

impl TerminalApp {
    pub(in crate::app) fn toggle_text_context(&mut self, ctx: &ComponentContext<Self>) {
        if self.close_text_context(ctx) {
            return;
        }
        let Some(picker) = self.picker.as_mut().filter(|p| p.mode == Mode::Text) else {
            return;
        };
        if picker.text.task.is_none() && picker.text_selection().is_some() {
            picker.text.show_context = true;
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
            && picker.text.show_context
            && !picker.text.revealing
        {
            picker.text.show_context = false;
            self.focus_picker_input(0, ctx);
            return true;
        }
        false
    }
}
