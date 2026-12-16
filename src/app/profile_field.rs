//! Shared account and bundle fields for SSH dotfiles and tools.
use super::*;

pub(super) mod saved;

// Compare Windows spellings without opening a file or resolving a network
// share while the profile editor is rendering.
pub(super) fn same_manifest_path(left: &Path, right: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Globalization::{CSTR_EQUAL, CompareStringOrdinal};

    if left == right {
        return true;
    }
    let (Ok(left), Ok(right)) = (std::path::absolute(left), std::path::absolute(right)) else {
        return false;
    };
    let left: Vec<_> = left.as_os_str().encode_wide().collect();
    let right: Vec<_> = right.as_os_str().encode_wide().collect();
    unsafe { CompareStringOrdinal(&left, &right, true) == CSTR_EQUAL }
}

fn wide_toolbar(app: &TerminalApp) -> bool {
    let mut available = app.workspace_width();
    if app.command_reference.open {
        available -= app.reference_width();
    }
    available >= 440.0
}

// Put Reuse in the slot reserved for Revise while the field is empty.
pub(super) fn reuse_menu(
    app: &TerminalApp,
    id: TabId,
    kind: saved::Kind,
    enabled: bool,
    ctx: &ViewContext<TerminalApp>,
) -> Option<View> {
    let Page::NewProfile(draft) = &app.tabs.get(id)?.page else {
        return None;
    };
    let excluded = draft.origin.editing().map(|base| base.name.as_str());
    let choices = saved::eligible(&app.catalog, excluded, kind);
    if choices.is_empty() {
        return None;
    }
    Some(View::component::<ReuseMenu>(MenuInput {
        id,
        kind,
        enabled,
        wide: wide_toolbar(app),
        choices,
        sender: ctx.sender(),
    }))
}

// A button with a flyout and a plain click handler have different native
// structures. Remount only this slot when switching between them.
pub(super) fn revise_or_reuse(reuse: Option<View>, revise: impl FnOnce() -> View) -> View {
    let action = match reuse {
        Some(button) => KeyedView::new("reuse", button),
        None => KeyedView::new("revise", revise()),
    };
    Grid::new().keyed_children([action])
}

#[derive(Clone)]
struct MenuInput {
    id: TabId,
    kind: saved::Kind,
    enabled: bool,
    wide: bool,
    choices: Vec<saved::Saved>,
    sender: LocalSender<Message>,
}

impl PartialEq for MenuInput {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
            && self.kind == other.kind
            && self.enabled == other.enabled
            && self.wide == other.wide
            && self.choices == other.choices
    }
}

// Leave the flyout open across terminal repaints.
struct ReuseMenu;

impl Component for ReuseMenu {
    type Input = MenuInput;
    type Message = ();

    fn create(_: &Self::Input, _: &ComponentContext<Self>) -> Self {
        Self
    }

    fn view(&self, input: &MenuInput, _: &mut ViewContext<Self>) -> View {
        let (id, kind, enabled) = (input.id, input.kind, input.enabled);
        let choices = input.choices.clone();
        let name = match kind {
            saved::Kind::Dotfiles(_) => "Reuse saved dotfiles bundle",
            saved::Kind::Tools => "Reuse saved tool bundle",
        };
        let items: Vec<_> = choices
            .iter()
            .map(|item| MenuItem::item(item.source.as_str(), item.label.as_str()))
            .collect();
        let menu = Menu::new(
            items,
            input.sender.callback(move |label: String| {
                let mut matches = choices.iter().filter(|item| item.label == label);
                let Some(item) = matches.next() else {
                    return Message::ControlIdle;
                };
                if matches.next().is_some() {
                    return Message::ControlIdle;
                }
                let item = Arc::new(item.clone());
                match kind {
                    saved::Kind::Dotfiles(_) => {
                        Message::ProfileDotfiles(id, profile_dotfiles::Action::Reuse(item))
                    }
                    saved::Kind::Tools => {
                        Message::ProfileTools(id, profile_tools::Action::Reuse(item))
                    }
                }
            }),
        );
        if input.wide {
            Button::new()
                .automation_name(name)
                .is_enabled(enabled)
                .content(
                    TextBlock::new()
                        .text("Reuse…")
                        .tooltip_with(title_tools::below(name)),
                )
                .menu(menu)
        } else {
            title_tools::button(name)
                .width(34.0)
                .height(34.0)
                .is_enabled(enabled)
                .content(
                    FontIcon::new()
                        .glyph("\u{e8a5}")
                        .tooltip_with(title_tools::below(name)),
                )
                .menu(menu)
        }
    }
}

