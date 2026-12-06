use super::*;

pub(super) fn live_source(session: &Session) -> Option<(Connection, String)> {
    let generation = session.health_connection_generation()?;
    let link = session.ssh_connection_at(generation)?;
    let (host, user, port, _) = link.verified_endpoint();
    Some((
        Connection {
            pane: session.pane_id,
            generation,
        },
        diagnostics::ssh_endpoint(user, host, port),
    ))
}

pub(super) fn preferred(pinned: Option<Connection>, app: &TerminalApp) -> Option<Connection> {
    pinned.or_else(|| {
        app.triage_session()
            .and_then(live_source)
            .map(|(connection, _)| connection)
    })
}

pub(super) fn choices<T>(
    app: &TerminalApp,
    mut request: impl FnMut(Connection, &str) -> Option<T>,
) -> Vec<(String, T)> {
    app.tabs
        .entries()
        .iter()
        .filter_map(|entry| {
            let Page::Terminal(tab) = &entry.value.page else {
                return None;
            };
            let (source, endpoint) = live_source(&tab.session)?;
            let request = request(source, &endpoint)?;
            let label = format!("{} · pane {}", safe_text(&entry.value.label), source.pane);
            Some((label, request))
        })
        .collect()
}

pub(super) fn picker<T: Clone + 'static>(
    name: &'static str,
    choices: Vec<(String, T)>,
    selected: Option<usize>,
    enabled: bool,
    select: impl Fn(T) -> Message + 'static,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    if choices.is_empty() {
        return View::empty();
    }
    let (labels, requests): (Vec<_>, Vec<_>) = choices.into_iter().unzip();
    ComboBox::new()
        .automation_name(name)
        .placeholder_text("Choose an SSH pane")
        .selected_index(selected)
        .items_source(labels)
        .is_enabled(enabled)
        .on_selection_changed(ctx.callback(move |index: Option<usize>| {
            index
                .filter(|&index| Some(index) != selected)
                .and_then(|index| requests.get(index))
                .cloned()
                .map_or(Message::ControlIdle, &select)
        }))
        .into()
}
