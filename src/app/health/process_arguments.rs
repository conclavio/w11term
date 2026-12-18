//! Show the captured argv vector without reconstructing a command line.
//! Callbacks identify a snapshot and an index, never a copy of a possible secret.
use super::*;
use w11term::ssh::health::ProcessDetails;

mod path;

const PAGE: usize = 8;
const PLAIN: &str = "Copy value";
const SHELL: &str = "Copy for shell";

#[derive(Clone, Copy)]
pub enum Edit {
    Page(usize),
    Copy(usize, Format),
    Reveal(usize),
}

#[derive(Clone, Copy)]
pub enum Format {
    Plain,
    Shell,
}

pub(super) struct Listing {
    owner: std::sync::Weak<()>,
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

fn page_for(index: usize, count: usize) -> Option<usize> {
    (index < count).then_some(index / PAGE)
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
        let mut page = panel.argument_listing(owner).map_or(0, |view| view.page);
        let status = match edit {
            Edit::Page(next) if next < args.len().div_ceil(PAGE) => {
                page = next;
                None
            }
            Edit::Reveal(index) if page_for(index, args.len()) == Some(page) => {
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
                return self.show_files_from_health(
                    source,
                    FileAction::Reveal(
                        source.pane,
                        source.generation,
                        target.directory,
                        target.name,
                    ),
                    ctx,
                );
            }
            Edit::Copy(index, format) if page_for(index, args.len()) == Some(page) => {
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
    let count = args.len();
    let listing = app.health.argument_listing(owner);
    let page = listing.map_or(0, |view| view.page);
    let first = page * PAGE;
    let end = (first + PAGE).min(count);
    let title = if details.arguments.is_none() {
        "Command arguments · Unavailable".to_owned()
    } else if details.arguments_truncated {
        format!("Command arguments · {count} complete")
    } else {
        format!("Command arguments · {count}")
    };
    let mut body = vec![KeyedView::new("argv-header", caption(&title))];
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
    for (index, raw) in args.iter().enumerate().take(end).skip(first) {
        let reveal = path::destination(raw, details.files_directory()).map(|_| {
            app.health
                .process_inspection_source()
                .is_some_and(|source| app.can_reveal_health_path(source))
        });
        body.push(argument_row(owner, index, raw, reveal, ctx));
    }
    body
}

fn argument_row(
    owner: &Arc<()>,
    index: usize,
    raw: &[u8],
    reveal: Option<bool>,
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
        reveal,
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
        Grid::new()
            .columns([GridLength::Auto, GridLength::STAR, GridLength::Auto])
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

// Preserve the open flyout when the live dashboard updates. The visit changes
// on every new snapshot, including an explicit refresh of the same PID.
#[derive(Clone)]
struct MenuInput {
    owner: Arc<()>,
    index: usize,
    enabled: bool,
    empty: bool,
    reveal: Option<bool>,
    sender: LocalSender<Message>,
}

impl PartialEq for MenuInput {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.owner, &other.owner)
            && self.index == other.index
            && self.enabled == other.enabled
            && self.empty == other.empty
            && self.reveal == other.reveal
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
        let (label, glyph) = if let Some(enabled) = input.reveal {
            items.push(MenuItem::separator("before-files"));
            items.push(command_menu_item("files", path::LABEL, enabled));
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
                        path::LABEL => Edit::Reveal(index),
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
                page: 1,
                status: Some("Copied".into()),
            }),
            ..Default::default()
        };
        assert_eq!(page_for(PAGE, PAGE + 1), Some(1));
        assert_eq!(page_for(PAGE + 1, PAGE + 1), None);
        assert_eq!(page_for(0, 0), None);
        assert_eq!(panel.argument_listing(&owner).unwrap().page, 1);
        assert!(panel.argument_listing(&Arc::new(())).is_none());
    }
}
