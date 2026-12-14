//! Resolve frame numbers against the exact graph behind an approved CPU review.
use super::*;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Weak,
};
use w11term::cpu_profile::Profile;

#[derive(Clone)]
pub(super) struct Source {
    profile: Weak<Profile>,
    rows: Rows,
    // Remember edits even if a completed follow-up is subsequently trimmed.
    withheld: BTreeSet<usize>,
}

#[derive(Clone, Default)]
pub(super) struct Rows {
    original: BTreeMap<usize, [u8; 32]>,
    approved: BTreeSet<usize>,
}

fn row(line: &str) -> Option<(usize, &str)> {
    let (number, body) = line.strip_prefix("[frame:")?.split_once("] ")?;
    body.contains(" · parent ").then_some(())?;
    Some((citations::number(number)?, body))
}

impl Rows {
    pub(super) fn capture(text: &str) -> Self {
        // Compare against this exact preview before any later zoom changes
        // roles and rankings. Never keep a second copy of the symbol names.
        let original = text
            .lines()
            .filter_map(row)
            .map(|(n, body)| (n, Sha256::digest(body).into()))
            .collect();
        Self {
            original,
            approved: BTreeSet::new(),
        }
    }

    fn commit(&mut self, text: &str, withheld: &mut BTreeSet<usize>) {
        let mut unchanged = BTreeSet::new();
        for (n, body) in text.split(['\n', '\r']).filter_map(row) {
            if let Some(expected) = self.original.get(&n) {
                if self.approved.insert(n) && *expected == <[u8; 32]>::from(Sha256::digest(body)) {
                    unchanged.insert(n);
                } else {
                    // Treat duplicated labels as ambiguous, even if one matches.
                    withheld.insert(n);
                }
            }
        }
        withheld.extend(self.original.keys().filter(|id| !unchanged.contains(id)));
        self.original.clear();
    }
}

fn excerpt(
    profile: &Profile,
    zoom: usize,
    withheld: &BTreeSet<usize>,
) -> Result<Attachment, &'static str> {
    let fresh = profile
        .review_excerpt(zoom)
        .ok_or("This call path is no longer available.")?;
    // A recursive call or another branch can show the same symbol under
    // a different frame number. Suppress the entire matching row.
    let hidden = withheld
        .iter()
        .map(|&n| profile.frame(n - 1).name.as_str())
        .collect::<BTreeSet<_>>();
    let mut any = false;
    let cpu_profile = fresh
        .lines()
        .map(|line| {
            if let Some((n, _)) = row(line) {
                if hidden.contains(profile.frame(n - 1).name.as_str()) {
                    return "[withheld here]";
                }
                any = true;
            }
            line
        })
        .collect::<Vec<_>>()
        .join("\n");
    if !any {
        return Err("All rows in this view were withheld by earlier edits.");
    }
    Ok(Attachment::CpuProfile { cpu_profile })
}

impl Source {
    pub(super) fn new(profile: &Arc<Profile>) -> Self {
        Self {
            profile: Arc::downgrade(profile),
            rows: Rows::default(),
            withheld: BTreeSet::new(),
        }
    }

    pub(super) fn capture(&mut self, excerpt: &str) {
        self.rows = Rows::capture(excerpt);
    }

    pub(super) fn retain_reviewed(&mut self, text: &str) {
        self.rows.commit(text, &mut self.withheld);
    }

    pub(super) fn approve(&mut self, rows: &mut Rows, text: &str) {
        rows.commit(text, &mut self.withheld);
    }

    fn matches(&self, profile: &Arc<Profile>) -> bool {
        self.profile.ptr_eq(&Arc::downgrade(profile))
    }
}

