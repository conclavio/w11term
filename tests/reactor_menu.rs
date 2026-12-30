use windows_reactor::test::{Command, EventId, EventPayload, Pump, QueuedEvent, RecordingRuntime};
use windows_reactor::{
    Button, Callback, ChildrenControl, Menu, MenuExt, MenuItem, StackPanel, TextBox, View,
};

fn panel(item: MenuItem, on_click: Callback<String>) -> View {
    StackPanel::new().children((
        TextBox::new().on_text_changed(|_| {}),
        Button::new().menu(Menu::new([item], on_click)),
    ))
}

fn dispatch_across_observation(before: View, after: View) -> usize {
    let mut pump = Pump::new(RecordingRuntime::default());
    pump.mount_view(before).unwrap();
    let mut commands = pump.runtime().commands().iter().flatten();
    let owner = commands
        .clone()
        .find_map(|command| match command {
            Command::SetOwnedMenu { owner, .. } => Some(*owner),
            _ => None,
        })
        .unwrap();
    let text_event = commands
        .find_map(|command| match command {
            Command::SubscribeEvent {
                node,
                event: EventId::TextBoxTextChanged,
                revision,
            } => Some(QueuedEvent::new(
                *node,
                EventId::TextBoxTextChanged,
                *revision,
                EventPayload::Str("x".into()),
            )),
            _ => None,
        })
        .unwrap();

    // A native property observation forces reconciliation through unchanged subtrees.
    pump.queue_event(text_event);
    assert_eq!(pump.dispatch_events().unwrap(), 1);
    pump.runtime_mut().queue_owned_click(owner, "SSH Health");
    pump.update_view(after).unwrap();
    pump.dispatch_events().unwrap()
}

#[test]
fn unchanged_button_flyout_preserves_a_queued_click() {
    let view = panel(
        MenuItem::item("health", "SSH Health"),
        Callback::new(|label| assert_eq!(label, "SSH Health")),
    );
    assert_eq!(dispatch_across_observation(view.clone(), view), 1);
}

#[test]
fn changed_button_flyout_rejects_a_stale_click() {
    let item = MenuItem::item("health", "SSH Health");
    let callback = Callback::new(|_| panic!("stale click"));
    let before = panel(item.clone(), callback.clone());
    let rebound = panel(item, Callback::new(|_| panic!("stale click on new target")));
    let replaced = panel(MenuItem::item("files", "SSH Files"), callback);
    assert_eq!(dispatch_across_observation(before.clone(), rebound), 0);
    assert_eq!(dispatch_across_observation(before, replaced), 0);
}
