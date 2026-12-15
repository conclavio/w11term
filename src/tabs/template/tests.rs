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
    }
    for depth in 2..=MAX_DEPTH + 1 {
        tree = split(Axis::Rows, 0.5, tree, leaf(depth as u64 + 1));
        assert!(current.saved_template(&tree).is_none());
        tabs.split(a, (), Axis::Rows).unwrap();
        let offer = tabs.pane_balance().unwrap();
        assert_eq!(offer.saved_template(&tree).is_some(), depth <= MAX_DEPTH);
    }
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