fn resolve(reply: &str, mut available: BTreeSet<usize>) -> Vec<usize> {
    reply
        .split("[frame:")
        .skip(1)
        .filter_map(|tail| citations::number(clip(tail, 21).split_once(']')?.0))
        .filter(|number| available.remove(number))
        .take(8)
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Citation {
    tab: TabId,
    sequence: u64,
    turns: usize,
    pub(super) number: usize,
}

impl PageState {
    pub(super) fn cpu_citations(&self, tab: TabId, app: &TerminalApp) -> Vec<Citation> {
        if self.task != Some(Task::CpuProfile) || !self.conversation_visible() {
            return Vec::new();
        }
        let (Some(last), Some(source), Some((profile, _))) = (
            self.turns.last(),
            &self.cpu_source,
            app.flame_graph.review_profile(),
        ) else {
            return Vec::new();
        };
        if !source.matches(profile) {
            return Vec::new();
        }
        let mut available = source.rows.approved.clone();
        for turn in &self.turns {
            if let Some(CapturedOutput::Cpu(rows)) = &turn.output {
                available.extend(&rows.approved);
            }
        }
        resolve(&last.reply.text, available)
            .into_iter()
            .map(|number| Citation {
                tab,
                sequence: self.sequence,
                turns: self.turns.len(),
                number,
            })
            .collect()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Target {
    tab: TabId,
    sequence: u64,
    turns: usize,
    zoom: usize,
}

impl Target {
    pub(super) fn button(self, ctx: &ViewContext<TerminalApp>) -> KeyedView {
        let label = format!("Attach CPU frame {} to follow-up", self.zoom + 1);
        KeyedView::new(
            "attach-cpu-frame",
            Button::new()
                .horizontal_alignment(HorizontalAlignment::Left)
                .automation_name(&label)
                .on_click(ctx.callback(move |_| message(Action::AttachCpu(self))))
                .content(label),
        )
    }
}

impl TerminalApp {
    pub(super) fn cpu_attachment_target(&self) -> Option<Target> {
        let Page::OpenRouter(page) = &self.tabs.active()?.page else {
            return None;
        };
        if page.task != Some(Task::CpuProfile) || !page.conversation_visible() || !page.can_attach()
        {
            return None;
        }
        let (profile, zoom) = self.flame_graph.review_profile()?;
        page.cpu_source
            .as_ref()?
            .matches(profile)
            .then_some(Target {
                tab: self.tabs.active_id()?,
                sequence: page.sequence,
                turns: page.turns.len(),
                zoom,
            })
    }

    pub(super) fn attach_cpu_profile(&mut self, target: Target, ctx: &ComponentContext<Self>) {
        if self.cpu_attachment_target() == Some(target)
            && let Some(page) = self.openrouter_page(target.tab)
            && let Some(source) = &page.cpu_source
            && let Some(profile) = source.profile.upgrade()
        {
            let withheld = source.withheld.clone();
            let (ticket, _) = page.begin("Preparing the selected CPU call path…", false);
            run(ctx, target.tab, ticket, move |_| {
                Ok(Outcome::Captured(excerpt(&profile, target.zoom, &withheld)))
            });
        }
    }

    pub(super) fn inspect_cpu_citation(&mut self, citation: Citation) {
        if self.tabs.active_id() == Some(citation.tab)
            && let Some(Page::OpenRouter(page)) = self.tabs.active().map(|tab| &tab.page)
            && page.cpu_citations(citation.tab, self).contains(&citation)
        {
            self.flame_graph.inspect_frame(citation.number - 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edited_draft_can_remove_but_never_invent_frame_targets() {
        let profile = Arc::new(Profile::parse("job;read 2\njob;write 1").unwrap());
        let excerpt = profile.review_excerpt(0).unwrap();
        let mut source = Source::new(&profile);
        source.capture(&excerpt);
        let edited = excerpt
            .replace("[frame:3]", "[frame:17]")
            .replace("write", "[redacted]");
        source.retain_reviewed(&edited.replace('\n', "\r"));
        let reply = "[frame:3] [frame:17] [frame:04] [frame:4] [frame:4] [frame:0] [frame:2]";
        assert_eq!(resolve(reply, source.rows.approved), [4, 2]);
    }

    #[test]
    fn edited_symbols_are_withheld_under_other_callers_and_across_zooms() {
        let profile = Arc::new(
            Profile::parse("worker;a;secret 5\nworker;b;secret 8\nworker;b;count 1").unwrap(),
        );
        let a = profile.stack_frame("worker;a").unwrap();
        let b = profile.stack_frame("worker;b").unwrap();
        let first = profile.review_excerpt(a).unwrap();
        let mut source = Source::new(&profile);
        source.capture(&first);
        source.retain_reviewed(&first.replace("secret", "xxx"));
        let fresh = excerpt(&profile, b, &source.withheld).unwrap();
        assert!(
            fresh.contains("[withheld here]")
                && !fresh.contains("secret")
                && fresh.contains("count")
        );
        let mut rows = Rows::capture(&fresh);
        let edited = fresh
            .lines()
            .filter(|line| !line.ends_with(" · count"))
            .collect::<Vec<_>>()
            .join("\r");
        source.approve(&mut rows, &edited);
        let root = excerpt(&profile, 0, &source.withheld).unwrap();
        assert!(!root.contains("secret") && !root.contains(" · count"));
        assert!(root.contains(" · worker") && root.contains(" · b"));
        assert_eq!(root.matches("[withheld here]").count(), 3);
        assert!(rows.original.is_empty());
        let json = serde_json::to_string(&root).unwrap();
        assert!(json.contains("cpu_profile") && !json.contains("secret"));
        assert!(serde_json::from_str::<Attachment>(&json).unwrap() == root);
    }

    #[test]
    fn omitted_or_ambiguous_rows_cannot_be_restored_from_a_later_zoom() {
        let profile = Arc::new(Profile::parse("worker 3").unwrap());
        let first = profile.review_excerpt(0).unwrap();
        let mut source = Source::new(&profile);
        source.capture(&first);
        let focus = first
            .lines()
            .find(|line| line.contains("[frame:1]"))
            .unwrap();
        source.retain_reviewed(&format!("{focus}\n{focus}"));
        assert_eq!(source.withheld, BTreeSet::from([1, 2]));
        assert!(excerpt(&profile, 0, &source.withheld).is_err());
    }

    #[test]
    fn citations_have_a_limit_and_skip_invalid_or_unterminated_references() {
        let mut reply = format!("[frame:+2] [frame:0] [frame:{} [frame:1", "9".repeat(5000));
        for n in (1..=12).rev() {
            reply.push_str(&format!("[frame:{n}]"));
        }
        assert_eq!(
            resolve(&reply, (1..=12).collect()),
            [12, 11, 10, 9, 8, 7, 6, 5]
        );
    }

    #[test]
    fn recent_can_restore_the_link_without_keeping_the_graph_alive() {
        let graph = || Arc::new(Profile::parse("job;read 2").unwrap());
        let original = graph();
        let mut page = PageState::default();
        page.task = Some(Task::CpuProfile);
        page.cpu_source = Some(Source::new(&original));
        page.set_evidence(Ok(original.review_excerpt(0).unwrap()));
        page.question = "Which path?".into();
        page.switch_away();
        assert!(page.cpu_source.is_none());
        page.resume(page.sequence);
        let source = page.cpu_source.as_ref().unwrap();
        assert!(source.matches(&original));
        assert!(!source.matches(&graph()));
        drop(original);
        assert!(source.profile.upgrade().is_none());
    }
}
