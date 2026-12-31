//! Only the port travels over SSH. Keep the URL suffix in the manager
//! until the user asks to copy a link to a specific running listener.
use super::*;

#[derive(PartialEq, Eq)]
pub struct LoopbackUrl {
    scheme: &'static str,
    remote: NonZeroU16,
    suffix: String,
}

impl LoopbackUrl {
    pub(in crate::app) fn parse(uri: &str) -> Option<Self> {
        if !safe_terminal_url(uri) || uri.contains('\\') || uri.contains(char::is_whitespace) {
            return None;
        }
        let (scheme, rest) = uri.split_once("://")?;
        let (scheme, default) = if scheme.eq_ignore_ascii_case("http") {
            ("http", 80)
        } else if scheme.eq_ignore_ascii_case("https") {
            ("https", 443)
        } else {
            return None;
        };

        // Check the original authority, before any DNS resolution, IDNA
        // conversion, numeric host expansion or percent decoding. The
        // forwarding implementation connects to IPv4 loopback exclusively.
        let boundary = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let (authority, suffix) = rest.split_at(boundary);
        let (host, remote) = match authority.split_once(':') {
            Some((host, port)) => (host, parse_port(port)?),
            None => (authority, NonZeroU16::new(default)?),
        };
        if !host.eq_ignore_ascii_case("localhost") && host != "127.0.0.1" {
            return None;
        }
        Some(Self {
            scheme,
            remote,
            suffix: suffix.to_owned(),
        })
    }

    pub(super) fn remote(&self) -> NonZeroU16 {
        self.remote
    }

    fn for_listener(&self, local: u16, remote: u16) -> Option<String> {
        (self.remote.get() == remote && local != 0).then(|| {
            format!(
                "{}://{}{}",
                self.scheme,
                windows_address(local),
                self.suffix
            )
        })
    }

    pub(super) fn description(&self, forwarded: bool) -> String {
        let advice = if forwarded {
            "Use Copy forwarded URL on an existing listener below."
        } else {
            "Start forwarding to copy the Windows URL."
        };
        let suffix = if self.suffix.is_empty() || self.suffix == "/" {
            ""
        } else {
            " The copy includes the original path and any query or fragment."
        };
        format!(
            "SSH link · {}://127.0.0.1:{} · {advice}{suffix}",
            self.scheme, self.remote
        )
    }
}

impl Panel {
    pub(super) fn copy_forwarded_url(
        &self,
        route: &Route,
        expected: &Arc<LoopbackUrl>,
    ) -> Option<String> {
        let link = self.url.as_ref()?;
        if !Arc::ptr_eq(link, expected)
            || self.origin.generation != route.generation
            || route.stopping
            || !route.handle.status().running
        {
            return None;
        }
        let url = link.for_listener(route.handle.local_port(), route.handle.remote_port())?;
        Some(match w11term::clipboard::write(&url) {
            Ok(()) => "Copied forwarded URL.".into(),
            Err(_) => "Could not copy the forwarded URL.".into(),
        })
    }

    pub(super) fn url_button(
        &self,
        id: TabId,
        route: &Route,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let Some(link) = self
            .url
            .as_ref()
            .filter(|u| u.remote.get() == route.handle.remote_port())
        else {
            return View::empty();
        };
        let link = link.clone();
        let origin = self.origin;
        let key = route.id;
        let local = route.handle.local_port();
        title_tools::button(&format!("Copy forwarded URL for port {local}"))
            .is_enabled(!route.stopping && route.handle.status().running)
            .on_click(ctx.callback(move |_| edit(id, origin, Edit::CopyUrl(key, link.clone()))))
            .content(FontIcon::new().glyph("\u{e71b}"))
            .tooltip_with(title_tools::below("Copy forwarded URL"))
    }
}

impl TerminalApp {
    pub(in crate::app) fn prepare_web_forward(
        &mut self,
        pane: u64,
        generation: u64,
        url: LoopbackUrl,
        ctx: &ComponentContext<Self>,
    ) {
        if self.can_open_window_dialog() && self.switcher.is_none() && self.picker.is_none() {
            self.forward_action(
                Action::Open(Origin { pane, generation }, Some(Seed::Web(Arc::new(url)))),
                ctx,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forwarded_url_only_substitutes_the_authority_on_a_matching_port() {
        for (link, port, expected) in [
            (
                "HTTP://LOCALHOST:8080/dev/a%2Fb?key=abc%20def&go=/one#top",
                8080,
                "http://127.0.0.1:52000/dev/a%2Fb?key=abc%20def&go=/one#top",
            ),
            (
                "https://127.0.0.1?test=x",
                443,
                "https://127.0.0.1:52000?test=x",
            ),
            ("http://localhost", 80, "http://127.0.0.1:52000"),
            (
                "http://127.0.0.1:65535/#section",
                65535,
                "http://127.0.0.1:52000/#section",
            ),
        ] {
            let url = LoopbackUrl::parse(link).unwrap();
            assert_eq!(url.for_listener(52000, port).as_deref(), Some(expected));
            assert!(url.for_listener(52000, 9009).is_none());
            assert!(url.for_listener(0, port).is_none());
            assert!(!url.description(false).contains("abc"));
            assert!(!url.description(true).contains("abc"));
        }
    }

    #[test]
    fn forwarded_url_rejects_credentials_aliases_and_malformed_loopback_links() {
        for link in [
            "file://localhost:8080",
            "http://localhost.evil:2000",
            "http://%6cocalhost/",
            "http://localhost:22@elsewhere/",
            "http://user@localhost/",
            "http://localhost\\@host",
            "http://127.1:8080",
            "http://[::1]:9000",
            "http://0.0.0.0:8080",
            "http://localhost:0",
            "http://localhost:65536",
            "http://localhost:",
            "http://localhost:+80",
            "http://localhost: 22",
            "https://localhost/\n",
        ] {
            assert!(LoopbackUrl::parse(link).is_none(), "{link}");
        }
        assert!(LoopbackUrl::parse(&format!("http://localhost/{}", "x".repeat(8192))).is_none());
    }
}
