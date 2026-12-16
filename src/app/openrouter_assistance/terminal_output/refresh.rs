//! A refresh replaces the bounded tail of one run. A tail can roll over, so
//! appending chunks would duplicate lines or join unrelated fragments.
use super::*;
use sha2::{Digest, Sha256};

pub(super) fn fingerprint(text: &str) -> [u8; 32] {
    // Keep no second unedited copy after the user removes sensitive text.
    Sha256::digest(text.replace("\r\n", "\n").replace('\r', "\n")).into()
}

impl Panel {
    pub(super) fn requested_index(&self, edit: Edit) -> Option<usize> {
        match (&self.preview, edit) {
            (None, Edit::Read(revision, index)) if self.browser.can_read(revision, index) => {
                Some(index)
            }
            // The command can fall out of a "running" filter after a status
            // change. Stay pinned to its original row until Back.
            (Some(current), Edit::Refresh(revision))
                if self.latest.is_none() && self.browser.revision == revision =>
            {
                Some(current.index)
            }
            _ => None,
        }
    }

    pub(super) fn receive_preview(&mut self, new: Preview) -> Option<String> {
        let notice = self.received(new);
        if !self.can_follow() {
            self.stop_following();
        } else if self.follow.is_some() {
            return None;
        }
        notice.map(str::to_owned)
    }

