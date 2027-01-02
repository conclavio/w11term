//! Leading filters shared by pane, tab and command searches.
use super::*;
use directory_split::{Directory, DirectorySource};
use w11term::events::Events;

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::app) struct Here {
    pub(in crate::app) login: bool,
    pub(in crate::app) address: bool,
    pub(in crate::app) folder: bool,
}

impl Here {
    pub(in crate::app) fn tabs(text: &str) -> Self {
        Self::parse(Mode::Commands(Search::Tabs), text).0
    }

    pub(super) fn parse(mode: Mode, text: &str) -> (Self, &str) {
        if matches!(
            mode,
            Mode::Focus | Mode::Destination { .. } | Mode::Commands(Search::Tabs)
        ) {
            Self::prefix(text)
        } else {
            (Self::default(), text)
        }
    }

    pub(in crate::app) fn command_query(text: &str, fuzzy: bool) -> (Self, &str) {
        let (scope, terms) = Self::prefix(text.trim());
        // The fuzzy parser already understands apostrophes. In literal
        // mode only quote reserved words, preserving shell syntax.
        if !fuzzy
            && let Some(literal) = terms.strip_prefix('\'')
            && Self::prefix(literal).0.active()
        {
            return (scope, literal);
        }
        (scope, terms)
    }

    fn prefix(mut text: &str) -> (Self, &str) {
        let mut scope = Self::default();
        loop {
            let start = text.trim_start();
            let (first, rest) = start.split_once(char::is_whitespace).unwrap_or((start, ""));
            if !scope.login && first.eq_ignore_ascii_case("ssh:here") {
                scope.login = true;
            } else if !scope.address && first.eq_ignore_ascii_case("addr:here") {
                scope.address = true;
            } else if !scope.folder && first.eq_ignore_ascii_case("cwd:here") {
                scope.folder = true;
            } else {
                break;
            }
            text = rest.trim_start();
        }
        (scope, text)
    }

    pub(super) fn active(self) -> bool {
        self.login || self.address || self.folder
    }

    pub(in crate::app) fn filter(self, app: &TerminalApp) -> Option<PaneFilter> {
        let mut filter = PaneFilter::default();
        if self.active() {
            let Page::Terminal(live) = &app.tabs.active()?.page else {
                return None;
            };
            if self.login {
                let link = live.session.ssh_connection()?;
                filter.login = Some(link.transport_changes().borrow().clone());
            }
            if self.address {
                let address @ DirectorySource::Ssh { .. } =
                    DirectorySource::from_source(&live.source)?
                else {
                    return None;
                };
                filter.address = Some(address);
            }
            if self.folder {
                filter.folder = Some(Folder::from_live(live)?);
            }
        }
        Some(filter)
    }
}

// A reconnect can leave the previous shell's last frame on screen.
fn current_report<'a>(frame: &'a Snapshot, events: &Events) -> Option<&'a Arc<str>> {
    let report = frame.reported_directory.as_ref()?;
    (events.shell_generation() == Some(frame.connection_generation)).then_some(report)
}

#[derive(Clone)]
pub(super) struct Folder {
    pub(super) source: DirectorySource,
    pub(super) path: Directory,
}

impl Folder {
    fn from_live(live: &LiveTab) -> Option<Self> {
        let source = DirectorySource::from_source(&live.source)?;
        let frame = live.session.frames.load();
        let path = source.decode(current_report(&frame, &live.session.events)?)?;
        Some(Self { source, path })
    }

    fn matches(&self, source: &DirectorySource, report: &str) -> bool {
        self.same_source(source)
            && source
                .decode(report)
                .is_some_and(|path| self.matches_path(&path))
    }

    fn same_source(&self, source: &DirectorySource) -> bool {
        match (&self.source, source) {
            (DirectorySource::Wsl(a), DirectorySource::Wsl(b)) => a.eq_ignore_ascii_case(b),
            _ => self.source == *source,
        }
    }

