use super::*;
use crate::app::log_text::TimestampFormat;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::borrow::Cow;
use std::cell::{Ref, RefCell};
use std::sync::Weak;
use w11term::sftp::{FileTail, FileTextMatch, PermissionReview};

const TAIL_POLL_MS: u32 = 1000;

mod bytes;
pub use bytes::{Action as ByteAction, BytePin, BytePinEdit};
mod change_source;
mod controls;
mod local_find;
mod source_pin;
use local_find::PreviewFind;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewKind {
    Text(Option<SourcePosition>),
    Bytes,
    Image,
    Tail,
    Log(LogStart),
    Properties,
    Checksum(u64),
}

impl PreviewKind {
    fn is_text(self) -> bool {
        matches!(self, Self::Text(_))
    }

    fn source_position(self) -> Option<SourcePosition> {
        match self {
            Self::Text(position) => position,
            _ => None,
        }
    }
}

#[derive(Clone)]
pub enum PermissionsAction {
    Edit,
    Input(String),
    Apply,
    Back,
}

#[derive(Default)]
enum Permissions {
    #[default]
    Unavailable,
    Ready(PermissionReview),
    Editing(PermissionReview, String),
    Applying,
}

fn parse_mode(input: &str) -> Option<u32> {
    let input = input.trim();
    if !(3..=4).contains(&input.len()) || !input.bytes().all(|c| (b'0'..=b'7').contains(&c)) {
        return None;
    }
    u32::from_str_radix(input, 8).ok()
}

pub(super) struct EntryPreview {
    serial: u64,
    target: FileTarget,
    kind: PreviewKind,
    content: Contents,
    text_match: Option<MatchPreview>,
    find: Option<PreviewFind>,
    source_pin: Option<source_pin::Feedback>,
    markdown: Option<markdown::Preview>,
    full_text: bool,
    checksum_available: bool,
    permissions: Permissions,
    link_target: Option<String>,
    opening_link: bool,
    comparison: Option<Comparison>,
    source_visit: Option<Box<change_source::Visit>>,
    tail: Option<TailView>,
    log: Option<log_document::Document>,
    status: Option<String>,
    saving_snapshot: bool,
    pub(super) cancel: TransferCancel,
    // Terminal output can re-render the window while the user selects text.
    view: PreviewCache,
}

#[derive(Default)]
struct PreviewCache {
    // A queued review must refer to the view that the user actually saw.
    revision: Arc<()>,
    question: Option<openrouter_assistance::QuoteTarget>,
    saved: RefCell<Option<CachedPreview>>,
}

struct CachedPreview {
    reference: Option<Weak<WindowReference>>,
    byte_pin: Option<u64>,
    view: View,
}

impl PreviewCache {
    fn get_or_init(
        &self,
        reference: Option<&Arc<WindowReference>>,
        byte_pin: Option<u64>,
        build: impl FnOnce() -> View,
    ) -> Ref<'_, View> {
        let matches = self.saved.borrow().as_ref().is_some_and(|saved| {
            saved.reference.as_ref().map(Weak::as_ptr) == reference.map(Arc::as_ptr)
                && saved.byte_pin == byte_pin
        });
        if !matches {
            self.saved.replace(Some(CachedPreview {
                reference: reference.map(Arc::downgrade),
                byte_pin,
                view: build(),
            }));
        }
        Ref::map(self.saved.borrow(), |saved| &saved.as_ref().unwrap().view)
    }

    fn take(&mut self) {
        self.revision = Arc::new(());
        self.question = None;
        self.saved.get_mut().take();
    }
}

enum Contents {
    Loading,
    Ready(String),
    Image(ImagePreview),
    Bytes(bytes::Viewer),
    Tail(FileTail),
    Error(String),
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum TailRead {
    Manual,
    Follow,
}

#[derive(Default)]
struct TailView {
    timer: Option<crate::ui_timer::RetryTimer>,
    read: Option<TailRead>,
    end: ElementRef<Grid>,
    scroll_pending: bool,
    timestamps: TimestampFormat,
}

impl TailView {
    fn following(&self) -> bool {
        self.timer.is_some()
    }

    fn reveal_end(&mut self) {
        if self.following() && self.scroll_pending && self.end.request_bring_into_view() {
            self.scroll_pending = false;
        }
    }
}

fn display_tail(tail: &FileTail, timestamps: TimestampFormat) -> Cow<'_, str> {
    if timestamps == TimestampFormat::Server {
        return Cow::Borrowed(&tail.text);
    }
    let mut display = String::with_capacity(tail.text.len());
    for (index, line) in tail.text.split_inclusive('\n').enumerate() {
        if index == 0 && tail.partial_first_line {
            display.push_str(line);
        } else {
            let contents = line
                .strip_suffix("\r\n")
                .or_else(|| line.strip_suffix('\n'))
                .unwrap_or(line);
            display.push_str(&timestamps.for_line(contents));
            display.push_str(&line[contents.len()..]);
        }
    }
    Cow::Owned(display)
}

struct ImagePreview {
    png: EncodedImage,
    width: u32,
    height: u32,
}

impl ImagePreview {
    fn from_reply(value: &Value) -> Result<Self, String> {
        let dimension = |key| {
            value[key]
                .as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .filter(|n| *n != 0)
                .ok_or_else(|| format!("Missing image {key} in the SFTP reply"))
        };
        let png = value["png"]
            .as_str()
            .ok_or_else(|| "Missing image in the SFTP reply".to_owned())
            .and_then(|data| STANDARD.decode(data).map_err(|error| error.to_string()))?;
        Ok(Self {
            png: EncodedImage::new(png),
            width: dimension("width")?,
            height: dimension("height")?,
        })
    }

    fn view(&self, name: &str) -> View {
        StackPanel::new().spacing(8.0).children((
            Image::new()
                .source_data(self.png.clone())
                .stretch(Stretch::Uniform)
                .max_width(440.0)
                .max_height(320.0)
                .automation_id("sftp-preview-image")
                .automation_name(format!("Image preview of {name}")),
            TextBlock::new().text(format!("{} × {} pixels", self.width, self.height)),
        ))
    }
}

#[derive(Clone)]
pub enum ReferenceAction {
    Set(u64),
    Clear(u64),
    ClearFromPreview(u64, u64),
    Open(FileTarget, u64),
    Compare(u64, u64),
    SetWindow(u64),
    CompareWindow(u64, Weak<WindowReference>),
    OpenWindow(FileTarget, Weak<WindowReference>),
    ClearWindow(Weak<WindowReference>),
}

pub(super) enum ComparisonReference {
    Pane(u64),
    Window {
        reference: Arc<WindowReference>,
        endpoint: String,
    },
}

pub(super) struct TextReference {
    id: u64,
    path: String,
    text: Arc<str>,
}

pub struct WindowReference {
    pub(super) id: u64,
    pub(super) path: String,
    pub(super) label: String,
    text: Arc<str>,
}

impl WindowReference {
    pub(in crate::app) fn comparison(&self) -> DocumentView {
        DocumentView::Compare(self.id)
    }
}

#[derive(Clone)]
pub enum ComparisonRead {
    Check(Arc<()>),
    Again(u64),
    SinceLastRead(u64),
}

enum Refresh {
    Keep,
    Advance(Arc<str>),
}

enum ComparisonFiles {
    Local { name: String, remote: String },
    Remote { reference: String, current: String },
    Recheck { path: String, original: Arc<str> },
}

impl ComparisonFiles {
    fn labels(&self) -> (String, String) {
        match self {
            Self::Local { name, remote } => (
                format!("Remote preview  {remote}"),
                format!("Local file  {name}"),
            ),
            Self::Remote { reference, current } => (
                format!("Reference  {reference}"),
                format!("Current preview  {current}"),
            ),
            Self::Recheck { path, .. } => (
                format!("Baseline preview  {path}"),
                format!("Current preview  {path}"),
            ),
        }
    }
}

pub(super) struct ComparisonDraft<'a> {
    label: &'static str,
    source: &'a str,
    destination: &'a str,
    pub(super) target: &'a FileTarget,
    pub(super) original: &'a str,
    pub(super) text: &'a str,
}

impl ComparisonDraft<'_> {
    pub(super) fn status(&self) -> String {
        let display = w11term::diagnostic_text::approval_text;
        format!(
            "Unsaved draft · Entire file\nFrom  {}\nTo  {}",
            display(self.source),
            display(self.destination)
        )
    }
}

struct Comparison {
    id: u64,
    files: ComparisonFiles,
    result: Option<Result<ComparisonOutput, String>>,
    cancel: TransferCancel,
    saving: bool,
    refresh: Option<Refresh>,
    review: comparison_view::State,
}

pub struct ComparedText {
    before: Arc<str>,
    after: String,
    difference: comparison_view::Differences,
}

impl ComparedText {
    fn new(before: Arc<str>, after: String) -> Arc<Self> {
        Arc::new(Self {
            difference: comparison_view::Differences::new(&before, &after),
            before,
            after,
        })
    }
}

#[derive(Clone)]
pub enum ComparisonOutput {
    Checksum(String),
    Text(Arc<ComparedText>),
}

#[derive(Clone)]
pub enum ExportAction {
    Save(u64, comparison_export::Format),
    Finished(u64, Result<Option<PathBuf>, String>),
}

impl Drop for Comparison {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

impl Comparison {
    fn new(id: u64, files: ComparisonFiles) -> Self {
        Self {
            id,
            files,
            result: None,
            cancel: TransferCancel::default(),
            saving: false,
            refresh: None,
            review: comparison_view::State::default(),
        }
    }

    fn compared_text(&self) -> Option<&ComparedText> {
        match self.result.as_ref()? {
            Ok(ComparisonOutput::Text(text)) => Some(text),
            _ => None,
        }
    }

    fn can_advance(&self) -> bool {
        matches!(self.files, ComparisonFiles::Recheck { .. })
            && self
                .compared_text()
                .is_some_and(|text| text.before.as_ref() != text.after)
    }

    fn pending_reference(&self) -> Option<&Arc<str>> {
        match self.refresh.as_ref()? {
            Refresh::Keep => self.captured_reference(),
            Refresh::Advance(last) => Some(last),
        }
    }

    fn captured_reference(&self) -> Option<&Arc<str>> {
        match (&self.files, &self.result) {
            (ComparisonFiles::Recheck { original, .. }, _) => Some(original),
            (ComparisonFiles::Remote { .. }, Some(Ok(ComparisonOutput::Text(text)))) => {
                Some(&text.before)
            }
            _ => None,
        }
    }

    fn summary(&self, remote: &str) -> String {
        let ComparisonFiles::Local { name, .. } = &self.files else {
            return String::new();
        };
        match &self.result {
            None => format!("Calculating local SHA-256 for {name}…"),
            Some(Ok(ComparisonOutput::Checksum(local))) if local == remote => {
                format!("Match · {name}")
            }
            Some(Ok(_)) => format!("Different · {name}"),
            Some(Err(error)) => format!("Could not compare {name}. {error}"),
        }
    }

    fn snapshots<'a>(&self, comparison: &'a ComparedText) -> comparison_view::Snapshots<'a> {
        comparison_view::Snapshots {
            before: &comparison.before,
            after: &comparison.after,
            difference: comparison.difference.selected(&self.review),
            labels: match &self.files {
                ComparisonFiles::Local { .. } => ("− Remote", "+ Local"),
                ComparisonFiles::Remote { .. } | ComparisonFiles::Recheck { .. } => {
                    ("− Reference", "+ Current")
                }
            },
            wrap: false,
        }
    }

    fn reviewable(&self) -> Option<comparison_view::Snapshots<'_>> {
        if self.saving || self.refresh.is_some() {
            return None;
        }
        Some(self.snapshots(self.compared_text()?))
    }

    fn text_view(
        &self,
        pane: u64,
        generation: u64,
        serial: u64,
        source: View,
        context: &ViewContext<TerminalApp>,
    ) -> View {
        let summary = |text: &str| {
            TextBlock::new()
                .automation_id("sftp-text-comparison-status")
                .text(text)
                .text_wrapping(TextWrapping::Wrap)
        };
        let (before, after) = self.files.labels();
        let identical = match &self.files {
            ComparisonFiles::Local { .. } => "The local file matches the remote preview.",
            ComparisonFiles::Remote { .. } => "The current preview matches the reference.",
            ComparisonFiles::Recheck { .. } => "No changes since the baseline preview.",
        };
        let content = match &self.result {
            None => summary("Comparing text…").into(),
            Some(Err(error)) => {
                summary(&format!("Could not compare the selected file. {error}")).into()
            }
            Some(Ok(ComparisonOutput::Text(comparison))) => {
                let id = self.id;
                let inspect = move |action| {
                    Message::Files(FileAction::ReviewComparison(
                        pane, generation, serial, id, action,
                    ))
                };
                let snapshots = self.snapshots(comparison);
                let changes = if snapshots.difference.is_empty() {
                    summary(crate::app::text_diff::match_message(
                        self.review.options,
                        identical,
                    ))
                    .into()
                } else {
                    snapshots.changes(&self.review, inspect, source, context)
                };
                let mode = comparison.difference.toggle(
                    &self.review,
                    !self.saving && self.refresh.is_none(),
                    inspect,
                    context,
                );
                StackPanel::new().spacing(6.0).children((mode, changes))
            }
            Some(Ok(ComparisonOutput::Checksum(_))) => View::empty(),
        };
        StackPanel::new().spacing(6.0).children((
            TextBlock::new()
                .text(before)
                .text_wrapping(TextWrapping::Wrap),
            TextBlock::new()
                .text(after)
                .text_wrapping(TextWrapping::Wrap),
            content,
        ))
    }
}

struct MatchPreview {
    lines: Vec<FileTextMatch>,
    selected: usize,
}

struct MatchContext {
    excerpt: String,
    before: Vec<String>,
    after: Vec<String>,
}

impl MatchContext {
    fn from_file(text: &str, hit: FileTextMatch) -> Option<Self> {
        const CONTEXT_LINES: usize = 2;
        let (before_text, from_line) = text.split_at_checked(hit.line_start)?;
        let before_text = before_text.strip_prefix('\u{feff}').unwrap_or(before_text);
        let mut before: Vec<_> = before_text
            .lines()
            .rev()
            .take(CONTEXT_LINES)
            .map(context_line)
            .collect();
        before.reverse();
        let after = from_line
            .lines()
            .skip(1)
            .take(CONTEXT_LINES)
            .map(context_line)
            .collect();
        Some(Self {
            excerpt: hit.excerpt(text)?,
            before,
            after,
        })
    }

    fn view(self, title: String, copy: View, pin: View, feedback: Option<View>) -> View {
        let Self {
            excerpt,
            before,
            after,
        } = self;
        let preceding = before.len();
        let heading = Grid::new()
            .columns([GridLength::STAR, GridLength::Auto])
            .children((
                TextBlock::new()
                    .text(title)
                    .text_wrapping(TextWrapping::Wrap)
                    .vertical_alignment(VerticalAlignment::Center),
                Border::new().grid_column(1).content(
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(4.0)
                        .children((copy, pin)),
                ),
            ));
        let mut fields = vec![KeyedView::new("line", heading)];
        if let Some(feedback) = feedback {
            fields.push(KeyedView::new("pin", Border::new().content(feedback)));
        }
        for (index, text) in before.into_iter().chain([excerpt]).chain(after).enumerate() {
            let mut block = TextBlock::new()
                .text(text)
                .text_wrapping(TextWrapping::Wrap)
                .min_height(18.0)
                .is_text_selection_enabled(true);
            if index == preceding {
                block = block
                    .automation_id("sftp-preview-match-line")
                    .font_weight(windows_reactor::FontWeight::SEMI_BOLD);
            }
            fields.push(KeyedView::new(format!("context-{index}"), block));
        }
        ScrollViewer::new()
            .max_height(420.0)
            .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto)
            .content(StackPanel::new().keyed_children(fields))
    }
}

fn context_line(text: &str) -> String {
    let mut chars = text.chars();
    let mut context: String = chars
        .by_ref()
        .take(160)
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    if chars.next().is_some() {
        context.push('…');
    }
    context
}

impl Drop for EntryPreview {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

impl EntryPreview {
    pub(super) fn target_is_current(&self, files: &FileDrawer) -> bool {
        files.checked_target_path(&self.target).is_ok()
    }

    fn selected_line(&self) -> Option<NonZeroUsize> {
        self.current_matches()
            .and_then(|hits| hits.lines.get(hits.selected))
            .and_then(|hit| NonZeroUsize::new(hit.line))
    }

    // A search result or manual line jump has its own coordinates. Even a
    // match on the original line need not refer to the same character.
    fn selected_position(&self) -> Option<SourcePosition> {
        let line = self.selected_line()?;
        Some(
            self.current_position()
                .filter(|p| p.line == line)
                .unwrap_or_else(|| line.into()),
        )
    }

    pub(super) fn log_capture_cancel(&self) -> TransferCancel {
        self.log
            .as_ref()
            .and_then(log_document::Document::follow_capture_cancel)
            .unwrap_or(&self.cancel)
            .clone()
    }

    fn editable(&self) -> bool {
        self.kind.is_text()
            && self.comparison.is_none()
            && matches!(self.content, Contents::Ready(_))
    }

    fn can_use_reference(&self) -> bool {
        self.editable() && self.source_visit.is_none()
    }

    fn comparing(&self) -> bool {
        self.comparison
            .as_ref()
            .is_some_and(|task| task.result.is_none() || task.refresh.is_some())
    }

    fn analysis_text(&self) -> Option<Cow<'_, str>> {
        if !self.kind.is_text() || self.saving_snapshot {
            return None;
        }
        let Contents::Ready(text) = &self.content else {
            return None;
        };
        if let Some(comparison) = &self.comparison {
            return comparison
                .reviewable()?
                .analysis_text(&comparison.review)
                .map(Cow::Owned);
        }
        if !self.searchable() {
            return None;
        }
        // An invalid jump or a failed search must never expand to the entire file.
        let visible = if let Some(hits) = self.current_matches()
            && !self.full_text
        {
            let hit = *hits.lines.get(hits.selected)?;
            let MatchContext {
                mut before,
                excerpt,
                after,
            } = MatchContext::from_file(text, hit)?;
            before.push(excerpt);
            before.extend(after);
            Cow::Owned(before.join("\n"))
        } else {
            Cow::Borrowed(text.strip_prefix('\u{feff}').unwrap_or(text))
        };
        (!visible.trim().is_empty()).then_some(visible)
    }

