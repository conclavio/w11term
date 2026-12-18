//! Show the captured argv vector without reconstructing a command line.
//! Callbacks identify a snapshot and an index, never a copy of a possible secret.
use super::*;
use w11term::ssh::health::ProcessDetails;

mod filter;
mod path;

const PAGE: usize = 8;
const PLAIN: &str = "Copy value";
const SHELL: &str = "Copy for shell";

pub enum Edit {
    Page(usize),
    Filter(String),
    Copy(usize, Format),
    Open(usize, path::Action),
}

#[derive(Clone, Copy)]
pub enum Format {
    Plain,
    Shell,
}

pub(super) struct Listing {
    owner: std::sync::Weak<()>,
    filter: filter::Filter,
    page: usize,
    status: Option<String>,
}

impl Panel {
    fn argument_listing(&self, owner: &Arc<()>) -> Option<&Listing> {
        self.arguments
            .as_ref()
            .filter(|listing| listing.owner.ptr_eq(&Arc::downgrade(owner)))
    }
}

fn printable(raw: &[u8]) -> Option<&str> {
    let text = std::str::from_utf8(raw).ok()?;
    (w11term::diagnostic_text::approval_text(text) == text).then_some(text)
}

fn copy_value(raw: &[u8], format: Format) -> Option<String> {
    let value = printable(raw)?;
    match format {
        Format::Plain => (!value.is_empty()).then(|| value.to_owned()),
        Format::Shell => w11term::ssh::posix_shell_argument(value).ok(),
    }
}

pub(super) fn has_filter(details: &ProcessDetails) -> bool {
    details
        .arguments
        .as_ref()
        .is_some_and(|args| args.len() > PAGE)
}

impl TerminalApp {
    pub(super) fn edit_process_arguments(
        &mut self,
        owner: &Arc<()>,
        edit: Edit,
        ctx: &ComponentContext<Self>,
    ) {
        if self.inspected_process(owner).is_none() || self.health.trace_draft.is_some() {
            return;
        }
        let panel = &self.health;
        let snapshot = match &panel.inventory {
            Some(browser) => browser.main_process_details(owner),
            None => panel.process_details(owner),
        };
        let Some(details) = snapshot else { return };
        let Some(args) = details.arguments.as_deref() else {
            return;
        };
        let listing = panel.argument_listing(owner);
        let mut filter = listing.map(|view| view.filter.clone()).unwrap_or_default();
        let mut page = listing.map_or(0, |view| view.page);
        let status = match edit {
            Edit::Filter(query) if has_filter(details) && query != filter.text => {
                filter = filter::Filter::new(query, args);
                page = 0;
                None
            }
            Edit::Page(next) if next < filter.count(args.len()).div_ceil(PAGE) => {
                page = next;
                None
            }
            Edit::Open(index, action) if filter.page_for(index, args.len()) == Some(page) => {
                let Some(source) = panel
                    .process_inspection_source()
                    .filter(|source| self.can_reveal_health_path(*source))
                else {
                    return;
                };
                let Some(target) = path::destination(&args[index], details.files_directory())
                else {
                    return;
                };
                if let Some(request) = target.request(source, action) {
                    self.show_process_files(
                        source,
                        owner,
                        process_tools::Row::Argument(index),
                        request,
                        ctx,
                    );
                }
                return;
            }
            Edit::Copy(index, format) if filter.page_for(index, args.len()) == Some(page) => {
                let Some(value) = copy_value(&args[index], format) else {
                    return;
                };
                Some(match w11term::clipboard::write(&value) {
                    Ok(()) => match format {
                        Format::Plain => format!("Copied argument {index}"),
                        Format::Shell => format!("Copied argument {index} for a POSIX shell"),
                    },
                    Err(error) => format!("Could not copy argument · {error}"),
                })
            }
            _ => return,
        };
        self.health.arguments = Some(Listing {
            owner: Arc::downgrade(owner),
            filter,
            page,
            status,
        });
    }
}

