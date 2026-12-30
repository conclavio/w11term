use super::*;
use std::path::Path;

fn draft() -> Draft {
    Draft {
        ticket: Arc::new(()),
        target: Destination {
            source: (12, 9),
            tab: 2,
            group: 3,
            label: "fixture".into(),
            fingerprint: "fixture key".into(),
        },
        commands: vec!["unsent".into()],
        previous: [Some("earlier".into()), None, None],
        sets: Default::default(),
        saved: None,
        values: None,
        choices: None,
    }
}

fn send(draft: &mut Draft, path: &Path, action: Action, capacity: usize) {
    draft.edit_sets(draft.ticket.clone(), action, capacity, || {
        Ok(path.to_owned())
    });
}

fn open(draft: &mut Draft, path: &Path) {
    let commands = draft.commands.clone();
    send(draft, path, Action::Open(commands), 3);
}

fn pair() -> CheckSet {
    CheckSet {
        name: "Service".into(),
        commands: vec!["status {{unit}}".into(), "logs {{unit}}".into()],
    }
}

#[test]
fn sets_require_current_review_and_capacity_then_restore_the_prior_draft() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sets.json");
    Library::update(&path, None, Some(pair())).unwrap();
    let mut state = super::super::State {
        draft: Some(draft()),
        ..Default::default()
    };
    let draft = state.draft.as_mut().unwrap();
    let old = draft.ticket.clone();
    let original = draft.commands.clone();
    open(draft, &path);
    let picker_ticket = draft.ticket.clone();
    assert!(state.reviewed(&old, &original).is_none());
    assert!(state.reviewed(&picker_ticket, &original).is_none());

    let draft = state.draft.as_mut().unwrap();
    send(draft, &path, Action::Preview(0, String::new()), 3);
    let preview = draft.ticket.clone();
    send(draft, &path, Action::Load, 1);
    assert!(choices::same_commands(&draft.commands, &original));
    send(draft, &path, Action::Load, 3);
    assert_eq!(draft.commands[0].as_ref(), "status {{unit}}");
    assert_eq!(draft.commands[1].as_ref(), "logs {{unit}}");
    assert!(draft.previous[0].is_none());
    let loaded = draft.commands.clone();
    let current = draft.ticket.clone();
    assert!(state.reviewed(&preview, &loaded).is_none());
    assert_eq!(state.reviewed(&current, &loaded), Some((12, 9)));

    let draft = state.draft.as_mut().unwrap();
    open(draft, &path);
    send(draft, &path, Action::Restore, 3);
    assert!(choices::same_commands(&draft.commands, &original));
    assert_eq!(draft.previous[0].as_deref(), Some("earlier"));
    assert!(state.reviewed(&old, &original).is_none());
}

#[test]
fn stale_preview_or_save_cannot_substitute_a_different_set() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sets.json");
    let mut d = draft();
    let original = d.commands.clone();
    d.edit_sets(
        d.ticket.clone(),
        Action::Open(vec!["other".into()]),
        3,
        || panic!("stale"),
    );
    assert!(d.sets.picker.is_none());
    open(&mut d, &path);
    send(&mut d, &path, Action::StartSave, 3);
    send(&mut d, &path, Action::Name("mine".into()), 3);
    send(&mut d, &path, Action::Save("old name".into()), 3);
    assert!(!path.exists());
    send(&mut d, &path, Action::Save("mine".into()), 3);
    send(&mut d, &path, Action::Search("unsent".into()), 3);
    send(&mut d, &path, Action::Preview(0, "unsent".into()), 3);
    let ticket = d.ticket.clone();
    let saved = Library::load(&path).unwrap();
    Library::update(&path, Some(&saved.entries()[0]), Some(pair())).unwrap();
    send(&mut d, &path, Action::Load, 3);
    assert!(matches!(d.sets.picker.as_ref().unwrap().page, Page::Browse));
    d.edit_sets(ticket, Action::Load, 3, || panic!("stale click"));
    assert!(choices::same_commands(&d.commands, &original));
    assert!(d.sets.restore.is_none());
    assert!(d.sets.picker.as_ref().unwrap().matches().is_empty());
}

#[test]
fn editing_a_set_is_local_and_only_saves_the_exact_reviewed_revision() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sets.json");
    Library::update(&path, None, Some(pair())).unwrap();
    let mut d = draft();
    let initial = d.commands.clone();
    open(&mut d, &path);
    send(&mut d, &path, Action::Preview(0, String::new()), 3);
    send(&mut d, &path, Action::StartEdit, 3);
    send(&mut d, &path, Action::Name("Reordered".into()), 3);
    let ticket = d.ticket.clone();
    send(&mut d, &path, Action::MoveUp(1), 3);
    d.edit_sets(ticket, Action::Change(0, "stale".into()), 3, || panic!());
    send(&mut d, &path, Action::AddCheck, 3);
    send(&mut d, &path, Action::Change(2, "a\r\nb".into()), 3);
    send(&mut d, &path, Action::DropCheck(1), 3);
    let mut updated = pair();
    updated.name = "Reordered".into();
    updated.commands = vec!["logs {{unit}}".into(), "a\nb".into()];
    send(&mut d, &path, Action::Update(pair()), 3);
    assert_eq!(Library::load(&path).unwrap().entries(), &[pair()]);
    send(&mut d, &path, Action::Update(updated.clone()), 3);
    assert_eq!(Library::load(&path).unwrap().entries(), &[updated]);
    assert!(choices::same_commands(&initial, &d.commands));
}

#[test]
fn concurrent_edits_and_conflicting_names_never_remove_either_original() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sets.json");
    let first = pair();
    let mut second = pair();
    second.name = "Target".into();
    Library::update(&path, None, Some(first.clone())).unwrap();
    Library::update(&path, None, Some(second.clone())).unwrap();
    let mut d = draft();
    open(&mut d, &path);
    send(&mut d, &path, Action::Preview(0, String::new()), 3);
    send(&mut d, &path, Action::StartEdit, 3);
    send(&mut d, &path, Action::Name(second.name.clone()), 3);
    send(&mut d, &path, Action::Update(second.clone()), 3);
    assert_eq!(
        Library::load(&path).unwrap().entries(),
        &[first.clone(), second.clone()]
    );
    let mut concurrent = pair();
    concurrent.commands.reverse();
    Library::update(&path, Some(&first), Some(concurrent.clone())).unwrap();
    let mut stale = pair();
    stale.name = "Renamed".into();
    send(&mut d, &path, Action::Name(stale.name.clone()), 3);
    send(&mut d, &path, Action::Update(stale), 3);
    assert_eq!(
        Library::load(&path).unwrap().entries(),
        &[concurrent, second]
    );
    let picker = d.sets.picker.as_ref().unwrap();
    assert!(picker.notice.as_deref().unwrap().contains("changed"));
    assert!(matches!(picker.page, Page::Edit(..)));
}