    fn dotfile_text(&self) -> Option<&str> {
        if !self.editable()
            || (!self.full_text
                && self
                    .current_matches()
                    .is_some_and(|hits| !hits.lines.is_empty()))
        {
            return None;
        }
        match &self.content {
            Contents::Ready(text) if !text.is_empty() => Some(text),
            _ => None,
        }
    }

    pub(super) fn dialog(
        &self,
        pane: u64,
        files: &FileDrawer,
        ssh: &SshOptions,
        named_profile: bool,
        references: PreviewReferences<'_>,
        context: &ViewContext<TerminalApp>,
    ) -> View {
        let generation = files.generation;
        if let Some(log) = &self.log {
            return log.dialog(pane, generation, self.serial, ssh, context);
        }
        let revision = files.listing_revision;
        let picking = files.picking.is_some();
        let window_reference = references.text.filter(|_| self.kind.is_text());
        let pin = references.bytes.filter(|_| self.kind == PreviewKind::Bytes);
        self.view
            .get_or_init(window_reference, pin.map(|p| p.id), || {
                let text_compare = self.comparison.as_ref().filter(|_| self.kind.is_text());
                let matches = self
                    .current_matches()
                    .filter(|hits| text_compare.is_none() && !hits.lines.is_empty());
                let markdown = self.markdown.as_ref().filter(|_| self.editable());
                let formatted = markdown.filter(|markdown| markdown.shown);
                let body = match &self.content {
                    Contents::Ready(_) if let Some(markdown) = formatted => {
                        let line = self.selected_line().filter(|_| !self.full_text);
                        markdown.view(line, |action| {
                            context.sender().send(Message::Files(FileAction::Markdown(
                                pane, generation, self.serial, action,
                            )));
                        })
                    }
                    Contents::Loading => TextBlock::new()
                        .text(match self.kind {
                            PreviewKind::Text(_) => "Loading preview…",
                            PreviewKind::Bytes => "Reading file bytes…",
                            PreviewKind::Image => "Loading image preview…",
                            PreviewKind::Tail => "Reading the end of the file…",
                            PreviewKind::Log(_) => {
                                unreachable!("log documents have their own dialog")
                            }
                            PreviewKind::Properties => "Loading properties…",
                            PreviewKind::Checksum(_) => "Calculating SHA-256 over SFTP…",
                        })
                        .into(),
                    Contents::Error(error) => {
                        let (id, message) = match self.kind {
                            PreviewKind::Text(_) => {
                                ("sftp-preview-error", "Could not preview this file.")
                            }
                            PreviewKind::Image => {
                                ("sftp-image-error", "Could not preview this image.")
                            }
                            PreviewKind::Bytes => ("sftp-bytes-error", "Could not read file bytes."),
                            PreviewKind::Log(_) => {
                                unreachable!("log documents have their own dialog")
                            }
                            PreviewKind::Tail => {
                                ("sftp-tail-error", "Could not read the file tail.")
                            }
                            PreviewKind::Properties => {
                                ("sftp-properties-error", "Could not read properties.")
                            }
                            PreviewKind::Checksum(_) => {
                                ("sftp-checksum-error", "Could not calculate SHA-256.")
                            }
                        };
                        TextBlock::new()
                            .automation_id(id)
                            .text(format!("{message} {error}"))
                            .text_wrapping(TextWrapping::Wrap)
                            .into()
                    }
                    Contents::Ready(_) if let Some(comparison) = text_compare => {
                        let source = self.comparison_source_button(pane, files, context);
                        comparison.text_view(pane, generation, self.serial, source, context)
                    }
                    Contents::Ready(text) => {
                        let match_view = matches.filter(|_| !self.full_text).and_then(|hits| {
                            let hit = hits.lines[hits.selected];
                            let position = self.selected_position()?;
                            let title = if let Some(column) = position.column {
                                format!("Source line {} · Column {column}", hit.line)
                            } else if let Some(line) = self.current_line() {
                                format!("Source line {line}")
                            } else if hits.lines.len() == 1 {
                                format!("Match on line {}", hit.line)
                            } else {
                                format!(
                                    "Match {} of {} · Line {}",
                                    hits.selected + 1,
                                    hits.lines.len(),
                                    hit.line,
                                )
                            };
                            let serial = self.serial;
                            let copy = Button::new()
                                .style(ButtonStyle::Subtle)
                                .padding(4.0)
                                .automation_name("Copy source location")
                                .is_enabled(!picking)
                                .on_click(context.callback(move |_| {
                                    Message::Files(FileAction::CopySourceLocation(
                                        pane, generation, serial, position,
                                    ))
                                }))
                                .content(StackPanel::new()
                                    .orientation(Orientation::Horizontal)
                                    .spacing(4.0)
                                    .children((
                                        FontIcon::new().glyph("\u{e8c8}"),
                                        TextBlock::new().text("Copy location"),
                                    )));
                            let (pin, feedback) = if named_profile {
                                self.source_pin_controls(pane, generation, position, picking, context)
                            } else {
                                (View::empty(), None)
                            };
                            Some(MatchContext::from_file(text, hit)?.view(title, copy, pin, feedback))
                        });
                        match_view.unwrap_or_else(|| self.full_text_view(text))
                    }
                    Contents::Image(image) => image.view(self.target.name()),
                    Contents::Bytes(viewer) => viewer.view(pane, generation, self.serial, pin, Arc::downgrade(&self.view.revision), context),
                    Contents::Tail(tail) => {
                        let timestamps = self
                            .tail
                            .as_ref()
                            .map_or_else(TimestampFormat::default, |view| view.timestamps);
                        let size = format!("File size  {} bytes", tail.file_size);
                        let summary = if tail.omitted_prefix {
                            format!("{size} · Earlier text omitted")
                        } else {
                            size
                        };
                        StackPanel::new().spacing(6.0).children((
                            TextBlock::new().text(summary),
                            self.full_text_view(&display_tail(tail, timestamps)),
                        ))
                    }
                };
                let serial = self.serial;
                let body_key = if text_compare.is_some() {
                    "text-comparison".to_owned()
                } else if formatted.is_some() {
                    "markdown".to_owned()
                } else if self.full_text {
                    "full-document".to_owned()
                } else if let Some(hits) = matches {
                    format!("match-{}", hits.selected)
                } else {
                    "document".to_owned()
                };
                let mut fields = Vec::new();
                if self.editable() {
                    fields.push(KeyedView::new(
                        "preview-actions",
                        self.document_actions(pane, files, named_profile, context),
                    ));
                }
                if self.searchable() {
                    fields.push(KeyedView::new("find", self.find_bar(pane, generation, context)));
                }
                if let Some(markdown) = markdown {
                    let toggle = |label: &str, formatted, selected| {
                        Button::new()
                            .automation_name(format!("Markdown {label}"))
                            .style(if selected {
                                ButtonStyle::Accent
                            } else {
                                ButtonStyle::Subtle
                            })
                            .on_click(context.callback(move |_| {
                                Message::Files(FileAction::Markdown(
                                    pane,
                                    generation,
                                    serial,
                                    markdown::Action::Show(formatted),
                                ))
                            }))
                            .content(label)
                    };
                    // The outline arrives asynchronously after the mode buttons.
                    let mut modes = vec![
                        KeyedView::new("source", toggle(
                            "Source", false, !markdown.shown && (matches.is_none() || self.full_text),
                        )),
                        KeyedView::new("preview", toggle("Preview", true, markdown.shown)),
                    ];
                    if let Some(picker) = markdown.outline_picker(pane, generation, serial, context) {
                        modes.push(KeyedView::new("outline", picker));
                    }
                    if let Some((ticket, line)) = markdown.selected_line() {
                        let ticket = ticket.clone();
                        modes.push(KeyedView::new(
                            "heading-line",
                            HyperlinkButton::new()
                                .automation_name(format!("Show heading in Source at line {line}"))
                                .on_click(context.callback(move |_| {
                                    Message::Files(FileAction::Markdown(
                                        pane, generation, serial, markdown::Action::SourceLine(ticket.clone(), line)
                                    ))
                                }))
                                .content(format!("Line {line}")),
                        ));
                    }
                    fields.push(KeyedView::new(
                        "markdown-mode",
                        StackPanel::new()
                            .orientation(Orientation::Horizontal)
                            .spacing(6.0)
                            .keyed_children(modes),
                    ));
                }
                let body_index = fields.len();
                fields.push(KeyedView::new(body_key, body));
                if (matches!(self.kind, PreviewKind::Checksum(_)) || text_compare.is_some())
                    && matches!(self.content, Contents::Ready(_))
                {
                    fields.push(KeyedView::new(
                        "compare-local",
                        Button::new()
                            .is_enabled(!picking && !self.comparing())
                            .on_click(context.callback(move |_| {
                                Message::Files(FileAction::Pick(
                                    pane,
                                    generation,
                                    revision,
                                    TransferPicker::ComparePreview(serial),
                                ))
                            }))
                            .content("Compare with local file…"),
                    ));
                }
                if text_compare.is_some() {
                    fields.push(KeyedView::new(
                        "comparison-actions",
                        self.document_actions(pane, files, named_profile, context),
                    ));
                }
                if let Some(tail) = &self.tail {
                    let following = tail.following();
                    let manual = tail.read == Some(TailRead::Manual);
                    let ready = !matches!(self.content, Contents::Loading);
                    fields.push(KeyedView::new(
                        "tail-timestamps",
                        CheckBox::new()
                            .is_enabled(matches!(self.content, Contents::Tail(_)))
                            .is_checked(tail.timestamps == TimestampFormat::Windows)
                            .on_is_checked_changed(context.callback(move |enabled| {
                                Message::Files(FileAction::SetTailLocalTimestamps(
                                    pane, generation, serial, enabled,
                                ))
                            }))
                            .content("Windows local timestamps"),
                    ));
                    fields.push(KeyedView::new(
                        "tail-actions",
                        StackPanel::new()
                            .orientation(Orientation::Horizontal)
                            .spacing(6.0)
                            .children((
                                Button::new()
                                    .is_enabled(ready && !manual && !following)
                                    .on_click(context.callback({
                                        let target = self.target.clone();
                                        move |_| {
                                            Message::Files(FileAction::Preview(
                                                pane,
                                                generation,
                                                target.clone(),
                                                PreviewKind::Log(LogStart::Page(None)),
                                            ))
                                        }
                                    }))
                                    .content("Open full log…"),
                                Button::new()
                                    .is_enabled(ready && !manual)
                                    .on_click(context.callback(move |_| {
                                        Message::Files(FileAction::SetTailFollow(
                                            pane, generation, serial, !following,
                                        ))
                                    }))
                                    .content(if following {
                                        "Pause follow"
                                    } else {
                                        "Follow tail"
                                    }),
                                Button::new()
                                    .is_enabled(ready && !manual && !following)
                                    .on_click(context.callback(move |_| {
                                        Message::Files(FileAction::RefreshTail(
                                            pane, generation, serial,
                                        ))
                                    }))
                                    .content(if manual {
                                        "Refreshing tail…"
                                    } else {
                                        "Refresh tail"
                                    }),
                            )),
                    ));
                }
                if matches.is_some() && formatted.is_none() {
                    let full = !self.full_text;
                    fields.push(KeyedView::new(
                        "toggle-match",
                        Button::new()
                            .on_click(context.callback(move |_| {
                                Message::Files(FileAction::ShowFullPreview(
                                    pane, generation, serial, full,
                                ))
                            }))
                            .content(if full {
                                "Show full file"
                            } else if self.current_line().is_some() {
                                "Back to source line"
                            } else {
                                "Back to match"
                            }),
                    ));
                } else if formatted.is_none() && text_compare.is_none() && self.current_matches().is_some()
                {
                    fields.insert(
                        body_index,
                        KeyedView::new(
                            "match-missing",
                            TextBlock::new()
                                .text(if let Some(notice) = self.find.as_ref().and_then(|find| find.notice.as_ref()) {
                                    notice.clone()
                                } else if let Some(line) = self.current_line() {
                                    format!(
                                        "Line {line} is outside this file. Showing the full file."
                                    )
                                } else {
                                    "The current file no longer matches the search.".to_owned()
                                })
                                .text_wrapping(TextWrapping::Wrap),
                        ),
                    );
                }
                if self.can_use_reference() {
                    fields.push(KeyedView::new(
                        "references",
                        self.reference_rows(pane, files, window_reference, context),
                    ));
                }
                if self.checksum_available
                    && !matches!(
                        self.permissions,
                        Permissions::Editing(..) | Permissions::Applying
                    )
                {
                    let target = self.target.clone();
                    fields.push(KeyedView::new(
                        "checksum",
                        Button::new()
                            .automation_name("Calculate SHA-256")
                            .on_click(context.callback(move |_| {
                                Message::Files(FileAction::Preview(
                                    pane,
                                    generation,
                                    target.clone(),
                                    PreviewKind::Checksum(serial),
                                ))
                            }))
                            .content("Calculate SHA-256"),
                    ));
                }
                if matches!(self.kind, PreviewKind::Checksum(_))
                    && matches!(self.content, Contents::Ready(_))
                {
                    fields.push(KeyedView::new(
                        "copy",
                        Button::new()
                            .on_click(context.callback(move |_| {
                                Message::Files(FileAction::CopyChecksum(pane, generation, serial))
                            }))
                            .content("Copy SHA-256"),
                    ));
                    fields.push(KeyedView::new(
                        "verified-download",
                        Button::new()
                            .is_enabled(!picking)
                            .on_click(context.callback(move |_| {
                                Message::Files(FileAction::VerifyChecksum(pane, generation, serial))
                            }))
                            .content("Use for verified download"),
                    ));
                    if let (Some(comparison), Contents::Ready(remote)) =
                        (&self.comparison, &self.content)
                    {
                        fields.push(KeyedView::new(
                            "comparison-summary",
                            TextBlock::new()
                                .automation_id("sftp-local-checksum-status")
                                .text(comparison.summary(remote))
                                .text_wrapping(TextWrapping::Wrap),
                        ));
                        if let Some(Ok(ComparisonOutput::Checksum(local))) = &comparison.result {
                            fields.push(KeyedView::new(
                                "local-digest",
                                TextBlock::new()
                                    .automation_id("sftp-local-checksum")
                                    .automation_name("Local SHA-256 digest")
                                    .text(format!("Local SHA-256  {local}"))
                                    .text_wrapping(TextWrapping::Wrap)
                                    .is_text_selection_enabled(true),
                            ));
                        }
                    }
                }
                if let Some(controls) = self.permissions_controls(pane, generation, context) {
                    fields.push(KeyedView::new("permissions", controls));
                }
                if self.link_target.is_some() {
                    fields.push(KeyedView::new(
                        "open-link-target",
                        Button::new()
                            .is_enabled(!self.opening_link)
                            .on_click(context.callback(move |_| {
                                Message::Files(FileAction::OpenLinkTarget(pane, generation, serial))
                            }))
                            .content(if self.opening_link {
                                "Opening link target…"
                            } else {
                                "Open link target"
                            }),
                    ));
                }
                if let Some(status) = &self.status {
                    // Keep reread failures visible above long documents.
                    let index = if self.kind.is_text() { 0 } else { fields.len() };
                    fields.insert(index, KeyedView::new(
                        "preview-status",
                        TextBlock::new()
                            .automation_id("sftp-preview-status")
                            .text(status)
                            .text_wrapping(TextWrapping::Wrap),
                    ));
                }
                ContentDialog::new()
                    .title(self.target.name())
                    .close_button_text(match self.kind {
                        PreviewKind::Text(_) | PreviewKind::Image | PreviewKind::Bytes => "Close preview",
                        PreviewKind::Tail => "Close tail",
                        PreviewKind::Log(_) => unreachable!("log documents have their own dialog"),
                        PreviewKind::Properties => "Close properties",
                        PreviewKind::Checksum(_) if matches!(self.content, Contents::Loading) => {
                            "Cancel calculation"
                        }
                        PreviewKind::Checksum(_) => "Close checksum",
                    })
                    .is_open(true)
                    .on_closed(context.callback(move |_| {
                        Message::Files(FileAction::ClosePreview(pane, generation, serial))
                    }))
                    .content(
                        StackPanel::new()
                            .min_width(280.0)
                            .spacing(8.0)
                            .keyed_children(fields),
                    )
            })
            .clone()
    }

    fn permissions_controls(
        &self,
        pane: u64,
        generation: u64,
        context: &ViewContext<TerminalApp>,
    ) -> Option<View> {
        let serial = self.serial;
        let action =
            move |action| Message::Files(FileAction::Permissions(pane, generation, serial, action));
        let button = |label, enabled, event: PermissionsAction| {
            Button::new()
                .automation_name(label)
                .is_enabled(enabled)
                .on_click(context.callback(move |_| action(event.clone())))
                .content(label)
        };
        match &self.permissions {
            Permissions::Unavailable => None,
            Permissions::Ready(_) => {
                Some(button("Edit permissions…", true, PermissionsAction::Edit))
            }
            Permissions::Editing(review, input) => {
                let input_field = TextBox::new()
                    .automation_name("Permission mode (octal)")
                    .placeholder_text("Permission mode (octal)")
                    .text(input)
                    .on_text_changed(
                        context.callback(move |mode| action(PermissionsAction::Input(mode))),
                    );
                let help = TextBlock::new()
                    .text("Enter three or four octal digits. The leading digit sets special bits in a four-digit mode.")
                    .text_wrapping(TextWrapping::Wrap);
                let actions = StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(6.0)
                    .children((
                        button(
                            "Apply permissions",
                            parse_mode(input).is_some_and(|mode| mode != review.mode()),
                            PermissionsAction::Apply,
                        ),
                        button("Cancel edit", true, PermissionsAction::Back),
                    ));
                Some(
                    StackPanel::new()
                        .spacing(6.0)
                        .children((input_field, help, actions)),
                )
            }
            Permissions::Applying => Some(TextBlock::new().text("Applying permissions…").into()),
        }
    }

