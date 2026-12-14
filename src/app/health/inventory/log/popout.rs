use super::*;

const PAGE: usize = PAGE_LINES;

#[derive(Clone)]
struct Index(Arc<disk::Snapshot>);
impl PartialEq for Index {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

#[derive(Clone, PartialEq)]
struct Input {
    title: String,
    index: Option<Index>,
    offset: usize,
    lines: Arc<[Arc<str>]>,
    first: usize,
    focus: usize,
    timestamps: TimestampFormat,
    shortened: bool,
}

impl Document {
    pub(super) fn open_snapshot(&self, title: String, ctx: &ComponentContext<TerminalApp>) {
        // Keep the immutable buffer alive without retaining a connection or follow stream.
        let (lines, offset) = match &self.snapshot.lines {
            Lines::InMemory(lines) => (lines.clone(), 0),
            Lines::Indexed(_) => {
                let Some(page) = &self.disk_page else { return };
                (
                    page.lines.iter().map(|s| Arc::from(s.as_str())).collect(),
                    page.first,
                )
            }
        };
        let _ = ctx.open_window(View::component::<Reader>(Input {
            title,
            lines,
            offset,
            index: self.snapshot.index().cloned().map(Index),
            first: self.snapshot.first,
            focus: self.highlighted_line().unwrap_or(self.first),
            timestamps: self.timestamps,
            shortened: self.snapshot.shortened,
        }));
    }
}

struct Reader {
    query: String,
    page: usize,
    wrap: bool,
    index: Option<Index>,
    disk: Option<disk::Page>,
    loading: bool,
    error: Option<String>,
}

enum Edit {
    Filter(String),
    Page(usize),
    Wrap,
    Loaded(Result<disk::Page, String>),
}

impl Component for Reader {
    type Input = Input;
    type Message = Edit;
    fn create(input: &Input, _: &ComponentContext<Self>) -> Self {
        Self {
            query: String::new(),
            page: input.focus / PAGE,
            wrap: true,
            index: input.index.clone(),
            disk: None,
            loading: false,
            error: None,
        }
    }
    fn update(&mut self, edit: Edit, ctx: &ComponentContext<Self>) {
        match edit {
            Edit::Filter(query) if self.query != query => {
                self.query = query;
                self.page = 0;
            }
            Edit::Filter(_) => (),
            Edit::Page(page) => {
                if let Some(Index(index)) = self.index.clone() {
                    if self.loading {
                        return;
                    }
                    self.loading = true;
                    self.error = None;
                    ctx.spawn_background_with_rejection(
                        move |_| {
                            Edit::Loaded(
                                index
                                    .page(page, &TransferCancel::default())
                                    .map_err(|e| e.to_string()),
                            )
                        },
                        Edit::Loaded(Err("Log worker unavailable".into())),
                    );
                } else {
                    self.page = page;
                }
            }
            Edit::Loaded(result) => {
                self.loading = false;
                match result {
                    Ok(page) => self.disk = Some(page),
                    Err(e) => self.error = Some(e),
                }
            }
            Edit::Wrap => self.wrap = !self.wrap,
        }
    }
    fn view(&self, input: &Input, ctx: &mut ViewContext<Self>) -> View {
        ctx.window_title(format!("w11term · {} · Snapshot", input.title));
        ctx.window_visuals(
            WindowVisuals::new()
                .client_size(1080.0, 700.0)
                .theme(WindowTheme::Dark),
        );
        let query = self.query.to_lowercase();
        let offset = self.disk.as_ref().map_or(input.offset, |page| page.first);
        let lines: Vec<&str> = if let Some(page) = &self.disk {
            page.lines.iter().map(String::as_str).collect()
        } else {
            input.lines.iter().map(AsRef::as_ref).collect()
        };
        let matched: Vec<_> = lines
            .into_iter()
            .enumerate()
            .filter(|(_, line)| query.is_empty() || line.to_lowercase().contains(&query))
            .collect();
        let pages = matched.len().div_ceil(PAGE);
        let page = self.page.min(pages.saturating_sub(1));
        let rows = matched
            .iter()
            .skip(page * PAGE)
            .take(PAGE)
            .map(|&(i, line)| {
                (
                    input.first + offset + i,
                    log_text::preview(input.timestamps.for_line(line), None),
                )
            });
        let text = log_text::numbered_view(
            &input.title,
            "ssh-inventory-log",
            rows,
            Some(input.first + input.focus),
        )
        .text_wrapping(if self.wrap {
            TextWrapping::Wrap
        } else {
            TextWrapping::NoWrap
        });
        let step = |label: &'static str, target, enabled| {
            Button::new()
                .is_enabled(enabled)
                .on_click(ctx.callback(move |_| Edit::Page(target)))
                .content(label)
        };
        let (previous, next) = if let Some(Index(index)) = &self.index {
            (
                step(
                    "Previous",
                    offset.saturating_sub(PAGE),
                    !self.loading && offset > 0,
                ),
                step(
                    "Next",
                    offset + PAGE,
                    !self.loading && offset + PAGE < index.len,
                ),
            )
        } else {
            (
                step("Previous", page.saturating_sub(1), page > 0),
                step("Next", page + 1, page + 1 < pages),
            )
        };
        let toolbar = Grid::new()
            .columns([GridLength::STAR, GridLength::Auto])
            .column_spacing(8.0)
            .children((
                TextBox::new()
                    .automation_name("Filter log snapshot")
                    .placeholder_text(if self.index.is_some() {
                        "Filter this page"
                    } else {
                        "Filter lines"
                    })
                    .text(&self.query)
                    .on_text_changed(ctx.callback(Edit::Filter)),
                StackPanel::new()
                    .grid_column(1)
                    .orientation(Orientation::Horizontal)
                    .spacing(8.0)
                    .children((
                        Button::new()
                            .on_click(ctx.callback(|_| Edit::Wrap))
                            .content(if self.wrap { "No wrap" } else { "Wrap" }),
                        previous,
                        next,
                    )),
            ));
        let summary = if let Some(e) = &self.error {
            e.clone()
        } else if self.loading {
            "Reading page…".into()
        } else if let Some(Index(index)) = &self.index {
            format!(
                "{} · Snapshot · Lines {}–{} of {} · {} shown",
                input.title,
                input.first + offset + 1,
                input.first + (offset + PAGE).min(index.len),
                input.first + index.len,
                matched.len()
            )
        } else {
            format!(
                "{} · Snapshot of retained lines · {} of {} lines · Page {} of {}{}",
                input.title,
                matched.len(),
                input.lines.len(),
                (page + 1).min(pages),
                pages,
                if input.shortened {
                    " · Some lines shortened or omitted"
                } else {
                    ""
                }
            )
        };
        Grid::new()
            .margin(Thickness::uniform(14.0))
            .row_spacing(10.0)
            .rows([GridLength::Auto, GridLength::STAR])
            .children((
                StackPanel::new()
                    .spacing(8.0)
                    .children((caption(&summary), toolbar)),
                ScrollViewer::new()
                    .grid_row(1)
                    .horizontal_scroll_bar_visibility(if self.wrap {
                        ScrollBarVisibility::Disabled
                    } else {
                        ScrollBarVisibility::Auto
                    })
                    .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto)
                    .content(text),
            ))
    }
}
