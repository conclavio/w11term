use super::*;
use crate::workspace::{SavedPane, SavedSource};

fn leaf(slot: u64) -> SavedLayout {
    SavedLayout::Leaf(SavedPane {
        slot,
        source: SavedSource::SavedProfile("missing profile".into()),
        pane_name: Some("saved label".to_owned().try_into().unwrap()),
        font_size: Some(19.0),
    })
}

fn split(axis: Axis, ratio: f64, first: SavedLayout, second: SavedLayout) -> SavedLayout {
    SavedLayout::Split {
        axis,
        ratio,
        first: Box::new(first),
        second: Box::new(second),
    }
}

fn roomy(_: TabId, _: Axis) -> Option<(f64, f64)> {
    Some((600.0, 32.0))
}

#[test]
fn template_uses_live_traversal_order_preserves_focus_and_is_one_exact_undo_step() {
    let mut tabs = Tabs::default();
    let a = tabs.insert("SSH");
    let b = tabs.split(a, "PowerShell", Axis::Columns).unwrap();
    let c = tabs.split(a, "logs", Axis::Rows).unwrap();
    assert!(tabs.initialize_ratio(&[], 0.4375));
    let original = tabs.active_layout().unwrap().clone();
    let saved = split(
        Axis::Rows,
        0.61,
        leaf(90),
        split(Axis::Columns, 0.27, leaf(5), leaf(20)),
    );
    let offer = tabs.pane_balance().unwrap();
    let template = offer.saved_template(&saved).unwrap();
    assert!(!template.unchanged());
    assert_eq!(
        template.layout(),
        &Layout::Split {
            axis: Axis::Rows,
            ratio: 0.61,
            first: Box::new(Layout::Leaf(a)),
            second: Box::new(Layout::Split {
                axis: Axis::Columns,
                ratio: 0.27,
                first: Box::new(Layout::Leaf(c)),
                second: Box::new(Layout::Leaf(b)),
            }),
        }
    );
    // Even changed slot numbers and a completely different launch recipe
    // yield the same geometry. They cannot influence the running sessions.
    let mut command = leaf(8);
    let SavedLayout::Leaf(pane) = &mut command else {
        unreachable!()
    };
    pane.source = SavedSource::Startup {
        connection: Box::new(SavedSource::SavedProfile("another profile".into())),
        launch: serde_json::from_value(serde_json::json!({
            "host":"example.invalid","user":"someone","port":22,"command":"echo unrelated"
        }))
        .unwrap(),
    };
    let other = split(
        Axis::Rows,
        0.61,
        command,
        split(Axis::Columns, 0.27, leaf(9), leaf(10)),
    );
    assert_eq!(offer.saved_template(&other).unwrap(), template);
    let dividers = SavedDividers::from_saved(&other).unwrap();
    assert_eq!(SavedDividers::from_saved(&saved).unwrap(), dividers);
    let debug = format!("{dividers:?}");
    for private in [
        "echo unrelated",
        "another profile",
        "missing profile",
        "saved label",
        "example.invalid",
        "someone",
    ] {
        assert!(!debug.contains(private));
    }
    tabs.select(b);
    assert!(tabs.balance_panes(template.measure(9.0, roomy).unwrap()));
    assert_eq!(tabs.active_layout(), Some(template.layout()));
    assert_eq!(tabs.active_id(), Some(b));
    assert_eq!(
        [a, b, c].map(|id| *tabs.get(id).unwrap()),
        ["SSH", "PowerShell", "logs"]
    );

    let revision = tabs.layout_revision(a);
    let same = tabs.pane_balance().unwrap().saved_template(&saved).unwrap();
    assert!(same.unchanged());
    assert!(!tabs.balance_panes(same.measure(9.0, roomy).unwrap()));
    assert_eq!(tabs.layout_revision(a), revision);
    let undo = tabs.pane_restore(LayoutDirection::Undo).unwrap();
    assert!(tabs.balance_panes(undo.measure(9.0, roomy).unwrap()));
    assert_eq!(tabs.active_layout(), Some(&original));
    assert!(tabs.pane_restore(LayoutDirection::Undo).is_none());
}