    fn matches_path(&self, path: &Directory) -> bool {
        // Compare decoded paths before any UI redaction or truncation. Never
        // resolve a shell-provided path on the client or start a WSL process.
        match (&self.path, path) {
            (Directory::Local(a), Directory::Local(b)) => {
                use std::os::windows::ffi::OsStrExt;
                use windows::Win32::Globalization::{CSTR_EQUAL, CompareStringOrdinal};
                let left: Vec<_> = a.as_os_str().encode_wide().collect();
                let right: Vec<_> = b.as_os_str().encode_wide().collect();
                unsafe { CompareStringOrdinal(&left, &right, true) == CSTR_EQUAL }
            }
            (Directory::Ssh(a), Directory::Ssh(b)) | (Directory::Wsl(a), Directory::Wsl(b)) => {
                a.trim_end_matches('/') == b.trim_end_matches('/')
            }
            _ => false,
        }
    }
}

#[derive(Default)]
pub(in crate::app) struct PaneFilter {
    login: Option<Arc<w11term::ssh::SshTransport>>,
    address: Option<DirectorySource>,
    folder: Option<Folder>,
}

impl PaneFilter {
    // A pinned command folder narrows the live filters. In particular a
    // conflicting cwd:here must yield no matches, never widen the search.
    pub(super) fn restrict_folder(mut self, pinned: Option<&Folder>) -> Option<Self> {
        if let Some(pin) = pinned {
            if let Some(current) = &self.folder {
                if !current.same_source(&pin.source) || !current.matches_path(&pin.path) {
                    return None;
                }
            } else {
                self.folder = Some(pin.clone());
            }
        }
        Some(self)
    }

    pub(in crate::app) fn active(&self) -> bool {
        self.login.is_some() || self.address.is_some() || self.folder.is_some()
    }

    pub(in crate::app) fn includes_login(&self, pane: u64) -> bool {
        self.login
            .as_ref()
            .is_none_or(|login| login.pane_ids.contains(&pane))
    }

    pub(in crate::app) fn includes_directory(
        &self,
        source: &DirectorySource,
        report: Option<&str>,
    ) -> bool {
        self.address
            .as_ref()
            .is_none_or(|address| address == source)
            && self
                .folder
                .as_ref()
                .is_none_or(|folder| report.is_some_and(|report| folder.matches(source, report)))
    }

    // A command can change its shell's directory while it runs. Both live
    // and retained results use the report captured at command start.
    pub(super) fn includes_command(
        &self,
        pane: u64,
        source: &Source,
        report: Option<&str>,
    ) -> bool {
        self.includes_login(pane)
            && ((self.folder.is_none() && self.address.is_none())
                || DirectorySource::from_source(source)
                    .is_some_and(|source| self.includes_directory(&source, report)))
    }

    pub(in crate::app) fn includes(&self, entry: &SearchPane) -> bool {
        if !self.includes_login(entry.pane())
            || self
                .address
                .as_ref()
                .is_some_and(|address| Some(address) != entry.directory_source.as_ref())
        {
            return false;
        }
        self.folder.as_ref().is_none_or(|folder| {
            let frame = entry.source.frames.load();
            entry.directory_source.as_ref().is_some_and(|source| {
                current_report(&frame, &entry.events)
                    .is_some_and(|report| folder.matches(source, report))
            })
        })
    }
}

struct FolderWatch {
    frames: FrameStore,
    events: Events,
    generation: u64,
    report: Option<Arc<str>>,
}

impl FolderWatch {
    fn capture(pane: &SearchPane) -> Self {
        let frame = pane.source.frames.load();
        Self {
            frames: pane.source.frames.clone(),
            events: pane.events.clone(),
            generation: frame.connection_generation,
            report: current_report(&frame, &pane.events).cloned(),
        }
    }

    fn unchanged(&self) -> bool {
        let frame = self.frames.load();
        self.generation == frame.connection_generation
            && current_report(&frame, &self.events) == self.report.as_ref()
    }
}

/// Text search scans a snapshot of the eligible panes. Recheck both ends
/// before reading history, accepting scan results or revealing a match.
pub(super) struct FolderPanes {
    origin: u64,
    panes: BTreeMap<u64, FolderWatch>,
}

impl FolderPanes {
    pub(super) fn available(tab: &AppTab) -> bool {
        matches!(&tab.page, Page::Terminal(live) if Folder::from_live(live).is_some())
    }

