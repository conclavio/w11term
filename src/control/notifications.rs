//! Read-only metadata shared by list and inspect. Keep raw trigger data,
//! including Find terms, out of both reports.
use crate::events::{AutomaticAlerts, OutputTrigger, PaneWatches};
use serde_json::{Value, json};

pub(super) fn add_to(report: &mut Value, watches: PaneWatches) {
    let automatic = watches.automatic;
    if automatic != AutomaticAlerts::default() {
        let rules = &mut report["notifications"]["automatic"];
        if let Some(interval) = automatic.matching_line {
            rules["matching_line_seconds"] = interval.seconds().into();
        }
        if automatic.failed_commands {
            rules["failed_commands"] = true.into();
        }
        if let Some(seconds) = automatic.long_commands {
            rules["long_command_seconds"] = json!(seconds);
        }
        if automatic.ssh_disconnects {
            rules["ssh_disconnects"] = true.into();
        }
    }
    if watches.has_one_shot() {
        let once = &mut report["notifications"]["one_shot"];
        if watches.command {
            once["command_finish"] = true.into();
        }
        if watches.matching_line {
            once["matching_line"] = true.into();
        }
        if let Some(trigger) = watches.output {
            let name = match trigger {
                OutputTrigger::NextOutput => "next-output",
                OutputTrigger::ProgramInput => "program-input",
                OutputTrigger::ProgramFinish => "program-finish",
                OutputTrigger::QuietSeconds(seconds) => {
                    once["quiet_seconds"] = seconds.into();
                    "quiet"
                }
            };
            once["output"] = name.into();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshots_omit_empty_groups_and_preserve_other_pane_fields() {
        let mut report = json!({"pane":7});
        add_to(&mut report, PaneWatches::default());
        assert_eq!(report, json!({"pane":7}));
        add_to(
            &mut report,
            PaneWatches {
                output: Some(OutputTrigger::QuietSeconds(60)),
                matching_line: true,
                command: true,
                automatic: AutomaticAlerts {
                    matching_line: None,
                    failed_commands: true,
                    long_commands: Some(95.try_into().unwrap()),
                    ssh_disconnects: true,
                },
            },
        );
        assert_eq!(
            report,
            json!({"pane":7,"notifications":{
                "automatic":{"failed_commands":true,"long_command_seconds":95,"ssh_disconnects":true},
                "one_shot":{"command_finish":true,"matching_line":true,"output":"quiet","quiet_seconds":60}
            }})
        );
    }

    #[test]
    fn repeated_line_watches_report_only_the_interval() {
        let mut report = json!({});
        let mut watches = PaneWatches::default();
        watches.automatic.matching_line = Some(crate::events::MatchInterval::Minute);
        add_to(&mut report, watches);
        assert_eq!(
            report,
            json!({"notifications":{"automatic":{"matching_line_seconds":60}}})
        );
    }

    #[test]
    fn one_shot_output_reports_only_the_active_trigger() {
        for (output, name) in [
            (OutputTrigger::NextOutput, "next-output"),
            (OutputTrigger::ProgramInput, "program-input"),
            (OutputTrigger::ProgramFinish, "program-finish"),
        ] {
            let mut report = json!({});
            add_to(
                &mut report,
                PaneWatches {
                    output: Some(output),
                    ..Default::default()
                },
            );
            assert_eq!(
                report,
                json!({"notifications":{"one_shot":{"output":name}}})
            );
        }
    }
}