    fn full_text_view(&self, text: &str) -> View {
        let (name, id) = match self.kind {
            PreviewKind::Text(_) | PreviewKind::Image => ("File contents", "sftp-preview-text"),
            PreviewKind::Tail => ("File tail", "sftp-file-tail"),
            PreviewKind::Bytes => unreachable!("byte pages have their own renderer"),
            PreviewKind::Log(_) => unreachable!("log documents have their own renderer"),
            PreviewKind::Properties => ("File properties", "sftp-properties-text"),
            PreviewKind::Checksum(_) => ("SHA-256 digest", "sftp-checksum-text"),
        };
        let mut fields = vec![KeyedView::new(
            "contents",
            TextBlock::new()
                .automation_name(name)
                .automation_id(id)
                .is_text_selection_enabled(true)
                .text(text),
        )];
        if self.kind.is_text() && text.is_empty() {
            fields.push(KeyedView::new("empty", TextBlock::new().text("Empty file")));
        } else if self.kind == PreviewKind::Tail && text.is_empty() {
            fields.push(KeyedView::new(
                "empty",
                TextBlock::new().text("No complete text at the end of the file"),
            ));
        }
        if let Some(tail) = self.tail.as_ref().filter(|tail| tail.following()) {
            fields.push(KeyedView::new(
                "tail-end",
                Grid::new()
                    .element_ref(&tail.end)
                    .horizontal_alignment(HorizontalAlignment::Left)
                    .height(1.0)
                    .width(1.0),
            ));
        }
        let scroll = ScrollViewer::new()
            .max_height(420.0)
            .horizontal_scroll_bar_visibility(ScrollBarVisibility::Auto)
            .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto);
        let scroll = if self.kind == PreviewKind::Tail {
            scroll.automation_name("File tail scroll area")
        } else {
            scroll
        };
        scroll.content(StackPanel::new().keyed_children(fields))
    }
}

impl FileDrawer {
    pub(super) fn take_text_review(
        &mut self,
        serial: u64,
        revision: &Arc<()>,
        available: bool,
        choice: ReviewChoice,
        question: Option<openrouter_assistance::QuoteTarget>,
    ) -> Option<(Option<openrouter_assistance::QuoteTarget>, String)> {
        if self.picking.is_some() || self.pending.is_some() {
            return None;
        }
        let (preview, _) = self.ready_preview(serial)?;
        if !Arc::ptr_eq(revision, &preview.view.revision) {
            return None;
        }
        let text = preview.analysis_text()?;
        let target = match choice.resolve(preview.view.question, question, available) {
            analysis::Decision::Review(target) => target,
            analysis::Decision::Stay { offer, notice } => {
                let preview = self.preview.as_mut()?;
                preview.view.take();
                preview.view.question = offer;
                preview.status = notice.map(str::to_owned);
                return None;
            }
        };
        let text = text.into_owned();
        let mut preview = self.take_preview()?;
        // The old dialog can still post Close or Find while Analysis opens.
        // Keep the captured contents, but retire every callback from that view.
        self.dialog_serial = self.dialog_serial.wrapping_add(1);
        preview.serial = self.dialog_serial;
        preview.view.take();
        if let Some(comparison) = &mut preview.comparison {
            comparison.review.renew_controls();
        }
        if let Some(markdown) = &mut preview.markdown {
            // A pending render will report back to the old dialog serial.
            markdown.parsing = None;
            markdown.set_shown(false);
        }
        self.analysis_return = Some(analysis::Snapshot::Preview(Box::new(preview)));
        self.cached.get_mut().take();
        Some((target, text))
    }

    pub(super) fn dotfile_preview(&self, serial: u64) -> Option<(String, String)> {
        if !self.open || self.picking.is_some() {
            return None;
        }
        let preview = self
            .preview
            .as_ref()
            .filter(|preview| preview.serial == serial)?;
        let path = self.checked_target_path(&preview.target).ok()?;
        Some((path, preview.dotfile_text()?.to_owned()))
    }