pub(super) fn rows(
    details: &ProcessDetails,
    owner: &Arc<()>,
    app: &TerminalApp,
    ctx: &ViewContext<TerminalApp>,
) -> Vec<KeyedView> {
    let args = details.arguments.as_deref().unwrap_or_default();
    let total = args.len();
    let listing = app.health.argument_listing(owner);
    let empty = filter::Filter::default();
    let filter = listing.map_or(&empty, |l| &l.filter);
    let count = filter.count(total);
    let page = listing.map_or(0, |view| view.page);
    let first = page * PAGE;
    let end = (first + PAGE).min(count);
    let title = if count < total {
        format!("Command arguments · {count} of {total}")
    } else if details.arguments.is_none() {
        "Command arguments · Unavailable".to_owned()
    } else if details.arguments_truncated {
        format!("Command arguments · {count} complete")
    } else {
        format!("Command arguments · {count}")
    };
    let mut body = vec![KeyedView::new("argv-header", caption(&title))];
    if has_filter(details) {
        let visit = owner.clone();
        body.push(KeyedView::new(
            "argv-filter",
            TextBox::new()
                .automation_name("Filter command arguments")
                .automation_id(crate::input::HEALTH_INVENTORY_FILTER_TAG)
                .placeholder_text("Fuzzy filter or #index")
                .text(&filter.text)
                .on_text_changed(ctx.callback(move |query| {
                    Message::Health(Action::ProcessArguments(visit.clone(), Edit::Filter(query)))
                })),
        ));
        if count == 0 {
            body.push(KeyedView::new(
                "argv-empty",
                caption("No matching arguments"),
            ));
        }
    }
    if count > PAGE {
        let change = |label, glyph, enabled, next| {
            let owner = owner.clone();
            process_tools::button(
                label,
                glyph,
                enabled,
                ctx.callback(move |_| {
                    Message::Health(Action::ProcessArguments(owner.clone(), Edit::Page(next)))
                }),
            )
        };
        body.push(KeyedView::new(
            "argv-navigation",
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(6.0)
                .children((
                    change(
                        "Previous arguments",
                        "\u{e76b}",
                        page > 0,
                        page.saturating_sub(1),
                    ),
                    caption(&format!("Page {} of {}", page + 1, count.div_ceil(PAGE)))
                        .vertical_alignment(VerticalAlignment::Center),
                    change("Next arguments", "\u{e76c}", end < count, page + 1),
                )),
        ));
    }
    if let Some(text) = listing.and_then(|state| state.status.as_deref()) {
        body.push(KeyedView::new("argv-status", caption(text)));
    }
    for offset in first..end {
        let index = filter.at(offset);
        let raw = &args[index];
        let files = path::destination(raw, details.files_directory()).map(|target| FileMenu {
            document: target.name.is_some(),
            enabled: app
                .health
                .process_inspection_source()
                .is_some_and(|source| app.can_reveal_health_path(source)),
        });
        let grid = app
            .health
            .process_grid(owner, process_tools::Row::Argument(index), ctx);
        body.push(argument_row(owner, index, raw, files, grid, ctx));
    }
    body
}

fn argument_row(
    owner: &Arc<()>,
    index: usize,
    raw: &[u8],
    files: Option<FileMenu>,
    grid: Grid,
    ctx: &ViewContext<TerminalApp>,
) -> KeyedView {
    let owner = owner.clone();
    let text = printable(raw);
    let (display, note) = match text {
        Some("") => (String::new(), "Empty argument"),
        Some(value) if value.trim() != value => {
            (format!("“{value}”"), "Leading or trailing spaces")
        }
        Some(value) => (value.to_owned(), ""),
        None => (
            raw.escape_ascii().to_string(),
            "Escaped bytes · Copy unavailable",
        ),
    };
    let copy = View::component::<ArgumentMenu>(MenuInput {
        owner,
        index,
        enabled: text.is_some(),
        empty: raw.is_empty(),
        files,
        sender: ctx.sender(),
    });
    let value = StackPanel::new()
        .spacing(1.0)
        .vertical_alignment(VerticalAlignment::Center)
        .children((
            if display.is_empty() {
                View::empty()
            } else {
                TextBlock::new()
                    .text(display)
                    .is_text_selection_enabled(true)
                    .text_wrapping(TextWrapping::Wrap)
                    .into()
            },
            if note.is_empty() {
                View::empty()
            } else {
                caption(note).into()
            },
        ));
    KeyedView::new(
        format!("argv-{index}"),
        grid.columns([GridLength::Auto, GridLength::STAR, GridLength::Auto])
            .column_spacing(8.0)
            .children((
                caption(&index.to_string())
                    .min_width(26.0)
                    .vertical_alignment(VerticalAlignment::Center),
                Border::new().grid_column(1).content(value),
                Border::new().grid_column(2).content(copy),
            )),
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct FileMenu {
    document: bool,
    enabled: bool,
}

// Preserve the open flyout when the live dashboard updates. The visit changes
// on every new snapshot, including an explicit refresh of the same PID.
#[derive(Clone)]
struct MenuInput {
    owner: Arc<()>,
    index: usize,
    enabled: bool,
    empty: bool,
    files: Option<FileMenu>,
    sender: LocalSender<Message>,
}

impl PartialEq for MenuInput {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.owner, &other.owner)
            && self.index == other.index
            && self.enabled == other.enabled
            && self.empty == other.empty
            && self.files == other.files
    }
}