#[test]
fn main_first_preserves_the_other_sessions_and_undoes_exactly() {
    let mut tabs = Tabs::default();
    let a = tabs.insert("SSH");
    let b = tabs.split(a, "PowerShell", Axis::Columns).unwrap();
    let c = tabs.split(a, "logs", Axis::Rows).unwrap();
    let d = tabs.split(b, "stats", Axis::Rows).unwrap();
    tabs.select(c);
    let before = tabs.pane_balance().unwrap();
    for (axis, stack) in [
        (Axis::Columns, Arrangement::Rows),
        (Axis::Rows, Arrangement::Columns),
    ] {
        let template = before.main_template(c, axis).unwrap();
        assert_eq!(
            template.layout(),
            &Layout::Split {
                axis,
                ratio: 0.6,
                first: Box::new(Layout::Leaf(c)),
                second: Box::new(stack.layout(&[a, b, d])),
            }
        );
        assert!(tabs.balance_panes(template.measure(9.0, roomy).unwrap()));
        assert_eq!(tabs.active_id(), Some(c));
        assert_eq!(tabs.active_layout(), Some(template.layout()));
        assert!(
            tabs.pane_balance()
                .unwrap()
                .main_template(c, axis)
                .unwrap()
                .unchanged()
        );
        let undo = tabs.pane_restore(LayoutDirection::Undo).unwrap();
        assert!(tabs.balance_panes(undo.measure(9.0, roomy).unwrap()));
        assert_eq!(tabs.pane_balance(), Some(before.clone()));
        assert!(tabs.pane_restore(LayoutDirection::Undo).is_none());
    }
}

#[test]
fn main_fit_uses_the_promoted_panes_own_cell_and_rejects_missing_or_duplicate_ids() {
    let mut tabs = Tabs::default();
    let a = tabs.insert(());
    let b = tabs.split(a, (), Axis::Rows).unwrap();
    let c = tabs.split(b, (), Axis::Rows).unwrap();
    let mut current = tabs.pane_balance().unwrap();
    assert!(current.main_template(u64::MAX, Axis::Rows).is_none());
    for (span, main, fits) in [(109.0, c, true), (109.0, b, false), (89.0, c, false)] {
        let sample = |id, axis| {
            Some(match axis {
                Axis::Columns if id == c => (span, 55.0),
                Axis::Columns => (span, 20.0),
                Axis::Rows => (120.0, 28.0),
            })
        };
        let samples = current.template_measurements(9.0, sample).unwrap();
        let template = current.main_template(main, Axis::Columns).unwrap();
        assert_eq!(samples.fits(&template), fits);
        assert_eq!(template.measure(9.0, sample).is_some(), fits);
    }
    Arc::make_mut(&mut current.layout).replace_leaves(&mut |id| if id == a { b } else { id });
    assert!(current.main_template(c, Axis::Rows).is_none());
}

#[test]
fn borrowing_an_open_split_changes_only_the_target_and_undoes_in_one_step() {
    let mut tabs = Tabs::default();
    let source = tabs.insert("top");
    let lower = tabs.split(source, "bottom left", Axis::Rows).unwrap();
    let right = tabs.split(lower, "bottom right", Axis::Columns).unwrap();
    assert!(tabs.set_ratio(&[], 0.625));
    assert!(tabs.set_ratio(&[true], 0.375));
    let original = tabs.group_layout(source).unwrap().clone();
    let revision = tabs.layout_revision(source).unwrap();
    assert!(tabs.toggle_zoom());

    let a = tabs.insert("SSH");
    let b = tabs.split(a, "PowerShell", Axis::Columns).unwrap();
    let c = tabs.split(a, "logs", Axis::Rows).unwrap();
    tabs.select(b);
    let before = tabs.pane_balance().unwrap();
    let dividers = SavedDividers::from_live(tabs.group_layout(source).unwrap()).unwrap();
    let same = split(
        Axis::Rows,
        0.625,
        leaf(7),
        split(Axis::Columns, 0.375, leaf(3), leaf(8)),
    );
    assert_eq!(dividers, SavedDividers::from_saved(&same).unwrap());
    let template = before.bind_dividers(&dividers).unwrap();
    assert_eq!(template.layout().leaves(), [a, c, b]);
    assert_eq!(
        SavedDividers::from_live(template.layout()).unwrap(),
        dividers
    );
    assert!(tabs.balance_panes(template.measure(9.0, roomy).unwrap()));
    assert_eq!(tabs.active_id(), Some(b));
    assert_eq!(tabs.active_layout(), Some(template.layout()));
    assert_eq!(tabs.group_layout(source), Some(&original));
    assert_eq!(tabs.group_focus(source), Some(right));
    assert!(tabs.group_zoomed(source));
    assert_eq!(tabs.layout_revision(source), Some(revision));

    let undo = tabs.pane_restore(LayoutDirection::Undo).unwrap();
    assert!(tabs.balance_panes(undo.measure(9.0, roomy).unwrap()));
    assert_eq!(tabs.pane_balance(), Some(before));
    assert!(tabs.pane_restore(LayoutDirection::Undo).is_none());
    assert_eq!(tabs.layout_revision(source), Some(revision));
}

