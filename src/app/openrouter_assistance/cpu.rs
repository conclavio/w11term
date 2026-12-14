//! Resolve frame numbers against the exact graph behind an approved CPU review.
use super::*;
use std::{collections::BTreeSet, sync::Weak};
use w11term::cpu_profile::Profile;

#[derive(Clone)]
pub(super) struct Source {
    profile: Weak<Profile>,
    rows: BTreeSet<usize>,
}

fn numbers(text: &str) -> BTreeSet<usize> {
    text.split(['\r', '\n'])
        .filter_map(|line| {
            let (number, row) = line.strip_prefix("[frame:")?.split_once("] ")?;
            row.contains(" · parent ").then_some(())?;
            citations::number(number)
        })
        .collect()
}

impl Source {
    pub(super) fn new(profile: &Arc<Profile>) -> Self {
        Self {
            profile: Arc::downgrade(profile),
            rows: BTreeSet::new(),
        }
    }

    pub(super) fn capture(&mut self, excerpt: &str) {
        self.rows = numbers(excerpt);
    }

    pub(super) fn retain_reviewed(&mut self, text: &str) {
        let approved = numbers(text);
        self.rows.retain(|number| approved.contains(number));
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
        resolve(&last.reply.text, source.rows.clone())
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

impl TerminalApp {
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
        assert_eq!(resolve(reply, source.rows), [4, 2]);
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