impl saved::Saved {
    pub(super) fn recheck(
        &self,
        store: &w11term::profiles::ProfileStore,
        draft: &ProfileDraft,
        kind: saved::Kind,
    ) -> Result<(), String> {
        let excluded = draft.origin.editing().map(|base| base.name.as_str());
        let current = store
            .inspect_catalog(&self.source)
            .is_ok_and(|(catalog, _)| self.is_current(&catalog, excluded, kind));
        current.then_some(()).ok_or_else(|| {
            "The saved bundle changed. Refresh the profiles and choose again.".to_owned()
        })
    }
}

/// Shared profile bundle toolbar. Space is measured in logical pixels
/// after accounting for a review open next to the editor.
pub(super) fn bundle_button(
    app: &TerminalApp,
    name: &'static str,
    caption: &'static str,
    glyph: &'static str,
    enabled: bool,
    click: Callback<()>,
) -> View {
    if !caption.is_empty() && wide_toolbar(app) {
        Button::new()
            .automation_name(name)
            .is_enabled(enabled)
            .on_click(click)
            .content(caption)
            .tooltip_with(title_tools::below(name))
    } else {
        title_tools::button(name)
            .width(34.0)
            .height(34.0)
            .is_enabled(enabled)
            .on_click(click)
            .content(FontIcon::new().glyph(glyph))
            .tooltip_with(title_tools::below(name))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Field {
    Bundle,
    Home,
    Fingerprint,
    Zdotdir,
    FishConfigDir,
}

pub(super) enum Problem {
    Address(anyhow::Error),
    Input(Field, String),
}

pub(super) struct Destination {
    pub(super) host: String,
    pub(super) user: String,
    pub(super) port: u16,
    pub(super) fingerprint: String,
    pub(super) home: String,
}

pub(super) fn destination(
    draft: &ProfileDraft,
    entered_key: &str,
    bundle: &str,
    empty_bundle: &str,
    home: &str,
) -> Result<Destination, Problem> {
    let (host, user, port) =
        parse_ssh_address(&draft.host, &draft.user, &draft.port).map_err(Problem::Address)?;
    if entered_key.trim().is_empty() && draft.fingerprint.trim().is_empty() {
        return Err(Problem::Input(
            Field::Fingerprint,
            "Use a connected SSH account or run Test connection to get the server key.".into(),
        ));
    }
    let fingerprint = profile_dotfiles::approved_fingerprint(entered_key, &draft.fingerprint)
        .map_err(|e| Problem::Input(Field::Fingerprint, e.to_string()))?;
    if bundle.trim().is_empty() {
        return Err(Problem::Input(Field::Bundle, empty_bundle.into()));
    }
    let home = home.trim();
    w11term::sftp::validate_dotfiles_home(home)
        .map_err(|e| Problem::Input(Field::Home, e.to_string()))?;
    Ok(Destination {
        host,
        user,
        port,
        fingerprint,
        home: home.to_owned(),
    })
}

pub(super) fn startup(
    shell: w11term::sftp::DotfileShell,
    zdotdir: &str,
    fish: &str,
) -> Result<(Option<String>, Option<String>), Problem> {
    profile_dotfiles::startup_fields(shell, zdotdir, fish).map_err(|e| {
        let field = if shell == w11term::sftp::DotfileShell::Fish {
            Field::FishConfigDir
        } else {
            Field::Zdotdir
        };
        Problem::Input(field, e.to_string())
    })
}

#[derive(Clone)]
pub(super) struct Issue {
    pub(super) field: Field,
    reason: String,
    pub(super) token: Arc<()>,
    row: ElementRef<Grid>,
    input: ElementRef<TextBox>,
}

impl Issue {
    pub(super) fn new(field: Field, reason: String) -> Self {
        Self {
            field,
            reason,
            token: Arc::new(()),
            row: ElementRef::new(),
            input: ElementRef::new(),
        }
    }

    pub(super) fn target(&self, token: &Arc<()>) -> Option<&ElementRef<TextBox>> {
        if !Arc::ptr_eq(&self.token, token) {
            return None;
        }
        // Scrolling just the input can leave the explanation below the viewport.
        let _ = self.row.request_bring_into_view();
        Some(&self.input)
    }
}

pub(super) fn row(
    issue: &Option<Issue>,
    which: Field,
    label: &str,
    value: &str,
    placeholder: &str,
    changed: Callback<String>,
) -> View {
    let mut row = Grid::new();
    let mut input = TextBox::new();
    let hint = if let Some(issue) = issue.as_ref().filter(|issue| issue.field == which) {
        row = row.element_ref(&issue.row);
        input = input.element_ref(&issue.input);
        TextBlock::new()
            .text(&issue.reason)
            .text_wrapping(TextWrapping::Wrap)
            .foreground(Color::rgb(255, 160, 150))
            .into()
    } else {
        View::empty()
    };
    row.children((StackPanel::new().spacing(4.0).children((
        TextBlock::new().text(label),
        input
            .text(value)
            .placeholder_text(placeholder)
            .automation_name(label)
            .on_text_changed(changed),
        hint,
    )),))
}