    pub(super) fn comparison_draft(&self, serial: u64, id: u64) -> Option<ComparisonDraft<'_>> {
        let (preview, original) = self.ready_preview(serial)?;
        let comparison = preview.comparison.as_ref()?;
        if self.editor.is_some()
            || self.pending.is_some()
            || self.picking.is_some()
            || self.analysis_return.is_some()
            || !preview.kind.is_text()
            || !preview.target.is_regular_file()
            || preview.saving_snapshot
            || preview.view.question.is_some()
            || comparison.id != id
            || comparison.saving
            || comparison.refresh.is_some()
        {
            return None;
        }
        // Use the complete snapshots even when only a filtered excerpt is displayed.
        // Local comparisons are the only ones with the remote target on the left.
        let pair = comparison.compared_text()?;
        let before = pair.before.as_ref();
        let after = pair.after.as_str();
        let (label, source, destination, text, target_text) = match &comparison.files {
            ComparisonFiles::Local { name, remote } => {
                ("Use local file as draft", name, remote, after, before)
            }
            ComparisonFiles::Remote { reference, current } => {
                ("Use reference as draft", reference, current, before, after)
            }
            ComparisonFiles::Recheck { path, .. } => {
                ("Use baseline as draft", path, path, before, after)
            }
        };
        (target_text == original && text != original).then_some(ComparisonDraft {
            label,
            source,
            destination,
            target: &preview.target,
            original,
            text,
        })
    }

    pub(super) fn take_preview_for_edit(
        &mut self,
        serial: u64,
    ) -> Option<(FileTarget, String, Option<SourcePosition>)> {
        let preview = self.preview.as_ref()?;
        if !self.open
            || preview.serial != serial
            || !preview.editable()
            || self.checked_target_path(&preview.target).is_err()
        {
            return None;
        }
        let target = preview.target.clone();
        let mut preview = self.take_preview()?;
        let position = preview.selected_position();
        let Contents::Ready(text) = std::mem::replace(&mut preview.content, Contents::Loading)
        else {
            unreachable!()
        };
        Some((target, text, position))
    }
    pub(super) fn begin_preview(
        &mut self,
        target: FileTarget,
        kind: PreviewKind,
    ) -> Result<(u64, Operation)> {
        let idle = if matches!(kind, PreviewKind::Checksum(_)) {
            // A completed Properties dialog is the source of this request.
            self.pending.is_none()
        } else {
            !self.busy()
        };
        ensure!(
            self.open && self.generation != 0 && idle && self.bookmarks.is_none(),
            "Open the file listing before starting a preview"
        );
        let path = self.checked_target_path(&target)?;
        let mut log = None;
        let operation = match kind {
            PreviewKind::Log(start) => {
                ensure!(target.is_regular_file(), "Select a regular file");
                let (document, operation) = log_document::Document::open(path, start);
                log = Some(document);
                operation
            }
            PreviewKind::Text(_) | PreviewKind::Image | PreviewKind::Tail | PreviewKind::Bytes => {
                ensure!(target.is_regular_file(), "Select a regular file to preview");
                match kind {
                    PreviewKind::Image => Operation::PreviewImage { path },
                    PreviewKind::Tail => Operation::PreviewTail { path },
                    PreviewKind::Bytes => Operation::PreviewBytes {
                        path,
                        offset: Some(0),
                    },
                    _ => Operation::PreviewText { path },
                }
            }
            PreviewKind::Properties => Operation::EntryProperties { path },
            PreviewKind::Checksum(properties) => {
                ensure!(
                    self.preview
                        .as_ref()
                        .is_some_and(|preview| preview.serial == properties
                            && preview.checksum_available
                            && preview.target == target),
                    "Reopen the selected file's properties to calculate SHA-256"
                );
                Operation::Sha256 {
                    path,
                    max_bytes: None,
                }
            }
        };
        self.end_filter_edit();
        self.dialog_serial = self.dialog_serial.wrapping_add(1);
        let markdown =
            (kind.is_text() && markdown::file_name(target.name())).then(markdown::Preview::default);
        self.preview = Some(EntryPreview {
            serial: self.dialog_serial,
            target,
            kind,
            content: Contents::Loading,
            text_match: None,
            find: None,
            source_pin: None,
            markdown,
            full_text: false,
            checksum_available: false,
            permissions: Permissions::Unavailable,
            link_target: None,
            opening_link: false,
            comparison: None,
            source_visit: None,
            tail: (kind == PreviewKind::Tail).then(TailView::default),
            log,
            status: None,
            saving_snapshot: false,
            cancel: TransferCancel::default(),
            view: PreviewCache::default(),
        });
        Ok((self.dialog_serial, operation))
    }

    pub(super) fn poll_log(
        &mut self,
        pane: u64,
        session: &Session,
        serial: u64,
        context: &ComponentContext<TerminalApp>,
    ) {
        if self.pending.is_some() {
            return;
        }
        if let Some(preview) = self
            .preview
            .as_mut()
            .filter(|preview| preview.serial == serial)
            && let Some(log) = &mut preview.log
            && let Some(operation) = log.poll()
            && let Err(error) = self.job(pane, session, operation, Step::Log(serial), context)
        {
            self.update_log(pane, serial, Err(format!("{error:#}")), context);
        }
    }

    pub(super) fn update_log(
        &mut self,
        pane: u64,
        serial: u64,
        reply: Result<Value, String>,
        context: &ComponentContext<TerminalApp>,
    ) {
        if let Some(preview) = self
            .preview
            .as_mut()
            .filter(|preview| preview.serial == serial)
            && let Some(log) = &mut preview.log
        {
            log.finish_capture(
                reply,
                log_document::Request {
                    pane,
                    generation: self.generation,
                    serial,
                    cancel: preview.cancel.clone(),
                    context,
                },
            );
        }
    }

    pub(in crate::app) fn log_buttons(&self, pane: u64) -> Option<crate::input::NavigationButtons> {
        let preview = self.preview.as_ref()?;
        let document = preview.log.as_ref()?;
        Some(document.navigation_buttons(pane, self.generation, preview.serial))
    }

    pub(super) fn log_preview_serial(&self) -> Option<u64> {
        self.preview
            .as_ref()
            .filter(|preview| preview.log.is_some())
            .map(|preview| preview.serial)
    }

    pub(super) fn log_action(
        &mut self,
        session: &Session,
        serial: u64,
        action: log_document::Action,
        context: &ComponentContext<TerminalApp>,
    ) {
        if let Some(preview) = self
            .preview
            .as_mut()
            .filter(|preview| preview.serial == serial)
            && let Some(log) = &mut preview.log
        {
            let opening = log.opened_path().is_none();
            log.act(
                action,
                &session.events,
                log_document::Request {
                    pane: session.pane_id,
                    generation: self.generation,
                    serial,
                    cancel: preview.cancel.clone(),
                    context,
                },
            );
            if opening && let Some(path) = log.opened_path() {
                self.history.opened_log(path);
            }
        }
    }

    pub(super) fn capture_log_export(
        &mut self,
        serial: u64,
        endpoint: String,
        kind: text_export::LogSaveKind,
    ) -> Option<log_document::LogExport> {
        self.preview
            .as_mut()
            .filter(|preview| preview.serial == serial)?
            .log
            .as_mut()?
            .capture_export(endpoint, kind)
    }

    pub(super) fn move_log_to_window(
        &mut self,
        serial: u64,
        endpoint: String,
        page: Arc<crate::app::log_index::Page>,
        timestamps: crate::app::log_text::TimestampFormat,
        context: &ComponentContext<TerminalApp>,
    ) {
        if let Some(log) = self
            .preview
            .as_mut()
            .filter(|preview| preview.serial == serial)
            .and_then(|preview| preview.log.as_mut())
            && log.move_to_window(endpoint, page, timestamps, context)
        {
            // Retire this preview before a follow poll can append to its index.
            self.cancel_preview();
        }
    }

    pub(super) fn take_log_review(
        &mut self,
        serial: u64,
        page: Arc<crate::app::log_index::Page>,
        number: std::num::NonZeroUsize,
        timestamps: crate::app::log_text::TimestampFormat,
        busy: bool,
    ) -> Option<log_document::ReviewCapture> {
        let capture = self
            .preview
            .as_mut()
            .filter(|p| p.serial == serial)?
            .log
            .as_mut()?
            .review_capture(page, number, timestamps, busy)?;
        self.cancel_preview();
        Some(capture)
    }

    pub(super) fn copy_log_entry(&mut self, serial: u64, endpoint: &str) {
        if let Some(log) = self
            .preview
            .as_mut()
            .filter(|preview| preview.serial == serial)
            .and_then(|preview| preview.log.as_mut())
        {
            log.copy_entry(endpoint);
        }
    }

    pub(super) fn save_preview_snapshot(
        &mut self,
        pane: u64,
        serial: u64,
        peer: BookmarkPeer,
        context: &ComponentContext<TerminalApp>,
    ) -> Result<()> {
        let Some(preview) = self.preview.as_ref().filter(|preview| {
            preview.serial == serial && preview.editable() && !preview.saving_snapshot
        }) else {
            return Ok(());
        };
        let Contents::Ready(text) = &preview.content else {
            return Ok(());
        };
        let path = self.checked_target_path(&preview.target)?;
        let text = text.clone();
        let preview = self.preview.as_mut().unwrap();
        preview.saving_snapshot = true;
        preview.status = Some("Saving the SSH snapshot…".into());
        preview.view.take();
        let generation = self.generation;
        let ready = move |result| {
            Message::Files(FileAction::PreviewSnapshotSaved(
                pane, generation, serial, result,
            ))
        };
        context.spawn_background_with_rejection(
            move |_| {
                let save = w11term::keys::data_dir()
                    .and_then(|data| vscode::recent::save_ssh_snapshot(&data, &peer, &path, text))
                    .map(|(entry, _, _)| entry.path)
                    .map_err(|error| format!("{error:#}"));
                ready(save)
            },
            ready(Err("The working-copy writer is unavailable.".into())),
        );
        Ok(())
    }

    pub(super) fn finish_preview_snapshot(&mut self, serial: u64, result: Result<PathBuf, String>) {
        if let Some(preview) = self
            .preview
            .as_mut()
            .filter(|preview| preview.serial == serial && preview.saving_snapshot)
        {
            preview.saving_snapshot = false;
            preview.status = Some(match result {
                Ok(path) => format!("Saved SSH snapshot to {}", path.display()),
                Err(error) => format!("Could not save the SSH snapshot. {error}"),
            });
            preview.view.take();
        }
    }

    fn preview_text(mut reply: Value) -> Result<String, String> {
        match reply.get_mut("text").map(Value::take) {
            Some(Value::String(text)) => Ok(text),
            _ => Err("Missing text in the SFTP preview reply".into()),
        }
    }

    pub(super) fn finish_preview(&mut self, serial: u64, reply: Result<Value, String>) {
        let Some(current) = self.preview.as_ref().filter(|p| p.serial == serial) else {
            return;
        };
        let Ok(path) = self.checked_target_path(&current.target) else {
            self.cancel_preview();
            return;
        };
        if !self.open {
            self.cancel_preview();
            return;
        }
        let preview = self.preview.as_mut().unwrap();
        if let Contents::Bytes(viewer) = &mut preview.content {
            preview.status = viewer.finish(reply);
            preview.view.take();
            return;
        }
        let content = reply.and_then(|value| match preview.kind {
            PreviewKind::Text(_) => Self::preview_text(value).map(Contents::Ready),
            PreviewKind::Image => ImagePreview::from_reply(&value).map(Contents::Image),
            PreviewKind::Bytes => bytes::Viewer::read(value).map(Contents::Bytes),
            PreviewKind::Log(_) => unreachable!("log snapshots use update_log"),
            PreviewKind::Tail => serde_json::from_value(value)
                .map(Contents::Tail)
                .map_err(|error| format!("Invalid file tail reply. {error}")),
            PreviewKind::Properties => {
                let target = value
                    .get("target")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                super::properties::display(&path, value)
                    .map(|(attrs, text)| {
                        let kind = EntryKind::from_permissions(attrs.permissions);
                        preview.checksum_available = kind == Some(EntryKind::File);
                        if entry_path(preview.target.parent(), preview.target.name()).is_ok() {
                            if let Some(review) = PermissionReview::from_attributes(&attrs) {
                                preview.permissions = Permissions::Ready(review);
                            }
                            if kind == Some(EntryKind::Symlink) {
                                preview.link_target =
                                    target.filter(|path| !path.is_empty() && !path.contains('\0'));
                            }
                        }
                        Contents::Ready(text)
                    })
                    .map_err(|error| format!("{error:#}"))
            }
            PreviewKind::Checksum(_) => value["sha256"]
                .as_str()
                .ok_or_else(|| "Missing SHA-256 in the SFTP reply".to_owned())
                .and_then(|sha256| normalize_sha256(sha256).map_err(|error| error.to_string()))
                .map(Contents::Ready),
        });
        if let Some(tail) = &mut preview.tail {
            let read = tail.read.take();
            let previous_status = preview.status.take();
            let changed = match content {
                Ok(Contents::Tail(next)) => match &preview.content {
                    Contents::Tail(previous) if *previous == next => false,
                    _ => {
                        preview.content = Contents::Tail(next);
                        tail.scroll_pending = true;
                        true
                    }
                },
                Err(error) if matches!(preview.content, Contents::Tail(_)) => {
                    preview.status = Some(format!("Could not refresh the file tail. {error}"));
                    false
                }
                Err(error) => {
                    if matches!(&preview.content, Contents::Error(previous) if *previous == error) {
                        false
                    } else {
                        preview.content = Contents::Error(error);
                        true
                    }
                }
                Ok(content) => {
                    preview.content = content;
                    true
                }
            };
            if changed || previous_status != preview.status || read == Some(TailRead::Manual) {
                preview.view.take();
            }
            tail.reveal_end();
            return;
        }
        self.apply_preview_content(content);
    }

    fn apply_preview_content(&mut self, content: Result<Contents, String>) {
        let preview = self.preview.as_mut().unwrap();
        preview.content = match content {
            Ok(content) => {
                if let Some(position) = preview.kind.source_position()
                    && let Contents::Ready(text) = &content
                {
                    preview.text_match = Some(MatchPreview {
                        lines: FileTextMatch::at_line(text, position.line)
                            .into_iter()
                            .collect(),
                        selected: 0,
                    });
                } else if preview.kind.is_text()
                    && let Contents::Ready(text) = &content
                    && let FileTarget::Search(_, hit) = &preview.target
                    && hit.content_match.is_some()
                    && let Some(panel) = &self.search
                {
                    preview.text_match = Some(MatchPreview {
                        lines: panel.match_file_text_lines(text).unwrap_or_default(),
                        selected: 0,
                    });
                }
                content
            }
            Err(error) => Contents::Error(error),
        };
        preview.view.take();
    }

    pub(super) fn begin_tail_refresh(&mut self, serial: u64, read: TailRead) -> Option<Operation> {
        let preview = self.preview.as_mut().filter(|preview| {
            preview.serial == serial && !matches!(preview.content, Contents::Loading)
        })?;
        let tail = preview.tail.as_mut()?;
        if (read == TailRead::Follow) != tail.following() {
            return None;
        }
        tail.reveal_end();
        if tail.read.is_some() {
            return None;
        }
        let target = preview.target.clone();
        if !self.open || self.pending.is_some() {
            return None;
        }
        let path = self.checked_target_path(&target).ok()?;
        let preview = self.preview.as_mut().unwrap();
        preview.tail.as_mut().unwrap().read = Some(read);
        if read == TailRead::Manual {
            preview.status = None;
            preview.view.take();
        }
        Some(Operation::PreviewTail { path })
    }

    pub(super) fn set_tail_local_timestamps(&mut self, serial: u64, enabled: bool) {
        if let Some(preview) = self
            .preview
            .as_mut()
            .filter(|preview| preview.serial == serial)
            && let Some(tail) = preview.tail.as_mut()
            && enabled != (tail.timestamps == TimestampFormat::Windows)
        {
            tail.timestamps = if enabled {
                TimestampFormat::Windows
            } else {
                TimestampFormat::Server
            };
            preview.view.take();
        }
    }

    pub(super) fn set_tail_follow(
        &mut self,
        pane: u64,
        serial: u64,
        enabled: bool,
        context: &ComponentContext<TerminalApp>,
    ) {
        let Some(preview) = self.preview.as_mut().filter(|preview| {
            self.open && preview.serial == serial && !matches!(preview.content, Contents::Loading)
        }) else {
            return;
        };
        let Some(tail) = preview.tail.as_mut() else {
            return;
        };
        if enabled == tail.following() || tail.read == Some(TailRead::Manual) {
            return;
        }
        if enabled {
            let generation = self.generation;
            let sender = context.sender();
            let poll = move || {
                sender.send(Message::Files(FileAction::PollTail(
                    pane, generation, serial,
                )));
                TAIL_POLL_MS
            };
            match crate::ui_timer::RetryTimer::with_next_delay(TAIL_POLL_MS, poll) {
                Ok(timer) => {
                    tail.timer = Some(timer);
                    tail.scroll_pending = true;
                    context.sender().send(Message::Files(FileAction::PollTail(
                        pane, generation, serial,
                    )));
                }
                Err(error) => {
                    preview.status = Some(format!("Could not follow the file tail. {error}"))
                }
            }
        } else {
            tail.timer = None;
            tail.scroll_pending = false;
            if tail.read.take() == Some(TailRead::Follow) {
                preview.cancel.cancel();
                preview.cancel = TransferCancel::default();
                if self.pending.as_ref().is_some_and(
                    |pending| matches!(pending.step, Step::Preview(current) if current == serial),
                ) {
                    self.pending.take();
                }
            }
        }
        preview.view.take();
    }

    pub(super) fn begin_link_target(&mut self, serial: u64) -> Option<Operation> {
        let preview = self.preview.as_ref()?;
        if !self.open || preview.serial != serial || preview.opening_link || self.pending.is_some()
        {
            return None;
        }
        let expected_target = preview.link_target.clone()?;
        let path = self.checked_target_path(&preview.target).ok()?;
        let preview = self.preview.as_mut()?;
        preview.opening_link = true;
        preview.status = None;
        preview.view.take();
        Some(Operation::OpenLinkTarget {
            path,
            expected_target,
        })
    }

    pub(super) fn opening_link_target(&self, serial: u64) -> bool {
        self.open
            && self
                .preview
                .as_ref()
                .is_some_and(|preview| preview.serial == serial && preview.opening_link)
    }

    pub(super) fn link_target_error(&mut self, serial: u64, error: String) {
        if let Some(preview) = self
            .preview
            .as_mut()
            .filter(|p| p.serial == serial && p.opening_link)
        {
            preview.opening_link = false;
            preview.status = Some(format!("Could not open link target. {error}"));
            preview.view.take();
        }
    }

    pub(super) fn permissions_action(
        &mut self,
        serial: u64,
        action: PermissionsAction,
    ) -> Option<(u32, Operation)> {
        let current = self.preview.as_ref()?;
        if !self.open || current.serial != serial || self.pending.is_some() {
            return None;
        }
        let path = self.checked_target_path(&current.target).ok()?;
        let preview = self.preview.as_mut()?;
        match (&mut preview.permissions, action) {
            (Permissions::Ready(review), PermissionsAction::Edit) => {
                preview.permissions =
                    Permissions::Editing(*review, format!("{:04o}", review.mode()));
                preview.status = None;
            }
            (Permissions::Editing(_, input), PermissionsAction::Input(value)) => *input = value,
            (Permissions::Editing(review, _), PermissionsAction::Back) => {
                preview.permissions = Permissions::Ready(*review);
            }
            (Permissions::Editing(review, input), PermissionsAction::Apply) => {
                let mode = parse_mode(input).filter(|&mode| mode != review.mode())?;
                let operation = Operation::SetEntryPermissions {
                    path,
                    review: *review,
                    mode,
                };
                preview.permissions = Permissions::Applying;
                preview.view.take();
                return Some((mode, operation));
            }
            _ => return None,
        }
        preview.view.take();
        None
    }

    pub(super) fn finish_permissions(
        &mut self,
        serial: u64,
        requested: u32,
        reply: Result<Value, String>,
    ) {
        let notice = match reply {
            Ok(value) => {
                let notice = match value["attrs"]["permissions"]
                    .as_u64()
                    .map(|mode| mode & 0o7777)
                {
                    Some(mode) if mode == u64::from(requested) => {
                        format!("Permissions updated to {mode:04o}")
                    }
                    Some(mode) => {
                        format!("Server reports mode {mode:04o} after applying {requested:04o}")
                    }
                    None => "Server acknowledged the change and did not report a mode".into(),
                };
                self.finish_preview(serial, Ok(value));
                notice
            }
            Err(error) => format!("Could not verify the requested mode. {error}"),
        };
        if let Some(preview) = self
            .preview
            .as_mut()
            .filter(|preview| preview.serial == serial)
        {
            if matches!(preview.permissions, Permissions::Applying) {
                preview.permissions = Permissions::Unavailable;
            }
            preview.status = Some(notice);
            preview.view.take();
        } else {
            self.status = notice;
        }
    }

    pub(super) fn markdown_action(
        &mut self,
        pane: u64,
        serial: u64,
        action: markdown::Action,
        context: &ComponentContext<TerminalApp>,
    ) {
        let Some(preview) = self
            .preview
            .as_mut()
            .filter(|preview| preview.serial == serial)
        else {
            return;
        };
        let (Contents::Ready(text), Some(markdown)) = (&preview.content, &mut preview.markdown)
        else {
            return;
        };
        match action {
            markdown::Action::RevealMatch(ticket) if preview.comparison.is_none() => {
                markdown.reveal_match(&ticket);
                return;
            }
            markdown::Action::Jump(ticket, index) if preview.comparison.is_none() => {
                markdown.jump(&ticket, index);
            }
            markdown::Action::SourceLine(ticket, line) if preview.comparison.is_none() => {
                if !markdown.selected_line().is_some_and(|(current, selected)| {
                    Arc::ptr_eq(current, &ticket) && selected == line
                }) {
                    return;
                }
                markdown.set_shown(false);
                preview.view.take();
                self.find_in_preview(serial, format!(":{line}"));
                // A previous visit may already have this query in full-file mode.
                self.show_full_preview(serial, false);
                return;
            }
            markdown::Action::Show(shown) if preview.comparison.is_none() => {
                let returning = markdown.shown;
                markdown.set_shown(shown);
                if !shown {
                    // Return to the selected match. A second Source click still
                    // switches to the full text without losing that match.
                    if !returning {
                        preview.full_text = true;
                    }
                } else if markdown.result.is_none() && markdown.parsing.is_none() {
                    let ticket = Arc::new(());
                    markdown.parsing = Some(ticket.clone());
                    let source = text.clone();
                    let cancel = preview.cancel.clone();
                    let generation = self.generation;
                    let parsed = move |result| {
                        Message::Files(FileAction::Markdown(
                            pane,
                            generation,
                            serial,
                            markdown::Action::Parsed(ticket.clone(), result),
                        ))
                    };
                    let rejected = parsed(Err(
                        "Markdown preview worker unavailable. Reopen the file to try again.".into(),
                    ));
                    context.spawn_background_with_rejection(
                        move |_| {
                            parsed(
                                markdown::Document::parse(&source, &cancel)
                                    .map(Arc::new)
                                    .map_err(|error| format!("{error:#}")),
                            )
                        },
                        rejected,
                    );
                }
            }
            markdown::Action::Parsed(ticket, result) => {
                if !markdown.finish_parse(&ticket, result) {
                    return;
                }
            }
            _ => return,
        }
        preview.view.take();
    }

    pub(super) fn show_full_preview(&mut self, serial: u64, full: bool) {
        if let Some(preview) = self.preview.as_mut().filter(|p| p.serial == serial)
            && preview.editable()
            && preview
                .current_matches()
                .is_some_and(|hits| !hits.lines.is_empty())
            && preview.full_text != full
        {
            preview.full_text = full;
            preview.source_pin = None;
            preview.view.take();
        }
    }

    pub(super) fn move_preview_match(&mut self, serial: u64, forward: bool) {
        let Some(preview) = self
            .preview
            .as_mut()
            .filter(|p| p.serial == serial && !p.full_text && p.searchable())
        else {
            return;
        };
        if let Some(hits) = preview.current_matches_mut()
            && let Some(selected) = hits
                .selected
                .checked_add_signed(if forward { 1 } else { -1 })
            && selected < hits.lines.len()
        {
            hits.selected = selected;
            preview.source_pin = None;
            preview.view.take();
        }
    }

    fn ready_preview(&self, serial: u64) -> Option<(&EntryPreview, &str)> {
        let preview = self
            .preview
            .as_ref()
            .filter(|p| p.serial == serial && self.open && p.target_is_current(self))?;
        let Contents::Ready(text) = &preview.content else {
            return None;
        };
        Some((preview, text))
    }

    fn ready_checksum(&self, serial: u64) -> Option<(&FileTarget, &str)> {
        let (preview, sha256) = self.ready_preview(serial)?;
        matches!(preview.kind, PreviewKind::Checksum(_)).then_some((&preview.target, sha256))
    }

    fn comparable_preview(&self, serial: u64) -> Option<(&EntryPreview, &str)> {
        let (preview, text) = self.ready_preview(serial)?;
        matches!(
            preview.kind,
            PreviewKind::Text(_) | PreviewKind::Checksum(_)
        )
        .then_some((preview, text))
    }

    pub(super) fn can_compare_local(&self, serial: u64) -> bool {
        self.comparable_preview(serial)
            .is_some_and(|(preview, _)| !preview.comparing() && preview.source_visit.is_none())
    }

    pub(super) fn reference_id(&self) -> Option<u64> {
        self.text_reference.as_ref().map(|reference| reference.id)
    }

    pub(super) fn reference_controls(
        &self,
        pane: u64,
        ctx: &ViewContext<TerminalApp>,
    ) -> Option<View> {
        let reference = self.text_reference.as_ref()?;
        let id = reference.id;
        let generation = self.generation;
        Some(
            StackPanel::new().spacing(4.0).children((
                TextBlock::new()
                    .automation_id("sftp-comparison-reference")
                    .text(format!("Comparison reference  {}", reference.path))
                    .text_wrapping(TextWrapping::Wrap),
                Button::new()
                    .is_enabled(!self.busy())
                    .on_click(ctx.callback(move |_| {
                        Message::Files(FileAction::TextReference(
                            pane,
                            generation,
                            ReferenceAction::Clear(id),
                        ))
                    }))
                    .content("Clear comparison reference"),
            )),
        )
    }

    pub(super) fn window_reference_status(
        &self,
        pane: u64,
        reference: Option<&Arc<WindowReference>>,
        context: &ViewContext<TerminalApp>,
    ) -> Option<View> {
        let reference = reference?;
        let expected = Arc::downgrade(reference);
        let generation = self.generation;
        Some(
            Grid::new()
                .columns([GridLength::Star(1.0), GridLength::Auto])
                .column_spacing(6.0)
                .children((
                    TextBlock::new()
                        .automation_id("sftp-window-reference")
                        .text(format!("Window reference  {}", reference.label))
                        .text_wrapping(TextWrapping::Wrap),
                    Button::new()
                        .grid_column(1)
                        .automation_name("Clear window reference")
                        .is_enabled(!self.busy())
                        .on_click(context.callback(move |_| {
                            Message::Files(FileAction::TextReference(
                                pane,
                                generation,
                                ReferenceAction::ClearWindow(expected.clone()),
                            ))
                        }))
                        .content("Clear"),
                )),
        )
    }

    fn set_reference(&mut self, serial: u64) {
        let Some((preview, text)) = self
            .ready_preview(serial)
            .filter(|(preview, _)| self.picking.is_none() && preview.can_use_reference())
        else {
            return;
        };
        let Ok(path) = self.checked_target_path(&preview.target) else {
            return;
        };
        let text = Arc::from(text);
        self.dialog_serial = self.dialog_serial.wrapping_add(1);
        self.text_reference = Some(TextReference {
            id: self.dialog_serial,
            path,
            text,
        });
        self.cancel_preview();
    }

    fn clear_reference(&mut self, id: u64, preview: Option<u64>) {
        let available = match preview {
            None => !self.busy(),
            Some(serial) => {
                self.picking.is_none()
                    && self
                        .ready_preview(serial)
                        .is_some_and(|(current, _)| current.can_use_reference())
            }
        };
        if self.open && available && self.reference_id() == Some(id) {
            self.text_reference = None;
            if let Some(preview) = &mut self.preview {
                preview.view.take();
            }
            self.cached.get_mut().take();
        }
    }

    pub(super) fn reference_action(
        &mut self,
        pane: u64,
        action: ReferenceAction,
        session: &Session,
        context: &ComponentContext<TerminalApp>,
    ) -> Result<()> {
        match action {
            ReferenceAction::Set(serial) => self.set_reference(serial),
            ReferenceAction::Clear(id) => self.clear_reference(id, None),
            ReferenceAction::ClearFromPreview(serial, id) => self.clear_reference(id, Some(serial)),
            ReferenceAction::Compare(serial, id) => {
                self.compare_reference(pane, serial, id, context);
            }
            ReferenceAction::Open(target, id) if self.reference_id() == Some(id) => {
                self.open_reference_target(
                    pane,
                    target,
                    session,
                    ComparisonReference::Pane(id),
                    context,
                )?;
            }
            ReferenceAction::Open(..)
            | ReferenceAction::SetWindow(..)
            | ReferenceAction::CompareWindow(..)
            | ReferenceAction::OpenWindow(..)
            | ReferenceAction::ClearWindow(..) => {}
        }
        Ok(())
    }

    pub(super) fn open_reference_target(
        &mut self,
        pane: u64,
        target: FileTarget,
        session: &Session,
        reference: ComparisonReference,
        context: &ComponentContext<TerminalApp>,
    ) -> Result<()> {
        let (serial, operation) = self.begin_preview(target, PreviewKind::Text(None))?;
        if let Err(error) = self.job(
            pane,
            session,
            operation,
            Step::CompareReference(serial, reference),
            context,
        ) {
            self.finish_preview(serial, Err(format!("{error:#}")));
        }
        Ok(())
    }

    pub(super) fn compare_requested_reference(
        &mut self,
        pane: u64,
        serial: u64,
        reference: ComparisonReference,
        context: &ComponentContext<TerminalApp>,
    ) {
        match reference {
            ComparisonReference::Pane(id) => self.compare_reference(pane, serial, id, context),
            ComparisonReference::Window {
                reference,
                endpoint,
            } => {
                self.compare_window_reference(pane, serial, &reference, endpoint, context);
            }
        }
    }

    pub(super) fn compare_reference(
        &mut self,
        pane: u64,
        serial: u64,
        reference_id: u64,
        context: &ComponentContext<TerminalApp>,
    ) {
        let Some(reference) = self
            .text_reference
            .as_ref()
            .filter(|r| r.id == reference_id)
        else {
            return;
        };
        self.compare_captured_reference(
            pane,
            serial,
            reference.path.clone(),
            reference.text.clone(),
            None,
            context,
        );
    }

    pub(super) fn make_window_reference(
        &self,
        serial: u64,
        peer: &BookmarkPeer,
    ) -> Option<WindowReference> {
        let (preview, text) = self
            .ready_preview(serial)
            .filter(|(preview, _)| self.picking.is_none() && preview.can_use_reference())?;
        let path = self.checked_target_path(&preview.target).ok()?;
        Some(WindowReference {
            id: next_comparison_id(),
            label: format!("{} · {path}", peer.destination_label()),
            path,
            text: Arc::from(text),
        })
    }

    pub(super) fn compare_window_reference(
        &mut self,
        pane: u64,
        serial: u64,
        before: &WindowReference,
        endpoint: String,
        context: &ComponentContext<TerminalApp>,
    ) {
        self.compare_captured_reference(
            pane,
            serial,
            before.label.clone(),
            before.text.clone(),
            Some(endpoint),
            context,
        );
    }

    fn compare_captured_reference(
        &mut self,
        pane: u64,
        serial: u64,
        reference: String,
        before: Arc<str>,
        endpoint: Option<String>,
        context: &ComponentContext<TerminalApp>,
    ) {
        let Some((preview, current)) = self
            .ready_preview(serial)
            .filter(|(preview, _)| self.picking.is_none() && preview.can_use_reference())
        else {
            return;
        };
        let Ok(path) = self.checked_target_path(&preview.target) else {
            return;
        };
        let files = ComparisonFiles::Remote {
            reference,
            current: match endpoint {
                Some(peer) => format!("{peer} · {path}"),
                None => path,
            },
        };
        let after = current.to_owned();
        self.dialog_serial = self.dialog_serial.wrapping_add(1);
        self.start_comparison(
            pane,
            serial,
            self.dialog_serial,
            files,
            context,
            move |cancel| {
                ensure!(!cancel.is_cancelled(), "Text comparison cancelled");
                Ok(ComparisonOutput::Text(ComparedText::new(before, after)))
            },
        );
    }

    pub(super) fn compare_local(
        &mut self,
        pane: u64,
        serial: u64,
        id: u64,
        path: PathBuf,
        context: &ComponentContext<TerminalApp>,
    ) {
        let Some((preview, content)) = self
            .comparable_preview(serial)
            .filter(|(preview, _)| !preview.comparing())
        else {
            return;
        };
        let Ok(remote_path) = self.checked_target_path(&preview.target) else {
            return;
        };
        let remote = preview.kind.is_text().then(|| Arc::from(content));
        let files = ComparisonFiles::Local {
            name: path
                .file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy()
                .into_owned(),
            remote: remote_path,
        };
        self.start_comparison(pane, serial, id, files, context, move |cancel| {
            if let Some(remote) = remote {
                w11term::sftp::local_preview_text(&path, cancel).and_then(|local| {
                    ensure!(!cancel.is_cancelled(), "Text comparison cancelled");
                    Ok(ComparisonOutput::Text(ComparedText::new(remote, local)))
                })
            } else {
                w11term::sftp::local_sha256(&path, cancel).map(ComparisonOutput::Checksum)
            }
        });
    }

    fn start_comparison(
        &mut self,
        pane: u64,
        serial: u64,
        id: u64,
        files: ComparisonFiles,
        context: &ComponentContext<TerminalApp>,
        read: impl FnOnce(&TransferCancel) -> Result<ComparisonOutput> + Send + 'static,
    ) {
        let preview = self.preview.as_mut().unwrap();
        preview.comparison = Some(Comparison::new(id, files));
        preview.status = None;
        preview.view.take();
        self.run_comparison(pane, serial, id, context, read);
    }

    pub(super) fn comparison_cancel(&self) -> Option<TransferCancel> {
        Some(self.preview.as_ref()?.comparison.as_ref()?.cancel.clone())
    }

    fn run_comparison(
        &self,
        pane: u64,
        serial: u64,
        id: u64,
        context: &ComponentContext<TerminalApp>,
        read: impl FnOnce(&TransferCancel) -> Result<ComparisonOutput> + Send + 'static,
    ) {
        let generation = self.generation;
        let Some(cancel) = self.comparison_cancel() else {
            return;
        };
        context.spawn_background_with_rejection(
            move |_| {
                Message::Files(FileAction::ComparisonReady(
                    pane,
                    generation,
                    serial,
                    id,
                    read(&cancel).map_err(|error| format!("{error:#}")),
                ))
            },
            Message::Files(FileAction::ComparisonReady(
                pane,
                generation,
                serial,
                id,
                Err("Comparison worker unavailable. Try again.".into()),
            )),
        );
    }

    pub(super) fn preview_change_field(&self) -> Option<SearchField> {
        let comparison = self.preview.as_ref()?.comparison.as_ref()?;
        comparison
            .review
            .keyboard_field(&comparison.compared_text()?.difference)
    }

    pub(super) fn preview_change_key(
        &self,
        pane: u64,
        id: u64,
        forward: bool,
    ) -> Option<FileAction> {
        let preview = self.preview.as_ref()?;
        let comparison = preview.comparison.as_ref()?;
        Some(FileAction::ReviewComparison(
            pane,
            self.generation,
            preview.serial,
            comparison.id,
            comparison_view::Action::Step(id, forward),
        ))
    }

    pub(super) fn review_comparison(
        &mut self,
        serial: u64,
        id: u64,
        action: comparison_view::Action,
    ) {
        if self.picking.is_none()
            && self.comparable_preview(serial).is_some()
            && let Some(preview) = &mut self.preview
            && let Some(comparison) = &mut preview.comparison
            && comparison.id == id
            && !comparison.saving
            && comparison.refresh.is_none()
            && let Some(Ok(ComparisonOutput::Text(text))) = &comparison.result
            && comparison
                .review
                .update(action, &text.difference, &text.before, &text.after)
        {
            preview.view.take();
        }
    }

    pub(super) fn begin_comparison_refresh(
        &mut self,
        serial: u64,
        read: ComparisonRead,
    ) -> Option<(u64, Operation)> {
        if self.picking.is_some() || self.pending.is_some() || self.generation == 0 {
            return None;
        }
        let (preview, text) = self.ready_preview(serial)?;
        if !preview.kind.is_text() || !preview.target.is_regular_file() || preview.saving_snapshot {
            return None;
        }
        let path = self.checked_target_path(&preview.target).ok()?;
        let mut refresh = Refresh::Keep;
        let original = match read {
            ComparisonRead::Check(revision) => {
                if !preview.can_use_reference() || !Arc::ptr_eq(&revision, &preview.view.revision) {
                    return None;
                }
                Some(Arc::from(text))
            }
            ComparisonRead::Again(id) | ComparisonRead::SinceLastRead(id) => {
                let comparison = preview.comparison.as_ref()?;
                if comparison.id != id || comparison.saving || comparison.refresh.is_some() {
                    return None;
                }
                if matches!(read, ComparisonRead::SinceLastRead(_)) {
                    if !comparison.can_advance() {
                        return None;
                    }
                    refresh = Refresh::Advance(Arc::from(text));
                } else {
                    comparison.captured_reference()?;
                }
                None
            }
        };
        let preview = self.preview.as_mut()?;
        self.dialog_serial = self.dialog_serial.wrapping_add(1);
        if let Some(original) = original {
            preview.comparison = Some(Comparison::new(
                self.dialog_serial,
                ComparisonFiles::Recheck {
                    path: path.clone(),
                    original,
                },
            ));
        }
        let comparison = preview.comparison.as_mut()?;
        comparison.id = self.dialog_serial;
        comparison.refresh = Some(refresh);
        preview.status = Some("Reading the current file again…".into());
        preview.view.take();
        Some((comparison.id, Operation::PreviewText { path }))
    }

    pub(super) fn compare_refreshed_text(
        &mut self,
        pane: u64,
        serial: u64,
        attempt: u64,
        reply: Result<Value, String>,
        context: &ComponentContext<TerminalApp>,
    ) {
        let Some(before) = self
            .ready_preview(serial)
            .and_then(|(preview, _)| preview.comparison.as_ref())
            .filter(|task| task.id == attempt)
            .and_then(Comparison::pending_reference)
            .cloned()
        else {
            return;
        };
        match reply.and_then(Self::preview_text) {
            Ok(after) => self.run_comparison(pane, serial, attempt, context, move |cancel| {
                ensure!(!cancel.is_cancelled(), "Text comparison cancelled");
                Ok(ComparisonOutput::Text(ComparedText::new(before, after)))
            }),
            Err(error) => self.finish_comparison(serial, attempt, Err(error)),
        }
    }

    pub(super) fn finish_comparison(
        &mut self,
        serial: u64,
        id: u64,
        result: Result<ComparisonOutput, String>,
    ) {
        if self.comparable_preview(serial).is_some()
            && let Some(preview) = self.preview.as_mut()
            && let Some(comparison) = &mut preview.comparison
            && comparison.id == id
        {
            if let Some(refresh) = comparison.refresh.take() {
                match result {
                    Ok(ComparisonOutput::Text(text)) => {
                        // Commit a new baseline only after both reading and
                        // comparing succeed. A retry can still use the old one.
                        if let (Refresh::Advance(last), ComparisonFiles::Recheck { original, .. }) =
                            (refresh, &mut comparison.files)
                        {
                            *original = last;
                        }
                        let content = Contents::Ready(text.after.clone());
                        comparison
                            .review
                            .refreshed(&text.difference, &text.before, &text.after);
                        comparison.result = Some(Ok(ComparisonOutput::Text(text)));
                        preview.status = None;
                        preview.find = None;
                        preview.source_pin = None;
                        preview.text_match = None;
                        preview.full_text = false;
                        preview.markdown = preview
                            .markdown
                            .take()
                            .map(|_| markdown::Preview::default());
                        self.apply_preview_content(Ok(content));
                    }
                    other => {
                        let error = other
                            .err()
                            .unwrap_or_else(|| "Expected a text comparison.".into());
                        preview.status = if comparison.result.is_none() {
                            // The first check failed. The original document, search
                            // and source location are still intact for a retry.
                            preview.comparison = None;
                            Some(format!("Could not check for changes. {error}"))
                        } else {
                            Some(format!(
                                "Showing the previous comparison. Could not refresh the current file. {error}"
                            ))
                        };
                        preview.view.take();
                    }
                }
            } else if comparison.result.is_none() {
                comparison.result = Some(result);
                preview.view.take();
            }
        }
    }

    pub(super) fn save_preview_comparison(
        &mut self,
        pane: u64,
        serial: u64,
        id: u64,
        format: comparison_export::Format,
        context: &ComponentContext<TerminalApp>,
    ) {
        if self.picking.is_some() {
            return;
        }
        let Some(preview) = self
            .preview
            .as_mut()
            .filter(|preview| preview.serial == serial)
        else {
            return;
        };
        let Some(comparison) = preview.comparison.as_mut().filter(|comparison| {
            comparison.id == id && !comparison.saving && comparison.refresh.is_none()
        }) else {
            return;
        };
        let Some(Ok(ComparisonOutput::Text(text))) = &comparison.result else {
            return;
        };
        let text = text.clone();
        let (before, after) = comparison.files.labels();
        let owner = crate::input::window().map(|window| window.0 as usize);
        comparison.saving = true;
        let options = comparison.review.options;
        preview.status = Some("Saving the comparison…".into());
        preview.view.take();
        let generation = self.generation;
        let ready = move |result| {
            Message::Files(FileAction::PreviewComparisonExport(
                pane,
                generation,
                serial,
                ExportAction::Finished(id, result),
            ))
        };
        context.spawn_background_with_rejection(
            move |_| {
                let save = owner
                    .context("The window is unavailable")
                    .and_then(|owner| {
                        comparison_export::save_snapshots(
                            owner,
                            format,
                            (&before, &text.before),
                            (&after, &text.after),
                            options,
                        )
                    });
                ready(save.map_err(|error| format!("{error:#}")))
            },
            ready(Err("The comparison writer is unavailable.".into())),
        );
    }

    pub(super) fn finish_preview_comparison_export(
        &mut self,
        serial: u64,
        id: u64,
        result: Result<Option<PathBuf>, String>,
    ) {
        if let Some(preview) = self
            .preview
            .as_mut()
            .filter(|preview| preview.serial == serial)
            && let Some(comparison) = preview
                .comparison
                .as_mut()
                .filter(|comparison| comparison.id == id && comparison.saving)
        {
            comparison.saving = false;
            preview.status = match result {
                Ok(Some(path)) => Some(format!("Saved comparison to {}", path.display())),
                Ok(None) => None,
                Err(error) => Some(format!("Could not save the comparison. {error}")),
            };
            preview.view.take();
        }
    }

    pub(super) fn comparison_picker_failed(&mut self, serial: u64, error: &str) {
        if self.comparable_preview(serial).is_some()
            && let Some(preview) = self.preview.as_mut()
        {
            preview.status = Some(format!("Could not select a local file. {error}"));
            preview.view.take();
        }
    }

    pub(super) fn dismiss_comparison(&mut self, serial: u64, id: u64) {
        if self.picking.is_none()
            && let Some(preview) = self
                .preview
                .as_mut()
                .filter(|preview| preview.serial == serial && preview.kind.is_text())
            && preview
                .comparison
                .take_if(|comparison| comparison.id == id)
                .is_some()
        {
            if matches!(
                self.pending.as_ref().map(|p| &p.step),
                Some(Step::RefreshComparison(..))
            ) {
                self.pending.take();
            }
            preview.status = None;
            preview.view.take();
        }
    }

    pub(super) fn comparison_picker_changed(&mut self, serial: u64) {
        if let Some(preview) = self
            .preview
            .as_mut()
            .filter(|preview| preview.serial == serial)
        {
            preview.view.take();
        }
    }

    fn selected_source_path(&self, serial: u64, expected: SourcePosition) -> Option<String> {
        let preview = self.preview.as_ref()?;
        let position = preview.selected_position()?;
        if !self.open
            || self.picking.is_some()
            || preview.serial != serial
            || !preview.searchable()
            || preview.full_text
            || position != expected
        {
            return None;
        }
        self.checked_target_path(&preview.target).ok()
    }

    fn source_location(&self, serial: u64, position: SourcePosition) -> Option<String> {
        let path = self.selected_source_path(serial, position)?;
        Some(format!("{path}:{position}"))
    }

    pub(super) fn copy_source_location(&mut self, serial: u64, position: SourcePosition) {
        let Some(location) = self.source_location(serial, position) else {
            return;
        };
        let status =
            if location.contains(char::is_control) || location.contains(['\u{2028}', '\u{2029}']) {
                "Cannot copy a source location containing control characters or line breaks".into()
            } else {
                match w11term::clipboard::write(&location) {
                    Ok(()) => format!("Copied location for line {}", position.line),
                    Err(error) => format!("Could not copy source location. {error}"),
                }
            };
        let preview = self.preview.as_mut().unwrap();
        preview.status = Some(status);
        preview.view.take();
    }

    pub(super) fn copy_checksum(&mut self, serial: u64) {
        let Some((_, sha256)) = self.ready_checksum(serial) else {
            return;
        };
        let status = match w11term::clipboard::write(sha256) {
            Ok(()) => "Copied SHA-256".to_owned(),
            Err(error) => format!("Could not copy SHA-256. {error}"),
        };
        let preview = self.preview.as_mut().unwrap();
        preview.status = Some(status);
        preview.view.take();
    }

    pub(super) fn verify_checksum(&mut self, serial: u64) -> Result<()> {
        if self.picking.is_some() {
            return Ok(());
        }
        let Some((target, digest)) = self.ready_checksum(serial) else {
            return Ok(());
        };
        let (target, digest) = (target.clone(), digest.to_owned());
        self.cancel_preview();
        self.begin_verified_download(target, digest)
    }

    pub(super) fn close_preview(&mut self, serial: u64) {
        if self.preview.as_ref().is_some_and(|p| p.serial == serial) {
            self.cancel_preview();
        }
    }

    fn take_preview(&mut self) -> Option<EntryPreview> {
        let preview = self.preview.take()?;
        // Remember only a completed document when the user leaves it, so a
        // match chosen during local search wins over the original diagnostic.
        let kind = match (&preview.kind, &preview.content) {
            (PreviewKind::Text(_), Contents::Ready(_)) => {
                PreviewKind::Text(preview.selected_position())
            }
            (PreviewKind::Image, Contents::Image(_)) => PreviewKind::Image,
            _ => return Some(preview),
        };
        if let Ok(path) = self.checked_target_path(&preview.target) {
            self.history.viewed_file(&path, kind);
        }
        Some(preview)
    }

    pub(super) fn cancel_preview(&mut self) {
        if self.take_preview().is_some() {
            if matches!(
                self.pending.as_ref().map(|p| &p.step),
                Some(
                    Step::Preview(_)
                        | Step::Log(_)
                        | Step::CompareReference(..)
                        | Step::RefreshComparison(..)
                        | Step::OpenLinkTarget(_)
                )
            ) {
                self.pending.take();
            }
            self.cached.get_mut().take();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn file_analysis_copies_the_displayed_context_and_rejects_retired_actions() {
        let (mut files, entry) = selected(ListedKind::Known(EntryKind::File));
        let (serial, _) = files
            .begin_preview(FileTarget::Listed(entry), PreviewKind::Text(None))
            .unwrap();
        let raw = format!(
            "private\n{}hidden\nbefore\nwarning 雪\nafter\nend\nprivate",
            "a".repeat(160)
        );
        files.finish_preview(serial, Ok(json!({"text": raw})));
        let revision = |files: &FileDrawer| files.preview.as_ref().unwrap().view.revision.clone();
        let full = revision(&files);
        files.find_in_preview(serial, "warning".into());
        assert!(
            files
                .take_text_review(serial, &full, true, ReviewChoice::Ask, None)
                .is_none()
        );
        let found = revision(&files);
        assert!(
            files
                .take_text_review(serial, &found, false, ReviewChoice::Ask, None)
                .is_none()
        );
        assert!(files.preview.as_ref().unwrap().status.is_some());
        assert!(
            files
                .take_text_review(serial, &found, true, ReviewChoice::Ask, None)
                .is_none()
        );
        let current = revision(&files);
        let (_, text) = files
            .take_text_review(serial, &current, true, ReviewChoice::Ask, None)
            .unwrap();
        assert_eq!(
            text,
            format!("{}…\nbefore\nwarning 雪\nafter\nend", "a".repeat(160))
        );
        assert!(!files.entry_dialog_open() && files.busy());
        let visit = files.analysis_visit(1, 7).unwrap();
        files.resume_analysis_snapshot(files.generation, true);
        files.close_preview(serial);
        files.find_in_preview(serial, ":1".into());
        let restored = files.preview.as_ref().unwrap();
        assert_ne!(restored.serial, serial);
        assert!(!Arc::ptr_eq(&current, &revision(&files)));
        assert_eq!(restored.analysis_text().as_deref(), Some(text.as_str()));
        let next = restored.serial;
        assert!(
            files
                .take_text_review(next, &current, true, ReviewChoice::Ask, None)
                .is_none()
        );
        let fresh = revision(&files);
        assert_eq!(
            files
                .take_text_review(next, &fresh, true, ReviewChoice::Ask, None)
                .unwrap()
                .1,
            text
        );
        assert_ne!(files.analysis_visit(1, 7).unwrap(), visit);
        files.selected = None;
        assert!(files.analysis_visit(1, 7).is_none());
        files.resume_analysis_snapshot(files.generation, true);
        assert!(!files.entry_dialog_open() && !files.busy());
    }

    #[test]
    fn reconnect_discards_parked_file_and_pending_markdown_cannot_stall_a_return() {
        let (mut files, entry) = selected(ListedKind::Known(EntryKind::File));
        let (serial, _) = files
            .begin_preview(FileTarget::Listed(entry), PreviewKind::Text(None))
            .unwrap();
        files.finish_preview(serial, Ok(json!({"text": "before"})));
        let preview = files.preview.as_mut().unwrap();
        let mut markdown = markdown::Preview::default();
        markdown.parsing = Some(Arc::new(()));
        preview.markdown = Some(markdown);
        let first = preview.view.revision.clone();
        files
            .take_text_review(serial, &first, true, ReviewChoice::Ask, None)
            .unwrap();
        files.resume_analysis_snapshot(files.generation, true);
        let preview = files.preview.as_ref().unwrap();
        assert!(preview.markdown.as_ref().unwrap().parsing.is_none());
        let next = preview.serial;
        let revision = preview.view.revision.clone();
        files
            .take_text_review(next, &revision, true, ReviewChoice::Ask, None)
            .unwrap();
        files.observe_connection(3);
        files.resume_analysis_snapshot(3, true);
        assert!(!files.entry_dialog_open() && !files.busy());
    }

    #[test]
    fn file_analysis_requires_source_and_never_falls_back_to_hidden_text() {
        let (mut files, entry) = selected(ListedKind::Known(EntryKind::File));
        let (serial, _) = files
            .begin_preview(FileTarget::Listed(entry), PreviewKind::Text(None))
            .unwrap();
        files.finish_preview(serial, Ok(json!({"text": "\u{feff}one\ntwo"})));
        for query in ["no match", ":99", ":0"] {
            files.find_in_preview(serial, query.into());
            assert!(files.preview.as_ref().unwrap().analysis_text().is_none());
        }
        files.find_in_preview(serial, ":2".into());
        files.show_full_preview(serial, true);
        let preview = files.preview.as_mut().unwrap();
        assert_eq!(preview.analysis_text().as_deref(), Some("one\ntwo"));
        let mut formatted = markdown::Preview::default();
        formatted.shown = true;
        preview.markdown = Some(formatted);
        assert!(preview.analysis_text().is_none());
        preview.markdown = None;
        preview.content = Contents::Ready("  \t\r\n".into());
        assert!(preview.analysis_text().is_none());
        preview.content = Contents::Error("unavailable".into());
        assert!(preview.analysis_text().is_none());
    }

    #[test]
    fn match_preview_keeps_nearby_lines_and_caps_long_context() {
        let text = format!(
            "\u{feff}Écho\r\n{}\r\n\r\n\tÉcho Écho\r\nfollowing\r\nlast nearby\r\noutside",
            "雪".repeat(170),
        );
        let filter = w11term::sftp::FilenameFilter {
            content_query: "^\\s*écho".into(),
            regex: true,
            ..Default::default()
        };
        let hits = filter.match_file_text_lines(&text).unwrap();
        assert_eq!(hits.iter().map(|hit| hit.line).collect::<Vec<_>>(), [1, 4]);
        assert_eq!(hits[0].line_start, '\u{feff}'.len_utf8());
        assert!(
            MatchContext::from_file(&text, hits[0])
                .unwrap()
                .before
                .is_empty()
        );
        let MatchContext {
            excerpt,
            before,
            after,
        } = MatchContext::from_file(&text, hits[1]).unwrap();
        assert_eq!(excerpt, " Écho Écho");
        assert_eq!(before, [format!("{}…", "雪".repeat(160)), String::new()]);
        assert_eq!(after, ["following", "last nearby"]);
        assert!(filter.match_file_text_lines("outside").unwrap().is_empty());
    }

    #[test]
    fn source_lines_share_search_offsets_and_preserve_the_entire_editable_document() {
        let text = "\u{feff}雪\r\n\r\n  fn later() {}\n";
        let line = |n| FileTextMatch::at_line(text, std::num::NonZeroUsize::new(n).unwrap());
        assert_eq!(line(1).unwrap().excerpt(text).unwrap(), "雪");
        assert_eq!(line(2).unwrap().excerpt(text).unwrap(), "");
        assert_eq!(line(3).unwrap().excerpt(text).unwrap(), "  fn later() {}");
        assert!(line(4).is_none());
        assert!(line(usize::MAX).is_none());

        for (number, found) in [(3, true), (4, false)] {
            let (mut files, entry) = selected(ListedKind::Known(EntryKind::File));
            let kind = PreviewKind::Text(NonZeroUsize::new(number).map(Into::into));
            let (serial, _) = files
                .begin_preview(FileTarget::Listed(entry), kind)
                .unwrap();
            files.finish_preview(serial, Ok(json!({"text": text})));
            let preview = files.preview.as_ref().unwrap();
            let hits = &preview.text_match.as_ref().unwrap().lines;
            assert_eq!(hits.first().copied(), line(number));
            assert_eq!(preview.dotfile_text().is_none(), found);
            files.show_full_preview(serial, true);
            assert_eq!(files.preview.as_ref().unwrap().full_text, found);
            let (_, original, source_line) = files.take_preview_for_edit(serial).unwrap();
            assert_eq!(original, text);
            assert_eq!(
                source_line,
                NonZeroUsize::new(number).filter(|_| found).map(Into::into)
            );
        }
    }

    #[test]
    fn source_location_only_copies_the_current_visible_match_and_literal_path() {
        let (mut files, entry) = selected(ListedKind::Known(EntryKind::File));
        let (serial, _) = files
            .begin_preview(FileTarget::Listed(entry), PreviewKind::Text(None))
            .unwrap();
        files.finish_preview(serial, Ok(json!({"text":"hit\nskip\nhit"})));
        let at = |n| SourcePosition::from(NonZeroUsize::new(n).unwrap());
        assert_eq!(files.source_location(serial, at(1)), None);
        files.find_in_preview(serial, "hit".into());
        assert_eq!(
            files.source_location(serial, at(1)).as_deref(),
            Some("/srv/雪/résumé 100% [pilot].txt:1")
        );
        files.move_preview_match(serial, true);
        assert_eq!(files.source_location(serial, at(1)), None);
        assert_eq!(files.source_location(serial.wrapping_add(1), at(3)), None);
        assert_eq!(
            files.source_location(serial, at(3)).as_deref(),
            Some("/srv/雪/résumé 100% [pilot].txt:3")
        );
        files.show_full_preview(serial, true);
        assert_eq!(files.source_location(serial, at(3)), None);
        files.show_full_preview(serial, false);
        files.listing_revision += 1;
        assert_eq!(files.source_location(serial, at(3)), None);
    }

    #[test]
    fn saving_a_preview_pin_requires_the_reviewed_column_and_a_current_offer() -> Result<()> {
        use w11term::profiles::{ProfileStore, SftpFilePin, SftpPinList};
        let dir = tempfile::tempdir()?;
        let catalog = dir.path().join("profiles.json");
        std::fs::write(
            &catalog,
            json!({"profiles":{"dev":{
                "host":"test.example","user":"pilot","auth":"none"
            }}})
            .to_string(),
        )?;
        let store = ProfileStore::new(catalog)?;
        let peer: BookmarkPeer = serde_json::from_value(json!({
            "host":"test.example","user":"pilot","port":22,"fingerprint":"SHA256:original"
        }))?;
        let (mut files, entry) = selected(ListedKind::Known(EntryKind::File));
        let path = entry_path(&entry.parent, &entry.name)?;
        let original = document_position("1:2").unwrap().unwrap();
        let moved = document_position("1:4").unwrap().unwrap();
        let (serial, _) = files
            .begin_preview(FileTarget::Listed(entry), PreviewKind::Text(Some(original)))
            .unwrap();
        files.finish_preview(serial, Ok(json!({"text":"source\n"})));
        let saved = || {
            store
                .sftp_pins("dev", &peer, SftpPinList::Files)
                .unwrap()
                .get(&path)
                .copied()
        };
        let save = |files: &mut FileDrawer, at, expected| {
            files.pin_source_location(serial, at, expected, &store, "dev", &peer)
        };
        save(&mut files, moved, None);
        assert_eq!(saved(), None);
        save(&mut files, original, None);
        let old = saved().unwrap();
        files.find_in_preview(serial, ":1:4".into());
        save(&mut files, moved, None);
        assert_eq!(saved(), Some(old));
        files.find_in_preview(serial, String::new());
        files.find_in_preview(serial, ":1:4".into());
        save(&mut files, moved, Some(old));
        assert_eq!(saved(), Some(old));
        save(&mut files, moved, None);
        save(&mut files, moved, Some(old));
        assert_eq!(
            saved(),
            Some(SftpFilePin::Text {
                line: Some(moved.line),
                column: moved.column
            })
        );
        Ok(())
    }

    #[test]
    fn manual_positions_and_local_matches_do_not_inherit_each_others_columns() {
        let (mut files, entry) = selected(ListedKind::Known(EntryKind::File));
        let path = entry_path(&entry.parent, &entry.name).unwrap();
        let (serial, _) = files
            .begin_preview(
                FileTarget::Listed(entry),
                PreviewKind::Text(document_position("2:5").unwrap()),
            )
            .unwrap();
        files.finish_preview(serial, Ok(json!({"text":"first\nsecond :2:3\nthird\n"})));
        let original = document_position("2:5").unwrap().unwrap();
        for (query, expected) in [
            ("second", "2"),
            (":2:3", "2:3"),
            ("::2:3", "2"),
            (":2", "2"),
            ("", "2:5"),
        ] {
            files.find_in_preview(serial, query.into());
            let position = document_position(expected).unwrap().unwrap();
            if position != original {
                assert!(files.source_location(serial, original).is_none());
            }
            assert_eq!(
                files.source_location(serial, position),
                Some(format!("{path}:{expected}")),
                "{query}"
            );
        }
        for invalid in [":0:3", ":2:0", ":2:", ":99:5"] {
            files.find_in_preview(serial, invalid.into());
            assert!(files.source_location(serial, original).is_none());
        }
        files.find_in_preview(serial, ":3:4".into());
        let position = document_position("3:4").unwrap();
        assert_eq!(files.take_preview_for_edit(serial).unwrap().2, position);
        assert_eq!(
            files.history.recent_preview(&path),
            Some(PreviewKind::Text(position))
        );
    }

    #[test]
    fn finding_in_captured_text_restores_the_original_line_and_full_view() {
        let (mut files, entry) = selected(ListedKind::Known(EntryKind::File));
        let path = entry_path(&entry.parent, &entry.name).unwrap();
        let (serial, _) = files
            .begin_preview(
                FileTarget::Listed(entry),
                PreviewKind::Text(NonZeroUsize::new(2).map(Into::into)),
            )
            .unwrap();
        let text = "\u{feff}Écho [a] :443\r\nunrelated\nécho [a] again\n";
        files.finish_preview(serial, Ok(json!({"text":text})));
        files.show_full_preview(serial, true);
        let location = |files: &FileDrawer| {
            let hits = files.preview.as_ref().unwrap().current_matches().unwrap();
            hits.lines.get(hits.selected).map(|hit| hit.line)
        };
        files.find_in_preview(serial.wrapping_add(1), "unrelated".into());
        assert!(files.preview.as_ref().unwrap().find.is_none());
        files.find_in_preview(serial, "écho [a]".into());
        assert_eq!(location(&files), Some(1));
        files.move_preview_match(serial, true);
        assert_eq!(location(&files), Some(3));
        files.find_in_preview(serial, "::443".into());
        assert_eq!(location(&files), Some(1));
        for query in [
            ":0",
            ":4",
            ":18446744073709551616",
            "absent",
            &"a".repeat(257),
        ] {
            files.find_in_preview(serial, query.into());
            assert_eq!(location(&files), None, "{query}");
        }
        files.find_in_preview(serial, String::new());
        assert_eq!(location(&files), Some(2));
        assert!(files.preview.as_ref().unwrap().full_text);
        files.find_in_preview(serial, ":3".into());
        assert_eq!(location(&files), Some(3));
        assert!(!files.preview.as_ref().unwrap().full_text);
        let (_, original, line) = files.take_preview_for_edit(serial).unwrap();
        assert_eq!(original, text);
        assert_eq!(line, NonZeroUsize::new(3).map(Into::into));
        assert_eq!(
            files.history.recent_preview(&path),
            Some(PreviewKind::Text(line))
        );
    }

    #[test]
    fn cancelled_and_failed_previews_do_not_enter_the_recent_file_list() {
        let (mut files, entry) = selected(ListedKind::Known(EntryKind::File));
        let target = FileTarget::Listed(entry);
        let (cancelled, _) = files
            .begin_preview(target.clone(), PreviewKind::Text(None))
            .unwrap();
        files.close_preview(cancelled);
        let (failed, _) = files
            .begin_preview(target, PreviewKind::Text(None))
            .unwrap();
        files.finish_preview(cancelled, Ok(json!({"text":"stale"})));
        files.finish_preview(failed, Err("not readable".into()));
        files.close_preview(failed);
        assert_eq!(files.history.recent_files().count(), 0);
    }

    #[test]
    fn line_navigation_stays_in_bounds_and_only_moves_the_current_context() {
        let (mut files, entry) = selected(ListedKind::Known(EntryKind::File));
        let (serial, _) = files
            .begin_preview(FileTarget::Listed(entry), PreviewKind::Text(None))
            .unwrap();
        let text = "hit\r\n\r\nother\nhit hit\n";
        let filter = w11term::sftp::FilenameFilter {
            content_query: "hit".into(),
            ..Default::default()
        };
        files.finish_preview(serial, Ok(json!({"text": text})));
        files.preview.as_mut().unwrap().text_match = Some(MatchPreview {
            lines: filter.match_file_text_lines(text).unwrap(),
            selected: 0,
        });
        let current = |files: &FileDrawer| {
            files
                .preview
                .as_ref()
                .unwrap()
                .text_match
                .as_ref()
                .unwrap()
                .selected
        };
        files.move_preview_match(serial, false);
        files.move_preview_match(serial.wrapping_add(1), true);
        assert_eq!(current(&files), 0);
        files.move_preview_match(serial, true);
        files.move_preview_match(serial, true);
        assert_eq!(current(&files), 1);
        files.show_full_preview(serial, true);
        files.move_preview_match(serial, false);
        files.show_full_preview(serial, false);
        assert_eq!(current(&files), 1);
        files.move_preview_match(serial, false);
        assert_eq!(current(&files), 0);
        files.move_preview_match(serial, true);
        let (_, original, source_line) = files.take_preview_for_edit(serial).unwrap();
        assert_eq!(original, text);
        assert_eq!(source_line, NonZeroUsize::new(4).map(Into::into));
    }

    #[test]
    fn verified_download_reuses_only_the_current_checksum_and_selection() {
        let (mut files, entry) = selected(ListedKind::Known(EntryKind::File));
        let (properties, _) = files
            .begin_preview(FileTarget::Listed(entry.clone()), PreviewKind::Properties)
            .unwrap();
        files.finish_preview(properties, Ok(json!({"attrs": {"permissions": 0o100644}})));
        let (checksum, _) = files
            .begin_preview(FileTarget::Listed(entry), PreviewKind::Checksum(properties))
            .unwrap();
        let digest = "f".repeat(64);
        files.finish_preview(checksum, Ok(json!({"sha256": digest})));

        files.verify_checksum(properties).unwrap();
        assert!(files.dialog.is_none());
        let selection = files.selected.take();
        files.verify_checksum(checksum).unwrap();
        assert!(files.dialog.is_none());
        files.selected = selection;

        files.verify_checksum(checksum).unwrap();
        assert!(files.preview.is_none());
        let dialog = files.dialog.as_ref().unwrap();
        assert!(!dialog.resume_download);
        assert_eq!(dialog.destination().unwrap(), digest);
        assert!(
            matches!(&dialog.action, EditAction::VerifyDownload(FileTarget::Listed(entry))
            if entry.name == "résumé 100% [pilot].txt")
        );
    }

    #[test]
    fn local_comparison_accepts_only_the_current_preview_and_cancels_on_close() {
        let (mut files, entry) = selected(ListedKind::Known(EntryKind::File));
        let (properties, _) = files
            .begin_preview(FileTarget::Listed(entry.clone()), PreviewKind::Properties)
            .unwrap();
        files.finish_preview(properties, Ok(json!({"attrs": {"permissions": 0o100644}})));
        let (checksum, _) = files
            .begin_preview(FileTarget::Listed(entry), PreviewKind::Checksum(properties))
            .unwrap();
        let digest = "f".repeat(64);
        files.finish_preview(checksum, Ok(json!({"sha256": digest})));
        assert!(files.can_compare_local(checksum));
        let cancel = TransferCancel::default();
        files.preview.as_mut().unwrap().comparison = Some(Comparison {
            id: 17,
            files: ComparisonFiles::Local {
                name: "local.bin".into(),
                remote: "/remote.bin".into(),
            },
            result: None,
            cancel: cancel.clone(),
            saving: false,
            refresh: None,
            review: comparison_view::State::default(),
        });

        files.finish_comparison(
            properties,
            17,
            Ok(ComparisonOutput::Checksum(digest.clone())),
        );
        files.finish_comparison(checksum, 16, Ok(ComparisonOutput::Checksum(digest.clone())));
        assert!(!files.can_compare_local(checksum));
        files.finish_comparison(checksum, 17, Ok(ComparisonOutput::Checksum("0".repeat(64))));
        files.finish_comparison(checksum, 17, Ok(ComparisonOutput::Checksum(digest.clone())));
        let comparison = files.preview.as_ref().unwrap().comparison.as_ref().unwrap();
        assert_eq!(comparison.summary(&digest), "Different · local.bin");
        assert!(files.can_compare_local(checksum));
        files.close_preview(checksum);
        assert!(cancel.is_cancelled());
        files.finish_comparison(checksum, 17, Ok(ComparisonOutput::Checksum(digest)));
        assert!(!files.can_compare_local(checksum));
    }

    #[test]
    fn returning_from_text_comparison_keeps_the_preview_and_discards_old_worker_replies() {
        let (mut files, entry) = selected(ListedKind::Known(EntryKind::File));
        let (serial, _) = files
            .begin_preview(FileTarget::Listed(entry), PreviewKind::Text(None))
            .unwrap();
        files.finish_preview(serial, Ok(json!({"text":"remote text\n"})));
        assert!(files.can_compare_local(serial));
        let task = |id| Comparison {
            id,
            files: ComparisonFiles::Local {
                name: "local.txt".into(),
                remote: "/remote.txt".into(),
            },
            result: None,
            cancel: TransferCancel::default(),
            saving: false,
            refresh: None,
            review: comparison_view::State::default(),
        };
        let old = task(20);
        let cancel = old.cancel.clone();
        files.preview.as_mut().unwrap().comparison = Some(old);
        assert!(!files.preview.as_ref().unwrap().editable());
        files.dismiss_comparison(serial, 20);
        assert!(cancel.is_cancelled());
        assert!(files.preview.as_ref().unwrap().editable());
        files.preview.as_mut().unwrap().comparison = Some(task(21));
        assert!(
            files
                .begin_comparison_refresh(serial, ComparisonRead::Again(21))
                .is_none()
        );
        files.finish_comparison(serial, 20, Err("old reply".into()));
        assert!(files.preview.as_ref().unwrap().comparing());
        files.finish_comparison(
            serial,
            21,
            Ok(ComparisonOutput::Text(ComparedText::new(
                Arc::from("remote text\n"),
                "new local\n".into(),
            ))),
        );
        assert!(!files.preview.as_ref().unwrap().comparing());
        assert!(
            files
                .begin_comparison_refresh(serial, ComparisonRead::Again(21))
                .is_none()
        );
        files.dismiss_comparison(serial, 21);
        assert_eq!(files.ready_preview(serial).unwrap().1, "remote text\n");
    }

    #[test]
    fn comparison_analysis_never_falls_back_to_raw_contents_or_a_retired_page() {
        let (mut files, entry) = selected(ListedKind::Known(EntryKind::File));
        let (serial, _) = files
            .begin_preview(FileTarget::Listed(entry), PreviewKind::Text(None))
            .unwrap();
        files.finish_preview(serial, Ok(json!({"text":"secret raw file"})));
        let preview = files.preview.as_mut().unwrap();
        preview.comparison = Some(Comparison {
            id: 42,
            files: ComparisonFiles::Remote {
                reference: "/secret-before".into(),
                current: "/secret-after".into(),
            },
            result: None,
            cancel: TransferCancel::default(),
            saving: false,
            refresh: None,
            review: Default::default(),
        });
        assert!(preview.analysis_text().is_none());
        let result = ComparedText::new("secret old\n".into(), "visible\n".into());
        files.finish_comparison(serial, 42, Ok(ComparisonOutput::Text(result)));
        let retired = files.preview.as_ref().unwrap().view.revision.clone();
        files.review_comparison(
            serial,
            42,
            comparison_view::Action::Filter("visible".into()),
        );
        assert!(
            files
                .take_text_review(serial, &retired, true, ReviewChoice::Ask, None)
                .is_none()
        );
        let preview = files.preview.as_mut().unwrap();
        let text = preview.analysis_text().unwrap();
        assert!(text.contains("+ Current line 1") && text.contains("visible"));
        assert!(!text.contains("secret"));
        preview.comparison.as_mut().unwrap().refresh = Some(Refresh::Keep);
        assert!(preview.analysis_text().is_none());
        let comparison = preview.comparison.as_mut().unwrap();
        comparison.refresh = None;
        comparison.saving = true;
        assert!(preview.analysis_text().is_none());
    }

    #[test]
    fn a_reread_ignores_old_markdown_work_even_when_a_new_parse_is_pending() {
        let stale = Arc::new(());
        let current = Arc::new(());
        let mut markdown = markdown::Preview::default();
        markdown.parsing = Some(current.clone());
        assert!(!markdown.finish_parse(&stale, Err("first read".into())));
        assert!(markdown.result.is_none());
        assert!(markdown.finish_parse(&current, Err("new read".into())));
        assert!(markdown.parsing.is_none());
        assert!(!markdown.finish_parse(&current, Err("duplicate".into())));
        assert_eq!(
            markdown.result.as_ref().unwrap().as_ref().err().unwrap(),
            "new read"
        );
    }

    #[test]
    fn visiting_a_filtered_change_restores_both_the_diff_and_the_prior_find() {
        use crate::app::text_diff::ChangePosition::Context;
        use comparison_view::Action;

        let (mut files, entry) = selected(ListedKind::Known(EntryKind::File));
        let (serial, _) = files
            .begin_preview(FileTarget::Listed(entry), PreviewKind::Text(None))
            .unwrap();
        let current = "same\r\nnew\n";
        files.finish_preview(serial, Ok(json!({"text": current})));
        files.preview.as_mut().unwrap().text_match = Some(MatchPreview {
            lines: (1..=2)
                .map(|n| FileTextMatch::at_line(current, NonZeroUsize::new(n).unwrap()).unwrap())
                .collect(),
            selected: 1,
        });
        files.find_in_preview(serial, ":1".into());
        let mut diff = Comparison::new(
            12,
            ComparisonFiles::Remote {
                reference: "a".into(),
                current: "b".into(),
            },
        );
        diff.result = Some(Ok(ComparisonOutput::Text(ComparedText::new(
            Arc::from("same\r\nold\n"),
            current.into(),
        ))));
        diff.review.position = Context(0);
        assert_eq!(diff.source_line(), None); // Removed from the reference.
        files.preview.as_mut().unwrap().comparison = Some(diff);
        let revision = |f: &FileDrawer| f.preview.as_ref().unwrap().view.revision.clone();
        let stale = revision(&files);
        files.review_comparison(serial, 12, Action::Filter("new".into()));
        files.review_comparison(serial, 12, Action::Go(1, Context(0)));
        files.toggle_comparison_source(serial, &stale);
        assert!(files.preview.as_ref().unwrap().comparison.is_some());
        let jump = revision(&files);
        files.toggle_comparison_source(serial, &jump);
        let preview = files.preview.as_ref().unwrap();
        assert_eq!(preview.selected_line(), NonZeroUsize::new(2));
        assert!(preview.source_visit.is_some());
        assert!(!files.can_compare_local(serial));
        assert!(
            files
                .begin_comparison_refresh(serial, ComparisonRead::Check(revision(&files)))
                .is_none()
        );
        files.toggle_comparison_source(serial, &jump);
        assert!(files.preview.as_ref().unwrap().source_visit.is_some());
        files.find_in_preview(serial, String::new());
        files.move_preview_match(serial, false);
        assert!(files.preview.as_ref().unwrap().current_matches().is_none());
        files.find_in_preview(serial, "same".into());
        files.toggle_comparison_source(serial, &revision(&files));
        files.review_comparison(serial, 12, Action::Filter(String::new()));
        files.dismiss_comparison(serial, 12);
        files.show_full_preview(serial, true);
        assert!(!files.preview.as_ref().unwrap().full_text);
        let restored = files.preview.as_ref().unwrap().comparison.as_ref().unwrap();
        assert_ne!(restored.id, 12);
        assert_eq!(restored.review.position, Context(0));
        assert_eq!(restored.source_line(), NonZeroUsize::new(2));
        files.dismiss_comparison(serial, restored.id);
        assert_eq!(
            files.preview.as_ref().unwrap().selected_line(),
            NonZeroUsize::new(1)
        );
        files.find_in_preview(serial, String::new());
        assert_eq!(
            files.preview.as_ref().unwrap().selected_line(),
            NonZeroUsize::new(2)
        );
    }

    #[test]
    fn only_offer_local_diff_jumps_for_unambiguous_remote_lines() {
        use crate::app::text_diff::ChangePosition::Context;
        let mut diff = Comparison::new(
            9,
            ComparisonFiles::Local {
                name: "disk".into(),
                remote: "host".into(),
            },
        );
        for (before, after, line) in [
            ("same\r\nold\n", "same\r\nnew\n", NonZeroUsize::new(2)),
            ("same\rold\n", "same\rnew\n", None),
        ] {
            diff.result = Some(Ok(ComparisonOutput::Text(ComparedText::new(
                Arc::from(before),
                after.into(),
            ))));
            diff.review.position = Context(0);
            assert_eq!(diff.source_line(), line);
            diff.review.position = Context(1);
            assert_eq!(diff.source_line(), None);
        }
    }

    #[test]
    fn checking_a_preview_rejects_stale_views_and_keeps_the_entire_baseline_across_retries() {
        let (mut files, entry) = selected(ListedKind::Known(EntryKind::File));
        let (serial, _) = files
            .begin_preview(FileTarget::Listed(entry), PreviewKind::Text(None))
            .unwrap();
        let original = "\u{feff}first\r\nsecond\nthird";
        files.finish_preview(serial, Ok(json!({"text": original})));
        let check = |files: &FileDrawer| {
            ComparisonRead::Check(files.preview.as_ref().unwrap().view.revision.clone())
        };
        let stale = check(&files);
        files.find_in_preview(serial, ":2".into());
        assert!(files.begin_comparison_refresh(serial, stale).is_none());
        let first = check(&files);
        let (attempt, _) = files
            .begin_comparison_refresh(serial, first.clone())
            .unwrap();
        assert!(
            files
                .begin_comparison_refresh(serial, first.clone())
                .is_none()
        );
        files.finish_comparison(serial, attempt, Err("unreadable".into()));
        let (preview, text) = files.ready_preview(serial).unwrap();
        assert!(preview.editable());
        assert_eq!(preview.selected_line().unwrap().get(), 2);
        assert_eq!(text, original);
        assert!(files.begin_comparison_refresh(serial, first).is_none());

        let (retry, _) = files
            .begin_comparison_refresh(serial, check(&files))
            .unwrap();
        let reference = |files: &FileDrawer| {
            files
                .preview
                .as_ref()
                .unwrap()
                .comparison
                .as_ref()
                .unwrap()
                .captured_reference()
                .unwrap()
                .clone()
        };
        let before = reference(&files);
        assert_eq!(&*before, original);
        let complete = |files: &mut FileDrawer, id, text: &str| {
            files.finish_comparison(
                serial,
                id,
                Ok(ComparisonOutput::Text(ComparedText::new(
                    before.clone(),
                    text.into(),
                ))),
            );
        };
        complete(&mut files, attempt, "wrong");
        assert_eq!(files.ready_preview(serial).unwrap().1, original);
        complete(&mut files, retry, "new");
        let (next, _) = files
            .begin_comparison_refresh(serial, ComparisonRead::Again(retry))
            .unwrap();
        assert!(Arc::ptr_eq(&before, &reference(&files)));
        complete(&mut files, next, "newer");
        files.dismiss_comparison(serial, next);
        assert_eq!(files.ready_preview(serial).unwrap().1, "newer");
    }

    #[test]
    fn local_draft_uses_the_right_side_and_keeps_the_left_for_conflict_checks() {
        let (mut files, entry) = selected(ListedKind::Known(EntryKind::File));
        let (serial, _) = files
            .begin_preview(FileTarget::Listed(entry), PreviewKind::Text(None))
            .unwrap();
        let local = "\u{feff}new\r\n雪\nend\r";
        let remote = "remote\r\n";
        files.finish_preview(serial, Ok(json!({"text": remote})));
        let pending = || {
            Some(Comparison::new(
                21,
                ComparisonFiles::Local {
                    name: "good.cfg".into(),
                    remote: "/target.cfg".into(),
                },
            ))
        };
        for (before, after) in [(remote, remote), ("stale", local)] {
            files.preview.as_mut().unwrap().comparison = pending();
            assert!(files.comparison_draft(serial, 21).is_none());
            files.finish_comparison(
                serial,
                21,
                Ok(ComparisonOutput::Text(ComparedText::new(
                    Arc::from(before),
                    after.into(),
                ))),
            );
            assert!(files.comparison_draft(serial, 21).is_none());
        }
        files.preview.as_mut().unwrap().comparison = pending();
        files.finish_comparison(
            serial,
            21,
            Ok(ComparisonOutput::Text(ComparedText::new(
                Arc::from(remote),
                local.into(),
            ))),
        );
        assert!(files.comparison_draft(serial + 1, 21).is_none());
        assert!(files.comparison_draft(serial, 20).is_none());
        let draft = files.comparison_draft(serial, 21).unwrap();
        assert_eq!((draft.text, draft.original), (local, remote));
        assert_eq!(draft.label, "Use local file as draft");
        assert!(draft.status().contains("From  good.cfg\nTo  /target.cfg"));
        files.open = false;
        assert!(files.comparison_draft(serial, 21).is_none());
    }

    #[test]
    fn compare_since_last_read_advances_only_on_success_and_rejects_late_results() {
        let (mut files, entry) = selected(ListedKind::Known(EntryKind::File));
        let (serial, _) = files
            .begin_preview(FileTarget::Listed(entry), PreviewKind::Text(None))
            .unwrap();
        files.finish_preview(serial, Ok(json!({"text": "first"})));
        let revision = files.preview.as_ref().unwrap().view.revision.clone();
        let (first, _) = files
            .begin_comparison_refresh(serial, ComparisonRead::Check(revision))
            .unwrap();
        let finish = |f: &mut FileDrawer, id, current: &str| {
            let before = f
                .preview
                .as_ref()
                .unwrap()
                .comparison
                .as_ref()
                .unwrap()
                .pending_reference()
                .unwrap()
                .clone();
            f.finish_comparison(
                serial,
                id,
                Ok(ComparisonOutput::Text(ComparedText::new(
                    before,
                    current.into(),
                ))),
            );
        };
        let baseline = |f: &FileDrawer| {
            f.preview
                .as_ref()
                .unwrap()
                .comparison
                .as_ref()
                .unwrap()
                .captured_reference()
                .unwrap()
                .clone()
        };
        finish(&mut files, first, "second");
        let draft = files.comparison_draft(serial, first).unwrap();
        assert_eq!((draft.text, draft.original), ("first", "second"));
        assert_eq!(draft.label, "Use baseline as draft");
        let (missing, _) = files
            .begin_comparison_refresh(serial, ComparisonRead::SinceLastRead(first))
            .unwrap();
        assert!(files.comparison_draft(serial, missing).is_none());
        files.finish_comparison(serial, missing, Err("file missing".into()));
        assert_eq!(baseline(&files).as_ref(), "first");
        assert_eq!(files.ready_preview(serial).unwrap().1, "second");
        assert!(
            files
                .begin_comparison_refresh(serial, ComparisonRead::SinceLastRead(first))
                .is_none()
        );
        let (retry, _) = files
            .begin_comparison_refresh(serial, ComparisonRead::SinceLastRead(missing))
            .unwrap();
        finish(&mut files, missing, "late");
        assert_eq!(baseline(&files).as_ref(), "first");
        finish(&mut files, retry, "third");
        assert!(files.comparison_draft(serial, missing).is_none());
        let draft = files.comparison_draft(serial, retry).unwrap();
        assert_eq!((draft.text, draft.original), ("second", "third"));
        assert_eq!(baseline(&files).as_ref(), "second");
        let (again, _) = files
            .begin_comparison_refresh(serial, ComparisonRead::Again(retry))
            .unwrap();
        finish(&mut files, again, "second");
        assert_eq!(baseline(&files).as_ref(), "second");
        assert!(
            files
                .begin_comparison_refresh(serial, ComparisonRead::SinceLastRead(again))
                .is_none()
        );
    }

    #[test]
    fn refreshing_a_reference_updates_the_preview_only_for_the_active_successful_attempt() {
        let (mut files, entry) = selected(ListedKind::Known(EntryKind::File));
        let (serial, _) = files
            .begin_preview(FileTarget::Listed(entry), PreviewKind::Text(None))
            .unwrap();
        files.finish_preview(serial, Ok(json!({"text":"old"})));
        let before: Arc<str> = Arc::from("captured");
        let output =
            |after: &str| ComparisonOutput::Text(ComparedText::new(before.clone(), after.into()));
        files.preview.as_mut().unwrap().comparison = Some(Comparison {
            id: 12,
            files: ComparisonFiles::Remote {
                reference: "source".into(),
                current: "target".into(),
            },
            result: Some(Ok(output("old"))),
            cancel: TransferCancel::default(),
            saving: true,
            refresh: None,
            review: comparison_view::State::default(),
        });
        assert!(
            files
                .begin_comparison_refresh(serial, ComparisonRead::Again(12))
                .is_none()
        );
        files
            .preview
            .as_mut()
            .unwrap()
            .comparison
            .as_mut()
            .unwrap()
            .saving = false;
        assert!(
            files
                .begin_comparison_refresh(serial, ComparisonRead::Again(11))
                .is_none()
        );
        use crate::app::text_diff::ChangePosition;
        let position = |files: &FileDrawer| {
            files
                .preview
                .as_ref()
                .unwrap()
                .comparison
                .as_ref()
                .unwrap()
                .review
                .position
        };
        let go = |i| comparison_view::Action::Go(0, ChangePosition::Context(i));
        files.review_comparison(serial, 11, go(1));
        files.review_comparison(serial, 12, go(2));
        assert_eq!(position(&files), ChangePosition::FIRST);
        files.review_comparison(serial, 12, go(1));
        assert_eq!(position(&files), ChangePosition::Context(1));
        let (failed, operation) = files
            .begin_comparison_refresh(serial, ComparisonRead::Again(12))
            .unwrap();
        assert!(
            matches!(operation, Operation::PreviewText { path } if path == "/srv/雪/résumé 100% [pilot].txt")
        );
        assert!(!files.can_compare_local(serial));
        assert!(
            files
                .begin_comparison_refresh(serial, ComparisonRead::Again(failed))
                .is_none()
        );
        files.finish_comparison(serial, failed, Err("unreadable".into()));
        assert_eq!(position(&files), ChangePosition::Context(1));
        let (preview, current) = files.ready_preview(serial).unwrap();
        assert_eq!(current, "old");
        assert!(preview.status.as_ref().unwrap().contains("unreadable"));
        let (second, _) = files
            .begin_comparison_refresh(serial, ComparisonRead::Again(failed))
            .unwrap();
        files.finish_comparison(serial, failed, Ok(output("stale")));
        assert_eq!(files.ready_preview(serial).unwrap().1, "old");
        files.finish_comparison(serial, second, Ok(output("updated")));
        assert_eq!(position(&files), ChangePosition::FIRST);
        let (preview, current) = files.ready_preview(serial).unwrap();
        assert_eq!(current, "updated");
        assert!(preview.status.is_none());
        assert!(Arc::ptr_eq(
            preview
                .comparison
                .as_ref()
                .unwrap()
                .captured_reference()
                .unwrap(),
            &before
        ));
        let (last, _) = files
            .begin_comparison_refresh(serial, ComparisonRead::Again(second))
            .unwrap();
        let cancel = files.comparison_cancel().unwrap();
        files.dismiss_comparison(serial, last);
        assert!(cancel.is_cancelled());
        files.finish_comparison(serial, last, Ok(output("late")));
        assert_eq!(files.ready_preview(serial).unwrap().1, "updated");
        assert!(files.ready_preview(serial).unwrap().0.editable());
    }

    #[test]
    fn comparison_draft_requires_the_same_capture_and_keeps_the_literal_remote_path() {
        let (mut files, entry) = selected(ListedKind::Known(EntryKind::File));
        let (serial, _) = files
            .begin_preview(FileTarget::Listed(entry), PreviewKind::Text(None))
            .unwrap();
        files.finish_preview(serial, Ok(json!({"text":"pinned"})));
        let peer = serde_json::from_value(json!({
            "host":"before.test", "port":22, "user":"ops", "fingerprint":"SHA256:test"
        }))
        .unwrap();
        let make = || Arc::new(files.make_window_reference(serial, &peer).unwrap());
        let original = make();
        let later = make();
        let draft = original.comparison();
        let reference = draft.reference(Some(&original)).unwrap().unwrap();
        assert_eq!(reference.path, "/srv/雪/résumé 100% [pilot].txt");
        assert!(draft.reference(None).is_err());
        assert!(draft.reference(Some(&later)).is_err());
        assert!(
            DocumentView::File
                .reference(Some(&later))
                .unwrap()
                .is_none()
        );
        assert!(DocumentView::Log.reference(None).unwrap().is_none());
    }

    #[test]
    fn clear_from_preview_requires_both_the_current_dialog_and_reference() {
        let (mut files, entry) = selected(ListedKind::Known(EntryKind::File));
        let (first, _) = files
            .begin_preview(FileTarget::Listed(entry.clone()), PreviewKind::Text(None))
            .unwrap();
        files.finish_preview(first, Ok(json!({"text":"original"})));
        files.set_reference(first);
        let id = files.reference_id().unwrap();
        let (second, _) = files
            .begin_preview(FileTarget::Listed(entry), PreviewKind::Text(None))
            .unwrap();
        files.finish_preview(second, Ok(json!({"text":"updated"})));
        files.clear_reference(id, None);
        files.clear_reference(id, Some(first));
        files.clear_reference(id + 1, Some(second));
        assert_eq!(files.reference_id(), Some(id));
        files.clear_reference(id, Some(second));
        assert_eq!(files.reference_id(), None);
        assert_eq!(files.ready_preview(second).unwrap().1, "updated");
    }

    #[test]
    fn pinned_reference_outlives_navigation_and_is_cleared_by_reconnect() {
        let (mut files, entry) = selected(ListedKind::Known(EntryKind::File));
        let (serial, _) = files
            .begin_preview(FileTarget::Listed(entry), PreviewKind::Text(None))
            .unwrap();
        files.finish_preview(serial, Ok(json!({"text":"before\r\n"})));
        files.set_reference(serial + 1);
        assert!(files.reference_id().is_none());
        files.set_reference(serial);
        let id = files.reference_id().unwrap();
        assert!(!files.entry_dialog_open());
        assert_eq!(&*files.text_reference.as_ref().unwrap().text, "before\r\n");
        assert_eq!(
            files.text_reference.as_ref().unwrap().path,
            "/srv/雪/résumé 100% [pilot].txt",
        );

        files.accept_listing(None, "/elsewhere".into(), Vec::new());
        files.clear_reference(id + 1, None);
        assert_eq!(files.reference_id(), Some(id));
        files.close();
        assert_eq!(files.reference_id(), Some(id));
        files.open = true;
        files.clear_reference(id, None);
        assert!(files.reference_id().is_none());

        files.text_reference = Some(TextReference {
            id,
            path: "/old".into(),
            text: "stale".into(),
        });
        files.observe_connection(files.generation + 1);
        assert!(files.reference_id().is_none());
    }

    #[test]
    fn byte_preview_pin_rechecks_the_visible_page_and_reference_before_changing_them() {
        let (mut files, entry) = selected(ListedKind::Known(EntryKind::File));
        let (serial, _) = files
            .begin_preview(FileTarget::Listed(entry), PreviewKind::Bytes)
            .unwrap();
        let page = || Ok(json!({"offset":0,"file_size":2,"bytes":[0,255]}));
        files.finish_preview(serial, page());
        let peer = serde_json::from_value(json!({
            "host":"source.test", "port":22, "user":"ops", "fingerprint":"SHA256:test"
        }))
        .unwrap();
        let revision =
            |files: &FileDrawer| Arc::downgrade(&files.preview.as_ref().unwrap().view.revision);
        let mut pin = None;
        let stale = revision(&files);
        assert!(files.byte_action(serial, ByteAction::Refresh).is_some());
        files.finish_preview(serial, page());
        files.edit_byte_pin(serial, &stale, BytePinEdit::Pin, &peer, &mut pin);
        assert!(pin.is_none());
        files.edit_byte_pin(serial, &revision(&files), BytePinEdit::Pin, &peer, &mut pin);
        let id = pin.as_ref().unwrap().id;
        files.edit_byte_pin(
            serial,
            &revision(&files),
            BytePinEdit::Clear(id + 1),
            &peer,
            &mut pin,
        );
        assert_eq!(pin.as_ref().unwrap().id, id);
        files.edit_byte_pin(
            serial,
            &revision(&files),
            BytePinEdit::Compare(id),
            &peer,
            &mut pin,
        );
        assert!(files.byte_action(serial, ByteAction::Refresh).is_none());
        files.edit_byte_pin(
            serial,
            &revision(&files),
            BytePinEdit::Back,
            &peer,
            &mut pin,
        );
        files.edit_byte_pin(
            serial,
            &revision(&files),
            BytePinEdit::Clear(id),
            &peer,
            &mut pin,
        );
        assert!(pin.is_none());
        assert!(files.byte_action(serial, ByteAction::Refresh).is_some());
    }

    #[test]
    fn byte_preview_rejects_stale_requests_and_retains_last_successful_read() {
        let (mut files, entry) = selected(ListedKind::Known(EntryKind::File));
        let (serial, operation) = files
            .begin_preview(FileTarget::Listed(entry), PreviewKind::Bytes)
            .unwrap();
        assert!(matches!(
            operation,
            Operation::PreviewBytes {
                offset: Some(0),
                ..
            }
        ));
        files.finish_preview(
            serial,
            Ok(json!({"offset":0,"file_size":512,"bytes":vec![0;256]})),
        );
        assert_eq!(files.byte_preview_serial(), Some(serial));
        assert!(files.byte_action(serial + 1, ByteAction::Next).is_none());
        assert!(matches!(
            files.byte_action(serial, ByteAction::Next),
            Some(Operation::PreviewBytes {
                offset: Some(256),
                ..
            })
        ));
        assert!(files.byte_action(serial, ByteAction::First).is_none());
        files.finish_preview(serial, Err("File changed".into()));
        let preview = files.preview.as_ref().unwrap();
        assert!(preview.status.as_ref().unwrap().contains("File changed"));
        assert!(matches!(preview.content, Contents::Bytes(_)));
        assert!(!preview.editable() && preview.analysis_text().is_none());
        assert!(matches!(
            files.byte_action(serial, ByteAction::Refresh),
            Some(Operation::PreviewBytes {
                offset: Some(0),
                ..
            })
        ));
        files.close_preview(serial);
        files.finish_preview(serial, Ok(json!({"offset":0,"file_size":0,"bytes":[]})));
        assert!(files.preview.is_none());
    }

    #[test]
    fn tail_refresh_stays_on_the_same_selection_and_keeps_the_last_good_read() {
        let (mut files, entry) = selected(ListedKind::Known(EntryKind::File));
        let (serial, operation) = files
            .begin_preview(FileTarget::Listed(entry), PreviewKind::Tail)
            .unwrap();
        let Operation::PreviewTail { path } = operation else {
            panic!("expected the tail operation");
        };
        assert!(files.begin_tail_refresh(serial, TailRead::Manual).is_none());
        files.finish_preview(
            serial,
            Ok(json!({"text":"old", "file_size":3, "omitted_prefix":false})),
        );
        assert!(
            files
                .begin_tail_refresh(serial + 1, TailRead::Manual)
                .is_none()
        );
        assert!(matches!(
            files.begin_tail_refresh(serial, TailRead::Manual),
            Some(Operation::PreviewTail { path: target }) if target == path
        ));
        assert!(files.begin_tail_refresh(serial, TailRead::Manual).is_none());
        files.finish_preview(serial, Err("File unavailable".into()));
        let preview = files.preview.as_ref().unwrap();
        assert!(matches!(&preview.content, Contents::Tail(tail) if tail.text == "old"));
        assert!(
            preview
                .status
                .as_deref()
                .unwrap()
                .contains("File unavailable")
        );
        assert!(files.begin_tail_refresh(serial, TailRead::Manual).is_some());
        files.finish_preview(
            serial,
            Ok(json!({"text":"new", "file_size":3, "omitted_prefix":false})),
        );
        let preview = files.preview.as_ref().unwrap();
        assert!(matches!(&preview.content, Contents::Tail(tail) if tail.text == "new"));
        assert!(preview.status.is_none());
        files.close_preview(serial);
        assert!(files.begin_tail_refresh(serial, TailRead::Manual).is_none());
    }

    fn selected(kind: ListedKind) -> (FileDrawer, ListedEntry) {
        let name = "résumé 100% [pilot].txt";
        let folder = "/srv/雪";
        let mut files = FileDrawer {
            open: true,
            generation: 2,
            ..Default::default()
        };
        files.accept_listing(
            None,
            folder.into(),
            vec![Entry {
                name: name.into(),
                kind,
                mtime: None,
                size: None,
            }],
        );
        files.set_filter("résumé".into());
        files.selected = Some(name.into());
        let entry = ListedEntry {
            parent: folder.into(),
            name: name.into(),
            kind,
            revision: files.listing_revision,
        };
        (files, entry)
    }

    #[test]
    fn preview_keeps_exact_text_and_existing_listing_selection() {
        let (mut files, entry) = selected(ListedKind::Known(EntryKind::File));
        let (serial, request) = files
            .begin_preview(FileTarget::Listed(entry.clone()), PreviewKind::Text(None))
            .unwrap();
        assert!(
            matches!(request, Operation::PreviewText { path } if path == "/srv/雪/résumé 100% [pilot].txt")
        );
        assert!(files.entry_dialog_open());
        assert!(matches!(
            files.preview.as_ref().unwrap().content,
            Contents::Loading
        ));
        let original = "\u{feff}\tαβ ⛵\r\n\nlast line  ";
        files.finish_preview(serial, Ok(json!({"text":original})));
        assert!(
            matches!(&files.preview.as_ref().unwrap().content, Contents::Ready(text) if text == original)
        );
        files.close_preview(serial);
        assert!(!files.busy());
        assert!(files.check_selected(&entry).is_ok());
        assert_eq!(files.filter, "résumé");
        assert_eq!(files.status, "");
    }

    #[test]
    fn preview_refuses_nonfiles_and_stale_entries() {
        for kind in [
            ListedKind::Known(EntryKind::Directory),
            ListedKind::Known(EntryKind::Symlink),
            ListedKind::Missing,
            ListedKind::Unsupported,
        ] {
            let (mut files, entry) = selected(kind);
            assert!(
                files
                    .begin_preview(FileTarget::Listed(entry), PreviewKind::Text(None))
                    .is_err()
            );
            assert!(!files.entry_dialog_open());
        }
        let (mut files, entry) = selected(ListedKind::Known(EntryKind::File));
        files.listing_revision += 1;
        assert!(
            files
                .begin_preview(FileTarget::Listed(entry.clone()), PreviewKind::Text(None))
                .is_err()
        );
        files.listing_revision = entry.revision;
        files.selected = None;
        assert!(
            files
                .begin_preview(FileTarget::Listed(entry), PreviewKind::Text(None))
                .is_err()
        );
    }

    #[test]
    fn discarded_reads_cannot_reopen_or_replace_another_preview() {
        let (mut files, entry) = selected(ListedKind::Known(EntryKind::File));
        let (first, _) = files
            .begin_preview(FileTarget::Listed(entry.clone()), PreviewKind::Text(None))
            .unwrap();
        let cancellation = files.preview.as_ref().unwrap().cancel.clone();
        files.close_preview(first);
        assert!(cancellation.is_cancelled());
        let (second, _) = files
            .begin_preview(FileTarget::Listed(entry.clone()), PreviewKind::Text(None))
            .unwrap();
        files.close_preview(first);
        files.finish_preview(first, Ok(json!({"text":"wrong file"})));
        assert!(matches!(
            files.preview.as_ref().unwrap().content,
            Contents::Loading
        ));
        files.finish_preview(second, Err("Binary data".into()));
        assert!(
            matches!(&files.preview.as_ref().unwrap().content, Contents::Error(error) if error == "Binary data")
        );
        files.accept_listing(None, "/elsewhere".into(), vec![]);
        files.finish_preview(second, Ok(json!({"text":"late"})));
        assert!(files.preview.is_none());
        assert_eq!(files.directory.as_deref(), Some("/elsewhere"));

        let (mut files, entry) = selected(ListedKind::Known(EntryKind::File));
        let (serial, _) = files
            .begin_preview(FileTarget::Listed(entry), PreviewKind::Text(None))
            .unwrap();
        let cancellation = files.preview.as_ref().unwrap().cancel.clone();
        files.observe_connection(3);
        files.finish_preview(serial, Ok(json!({"text":"old peer"})));
        assert!(cancellation.is_cancelled());
        assert!(files.preview.is_none());
    }

    #[test]
    fn permission_edits_require_the_reviewed_entry_and_show_the_reported_mode() {
        let (mut drawer, entry) = selected(ListedKind::Known(EntryKind::File));
        let (serial, _) = drawer
            .begin_preview(FileTarget::Listed(entry), PreviewKind::Properties)
            .unwrap();
        drawer.finish_preview(
            serial,
            Ok(json!({"attrs":{"permissions":0o100640,"uid":1701,"gid":2048}})),
        );
        assert!(
            drawer
                .permissions_action(serial + 1, PermissionsAction::Edit)
                .is_none()
        );
        assert!(matches!(
            drawer.preview.as_ref().unwrap().permissions,
            Permissions::Ready(_)
        ));
        drawer.permissions_action(serial, PermissionsAction::Edit);
        for invalid in ["8", "0999", "0o700", "00000", "640"] {
            drawer.permissions_action(serial, PermissionsAction::Input(invalid.into()));
            assert!(
                drawer
                    .permissions_action(serial, PermissionsAction::Apply)
                    .is_none(),
                "{invalid}"
            );
        }
        drawer.permissions_action(serial, PermissionsAction::Input("4750".into()));
        let (mode, operation) = drawer
            .permissions_action(serial, PermissionsAction::Apply)
            .unwrap();
        assert_eq!(mode, 0o4750);
        assert!(
            matches!(operation, Operation::SetEntryPermissions { mode: 0o4750, review, .. } if review.mode() == 0o640)
        );
        assert!(
            drawer
                .permissions_action(serial, PermissionsAction::Apply)
                .is_none()
        );
        drawer.finish_permissions(
            serial,
            mode,
            Ok(json!({"attrs":{"permissions":0o100750,"uid":1701,"gid":2048}})),
        );
        let preview = drawer.preview.as_ref().unwrap();
        assert!(
            matches!(preview.permissions, Permissions::Ready(review) if review.mode() == 0o750)
        );
        assert_eq!(
            preview.status.as_deref(),
            Some("Server reports mode 0750 after applying 4750")
        );
    }

    #[test]
    fn opening_a_link_uses_the_current_properties_and_keeps_them_on_error() {
        let (mut drawer, entry) = selected(ListedKind::Known(EntryKind::Symlink));
        let (serial, _) = drawer
            .begin_preview(FileTarget::Listed(entry), PreviewKind::Properties)
            .unwrap();
        drawer.finish_preview(
            serial,
            Ok(json!({"attrs":{"permissions":0o120777},"target":"../payload $now.txt"})),
        );
        assert!(drawer.begin_link_target(serial + 1).is_none());
        assert!(matches!(
            drawer.begin_link_target(serial),
            Some(Operation::OpenLinkTarget { expected_target, .. }) if expected_target == "../payload $now.txt"
        ));
        assert!(drawer.opening_link_target(serial));
        assert!(drawer.begin_link_target(serial).is_none());
        drawer.link_target_error(serial, "Missing target".into());
        let preview = drawer.preview.as_ref().unwrap();
        assert!(!preview.opening_link);
        assert!(
            matches!(&preview.content, Contents::Ready(text) if text.contains("../payload $now.txt"))
        );
        assert_eq!(
            preview.status.as_deref(),
            Some("Could not open link target. Missing target")
        );
        drawer.close_preview(serial);
        assert!(!drawer.opening_link_target(serial));
    }

    #[test]
    fn properties_accept_all_listed_types_and_never_offer_an_editable_document() {
        for kind in [
            ListedKind::Known(EntryKind::File),
            ListedKind::Known(EntryKind::Directory),
            ListedKind::Known(EntryKind::Symlink),
            ListedKind::Unsupported,
            ListedKind::Missing,
        ] {
            let (mut files, entry) = selected(kind);
            let (serial, request) = files
                .begin_preview(FileTarget::Listed(entry.clone()), PreviewKind::Properties)
                .unwrap();
            assert!(
                matches!(request, Operation::EntryProperties { path } if path == "/srv/雪/résumé 100% [pilot].txt")
            );
            files.finish_preview(serial, Ok(json!({"attrs":{"size":17}})));
            let details = files.preview.as_ref().unwrap();
            assert!(matches!(&details.content, Contents::Ready(text) if text.contains("17 bytes")));
            assert!(!details.editable());
            files.start_editor(serial, None);
            assert!(files.editor.is_none());
            assert!(files.entry_dialog_open());
            files.close_preview(serial);
            assert!(!files.busy());
            assert!(files.check_selected(&entry).is_ok());
        }
    }

    #[test]
    fn stale_properties_callbacks_cannot_replace_or_close_a_text_preview() {
        let (mut files, entry) = selected(ListedKind::Known(EntryKind::File));
        let (details, _) = files
            .begin_preview(FileTarget::Listed(entry.clone()), PreviewKind::Properties)
            .unwrap();
        let cancel = files.preview.as_ref().unwrap().cancel.clone();
        files.close_preview(details);
        assert!(cancel.is_cancelled());
        let (text, _) = files
            .begin_preview(FileTarget::Listed(entry.clone()), PreviewKind::Text(None))
            .unwrap();
        files.finish_preview(details, Ok(json!({"attrs":{"size":0}})));
        files.close_preview(details);
        assert!(matches!(
            files.preview.as_ref().unwrap().content,
            Contents::Loading
        ));
        files.finish_preview(text, Ok(json!({"text":"actual file"})));
        assert!(files.preview.as_ref().unwrap().editable());
        files.close_preview(text);

        let (details, _) = files
            .begin_preview(FileTarget::Listed(entry.clone()), PreviewKind::Properties)
            .unwrap();
        let cancel = files.preview.as_ref().unwrap().cancel.clone();
        files.listing_revision += 1;
        files.finish_preview(details, Ok(json!({"attrs":{}})));
        assert!(cancel.is_cancelled());
        assert!(files.preview.is_none());
        assert!(
            files
                .begin_preview(FileTarget::Listed(entry), PreviewKind::Properties)
                .is_err()
        );
    }
}
