use super::*;
use crate::app::clipboard_paste::Origin;
use w11term::{sftp::ComparisonArchive, terminal};

/// A highlighted row can move between windows or be replaced as the filter changes.
/// Bind the button to both logins, independently of the row's current index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pair {
    active: Origin,
    target: Origin,
    window: Option<u64>,
}

struct Offered {
    pair: Pair,
    active: Arc<Snapshot>,
    selected: Arc<Snapshot>,
}

impl Offered {
    fn reader(
        self,
        before: String,
        after: String,
    ) -> impl FnOnce() -> anyhow::Result<ComparisonArchive> + Send + 'static {
        move || {
            let read = |frame: &Snapshot, name: &str| {
                let text = terminal::comparison_viewport(frame).map_err(anyhow::Error::msg)?;
                anyhow::ensure!(!text.is_empty(), "{name} has no visible text.");
                Ok::<_, anyhow::Error>(text)
            };
            ComparisonArchive::pane_text(
                (
                    format!("Reference · {before}"),
                    read(&self.active, &before)?,
                ),
                (format!("Current · {after}"), read(&self.selected, &after)?),
            )
        }
    }
}

impl Pair {
    // Resolve the original owners at refresh time. Keeping FrameStores in the
    // dialog would retain closed sessions and could silently return old text.
    pub(in crate::app) fn recapture(
        self,
        app: &TerminalApp,
    ) -> Option<impl FnOnce() -> anyhow::Result<ComparisonArchive> + Send + 'static> {
        if app.paste_origin()? != self.active {
            return None;
        }
        let local = |origin: Origin| {
            let id = app.tab_for_pane(origin.pane)?;
            let tab = app.tabs.get(id)?;
            let Page::Terminal(live) = &tab.page else {
                return None;
            };
            if app.tabs.group_id(id)? != origin.group || !live.find_available() {
                return None;
            }
            let name = tab
                .pane_name()
                .map_or(tab.label.as_str(), |name| name.as_str());
            Some((
                live.session.frames.load(),
                pane_text::pane_label(origin.pane, name),
            ))
        };
        let (active, before) = local(self.active)?;
        let (selected, after) = if let Some(window) = self.window {
            let owner = app
                .sibling_pane_search_entries()
                .into_iter()
                .find(|entry| entry.window == window)?;
            let target = owner.entries.iter().find(|entry| {
                entry.pane() == self.target.pane && entry.choice.group == self.target.group
            })?;
            if target.source.blocked || target.source.prompts.current().is_some() {
                return None;
            }
            let row = &target.choice;
            let name = row.pane_name.as_deref().unwrap_or(&row.label);
            (
                target.source.frames.load(),
                pane_text::pane_label(row.pane, name),
            )
        } else {
            local(self.target)?
        };
        if active.connection_generation != self.active.connection
            || selected.connection_generation != self.target.connection
            || active.prompt.is_some()
            || selected.prompt.is_some()
        {
            return None;
        }
        Some(
            Offered {
                pair: self,
                active,
                selected,
            }
            .reader(before, after),
        )
    }
}

impl Picker {
    fn comparison(&self, app: &TerminalApp) -> Option<Offered> {
        if self.mode != Mode::Focus || app.export.pending.is_some() || !app.can_open_window_dialog()
        {
            return None;
        }
        let row = self.matches.get(self.selected)?;
        let preview = self.preview.as_ref()?;
        let origin = app.paste_origin()?;
        if origin.pane == row.pane
            || preview.pane != row.pane
            || preview.source.blocked
            || preview.source.prompts.current().is_some()
        {
            return None;
        }
        let Page::Terminal(tab) = &app.tabs.active()?.page else {
            return None;
        };
        if !tab.find_available() {
            return None;
        }
        let active = tab.session.frames.load();
        let selected = preview.frame.borrow().clone();
        let latest = preview.source.frames.load();
        if active.connection_generation != origin.connection
            || active.prompt.is_some()
            || selected.connection_generation != latest.connection_generation
            || selected.prompt.is_some()
            || latest.prompt.is_some()
        {
            return None;
        }
        Some(Offered {
            pair: Pair {
                active: origin,
                target: Origin {
                    pane: row.pane,
                    group: row.group,
                    connection: selected.connection_generation,
                },
                window: row.window,
            },
            active,
            selected,
        })
    }

    pub(super) fn compare_button(&self, app: &TerminalApp, ctx: &ViewContext<TerminalApp>) -> View {
        if self.mode != Mode::Focus || app.paste_origin().is_none() {
            return View::empty();
        }
        let launch = self.launch.clone();
        let offered = self.comparison(app).map(|capture| capture.pair);
        let name = "Compare selected pane with active pane";
        title_tools::button(name)
            .grid_column(3)
            .width(32.0)
            .height(32.0)
            .is_enabled(offered.is_some())
            .on_click(ctx.callback(move |_| {
                offered.map_or(Message::ControlIdle, |pair| {
                    Message::PickerCompare(launch.clone(), pair)
                })
            }))
            .content(FontIcon::new().glyph("\u{e8ab}"))
            .tooltip_with(title_tools::below(if offered.is_some() {
                "Compare visible text with the active pane · Ctrl+Enter"
            } else {
                "Select a different terminal pane to compare its visible text"
            }))
    }
}

impl TerminalApp {
    pub(in crate::app) fn compare_picker_panes(
        &mut self,
        click: Option<(Arc<()>, Pair)>,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(picker) = &self.picker else { return };
        let Some(offer) = picker.comparison(self) else {
            return;
        };
        if click.is_some_and(|(launch, pair)| {
            !Arc::ptr_eq(&launch, &picker.launch) || pair != offer.pair
        }) {
            return;
        }
        // Retain the frames the user saw. Check that both panes still own those
        // sessions even if a directory change or reconnect has reranked the list.
        self.refresh_window_pane_search(ctx);
        let Some(picker) = &self.picker else { return };
        if picker
            .comparison(self)
            .is_none_or(|current| current.pair != offer.pair)
        {
            self.focus_picker_input(0, ctx);
            return;
        }
        let row = &picker.matches[picker.selected];
        let Some(tab) = self.tabs.active() else {
            return;
        };
        let name = tab
            .pane_name()
            .map_or(tab.label.as_str(), |name| name.as_str());
        let before = pane_text::pane_label(offer.pair.active.pane, name);
        let after = pane_text::pane_label(row.pane, row.pane_name.as_deref().unwrap_or(&row.label));
        self.close_picker(ctx);
        self.inspect_pane_text(Some(offer.pair), offer.reader(before, after), ctx);
    }
}
