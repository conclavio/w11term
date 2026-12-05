use super::{Action, Target, caption};
use crate::app::{Message, TerminalApp};
use anyhow::{Context, Result, bail, ensure};
use w11term::ssh::health::{group::comparison::Limits, saved::history::parse_thousandths};
use windows_reactor::*;

const MIB: u64 = 1024 * 1024;

#[derive(Clone, Copy)]
pub enum Field {
    Cpu,
    Ram,
    Load,
}

#[derive(Clone)]
pub enum Edit {
    Begin,
    Change(Field, String),
    Cancel,
}

pub(in crate::app) struct Draft {
    cpu: String,
    ram: String,
    load: String,
}

impl Draft {
    pub(in crate::app) fn new(limits: Limits) -> Self {
        Self {
            cpu: limits
                .cpu_increase_hundredths_pp
                .map_or_else(String::new, |n| format!("{}.{:02}", n / 100, n % 100)),
            ram: limits
                .memory_used_increase_bytes
                .map_or_else(String::new, |n| {
                    if n.is_multiple_of(MIB) {
                        (n / MIB).to_string()
                    } else {
                        format!("{n} B")
                    }
                }),
            load: limits
                .load_increase_thousandths
                .map_or_else(String::new, |n| format!("{}.{:03}", n / 1000, n % 1000)),
        }
    }

    pub(in crate::app) fn change(&mut self, field: Field, value: String) {
        match field {
            Field::Cpu => self.cpu = value,
            Field::Ram => self.ram = value,
            Field::Load => self.load = value,
        }
    }

    pub(in crate::app) fn limits(&self) -> Result<Limits> {
        let limits = Limits {
            cpu_increase_hundredths_pp: optional(&self.cpu, cpu_increase)?,
            memory_used_increase_bytes: optional(&self.ram, memory_increase)?,
            load_increase_thousandths: optional(&self.load, |value| {
                parse_thousandths(value).context("One-minute load increase is invalid")
            })?,
        };
        limits.validate()?;
        Ok(limits)
    }

    pub(in crate::app) fn fields(
        &self,
        busy: bool,
        on_change: impl Fn(Field, String) -> Message + Clone + 'static,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let input = |field, label: &'static str, value: &str| {
            let on_change = on_change.clone();
            StackPanel::new().spacing(4.0).children((
                TextBlock::new().text(label),
                TextBox::new()
                    .automation_name(label)
                    .text(value)
                    .is_enabled(!busy)
                    .on_text_changed(ctx.callback(move |value| on_change(field, value))),
            ))
        };
        View::fragment((
            input(
                Field::Cpu,
                "CPU increase limit (percentage points)",
                &self.cpu,
            ),
            input(Field::Ram, "RAM increase limit (MiB or B)", &self.ram),
            input(Field::Load, "One-minute load increase limit", &self.load),
        ))
    }

    pub(super) fn view(
        &self,
        target: &Target,
        editing_existing: bool,
        busy: bool,
        error: Option<&str>,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let edit_target = target.clone();
        ScrollViewer::new().content(
            StackPanel::new()
                .margin(16.0)
                .spacing(12.0)
                .max_width(520.0)
                .horizontal_alignment(HorizontalAlignment::Left)
                .children((
                    TextBlock::new()
                        .text(if editing_existing {
                            "Edit Health policy"
                        } else {
                            "New Health policy"
                        })
                        .font_size(24.0),
                    caption("Leave a limit blank to skip that metric.".into()),
                    self.fields(
                        busy,
                        move |field, value| {
                            edit_target.message(Action::EditPolicy(Edit::Change(field, value)))
                        },
                        ctx,
                    ),
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(8.0)
                        .children((
                            Button::new()
                                .is_enabled(!busy)
                                .on_click(target.click(Action::SavePolicyDraft, ctx))
                                .content("Save and apply…"),
                            Button::new()
                                .is_enabled(!busy)
                                .on_click(target.click(Action::EditPolicy(Edit::Cancel), ctx))
                                .content("Cancel policy edit"),
                        )),
                    error.map_or_else(View::empty, |error| caption(error.into()).into()),
                )),
        )
    }
}

fn optional<T>(value: &str, parse: impl FnOnce(&str) -> Result<T>) -> Result<Option<T>> {
    let value = value.trim();
    (!value.is_empty()).then(|| parse(value)).transpose()
}

fn cpu_increase(value: &str) -> Result<u16> {
    let hundredths = parse_thousandths(value)
        .ok()
        .filter(|&n| {
            n <= 100_000
                && value
                    .split_once('.')
                    .is_none_or(|(_, part)| part.len() <= 2)
        })
        .context("CPU increase must be from 0 to 100 with up to two decimal places")?
        / 10;
    Ok(u16::try_from(hundredths)?)
}

fn memory_increase(value: &str) -> Result<u64> {
    let message = "RAM increase must be a whole number in MiB or bytes";
    let mut parts = value.split_whitespace();
    let amount = parts
        .next()
        .and_then(|part| part.parse::<u64>().ok())
        .context(message)?;
    let unit = match parts.next() {
        None => MIB,
        Some(unit) if unit.eq_ignore_ascii_case("MiB") => MIB,
        Some(unit) if unit.eq_ignore_ascii_case("B") => 1,
        Some(_) => bail!(message),
    };
    ensure!(parts.next().is_none(), message);
    amount
        .checked_mul(unit)
        .context("RAM increase limit is too large")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draft_preserves_exact_policy_units() {
        let limits = Limits {
            cpu_increase_hundredths_pp: Some(10_000),
            memory_used_increase_bytes: Some(u64::MAX),
            load_increase_thousandths: Some(u64::MAX),
        };
        let parsed = Draft::new(limits).limits().unwrap();
        assert_eq!(
            parsed.cpu_increase_hundredths_pp,
            limits.cpu_increase_hundredths_pp
        );
        assert_eq!(
            parsed.memory_used_increase_bytes,
            limits.memory_used_increase_bytes
        );
        assert_eq!(
            parsed.load_increase_thousandths,
            limits.load_increase_thousandths
        );
        assert_eq!(memory_increase("8 MiB").unwrap(), 8 * MIB);
    }

    #[test]
    fn draft_rejects_missing_limits_overflow_and_excess_precision() {
        assert!(Draft::new(Limits::default()).limits().is_err());
        assert!(memory_increase("17592186044416 MiB").is_err());
        assert!(cpu_increase("1.250").is_err());
        assert!(cpu_increase("101").is_err());
    }
}
