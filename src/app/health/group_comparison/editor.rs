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
    RootDrop,
    InodeDrop,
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
    root_drop: String,
    inode_drop: String,
}

impl Draft {
    pub(in crate::app) fn new(limits: Limits) -> Self {
        Self {
            cpu: limits
                .cpu_increase_hundredths_pp
                .map_or_else(String::new, |n| format!("{}.{:02}", n / 100, n % 100)),
            ram: format_bytes_limit(limits.memory_used_increase_bytes),
            root_drop: format_bytes_limit(limits.root_available_drop_bytes),
            inode_drop: limits
                .root_free_drop_inodes
                .map_or_else(String::new, |n| n.to_string()),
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
            Field::RootDrop => self.root_drop = value,
            Field::InodeDrop => self.inode_drop = value,
        }
    }

    pub(in crate::app) fn limits(&self) -> Result<Limits> {
        let limits = Limits {
            cpu_increase_hundredths_pp: optional(&self.cpu, cpu_increase)?,
            memory_used_increase_bytes: optional(&self.ram, |value| {
                bytes_limit(value, "RAM increase")
            })?,
            root_available_drop_bytes: optional(&self.root_drop, |value| {
                bytes_limit(value, "Root (/) space drop")
            })?,
            root_free_drop_inodes: optional(&self.inode_drop, |value| {
                value
                    .parse()
                    .context("Root (/) inode drop must be a nonnegative whole number")
            })?,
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
            input(
                Field::RootDrop,
                "Maximum drop in available space on / (MiB or B)",
                &self.root_drop,
            ),
            input(
                Field::InodeDrop,
                "Maximum drop in free inodes on /",
                &self.inode_drop,
            ),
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

fn format_bytes_limit(limit: Option<u64>) -> String {
    limit.map_or_else(String::new, |n| {
        if n.is_multiple_of(MIB) {
            (n / MIB).to_string()
        } else {
            format!("{n} B")
        }
    })
}

fn bytes_limit(value: &str, field: &str) -> Result<u64> {
    let message = || format!("{field} must be a whole number in MiB or bytes");
    let mut parts = value.split_whitespace();
    let amount = parts
        .next()
        .and_then(|part| part.parse::<u64>().ok())
        .with_context(message)?;
    let unit = match parts.next() {
        None => MIB,
        Some(unit) if unit.eq_ignore_ascii_case("MiB") => MIB,
        Some(unit) if unit.eq_ignore_ascii_case("B") => 1,
        Some(_) => bail!(message()),
    };
    ensure!(parts.next().is_none(), message());
    amount
        .checked_mul(unit)
        .with_context(|| format!("{field} limit is too large"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draft_preserves_exact_policy_units() {
        let limits = Limits {
            cpu_increase_hundredths_pp: Some(10_000),
            memory_used_increase_bytes: Some(u64::MAX),
            root_available_drop_bytes: Some(u64::MAX - 1),
            root_free_drop_inodes: Some(u64::MAX - 2),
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
        assert_eq!(
            parsed.root_available_drop_bytes,
            limits.root_available_drop_bytes
        );
        assert_eq!(bytes_limit("8 MiB", "RAM increase").unwrap(), 8 * MIB);
        assert_eq!(parsed.root_free_drop_inodes, limits.root_free_drop_inodes);
    }

    #[test]
    fn inode_limit_preserves_zero_and_counts_without_space_units() {
        let mut draft = Draft::new(Limits::default());
        for input in ["-1", "0.5", "10 B", "1 MiB", "18446744073709551616"] {
            draft.change(Field::InodeDrop, input.into());
            assert!(draft.limits().err().unwrap().to_string().contains("inode"));
        }
        draft.change(Field::InodeDrop, " 0 ".into());
        assert_eq!(draft.limits().unwrap().root_free_drop_inodes, Some(0));
        draft.change(Field::RootDrop, "1".into());
        draft.change(Field::InodeDrop, String::new());
        let limits = draft.limits().unwrap();
        assert_eq!(limits.root_available_drop_bytes, Some(MIB));
        assert_eq!(limits.root_free_drop_inodes, None);
    }

    #[test]
    fn root_space_policy_field_uses_mib_or_exact_bytes_and_can_be_cleared() {
        let mut draft = Draft::new(Limits::default());
        for (input, expected) in [("1", MIB), ("0", 0), (" 42 B ", 42), ("35 MiB", 35 * MIB)] {
            draft.change(Field::RootDrop, input.into());
            assert_eq!(
                draft.limits().unwrap().root_available_drop_bytes,
                Some(expected)
            );
        }
        for invalid in ["-1", "0.5", "1 MB", "17592186044416 MiB"] {
            draft.change(Field::RootDrop, invalid.into());
            assert!(
                draft
                    .limits()
                    .err()
                    .unwrap()
                    .to_string()
                    .contains("Root (/)")
            );
        }
        draft.change(Field::RootDrop, String::new());
        assert!(draft.limits().is_err());
    }

    #[test]
    fn draft_rejects_missing_limits_overflow_and_excess_precision() {
        assert!(Draft::new(Limits::default()).limits().is_err());
        assert!(bytes_limit("17592186044416 MiB", "RAM increase").is_err());
        assert!(cpu_increase("1.250").is_err());
        assert!(cpu_increase("101").is_err());
    }
}
