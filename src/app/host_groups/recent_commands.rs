use super::*;
use crate::app::command_palette::query::Query;

const LIMIT: usize = 50;

#[derive(Default)]
pub(super) struct RecentCommands {
    commands: VecDeque<(u64, Arc<str>)>,
}

impl RecentCommands {
    pub(super) fn record(&mut self, submission: u64, command: Arc<str>) {
        self.commands.retain(|(_, previous)| previous != &command);
        self.commands.push_front((submission, command));
        self.commands.truncate(LIMIT);
    }

    pub(super) fn get(&self, submission: u64) -> Option<&str> {
        self.commands
            .iter()
            .find(|(id, _)| *id == submission)
            .map(|(_, text)| text.as_ref())
    }

    fn matches(&self, query: &str, fuzzy: bool) -> impl Iterator<Item = (u64, &str)> {
        let needle = query.trim().to_lowercase();
        let pattern = (fuzzy && !needle.is_empty()).then(|| Query::names_and_details(query));
        let mut matches: Vec<_> = self
            .commands
            .iter()
            .filter_map(|(id, text)| {
                let rank = if let Some(pattern) = &pattern {
                    pattern.rank_fields([(text, &text.to_lowercase(), true)])?
                } else if needle.is_empty() || text.to_lowercase().contains(&needle) {
                    Default::default()
                } else {
                    return None;
                };
                Some((rank, *id, text.as_ref()))
            })
            .collect();
        if pattern.is_some() {
            matches.sort_by_key(|(rank, _, _)| *rank);
        }
        matches.into_iter().map(|(_, id, text)| (id, text))
    }
}

impl TerminalApp {
    pub(in crate::app) fn recent_group_commands(
        &self,
        group: TabId,
        query: &str,
        fuzzy: bool,
    ) -> impl Iterator<Item = (u64, &str)> {
        let page = match self.tabs.get(group).map(|tab| &tab.page) {
            Some(Page::HostGroup(page)) if self.host_group_command_target() == Some(group) => {
                Some(page)
            }
            _ => None,
        };
        page.into_iter()
            .flat_map(move |page| page.recent_commands.matches(query, fuzzy))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_commands_are_bounded_and_match_the_entire_exact_line() {
        let mut group = HostGroup::default();
        let submit = |group: &mut HostGroup, content| {
            group.submit(content, Vec::new(), GroupTranscript::default());
        };
        let command = format!("{}  [ÉTAT]", "output".repeat(90));
        submit(
            &mut group,
            SubmissionContent::Command(command.as_str().into()),
        );
        for id in 2..=LIMIT {
            submit(
                &mut group,
                SubmissionContent::Command(format!("run {id}").into()),
            );
        }
        submit(&mut group, SubmissionContent::Environment(BTreeMap::new()));
        assert_eq!(group.recent_commands.matches("", false).count(), LIMIT);
        assert_eq!(
            group.recent_commands.matches(" [état] ", false).next(),
            Some((1, command.as_str()))
        );
        assert_eq!(
            group
                .recent_commands
                .matches("group variables", false)
                .count(),
            0
        );
        assert!(
            group
                .submissions
                .iter()
                .all(|submission| submission.id != 1)
        );
        submit(&mut group, SubmissionContent::Command("run latest".into()));
        assert!(group.recent_commands.get(1).is_none());
        assert_eq!(group.recent_commands.get(2), Some("run 2"));

        submit(&mut group, SubmissionContent::Command("run 2".into()));
        assert!(group.recent_commands.get(2).is_none());
        assert_eq!(
            group.recent_commands.matches("run 2", false).next(),
            Some((LIMIT as u64 + 3, "run 2"))
        );
        assert_eq!(group.recent_commands.matches("", false).count(), LIMIT);
    }

    #[test]
    fn fuzzy_recent_search_ranks_matches_and_recalls_the_original_text() {
        let mut recent = RecentCommands::default();
        let command = "git status   --short";
        recent.record(1, command.into());
        recent.record(2, "gst previous".into());
        recent.record(3, "git status --debug".into());
        recent.record(4, "printf '%s' '!ready' | cat".into());
        recent.record(5, command.into());
        recent.record(6, "gst current".into());
        assert!(recent.get(1).is_none(), "recall uses the latest submission");
        assert_eq!(
            recent
                .matches("gst !debug", true)
                .map(|(id, _)| id)
                .collect::<Vec<_>>(),
            [6, 2, 5],
        );
        assert_eq!(
            recent.matches("gst ^git !debug", true).next(),
            Some((5, command))
        );
        assert_eq!(recent.matches("GST ^git", false).next(), None);
        let literal = "printf '%s' '!ready' | cat";
        assert_eq!(recent.matches(literal, false).next(), Some((4, literal)));
        assert_eq!(
            recent.matches(r"^printf \!ready \| cat$", true).next(),
            Some((4, literal))
        );
    }
}
