use super::{IFileDialog, IFileDialogCustomize, Interface, WindowOptions, wincore};
use windows::core::HSTRING;

const NAME: u32 = 0x4b20;
const SUMMON: u32 = 0x4b21;
const DROP_DOWN: u32 = 0x4b22;
const FOCUS: u32 = 0x4b23;
const FULLSCREEN: u32 = 0x4b24;
const TOPMOST: u32 = 0x4b25;

pub(super) struct Choices {
    controls: IFileDialogCustomize,
    window: WindowOptions,
}

impl Choices {
    pub(super) fn offer(
        dialog: &IFileDialog,
        window: WindowOptions,
    ) -> wincore::Result<Option<Self>> {
        if window.name.is_none()
            && window.summon.is_none()
            && window.drop_down.is_none()
            && window.flags == Default::default()
        {
            return Ok(None);
        }
        let controls = dialog.cast::<IFileDialogCustomize>()?;
        let offer = |id, label: String| unsafe {
            controls.AddCheckButton(id, &HSTRING::from(label), false)
        };
        if let Some(name) = &window.name {
            offer(
                NAME,
                format!("Window name ({})", name.as_str().replace('&', "&&")),
            )?;
        }
        if let Some(chord) = window.summon {
            offer(SUMMON, format!("Summon key ({chord})"))?;
        }
        if let Some((height, auto_hide)) = window.drop_down {
            let suffix = if auto_hide { ", auto-hide" } else { "" };
            offer(
                DROP_DOWN,
                format!("Drop-down ({}%{suffix})", height.percent()),
            )?;
        }
        for (enabled, id, label) in [
            (window.flags.fullscreen, FULLSCREEN, "Fullscreen"),
            (window.flags.focus_mode, FOCUS, "Focus mode"),
            (window.flags.always_on_top, TOPMOST, "Always on top"),
        ] {
            if enabled {
                offer(id, label.into())?;
            }
        }
        Ok(Some(Self { controls, window }))
    }

    pub(super) fn selected(self) -> wincore::Result<WindowOptions> {
        let mut selected = self.window;
        let checked = |id| unsafe {
            self.controls
                .GetCheckButtonState(id)
                .map(|state| state.as_bool())
        };
        if selected.name.is_some() && !checked(NAME)? {
            selected.name = None;
        }
        if selected.summon.is_some() && !checked(SUMMON)? {
            selected.summon = None;
        }
        if selected.drop_down.is_some() && !checked(DROP_DOWN)? {
            selected.drop_down = None;
        }
        selected.flags.focus_mode = selected.flags.focus_mode && checked(FOCUS)?;
        selected.flags.fullscreen = selected.flags.fullscreen && checked(FULLSCREEN)?;
        selected.flags.always_on_top = selected.flags.always_on_top && checked(TOPMOST)?;
        Ok(selected)
    }
}
