use super::{IFileDialog, IFileDialogCustomize, Interface, WindowOptions, wincore};
use windows::core::HSTRING;

const NAME: u32 = 0x4b20;
const SUMMON: u32 = 0x4b21;
const DROP_DOWN: u32 = 0x4b22;

pub(super) struct Choices {
    controls: IFileDialogCustomize,
    window: WindowOptions,
}

impl Choices {
    pub(super) fn offer(
        dialog: &IFileDialog,
        window: WindowOptions,
    ) -> wincore::Result<Option<Self>> {
        if window.name.is_none() && window.summon.is_none() && window.drop_down.is_none() {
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
        Ok(selected)
    }
}