struct ArgumentMenu;

impl Component for ArgumentMenu {
    type Input = MenuInput;
    type Message = ();

    fn create(_: &MenuInput, _: &ComponentContext<Self>) -> Self {
        Self
    }

    fn view(&self, input: &MenuInput, _: &mut ViewContext<Self>) -> View {
        let owner = input.owner.clone();
        let index = input.index;
        let mut items = vec![
            command_menu_item("value", PLAIN, !input.empty && input.enabled),
            command_menu_item("shell", SHELL, input.enabled),
        ];
        let (label, glyph) = if let Some(FileMenu { enabled, document }) = input.files {
            items.push(MenuItem::separator("before-files"));
            items.push(command_menu_item("files", path::LABEL, enabled));
            if document {
                items.push(command_menu_item("preview", path::PREVIEW, enabled));
                items.push(command_menu_item("log", path::LOG, enabled));
            }
            (format!("Argument {index} actions"), "\u{e712}")
        } else {
            (format!("Copy argument {index}"), "\u{e8c8}")
        };
        title_tools::button(&label)
            .width(30.)
            .height(30.)
            .is_enabled(input.enabled)
            .content(
                FontIcon::new()
                    .glyph(glyph)
                    .tooltip_with(title_tools::below(&label)),
            )
            .menu(Menu::new(
                items,
                input.sender.callback(move |choice: String| {
                    let edit = match choice.as_str() {
                        PLAIN => Edit::Copy(index, Format::Plain),
                        SHELL => Edit::Copy(index, Format::Shell),
                        path::LABEL => Edit::Open(index, path::Action::Reveal),
                        path::PREVIEW => Edit::Open(index, path::Action::Preview),
                        path::LOG => Edit::Open(index, path::Action::Log),
                        _ => return Message::ControlIdle,
                    };
                    Message::Health(Action::ProcessArguments(owner.clone(), edit))
                }),
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_preserves_exact_values_and_can_quote_one_argument() {
        for text in ["", "two words", "  ", "a'b $x [a] 雪", "trail\\", "--label"] {
            let raw = text.as_bytes();
            assert_eq!(
                copy_value(raw, Format::Plain).as_deref(),
                (!text.is_empty()).then_some(text)
            );
            let quoted = copy_value(raw, Format::Shell).unwrap();
            assert_eq!(shlex::split(&quoted), Some(vec![text.to_string()]));
        }
        for raw in [
            &b"\xff"[..],
            b"next\ncommand",
            b"a\tb",
            "test\u{202e}arg".as_bytes(),
        ] {
            assert!(copy_value(raw, Format::Plain).is_none());
            assert!(copy_value(raw, Format::Shell).is_none());
        }
    }

    #[test]
    fn only_the_current_snapshot_owns_the_page_and_copy_status() {
        let owner = Arc::new(());
        let panel = Panel {
            arguments: Some(Listing {
                owner: Arc::downgrade(&owner),
                filter: filter::Filter::default(),
                page: 1,
                status: Some("Copied".into()),
            }),
            ..Default::default()
        };
        let filter = filter::Filter::default();
        assert_eq!(filter.page_for(PAGE, PAGE + 1), Some(1));
        assert_eq!(filter.page_for(PAGE + 1, PAGE + 1), None);
        assert_eq!(filter.page_for(0, 0), None);
        assert_eq!(panel.argument_listing(&owner).unwrap().page, 1);
        assert!(panel.argument_listing(&Arc::new(())).is_none());
    }
}
