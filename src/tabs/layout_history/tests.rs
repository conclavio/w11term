use super::*;
use LayoutDirection::{Redo, Undo};

fn pair() -> (Tabs<&'static str>, TabId, TabId) {
    let mut tabs = Tabs::default();
    let a = tabs.insert("shell");
    let b = tabs.split(a, "logs", Axis::Columns).unwrap();
    (tabs, a, b)
}

fn plan(tabs: &Tabs<&str>, direction: LayoutDirection) -> BalancedPanes {
    tabs.pane_restore(direction)
        .unwrap()
        .measure(9.0, |_, _| Some((500.0, 40.0)))
        .unwrap()
}

fn step(tabs: &mut Tabs<&str>, direction: LayoutDirection) {
    assert!(tabs.balance_panes(plan(tabs, direction)));
}

#[test]
fn mixed_edits_restore_exact_trees_without_changing_sessions_or_focus() {
    let (mut tabs, a, b) = pair();
    let c = tabs.split(b, "local", Axis::Rows).unwrap();
    assert!(tabs.initialize_ratio(&[], 0.4375));
    assert!(tabs.initialize_ratio(&[true], 0.655));
    let mut trees = vec![tabs.active_layout().unwrap().clone()];
    assert!(tabs.pane_restore(Undo).is_none());
    tabs.rotate_split(tabs.pane_rotation().unwrap()).unwrap();
    trees.push(tabs.active_layout().unwrap().clone());
    assert!(tabs.swap_panes(tabs.pane_swap(Direction::Left).unwrap()));
    trees.push(tabs.active_layout().unwrap().clone());
    let grid = tabs
        .pane_balance()
        .unwrap()
        .measure_arrangement(Arrangement::Grid, 9.0, |_, _| Some((500.0, 40.0)))
        .unwrap();
    assert!(tabs.balance_panes(grid));
    trees.push(tabs.active_layout().unwrap().clone());
    tabs.select(a);
    for saved in trees.iter().rev().skip(1) {
        step(&mut tabs, Undo);
        assert_eq!(tabs.active_layout(), Some(saved));
        assert_eq!(tabs.active_id(), Some(a));
    }
    assert!(tabs.pane_restore(Undo).is_none());
    for saved in &trees[1..] {
        step(&mut tabs, Redo);
        assert_eq!(tabs.active_layout(), Some(saved));
        assert_eq!(tabs.active_id(), Some(a));
    }
    assert!(tabs.pane_restore(Redo).is_none());
    assert_eq!(
        [a, b, c].map(|id| *tabs.get(id).unwrap()),
        ["shell", "logs", "local"]
    );
}

#[test]
fn divider_moves_coalesce_and_returning_to_start_preserves_redo() {
    let (mut tabs, _, _) = pair();
    let start = tabs.active_layout().unwrap().clone();
    let mut gesture = DividerGesture::default();
    for tick in 1..=55 {
        assert!(tabs.drag_divider(&[], 0.5 + f64::from(tick) / 200.0, &mut gesture));
    }
    let end = tabs.active_layout().unwrap().clone();
    step(&mut tabs, Undo);
    assert_eq!(tabs.active_layout(), Some(&start));
    assert!(tabs.pane_restore(Undo).is_none());
    let mut cancelled = DividerGesture::default();
    assert!(tabs.drag_divider(&[], 0.3, &mut cancelled));
    assert!(tabs.drag_divider(&[], 0.5, &mut cancelled));
    assert!(!tabs.drag_divider(&[], 0.5, &mut cancelled));
    assert!(tabs.set_ratio(&[], 0.5));
    assert!(!tabs.set_ratio(&[false], 0.3));
    assert!(tabs.pane_restore(Undo).is_none());
    step(&mut tabs, Redo);
    assert_eq!(tabs.active_layout(), Some(&end));
    step(&mut tabs, Undo);
    assert!(tabs.set_ratio(&[], 0.42));
    assert!(tabs.pane_restore(Redo).is_none());
}

