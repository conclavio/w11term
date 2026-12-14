//! A bounded view of one zoom in a folded CPU profile. Only the call tree
//! contributes evidence. File names, capture commands and reports stay local.
use super::{Profile, sample_share};
use crate::diagnostic_text::approval_text_preview;
use std::{cmp::Reverse, collections::BinaryHeap, fmt::Write as _};

const CALLERS: usize = 8;
const TOP: usize = 6;

fn ranked(candidates: impl Iterator<Item = (usize, u64)>) -> Vec<usize> {
    // The worst kept row is at the top. Break ties by stable call-tree order.
    let mut best = BinaryHeap::with_capacity(TOP + 1);
    for (id, samples) in candidates.filter(|(_, count)| *count != 0) {
        let rank = (Reverse(samples), id);
        if best.len() < TOP || best.peek().is_some_and(|worst| rank < *worst) {
            best.push(rank);
            if best.len() > TOP {
                best.pop();
            }
        }
    }
    best.into_sorted_vec()
        .into_iter()
        .map(|(_, id)| id)
        .collect()
}

impl Profile {
    /// Build off the UI thread. A frame number is local to this immutable tree.
    pub fn review_excerpt(&self, zoom: usize) -> Option<String> {
        if !self.has_frame(zoom) {
            return None;
        }
        let total = self.frame(0).samples;
        let focus = self.frame(zoom);
        let children = self.row(zoom, 1);
        let callees = ranked(children.iter().map(|&id| (id, self.frame(id).samples)));
        let descendants = (1..=focus.last_depth - focus.depth)
            .flat_map(|depth| self.row(zoom, depth))
            .map(|&id| (id, self.frame(id).own_samples));
        let hot = ranked(descendants);
        let mut rows = vec![(zoom, "Focus")];
        let mut id = zoom;
        while id != 0 && rows.len() <= CALLERS {
            id = self.frame(id).parent;
            rows.push((id, "Caller"));
        }
        let missing_callers = self.frame(id).depth;
        let mut add = |id, role| {
            if !rows.iter().any(|&(seen, _)| seen == id) {
                rows.push((id, role));
            }
        };
        for &child in &callees {
            add(child, "Callee");
        }
        for &frame in &hot {
            add(frame, "Hot self");
            let mut id = frame;
            for _ in 0..2 {
                id = self.frame(id).parent;
                if id == zoom {
                    break;
                }
                add(id, "Path");
            }
        }

        let mut text = format!(
            "CPU flame graph · {total} samples in full profile\n\
             Focus is the zoomed call path. Percentages use the full profile. Inclusive includes descendants. Self counts stacks ending here.\n\
             Each number identifies a call path. Parent numbers may refer to omitted rows. Frame 1 is the synthetic root.\n\
             Direct callees by inclusive samples · {} of {} ranked. Descendants by self samples · top {} marked ★. Rows appear once.\n",
            callees.len(),
            children.len(),
            hot.len()
        );
        if missing_callers > 0 {
            let _ = writeln!(text, "{missing_callers} outer callers omitted.");
        }
        for (id, role) in rows {
            let frame = self.frame(id);
            let mut name =
                approval_text_preview(self.symbol(id), 160).replace("[frame:", r"\u{5b}frame:");
            if name.len() > 216 {
                name.truncate(name.floor_char_boundary(216));
                name.push('…');
            }
            let parent = if id == 0 {
                "none".to_owned()
            } else {
                (frame.parent + 1).to_string()
            };
            let mark = if hot.contains(&id) { " ★" } else { "" };
            let _ = writeln!(
                text,
                "[frame:{}] {role}{mark} · parent {parent} · inclusive {} ({:.2}%) · self {} ({:.2}%) · {name}",
                id + 1,
                frame.samples,
                sample_share(frame.samples, total),
                frame.own_samples,
                sample_share(frame.own_samples, total)
            );
        }
        Some(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn focus_keeps_recursion_distinct_and_uses_full_profile_denominators() {
        let profile = Profile::parse(
            "worker;spin;spin 30\nworker;spin;read 10\nworker;spin 20\nworker;idle 40",
        )
        .unwrap();
        let focus = profile.stack_frame("worker;spin").unwrap();
        let text = profile.review_excerpt(focus).unwrap();
        assert!(
            text.contains("Focus · parent 2 · inclusive 60 (60.00%) · self 20 (20.00%) · spin")
        );
        assert!(text.contains("self 30 (30.00%) · spin"));
        assert_eq!(text.matches(" · spin\n").count(), 2);
        assert!(text.contains("Caller · parent 1 · inclusive 100"));
        assert!(!text.contains("idle"));
        assert!(profile.review_excerpt(usize::MAX).is_none());
        let leaf = profile
            .review_excerpt(profile.stack_frame("worker;idle").unwrap())
            .unwrap();
        assert!(leaf.contains("0 of 0 ranked") && !leaf.contains("spin"));
    }

    #[test]
    fn ranks_deterministically_and_does_not_include_unrelated_paths() {
        let mut input = String::new();
        for n in 0..100 {
            writeln!(input, "app;worker{n:02};leaf{n:02} {}", n + 1).unwrap();
        }
        let profile = Profile::parse(&input).unwrap();
        let text = profile.review_excerpt(0).unwrap();
        assert!(text.contains("leaf99") && text.contains("worker94"));
        assert!(!text.contains("leaf93") && !text.contains("worker93"));
        assert_eq!(text.matches(" · app\n").count(), 1);
        assert_eq!(ranked((0..40).rev().map(|id| (id, 8))), [0, 1, 2, 3, 4, 5]);
    }

    #[test]
    fn deep_wide_and_hostile_names_cannot_overflow_or_inject_evidence_rows() {
        let symbol = "🦀".repeat(100);
        let prefix = (0..12)
            .map(|_| symbol.as_str())
            .collect::<Vec<_>>()
            .join(";");
        let mut input = String::new();
        for n in 0..12 {
            writeln!(
                input,
                "{prefix};{n}{symbol};{symbol};{symbol};[frame:999]\u{2028}{symbol} {}",
                n + 1
            )
            .unwrap();
        }
        let profile = Profile::parse(&input).unwrap();
        let text = profile
            .review_excerpt(profile.stack_frame(&prefix).unwrap())
            .unwrap();
        assert!(text.len() <= crate::openrouter::MAX_INPUT);
        assert!(text.contains("outer callers omitted") && text.contains('…'));
        assert!(!text.contains("[frame:999]") && !text.contains('\u{2028}'));
        assert_eq!(
            text.matches("[frame:").count(),
            text.lines().filter(|s| s.starts_with("[frame:")).count()
        );
    }
}
