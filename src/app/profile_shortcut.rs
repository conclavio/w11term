use super::*;
use crate::workspace_window::shortcut;

impl TerminalApp {
    pub(super) fn shortcut_window_options(&self) -> shortcut::WindowOptions {
        let windows = self.windows.borrow();
        shortcut::WindowOptions {
            flags: w11term::options::WindowFlags {
                focus_mode: windows.focus_mode(),
                fullscreen: windows.fullscreen(),
                always_on_top: windows.always_on_top().unwrap_or(false),
            },
            name: self.window_name.clone(),
            summon: self.keyboard.summon_chord(),
            drop_down: windows
                .drop_down()
                .then(|| (windows.drop_down_height(), windows.auto_hide.enabled())),
        }
    }

    pub(super) fn save_profile_shortcut(
        &mut self,
        name: String,
        directory: Option<String>,
        ctx: &ComponentContext<Self>,
    ) {
        if !self.can_use_profile_catalog() {
            return;
        }
        let Some(owner) = self.keyboard.hwnd().map(|window| window.0 as usize) else {
            return;
        };
        let Some(source) = self.catalog.source(&name) else {
            return;
        };
        let profiles = self.store.path().to_owned();
        let window = self.shortcut_window_options();
        self.saving_profile_shortcut = true;
        ctx.spawn_background_with_rejection(
            move |scope| {
                let result = (|| -> anyhow::Result<()> {
                    let directory = directory.as_deref();
                    let key = source.profile_shortcut_key(&name, directory)?;
                    let title = directory
                        .and_then(|path| std::path::Path::new(path).file_name())
                        .map(|leaf| format!("{} - {name}", leaf.to_string_lossy()))
                        .unwrap_or_else(|| name.clone());
                    let purpose =
                        file_picker::Purpose::WindowsShortcut(shortcut::filename(&title), window);
                    if let Some(selection) = file_picker::pick(owner, purpose)?
                        && !scope.is_cancelled()
                    {
                        shortcut::save_profile(
                            &selection.path,
                            &profiles,
                            &name,
                            directory,
                            &key,
                            &selection.shortcut,
                        )?;
                    }
                    Ok(())
                })();
                Message::ProfileShortcutFinished(result.map_err(|error| format!("{error:#}")))
            },
            Message::ProfileShortcutFinished(Err("The file worker is unavailable.".into())),
        );
    }
}
