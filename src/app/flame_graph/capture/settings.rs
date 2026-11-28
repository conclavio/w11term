use super::{Action, send};
use crate::app::flame_graph::{Action as ViewerAction, Outcome as ViewerOutcome, Panel, message};
use crate::app::*;
use w11term::ssh::CpuCaptureSettings;

pub enum Choice {
    Load,
    Save,
    SaveReport,
}

pub enum Outcome {
    Loaded(CpuCaptureSettings),
    Saved,
}

pub(super) fn controls(idle: bool, ctx: &ViewContext<TerminalApp>) -> KeyedView {
    KeyedView::new(
        "capture-settings",
        StackPanel::new()
            .orientation(Orientation::Horizontal)
            .spacing(8.0)
            .children((
                Button::new()
                    .is_enabled(idle)
                    .on_click(ctx.callback(|_| send(Action::Settings(Choice::Load))))
                    .content("Load settings…"),
                Button::new()
                    .is_enabled(idle)
                    .on_click(ctx.callback(|_| send(Action::Settings(Choice::Save))))
                    .content("Save settings…"),
            )),
    )
}

impl TerminalApp {
    pub(super) fn choose_cpu_settings(&mut self, choice: Choice, ctx: &ComponentContext<Self>) {
        let panel = &mut self.flame_graph;
        if !panel.open || panel.pending.is_some() {
            return;
        }
        let Some(owner) = self.keyboard.hwnd().map(|window| window.0 as usize) else {
            return;
        };
        let contents = match choice {
            Choice::Load => {
                if panel.capture.is_none() {
                    return;
                }
                Ok(None)
            }
            Choice::Save => {
                let Some(form) = &panel.capture else {
                    return;
                };
                form.portable_settings()
                    .and_then(|settings| settings.settings_json())
                    .map(Some)
            }
            Choice::SaveReport => {
                let Some(verified) = panel
                    .visible_graph()
                    .and_then(|graph| graph.verified_report.as_ref())
                else {
                    return;
                };
                CpuCaptureSettings::from(verified.report.as_ref())
                    .settings_json()
                    .map(Some)
            }
        };
        let contents = match contents {
            Ok(contents) => contents,
            Err(error) => {
                panel.status = Some(format!("{error:#}"));
                return;
            }
        };
        let current = panel.loaded.as_ref().map_or_else(
            || self.store.path().to_owned(),
            |loaded| loaded.path.clone(),
        );
        let purpose = file_picker::Purpose::CaptureSettings {
            current,
            kind: file_picker::CaptureFileKind::Cpu,
            save: contents.is_some(),
        };
        let ticket = panel.begin("Choosing a CPU capture settings file…");
        let rejected = message(ViewerAction::Finished(
            ticket.clone(),
            Err("CPU capture settings worker unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |scope| {
                let result = (|| -> anyhow::Result<_> {
                    let Some(file) = file_picker::pick(owner, purpose)? else {
                        return Ok(None);
                    };
                    if scope.is_cancelled() {
                        return Ok(None);
                    }
                    let outcome = if let Some(contents) = contents {
                        w11term::transcript::save(&file.path, &contents, false)
                            .context("Saving new CPU capture settings")?;
                        Outcome::Saved
                    } else {
                        Outcome::Loaded(CpuCaptureSettings::load_settings(&file.path)?)
                    };
                    Ok(Some(ViewerOutcome::Settings(outcome)))
                })()
                .map_err(|error| format!("{error:#}"));
                message(ViewerAction::Finished(ticket, result))
            },
            rejected,
        );
    }
}

pub(in crate::app::flame_graph) fn finish(panel: &mut Panel, outcome: Outcome) {
    panel.status = Some(match outcome {
        Outcome::Saved => "Saved CPU capture settings".into(),
        Outcome::Loaded(settings) => {
            let Some(form) = &mut panel.capture else {
                return;
            };
            form.load_settings(settings);
            "Loaded CPU capture settings".into()
        }
    });
}
