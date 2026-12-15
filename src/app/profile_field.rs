//! Shared account and bundle fields for SSH dotfiles and tools.
use super::*;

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
    let mut available = app.workspace_width();
    if app.command_reference.open {
        available -= app.reference_width();
    }
    if !caption.is_empty() && available >= 440.0 {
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
