# Windows Reactor

The vendored source is the windows-reactor 0.100.0 crate published from
[a57cc321](https://github.com/microsoft/windows-rs/tree/a57cc321bfdbac6bb98c488ba49f399da8fcb98a/crates/libs/reactor).
Its original MIT and Apache-2.0 license files are included.

Local changes backport the element cursor property from
[windows-rs PR #5414](https://github.com/microsoft/windows-rs/pull/5414).
The 0.100.0 property reconciler sets or clears WinUI's protected cursor
on the Border through the Windows App SDK 2.4.0 ABI. Remove the local Cargo
patch when upgrading to a release that provides Border::pointer_cursor.

The local element reference can request scrolling after layout for the SFTP
log tail. [WinUI StartBringIntoView](https://learn.microsoft.com/windows/windows-app-sdk/api/winrt/microsoft.ui.xaml.uielement.startbringintoview)

The keyboard accelerator mapping exposes F, G, F3, Escape and the Shift
modifier for detached log windows. Each window registers its own shortcuts.

Compact toolbar buttons and toggle buttons can set native
[Control.Padding](https://learn.microsoft.com/windows/windows-app-sdk/api/winrt/microsoft.ui.xaml.controls.control.padding)
to reserve the content area for their icons.

An explicit tab strip width or selection change queues a scroll to the
selected header after layout. This keeps the selected header visible when
the native title bar narrows.

A menu attached to a TabViewItem uses WinUI's ContextFlyout property for
the mouse and keyboard context-menu gestures. The native TitleBar left
header accepts the tab strip in a pointer-interactive region. The runtime
refreshes its drag regions when the strip width changes independently of
the window.

The explicit `button_context_menu` attachment uses the same native
ContextFlyout for sidebar buttons so their main click action still selects
the tab or pane. Regular button menus keep the primary flyout behavior.

Regular button flyouts retain queued clicks when a native property update
revisits the same button, menu items and callback. Changing the target,
items or callback still invalidates clicks from the old menu.

Border queues PointerReleased before releasing capture so a synchronous
PointerCaptureLost cannot cancel a completed chart selection.

The TextBox reconciler applies AcceptsReturn before the initial text value
so WinUI preserves multiline previews.

`AutomationExt::automation_help_text` sets and clears the native WinUI
AutomationProperties.HelpText attached property. Tab headers expose connection
details separately from their names and unread counts.

The TextBox runtime queues changes from the Text dependency property so a
form submission can consume the latest value before WinUI raises TextChanged.

RichTextBlock supports a font family and per-run foreground colors. The
native projection uses the FontFamily factory and text element setters from
the Windows App SDK 2.4.0 WinMD.

RichTextBlock renders a hyperlink as plain text if the native URI or
navigation property cannot be set. The rest of the paragraph still renders.

RichTextInline::Action uses the WinUI Hyperlink Click event from the SDK
2.4.0 WinMD. It queues a local numeric action through RichText::on_action
without setting NavigateUri. Detached log readers use it for line numbers.

`ScrollViewer::on_scroll_up` uses WinUI's VerticalOffset dependency property
and checks ScrollableHeight to ignore movement clamped to the bottom during
layout. It registers a native callback only while the app is following a
streaming analysis reply. The bindings expose the existing property slots
and IDependencyObject.GetValue.
