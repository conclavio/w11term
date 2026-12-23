use super::*;
use directory_split::DirectorySource;
use w11term::events::Events;

// Pin the starting pane and its configured address when the user selects
// the scope. Edits and refreshes may change the set of peers, never the key.
#[derive(PartialEq, Eq)]
pub(super) struct Origin {
    pane: u64,
    generation: u64,
    address: DirectorySource,
}

impl Origin {
    pub(super) fn capture(tab: &AppTab) -> Option<Self> {
        let Page::Terminal(live) = &tab.page else {
            return None;
        };
        let address @ DirectorySource::Ssh { .. } = DirectorySource::from_source(&live.source)?
        else {
            return None;
        };
        Some(Self {
            pane: live.session.pane_id,
            generation: live.session.frames.load().connection_generation,
            address,
        })
    }
}

struct SessionWatch {
    frames: FrameStore,
    events: Events,
    generation: u64,
    live: bool,
}

impl SessionWatch {
    fn capture(pane: &SearchPane) -> Self {
        Self {
            frames: pane.source.frames.clone(),
            events: pane.events.clone(),
            generation: pane.source.frames.load().connection_generation,
            live: pane.events.shell_generation().is_some(),
        }
    }

    fn unchanged(&self) -> bool {
        // A new shell stream can start before its first frame arrives.
        // A stopped pane can still have searchable retained output.
        self.frames.load().connection_generation == self.generation
            && self.events.shell_generation() == self.live.then_some(self.generation)
    }
}

pub(super) struct Panes {
    origin: Arc<Origin>,
    sessions: BTreeMap<u64, SessionWatch>,
}

impl Panes {
    pub(super) fn capture(app: &TerminalApp, origin: Arc<Origin>) -> Self {
        let local = app.pane_search_entries();
        let siblings = app.sibling_pane_search_entries();
        Self::from_entries(
            origin,
            local
                .iter()
                .chain(siblings.iter().flat_map(|w| w.entries.iter())),
        )
    }

    fn from_entries<'a>(
        origin: Arc<Origin>,
        entries: impl Iterator<Item = &'a SearchPane>,
    ) -> Self {
        let sessions = entries
            .filter(|pane| pane.directory_source.as_ref() == Some(&origin.address))
            .map(|pane| (pane.pane(), SessionWatch::capture(pane)))
            .collect();
        Self { origin, sessions }
    }

    pub(super) fn includes(&self, pane: u64) -> bool {
        self.sessions
            .get(&self.origin.pane)
            .is_some_and(|start| start.generation == self.origin.generation && start.unchanged())
            && (pane == self.origin.pane
                || self
                    .sessions
                    .get(&pane)
                    .is_some_and(SessionWatch::unchanged))
    }

    // Check the destination window's live source as well as the original
    // registry snapshot before and after the worker reveals the match.
    pub(super) fn matches_target(&self, pane: u64, source: &Source, generation: u64) -> bool {
        self.sessions
            .get(&pane)
            .is_some_and(|watch| watch.generation == generation)
            && DirectorySource::from_source(source).as_ref() == Some(&self.origin.address)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ssh(user: &str, host: &str, port: u16) -> Source {
        Source::Ssh(
            serde_json::from_value(serde_json::json!({
                "user": user, "host": host, "port": port, "auth": "none"
            }))
            .unwrap(),
        )
    }

    fn origin() -> Arc<Origin> {
        Arc::new(Origin {
            pane: 1,
            generation: 1,
            address: DirectorySource::from_source(&ssh("Dev", "BUILD.test", 2222)).unwrap(),
        })
    }

    fn entry(pane: u64, source: Source, profile: Option<&str>) -> SearchPane {
        let (tx, _) = mpsc::unbounded_channel();
        let terminal = w11term::terminal::create(Default::default(), tx);
        let mut frame = Snapshot::capture(&terminal, None, 1, 0, String::new(), 0);
        frame.connection_generation = pane;
        // Identical display strings must not put unrelated panes in scope.
        let mut choice =
            crate::app::pane_picker::tests::row(pane, "Build", "Build", "Dev@build.test:2222");
        choice.profile = profile.map(str::to_owned);
        SearchPane {
            shell: command_reference::pane_shell(Some(&source)),
            direct_ssh: matches!(source, Source::Ssh(_)),
            choice,
            source: PreviewSource {
                frames: FrameStore::new(frame),
                font_size: None,
                blocked: false,
                prompts: Default::default(),
            },
            events: Events::default(),
            directory_source: DirectorySource::from_source(&source),
        }
    }

    #[test]
    fn address_scope_matches_profiles_and_quick_connect_across_windows() {
        let entries = [
            entry(1, ssh("Dev", "BUILD.test", 2222), Some("Build")),
            entry(2, ssh("Dev", "build.TEST", 2222), Some("Other")),
            entry(3, ssh("Dev", "build.test", 2222), None),
            entry(4, ssh("dev", "build.test", 2222), Some("Build")),
            entry(5, ssh("Dev", "build.test", 22), Some("Build")),
            entry(6, ssh("Dev", "backup.test", 2222), Some("Build")),
            entry(7, Source::Demo, None),
        ];
        let range = SearchRange::Address(Arc::new(Panes::from_entries(origin(), entries.iter())));
        for pane in &entries {
            for local in [true, false] {
                assert_eq!(
                    range.includes(pane.pane(), local, 5, pane.choice.profile_key()),
                    pane.pane() <= 3
                );
            }
        }
    }

    #[test]
    fn address_results_recheck_the_endpoint_and_both_sessions_on_refresh_and_reveal() {
        let entries = [
            entry(1, ssh("Dev", "BUILD.test", 2222), None),
            entry(2, ssh("Dev", "build.test", 2222), Some("Build")),
        ];
        let pinned = origin();
        let refresh = || Panes::from_entries(pinned.clone(), entries.iter());
        let first = refresh();
        assert!(first.includes(2));
        assert!(first.matches_target(2, &ssh("Dev", "Build.test", 2222), 2));
        assert!(!first.matches_target(2, &ssh("Dev", "changed.test", 2222), 2));
        assert!(!first.matches_target(2, &ssh("Dev", "Build.test", 2222), 3));

        let replace = |pane: &SearchPane| {
            let frames = &pane.source.frames;
            let mut frame = (*frames.load()).clone();
            frame.connection_generation += 1;
            frames.publish(frame);
        };
        replace(&entries[1]);
        assert!(!first.includes(2));
        assert!(first.includes(1));
        let second = refresh();
        assert!(second.includes(2));
        replace(&entries[0]);
        assert!(!second.includes(2));
        assert!(!refresh().includes(2));
    }
}