#[test]
fn dispatch_snapshot_can_rebind_only_to_the_same_pane_count() {
    fn assert_dispatch<T: Send + 'static>() {}
    assert_dispatch::<SavedDividers>();
    let saved = SavedDividers::from_saved(&split(
        Axis::Rows,
        0.4,
        split(Axis::Columns, 0.3, leaf(8), leaf(12)),
        leaf(2),
    ))
    .unwrap();
    let mut tabs = Tabs::default();
    for _ in 0..2 {
        let first = tabs.insert(());
        let last = tabs.split(first, (), Axis::Columns).unwrap();
        assert!(tabs.pane_balance().unwrap().bind_dividers(&saved).is_none());
        let middle = tabs.split(first, (), Axis::Rows).unwrap();
        let template = tabs.pane_balance().unwrap().bind_dividers(&saved).unwrap();
        assert_eq!(template.layout().leaves(), [first, middle, last]);
        assert!(tabs.balance_panes(template.measure(6.0, roomy).unwrap()));
        assert!(
            tabs.pane_balance()
                .unwrap()
                .bind_dividers(&saved)
                .unwrap()
                .unchanged()
        );
        tabs.split(middle, (), Axis::Columns).unwrap();
        assert!(tabs.pane_balance().unwrap().bind_dividers(&saved).is_none());
    }
}

#[test]
fn snapshot_limits_pane_count_even_in_a_shallow_tree() {
    fn balanced(start: u64, count: usize) -> SavedLayout {
        if count == 1 {
            return leaf(start);
        }
        let left = count / 2;
        split(
            Axis::Rows,
            0.5,
            balanced(start, left),
            balanced(start + left as u64, count - left),
        )
    }
    assert!(SavedDividers::from_saved(&leaf(1)).is_none());
    assert!(SavedDividers::from_saved(&balanced(1, MAX_WORKSPACE_PANES)).is_some());
    assert!(SavedDividers::from_saved(&balanced(1, MAX_WORKSPACE_PANES + 1)).is_none());
    let ids: Vec<_> = (1..=MAX_WORKSPACE_PANES as u64 + 1).collect();
    let full = Arrangement::Grid.layout(&ids[..MAX_WORKSPACE_PANES]);
    assert!(SavedDividers::from_live(&Layout::Leaf(1)).is_none());
    assert!(SavedDividers::from_live(&full).is_some());
    assert!(SavedDividers::from_live(&Arrangement::Grid.layout(&ids)).is_none());
}

#[test]
fn reject_wrong_counts_bad_weights_and_excessive_depth() {
    let mut tabs = Tabs::default();
    let a = tabs.insert(());
    tabs.split(a, (), Axis::Columns).unwrap();
    let current = tabs.pane_balance().unwrap();
    assert!(current.saved_template(&leaf(1)).is_none());
    let mut tree = split(Axis::Columns, 0.5, leaf(1), leaf(2));
    for ratio in [0.0, 1.0, -0.1, f64::NAN, f64::INFINITY] {
        let bad = split(Axis::Columns, ratio, leaf(1), leaf(2));
        assert!(current.saved_template(&bad).is_none());
        let bad = Layout::Split {
            axis: Axis::Rows,
            ratio,
            first: Box::new(Layout::Leaf(1)),
            second: Box::new(Layout::Leaf(2)),
        };
        assert!(SavedDividers::from_live(&bad).is_none());
    }
    for depth in 2..=MAX_DEPTH + 1 {
        tree = split(Axis::Rows, 0.5, tree, leaf(depth as u64 + 1));
        assert!(current.saved_template(&tree).is_none());
        tabs.split(a, (), Axis::Rows).unwrap();
        let offer = tabs.pane_balance().unwrap();
        assert_eq!(offer.saved_template(&tree).is_some(), depth <= MAX_DEPTH);
        assert_eq!(
            SavedDividers::from_live(offer.layout()).is_some(),
            depth <= MAX_DEPTH
        );
    }
}