#[test]
fn stale_offers_and_insufficient_space_do_not_consume_history() {
    let (mut tabs, a, _) = pair();
    tabs.set_ratio(&[], 0.25);
    tabs.set_ratio(&[], 0.625);
    let undo = tabs.pane_restore(Undo).unwrap();
    assert!(!undo.fits(9.0, |_, _| Some((60.0, 40.0))));
    assert!(undo.measure(9.0, |_, _| None).is_none());
    assert_eq!(tabs.pane_restore(Undo).unwrap(), undo);
    let stale = plan(&tabs, Undo);
    tabs.set_ratio(&[], 0.75);
    tabs.set_ratio(&[], 0.625);
    // Same current tree as before, but the previous layout has changed.
    assert!(!tabs.balance_panes(stale));
    let offered = plan(&tabs, Undo);
    tabs.toggle_zoom();
    assert!(tabs.pane_restore(Undo).is_none());
    assert!(!tabs.balance_panes(offered));
    tabs.toggle_zoom();
    let offered = plan(&tabs, Undo);
    tabs.insert("other");
    assert!(!tabs.balance_panes(offered));
    tabs.select(a);
    step(&mut tabs, Undo);
    assert!(matches!(
        tabs.active_layout(),
        Some(Layout::Split { ratio: 0.75, .. })
    ));
}

#[test]
fn membership_changes_reset_history_but_moves_of_the_whole_tab_keep_it() {
    let (mut tabs, a, b) = pair();
    tabs.set_ratio(&[], 0.25);
    let mut moved = tabs.take_group(a).unwrap();
    let other = moved
        .duplicate_active_group(|v| Ok::<_, ()>(*v), |v| v)
        .unwrap()
        .unwrap();
    assert_ne!(a, other);
    assert!(moved.pane_restore(Undo).is_none());
    moved.select(a);
    let detached = moved.detach_pane(b).unwrap();
    moved.return_detached_pane(*detached);
    step(&mut moved, Undo);
    let c = moved.split(a, "third", Axis::Rows).unwrap();
    assert!(moved.pane_restore(Redo).is_none());
    moved.set_ratio(&[], 0.7);
    let offered = plan(&moved, Undo);
    moved.remove(c);
    assert!(moved.pane_restore(Undo).is_none());
    assert!(!moved.balance_panes(offered));
    moved.set_ratio(&[], 0.3);
    let d = moved.insert("elsewhere");
    moved.split(d, "sibling", Axis::Rows).unwrap();
    moved.set_ratio(&[], 0.4);
    assert!(moved.move_to_tab_in_background(b, d, Direction::Left));
    assert!(moved.pane_restore(Undo).is_none());
    moved.select(a);
    assert!(moved.pane_restore(Undo).is_none());
}

#[test]
fn revisions_cover_every_visible_change_without_reusing_an_old_tree_version() {
    let (mut tabs, a, b) = pair();
    let revision = |tabs: &Tabs<&str>| tabs.layout_revision(a).unwrap();
    let mut seen = std::collections::HashSet::new();
    assert!(seen.insert(revision(&tabs)));
    assert!(tabs.set_ratio(&[], 0.5));
    tabs.select(a);
    tabs.toggle_zoom();
    tabs.toggle_zoom();
    assert!(seen.contains(&revision(&tabs)));
    let mut drag = DividerGesture::default();
    for ratio in [0.4, 0.3, 0.5] {
        assert!(tabs.drag_divider(&[], ratio, &mut drag));
        assert!(seen.insert(revision(&tabs)));
    }
    tabs.set_ratio(&[], 0.7);
    assert!(seen.insert(revision(&tabs)));
    step(&mut tabs, Undo);
    assert!(seen.insert(revision(&tabs)));
    step(&mut tabs, Redo);
    assert!(seen.insert(revision(&tabs)));
    let other = tabs.insert("other");
    assert!(seen.insert(tabs.layout_revision(other).unwrap()));
    assert!(tabs.move_to_tab_in_background(b, other, Direction::Right));
    assert!(seen.insert(revision(&tabs)));
    assert!(seen.insert(tabs.layout_revision(other).unwrap()));
}

#[test]
fn multi_axis_resize_commits_once_and_history_is_bounded() {
    let (mut tabs, _, b) = pair();
    tabs.split(b, "third", Axis::Rows).unwrap();
    let start = tabs.active_layout().unwrap().clone();
    assert!(!tabs.resize_dividers(&[(vec![], 0.6), (vec![false], 0.4)]));
    assert_eq!(tabs.active_layout(), Some(&start));
    assert!(tabs.resize_dividers(&[(vec![], 0.6), (vec![true], 0.4)]));
    step(&mut tabs, Undo);
    assert_eq!(tabs.active_layout(), Some(&start));
    assert!(tabs.pane_restore(Undo).is_none());
    for n in 0..LIMIT + 5 {
        assert!(tabs.set_ratio(&[], 0.2 + n as f64 / 100.0));
    }
    for _ in 0..LIMIT {
        step(&mut tabs, Undo);
    }
    assert!(tabs.pane_restore(Undo).is_none());
    for _ in 0..LIMIT {
        step(&mut tabs, Redo);
    }
    assert!(tabs.pane_restore(Redo).is_none());
}