    fn received(&mut self, mut new: Preview) -> Option<&'static str> {
        let Some(previous) = self.preview.as_mut() else {
            self.preview = Some(new);
            return None;
        };
        let edited = fingerprint(&previous.text) != previous.original;
        if previous.original == new.original {
            previous.status = new.status;
            previous.running = new.running;
            previous.truncated = new.truncated;
            previous.earlier = false;
            return Some(if edited {
                "Output unchanged. Your edits are intact."
            } else {
                "Output unchanged."
            });
        }
        new.include_command = previous.include_command;
        if edited {
            // Avoid redisplaying a secret the user may have just removed.
            self.latest = Some(new);
            return None;
        }
        self.replace_preview(new);
        Some("Output updated. Review the new snapshot before using it.")
    }

    fn replace_preview(&mut self, new: Preview) {
        // Remount the editor so Undo cannot resurrect the previous response.
        self.editor_revision += 1;
        self.preview = Some(new);
    }

    pub(super) fn resolve_refresh(&mut self, edit: Edit) -> Option<&'static str> {
        let status = match edit {
            Edit::Keep => {
                self.latest.take()?;
                self.preview.as_mut()?.earlier = true;
                "Kept your edits and the earlier snapshot’s status."
            }
            Edit::Replace => {
                let latest = self.latest.take()?;
                self.replace_preview(latest);
                "Output updated. Review the new snapshot before using it."
            }
            _ => return None,
        };
        self.ticket = Arc::new(());
        Some(status)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(text: &str, exit_code: Option<i32>) -> Preview {
        Preview::new(
            7,
            Output {
                text: text.into(),
                status: if exit_code.is_some() {
                    "completed"
                } else {
                    "running"
                }
                .into(),
                exit_code,
                truncated: false,
            },
        )
    }

    #[test]
    fn following_only_a_running_job_keeps_one_owner_until_completion() {
        let mut panel = Panel::default();
        assert!(!panel.can_follow());
        panel.receive_preview(snapshot("first", None));
        assert!(panel.can_follow());
        let before = panel.ticket.clone();
        assert!(panel.start_following(|_| {}));
        let ticket = panel.ticket.clone();
        assert!(!Arc::ptr_eq(&before, &ticket));
        assert!(panel.receive_preview(snapshot("more", None)).is_none());
        assert!(panel.follow.is_some() && Arc::ptr_eq(&ticket, &panel.ticket));
        panel.receive_preview(snapshot("more", Some(0)));
        assert!(!panel.can_follow() && panel.follow.is_none());
        assert!(!Arc::ptr_eq(&ticket, &panel.ticket));
        assert_eq!(panel.preview.unwrap().text, "more");
    }

    #[test]
    fn follow_stops_on_a_limit_change_or_conflict_without_overwriting_edits() {
        let mut panel = Panel::default();
        panel.receive_preview(snapshot("private", None));
        assert!(panel.start_following(|_| {}));
        let old = panel.ticket.clone();
        panel.changed_limit();
        assert!(panel.follow.is_none() && !Arc::ptr_eq(&panel.ticket, &old));
        panel.preview.as_mut().unwrap().text = "removed".into();
        assert!(panel.start_following(|_| {}));
        panel.receive_preview(snapshot("private and more", None));
        assert!(!panel.can_follow() && panel.follow.is_none());
        assert_eq!(panel.preview.as_ref().unwrap().text, "removed");
        assert!(panel.latest.is_some());
        panel.resolve_refresh(Edit::Keep).unwrap();
        assert!(!panel.can_follow());
    }

    #[test]
    fn changing_the_allowance_retires_reads_and_refreshes_without_losing_the_run() {
        let mut panel = Panel::default();
        panel
            .browser
            .refresh(std::iter::once(("uptime", "running", None)));
        let queued = Edit::Read(panel.browser.revision, 0);
        panel.changed_limit();
        assert_eq!(panel.requested_index(queued), None);
        assert_eq!(
            panel.requested_index(Edit::Read(panel.browser.revision, 0)),
            Some(0)
        );
        panel.received(snapshot("sample", None));
        let queued = Edit::Refresh(panel.browser.revision);
        panel.changed_limit();
        assert_eq!(panel.requested_index(queued), None);
        assert_eq!(
            panel.requested_index(Edit::Refresh(panel.browser.revision)),
            Some(7)
        );
    }

    #[test]
    fn output_refresh_stays_on_the_selected_run_even_when_the_filter_no_longer_matches() {
        let mut panel = Panel::default();
        assert!(
            panel
                .requested_index(Edit::Refresh(panel.browser.revision))
                .is_none()
        );
        panel.received(snapshot("part one", None));
        panel.preview.as_mut().unwrap().include_command = true;
        assert!(panel.browser.visible().is_empty());
        assert_eq!(
            panel.requested_index(Edit::Refresh(panel.browser.revision)),
            Some(7)
        );
        assert_eq!(
            panel.requested_index(Edit::Read(panel.browser.revision, 0)),
            None
        );
        panel.received(snapshot("part two", Some(1)));
        assert_eq!(panel.editor_revision, 1);
        assert!(panel.latest.is_none());
        let plan = panel.preview.unwrap().plan("test job", Default::default());
        let result = plan.selected(false).unwrap();
        assert!(result.contains("exit 1") && result.contains("test job"));
        assert!(result.ends_with("part two") && !result.contains("part one"));
    }

    #[test]
    fn status_only_update_preserves_even_an_empty_redaction_and_never_restores_secrets() {
        let mut panel = Panel::default();
        panel.received(snapshot("secret\r\nvalue", None));
        panel.preview.as_mut().unwrap().text.clear();
        panel.received(snapshot("secret\nvalue", Some(0)));
        let plan = panel
            .preview
            .as_ref()
            .unwrap()
            .plan("private", Default::default());
        let result = plan.selected(false).unwrap();
        assert!(result.contains("exit 0") && result.ends_with("Output\n"));
        assert!(!result.contains("secret") && !result.contains("private"));
        assert!(panel.latest.is_none());
        assert_eq!(panel.editor_revision, 0);
    }

    #[test]
    fn changed_tail_needs_a_decision_and_never_pairs_old_edits_with_a_new_exit_code() {
        let mut panel = Panel::default();
        panel.received(snapshot("secret", None));
        panel.preview.as_mut().unwrap().text = "masked".into();
        panel.received(snapshot("secret and more", Some(7)));
        let ticket = panel.ticket.clone();
        assert_eq!(
            panel.requested_index(Edit::Refresh(panel.browser.revision)),
            None
        );
        for stale in [
            Edit::Back,
            Edit::Use(panel.staging.clone()),
            Edit::Text("late".into()),
        ] {
            assert!(panel.resolve_refresh(stale).is_none());
        }
        panel.resolve_refresh(Edit::Keep).unwrap();
        assert!(!Arc::ptr_eq(&ticket, &panel.ticket));
        assert!(panel.latest.is_none());
        let plan = panel
            .preview
            .as_ref()
            .unwrap()
            .plan("private", Default::default());
        let result = plan.selected(false).unwrap();
        assert!(result.contains("running") && result.contains("earlier snapshot"));
        assert!(result.ends_with("masked") && !result.contains("exit 7"));
        assert!(!result.contains("secret"));
        panel.received(snapshot("most recent", Some(3)));
        panel.resolve_refresh(Edit::Replace).unwrap();
        assert!(panel.latest.is_none());
        assert_eq!(panel.editor_revision, 1);
        let plan = panel.preview.unwrap().plan("private", Default::default());
        let result = plan.selected(false).unwrap();
        assert!(result.contains("exit 3") && result.ends_with("most recent"));
        assert!(!result.contains("earlier snapshot") && !result.contains("private"));
    }

    #[test]
    fn failed_refresh_keeps_the_existing_editor_and_retired_requests_are_ignored() {
        let mut page = PageState::default();
        let mut panel = Box::<Panel>::default();
        panel.received(snapshot("first", None));
        panel.preview.as_mut().unwrap().text = "edited".into();
        assert!(panel.start_following(|_| {}));
        page.terminal_output = Some(panel);
        let (old, _) = page.begin("reading", true);
        let (current, _) = page.begin("reading", true);
        page.finish(old, Err("stale".into()));
        assert!(page.pending.is_some());
        assert!(page.terminal_output.as_ref().unwrap().follow.is_some());
        page.finish(current, Err("refresh failed".into()));
        assert_eq!(page.status.as_deref(), Some("refresh failed"));
        let panel = page.terminal_output.as_ref().unwrap();
        assert!(panel.follow.is_none());
        assert!(panel.latest.is_none());
        assert_eq!(panel.preview.as_ref().unwrap().text, "edited");
    }
}