#[test]
fn picker_samples_each_axis_once_and_agrees_with_exact_fit_for_mixed_cells() {
    let mut tabs = Tabs::default();
    let a = tabs.insert(());
    let b = tabs.split(a, (), Axis::Columns).unwrap();
    let c = tabs.split(a, (), Axis::Rows).unwrap();
    let live = tabs.pane_balance().unwrap();
    for divider in [6.0, 7.5, 9.0] {
        let sample = |id, axis| {
            Some(match axis {
                Axis::Columns if id == b => (218.0, 47.0),
                Axis::Columns => (156.5, 23.5),
                Axis::Rows if id == c => (64.5, 38.2),
                Axis::Rows if id == a => (120.0, 30.0),
                Axis::Rows => (200.0, 50.0),
            })
        };
        let mut calls = Vec::new();
        let measured = live
            .template_measurements(divider, |id, axis| {
                calls.push((id, axis));
                sample(id, axis)
            })
            .unwrap();
        assert_eq!(
            calls,
            [Axis::Columns, Axis::Rows]
                .into_iter()
                .flat_map(|axis| [a, c, b].map(|id| (id, axis)))
                .collect::<Vec<_>>()
        );
        for ratio in [0.05, 0.25, 0.5, 0.75, 0.95] {
            for axis in [Axis::Rows, Axis::Columns] {
                let tree = split(
                    axis,
                    ratio,
                    split(Axis::Columns, 0.3, leaf(1), leaf(2)),
                    leaf(3),
                );
                let candidate = live.saved_template(&tree).unwrap();
                let exact = candidate.fits(divider, sample);
                assert_eq!(measured.fits(&candidate), exact);
                assert_eq!(measured.fits(&candidate), exact);
                if ratio == 0.5 {
                    assert!(exact);
                }
                if ratio == 0.95 {
                    assert!(!exact);
                }
            }
        }
        assert_eq!(calls.len(), 6);
    }
}

#[test]
fn picker_snapshot_tracks_exact_measurements_dividers_and_live_ownership() {
    let mut tabs = Tabs::default();
    let a = tabs.insert(());
    let b = tabs.split(a, (), Axis::Columns).unwrap();
    let live = tabs.pane_balance().unwrap();
    let tree = split(Axis::Rows, 0.25, leaf(8), leaf(3));
    let candidate = live.saved_template(&tree).unwrap();
    let capture =
        |divider, span, minimum| live.template_measurements(divider, |_, _| Some((span, minimum)));
    let snapshot = capture(7.5, 136.0, 32.0).unwrap();
    assert!(snapshot.fits(&candidate));
    assert_eq!(snapshot, capture(7.5, 136.0, 32.0).unwrap());
    for changed in [
        capture(7.5, 135.99, 32.0),
        capture(7.5, 136.0, 32.1),
        capture(9.0, 136.0, 32.0),
    ] {
        let changed = changed.unwrap();
        assert_ne!(snapshot, changed);
        assert!(!changed.fits(&candidate));
    }
    assert!(capture(f64::NAN, 136.0, 32.0).is_none());
    assert!(capture(7.5, 0.99, 32.0).is_none());
    assert!(capture(7.5, 136.0, 0.0).is_none());
    assert!(
        live.template_measurements(7.5, |id, axis| {
            (id != b || axis != Axis::Rows).then_some((136.0, 32.0))
        })
        .is_none()
    );
    let mut wrong = candidate.clone();
    wrong.expected.group = b;
    assert!(!snapshot.fits(&wrong));
    let mut reordered = candidate.clone();
    Arc::make_mut(&mut reordered.target).replace_leaves(&mut |id| if id == a { b } else { a });
    assert!(!snapshot.fits(&reordered));
    tabs.set_ratio(&[], 0.6);
    let changed = tabs.pane_balance().unwrap().saved_template(&tree).unwrap();
    assert!(!snapshot.fits(&changed));
}

#[test]
fn recheck_tab_zoom_and_dividers_and_never_clamp_an_infeasible_template() {
    let mut tabs = Tabs::default();
    let a = tabs.insert(());
    tabs.split(a, (), Axis::Columns).unwrap();
    let saved = split(Axis::Rows, 0.25, leaf(8), leaf(3));
    let template = tabs.pane_balance().unwrap().saved_template(&saved).unwrap();
    assert!(!template.fits(7.5, |_, _| None));
    // The shared height must leave 32 physical pixels in the first quarter.
    assert!(template.measure(7.5, |_, _| Some((135.0, 32.0))).is_none());
    assert!(template.fits(7.5, |_, _| Some((136.0, 32.0))));
    let plan = || template.measure(7.5, roomy).unwrap();
    tabs.toggle_zoom();
    assert!(tabs.pane_balance().is_none());
    assert!(!tabs.balance_panes(plan()));
    tabs.toggle_zoom();
    tabs.insert(());
    assert!(!tabs.balance_panes(plan()));
    tabs.select(a);
    tabs.set_ratio(&[], 0.625);
    assert!(!tabs.balance_panes(plan()));
    assert!(matches!(
        tabs.active_layout(),
        Some(Layout::Split { ratio: 0.625, .. })
    ));
}