    pub(super) fn capture(app: &TerminalApp) -> Option<Self> {
        let Page::Terminal(live) = &app.tabs.active()?.page else {
            return None;
        };
        let folder = Folder::from_live(live)?;
        let origin = live.session.pane_id;
        let local = app.pane_search_entries();
        let siblings = app.sibling_pane_search_entries();
        let panes = local
            .iter()
            .chain(siblings.iter().flat_map(|w| w.entries.iter()))
            .filter_map(|pane| {
                let source = pane.directory_source.as_ref()?;
                let watch = FolderWatch::capture(pane);
                folder
                    .matches(source, watch.report.as_deref()?)
                    .then_some((pane.pane(), watch))
            })
            .collect();
        let scope = Self { origin, panes };
        scope.includes(origin).then_some(scope)
    }

    pub(super) fn includes(&self, pane: u64) -> bool {
        self.panes.get(&pane).is_some_and(FolderWatch::unchanged)
            && (pane == self.origin
                || self
                    .panes
                    .get(&self.origin)
                    .is_some_and(FolderWatch::unchanged))
    }
}

impl TerminalApp {
    pub(super) fn watch_picker_scope(
        &self,
        mode: Mode,
        query: &str,
        ctx: &ComponentContext<Self>,
    ) -> Option<crate::ui_timer::RetryTimer> {
        let (filters, _) = PaneFilters::parse(mode, query);
        let scope = filters.here;
        // The configured SSH address does not depend on live shell reports.
        if !scope.login && !scope.folder {
            return None;
        }
        let Page::Terminal(tab) = &self.tabs.active()?.page else {
            return None;
        };
        if scope.login && !matches!(tab.source, Source::Ssh(_)) {
            return None;
        }
        // Subscribe before sampling. Hidden panes can change connection or
        // folder without redrawing the active terminal. Only watch reports
        // while the folder filter is open, independent of terminal output rate.
        let connection = scope.login.then(|| tab.session.ssh_connection_changes());
        let members = connection
            .as_ref()
            .and_then(|_| tab.session.ssh_connection())
            .map(|link| link.transport_changes());
        let mut folders = Vec::new();
        if scope.folder {
            let local = self.pane_search_entries();
            let siblings = if filters.recent {
                Vec::new()
            } else {
                self.sibling_pane_search_entries()
            };
            for pane in local
                .iter()
                .chain(siblings.iter().flat_map(|w| w.entries.iter()))
            {
                if pane.directory_source.is_some() {
                    folders.push(FolderWatch::capture(pane));
                }
            }
        }
        let sender = ctx.sender();
        const INTERVAL: u32 = 250;
        crate::ui_timer::RetryTimer::with_next_delay(INTERVAL, move || {
            if connection
                .as_ref()
                .is_some_and(|watch| matches!(watch.has_changed(), Ok(true)))
                || members
                    .as_ref()
                    .is_some_and(|watch| matches!(watch.has_changed(), Ok(true)))
                || folders.iter().any(|watch| !watch.unchanged())
            {
                sender.send(Message::WindowSearchChanged);
            }
            INTERVAL
        })
        .ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_watches_follow_the_same_folder_and_login_as_the_filtered_list() {
        let both = Here {
            login: true,
            address: false,
            folder: true,
        };
        for query in [
            "is:recent ssh:here cwd:here",
            "cwd:here is:unread is:recent ssh:here",
            "ssh:here is:recent cwd:here",
        ] {
            let (filters, terms) = PaneFilters::parse(Mode::Focus, query);
            assert_eq!(filters.here, both);
            assert!(filters.recent && terms.is_empty());
        }
        let (tabs, rest) =
            PaneFilters::parse(Mode::Commands(Search::Tabs), "ssh:here cwd:here is:recent");
        assert_eq!(tabs.here, both);
        assert!(!tabs.recent);
        assert_eq!(rest, "is:recent");
    }

    #[test]
    fn folder_filter_combines_with_login_and_preserves_position_status_and_literal_queries() {
        let both = Here {
            login: true,
            address: false,
            folder: true,
        };
        for mode in [
            Mode::Focus,
            Mode::Destination { source: 1 },
            Mode::Commands(Search::Tabs),
        ] {
            for text in ["CWD:here ssh:here Tab 2", " ssh:here  cwd:HERE Tab 2"] {
                assert_eq!(Here::parse(mode, text), (both, "Tab 2"));
            }
            for literal in ["'cwd:here", "logs cwd:here", "cwd:hereafter", "cwd:here:2"] {
                assert_eq!(Here::parse(mode, literal), (Here::default(), literal));
            }
        }
        for mode in [
            Mode::HostRoster(2),
            Mode::Commands(Search::Windows),
            Mode::Text,
        ] {
            assert!(!Here::parse(mode, "cwd:here").0.active());
        }
        assert!(PaneQuery::uses_activity(
            Mode::Focus,
            "cwd:here is:watched is:working"
        ));
    }

    fn folder(source: DirectorySource, report: &str) -> Folder {
        let path = source.decode(report).unwrap();
        Folder { source, path }
    }

    #[test]
    fn history_matches_command_start_reports_and_preserves_literal_operators() {
        let (scope, terms) = Here::command_query("  SSH:here cwd:here  cargo | rg log ", false);
        assert!(scope.folder && scope.login);
        assert_eq!(terms, "cargo | rg log");
        assert_eq!(
            Here::command_query("'cwd:here git", false),
            (Here::default(), "cwd:here git")
        );
        assert_eq!(Here::command_query("'cwd:here", true).1, "'cwd:here");
        assert_eq!(Here::command_query("'echo hi'", false).1, "'echo hi'");
        assert_eq!(Here::command_query("git cwd:here", false).1, "git cwd:here");
        let source = DirectorySource::Wsl("Ubuntu".into());
        let filter = PaneFilter {
            address: None,
            folder: Some(folder(
                DirectorySource::Wsl("Ubuntu".into()),
                "file:///srv/repo/",
            )),
            login: Some(Arc::new(w11term::ssh::SshTransport {
                id: 9,
                pane_ids: [1, 4].into(),
            })),
        };
        assert!(filter.includes_login(4));
        assert!(!filter.includes_login(3));
        assert!(filter.includes_directory(&source, Some("file:///srv/repo")));
        assert!(!filter.includes_directory(&source, Some("file:///srv/repo/build")));
        assert!(!filter.includes_directory(&source, None));
        assert!(PaneFilter::default().includes_directory(&source, None));
    }

    #[test]
    fn command_search_requires_both_the_login_and_the_original_folder() {
        let source = Source::Ssh(
            serde_json::from_value(serde_json::json!({
                "host": "build.test", "port": 2290, "user": "dev", "auth": "none"
            }))
            .unwrap(),
        );
        let mut filter = PaneFilter {
            address: None,
            folder: Some(folder(
                DirectorySource::from_source(&source).unwrap(),
                "file:///src/a%20b",
            )),
            login: Some(Arc::new(w11term::ssh::SshTransport {
                id: 7,
                pane_ids: [2, 4].into(),
            })),
        };
        let start = Some("file://build.test/src/a%20b/");
        assert!(filter.includes_command(4, &source, start));
        assert!(!filter.includes_command(3, &source, start));
        assert!(!filter.includes_command(4, &source, Some("file://build.test/src/other")));
        assert!(!filter.includes_command(4, &source, Some("file://other.test/src/a%20b")));
        assert!(!filter.includes_command(4, &source, None));
        filter.folder = None;
        assert!(filter.includes_command(4, &source, None));
    }

    #[test]
    fn address_search_uses_the_configured_destination_without_a_folder_report_or_shared_login() {
        let (scope, terms) = Here::command_query("ADDR:here cargo test", false);
        assert!(scope.address && !scope.login && !scope.folder);
        assert_eq!(terms, "cargo test");
        assert_eq!(
            Here::command_query("'addr:here git", false),
            (Here::default(), "addr:here git")
        );
        let (filters, terms) = PaneFilters::parse(
            Mode::Focus,
            "is:recent addr:here is:unread ssh:here cwd:here logs",
        );
        assert!(
            filters.recent
                && filters.unread
                && filters.here.address
                && filters.here.login
                && filters.here.folder
        );
        assert_eq!(terms, "logs");
        for literal in ["'addr:here", "logs addr:here", "addr:hereafter"] {
            assert_eq!(
                Here::parse(Mode::Focus, literal),
                (Here::default(), literal)
            );
        }
        assert!(!Here::parse(Mode::Text, "addr:here").0.active());
        let ssh = |user: &str, host: &str, port: u16| {
            Source::Ssh(
                serde_json::from_value(serde_json::json!({
                    "host": host, "port": port, "user": user, "auth": "none"
                }))
                .unwrap(),
            )
        };
        let filter = PaneFilter {
            address: DirectorySource::from_source(&ssh("dev", "Build.Test", 2290)),
            ..Default::default()
        };
        assert!(filter.active());
        assert!(filter.includes_command(4, &ssh("dev", "build.test", 2290), None));
        assert!(!filter.includes_directory(&DirectorySource::Local, None));
        for source in [
            ssh("Dev", "build.test", 2290),
            ssh("dev", "elsewhere", 2290),
            ssh("dev", "build.test", 22),
        ] {
            assert!(!filter.includes_command(4, &source, Some("file://build.test/src")));
        }
    }

    #[test]
    fn remote_folders_require_the_same_user_host_port_and_exact_decoded_path() {
        let ssh = |user: &str, host: &str, port| DirectorySource::Ssh {
            user: user.to_owned(),
            host: host.to_owned(),
            port,
        };
        let here = folder(ssh("a", "srv", 2222), "file://srv/repo/Build%20Logs");
        let same = "file:///repo/Build Logs/";
        assert!(here.matches(&here.source, same));
        for path in [
            "file:///repo/build%20logs",
            "file:///repo/Build Logs/child",
            "file://other/repo/Build Logs",
            "file:///repo%2FBuild Logs",
        ] {
            assert!(!here.matches(&here.source, path));
        }
        for source in [
            ssh("A", "srv", 2222),
            ssh("a", "srv", 22),
            ssh("a", "other", 2222),
            DirectorySource::Wsl("srv".into()),
        ] {
            assert!(!here.matches(&source, same));
        }
    }

    #[test]
    fn a_command_folder_intersects_current_folder_and_keeps_endpoint_restrictions() {
        let source = DirectorySource::Ssh {
            user: "sam".into(),
            host: "build".into(),
            port: 2222,
        };
        let pin = folder(source.clone(), "file:///srv/Build%20Logs/");
        let here = |report| PaneFilter {
            folder: Some(folder(source.clone(), report)),
            ..Default::default()
        };
        let both = here("file://build/srv/Build%20Logs")
            .restrict_folder(Some(&pin))
            .unwrap();
        assert!(both.includes_directory(&source, Some("file:///srv/Build%20Logs")));
        assert!(!both.includes_directory(&source, Some("file:///srv/Build%20Logs/jobs")));
        assert!(!both.includes_directory(&source, None));
        assert!(
            here("file:///srv/build%20logs")
                .restrict_folder(Some(&pin))
                .is_none()
        );
        let other = PaneFilter {
            address: Some(DirectorySource::Local),
            ..Default::default()
        };
        assert!(
            !other
                .restrict_folder(Some(&pin))
                .unwrap()
                .includes_directory(&source, Some("file:///srv/Build%20Logs"))
        );
        let local = folder(DirectorySource::Local, "file:///C:/work");
        assert!(
            PaneFilter {
                folder: Some(local),
                ..Default::default()
            }
            .restrict_folder(Some(&pin))
            .is_none()
        );
    }

    #[test]
    fn windows_folders_compare_without_case_while_wsl_keeps_distribution_and_linux_case() {
        let local = folder(DirectorySource::Local, "file:///C:/Users/Zo%C3%AB/src");
        assert!(local.matches(&DirectorySource::Local, "file:///c:/users/ZO%C3%8B/Src/"));
        let ubuntu = DirectorySource::Wsl("ubuntu".into());
        assert!(!local.matches(&ubuntu, "file:///C:/Users/Zo%C3%AB/src"));
        let wsl = folder(
            DirectorySource::Wsl("Ubuntu".into()),
            "file://wsl.localhost/ubuntu/src",
        );
        assert!(wsl.matches(&ubuntu, "file:///src/"));
        assert!(!wsl.matches(&ubuntu, "file:///Src"));
        assert!(!wsl.matches(&DirectorySource::Wsl("Debian".into()), "file:///src"));
    }
}
