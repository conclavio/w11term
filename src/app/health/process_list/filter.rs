use super::{ProcessBaseline, Row, state_code};
use std::num::NonZeroU32;

enum Limit<T = u64> {
    Equal(T),
    Greater(T),
    Less(T),
    AtLeast(T),
    AtMost(T),
}

impl<T: Ord + Copy> Limit<T> {
    fn parse(text: &str, units: fn(&str) -> Option<T>) -> Option<Self> {
        Some(if let Some(v) = text.strip_prefix(">=") {
            Self::AtLeast(units(v)?)
        } else if let Some(v) = text.strip_prefix("<=") {
            Self::AtMost(units(v)?)
        } else if let Some(v) = text.strip_prefix('>') {
            Self::Greater(units(v)?)
        } else if let Some(v) = text.strip_prefix('<') {
            Self::Less(units(v)?)
        } else {
            Self::Equal(units(text.strip_prefix('=').unwrap_or(text))?)
        })
    }

    fn matches(&self, actual: T) -> bool {
        match *self {
            Self::Equal(value) => actual == value,
            Self::Greater(value) => actual > value,
            Self::Less(value) => actual < value,
            Self::AtLeast(value) => actual >= value,
            Self::AtMost(value) => actual <= value,
        }
    }
}

fn decimal(value: &str) -> Option<u64> {
    if !value.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    value.parse().ok()
}

fn cpu_tenths(value: &str) -> Option<u64> {
    let value = value.strip_suffix('%').unwrap_or(value);
    let (whole, fraction) = match value.split_once('.') {
        Some((whole, fraction)) if fraction.len() == 1 => (whole, decimal(fraction)?),
        Some(_) => return None,
        None => (value, 0),
    };
    decimal(whole)?.checked_mul(10)?.checked_add(fraction)
}

fn resident_bytes(value: &str) -> Option<u64> {
    let offset = value
        .find(|ch: char| !ch.is_ascii_digit())
        .unwrap_or(value.len());
    let (number, unit) = value.split_at(offset);
    let scale = match unit.to_ascii_lowercase().as_str() {
        "" | "b" => 1,
        "kib" => 1 << 10,
        "mib" => 1 << 20,
        "gib" => 1 << 30,
        "tib" => 1 << 40,
        "kb" => 1_000,
        "mb" => 1_000_000,
        "gb" => 1_000_000_000,
        "tb" => 1_000_000_000_000,
        _ => return None,
    };
    decimal(number)?.checked_mul(scale)
}

fn byte_rate(value: &str) -> Option<u64> {
    resident_bytes(
        value
            .strip_suffix("/s")
            .or_else(|| value.strip_suffix("/S"))
            .unwrap_or(value),
    )
}

fn signed_bytes(value: &str) -> Option<i128> {
    if let Some(amount) = value.strip_prefix(['-', '−']) {
        Some(-i128::from(resident_bytes(amount)?))
    } else {
        resident_bytes(value.strip_prefix('+').unwrap_or(value)).map(i128::from)
    }
}

fn thread_count(value: &str) -> Option<u64> {
    decimal(value).filter(|n| u32::try_from(*n).is_ok())
}

fn age_seconds(value: &str) -> Option<u64> {
    let mut chars = value.chars();
    let unit = match chars.next_back()?.to_ascii_lowercase() {
        's' => 1,
        'm' => 60,
        'h' => 3600,
        'd' => 86400,
        _ => return None,
    };
    decimal(chars.as_str())?.checked_mul(unit)
}

#[derive(Default)]
pub(super) struct ProcessFilter {
    pid: Option<u32>,
    parent: Option<u32>,
    state: Option<char>,
    cpu: Option<Limit>,
    rss: Option<Limit>,
    rss_change: Option<Limit<i128>>,
    identity: Option<Identity>,
    read: Option<Limit>,
    write: Option<Limit>,
    io: Option<Limit<u128>>,
    threads: Option<Limit>,
    age: Option<Limit>,
    words: Vec<String>,
}

enum Identity {
    New,
    Reused,
    Same,
}

impl Identity {
    fn matches(&self, earlier: ProcessBaseline) -> bool {
        match self {
            Self::New => matches!(
                earlier,
                ProcessBaseline::NewlyListed | ProcessBaseline::Reused
            ),
            Self::Reused => earlier == ProcessBaseline::Reused,
            Self::Same => matches!(earlier, ProcessBaseline::Continuing(_)),
        }
    }
}

impl ProcessFilter {
    // A numeric query on its own still looks up an exact process ID.
    // Use pid: to combine an exact PID with other terms. A parent PID can be zero.
    pub(super) fn parse(query: &str) -> Result<Self, &'static str> {
        const PARENT_HELP: &str = "Use one parent PID, for example ppid:42 worker.";
        const STATE_HELP: &str =
            "Use one state, for example state:blocked, state:Z or state:running.";
        let mut filter = Self::default();
        if let Ok(pid) = query.parse() {
            filter.pid = Some(pid);
            return Ok(filter);
        }
        for word in query.split_whitespace() {
            match word.split_once(':') {
                Some((key, value)) if key.eq_ignore_ascii_case("pid") => {
                    const HELP: &str = "Use one positive PID, for example pid:42 threads:>=8.";
                    if filter.pid.is_some() || !value.bytes().all(|b| b.is_ascii_digit()) {
                        return Err(HELP);
                    }
                    filter.pid = Some(value.parse::<NonZeroU32>().map_err(|_| HELP)?.get());
                }
                Some((key, value)) if key.eq_ignore_ascii_case("ppid") => {
                    if filter.parent.is_some() || !value.bytes().all(|b| b.is_ascii_digit()) {
                        return Err(PARENT_HELP);
                    }
                    filter.parent = Some(value.parse().map_err(|_| PARENT_HELP)?);
                }
                Some((key, value)) if key.eq_ignore_ascii_case("change") => {
                    const HELP: &str =
                        "Use one process change, such as change:new, change:reused or change:same.";
                    if filter.identity.is_some() {
                        return Err(HELP);
                    }
                    filter.identity = Some(match value.to_ascii_lowercase().as_str() {
                        "new" => Identity::New,
                        "reused" => Identity::Reused,
                        "same" => Identity::Same,
                        _ => return Err(HELP),
                    });
                }
                Some((key, value)) if key.eq_ignore_ascii_case("state") => {
                    if filter.state.is_some() {
                        return Err(STATE_HELP);
                    }
                    filter.state = Some(state_code(value).ok_or(STATE_HELP)?);
                }
                Some((key, value)) if key.eq_ignore_ascii_case("cpu") => {
                    const HELP: &str = "Use one CPU threshold, for example cpu:>=25.5%.";
                    if filter.cpu.is_some() {
                        return Err(HELP);
                    }
                    filter.cpu = Some(Limit::parse(value, cpu_tenths).ok_or(HELP)?);
                }
                Some((key, value)) if key.eq_ignore_ascii_case("rss") => {
                    const HELP: &str = "Use one memory threshold, for example rss:>512MiB.";
                    if filter.rss.is_some() {
                        return Err(HELP);
                    }
                    filter.rss = Some(Limit::parse(value, resident_bytes).ok_or(HELP)?);
                }
                Some((key, value)) if key.eq_ignore_ascii_case("rss-change") => {
                    const HELP: &str =
                        "Use one RSS change, such as rss-change:>=8MiB or rss-change:<=-1MiB.";
                    if filter.rss_change.is_some() {
                        return Err(HELP);
                    }
                    filter.rss_change = Some(Limit::parse(value, signed_bytes).ok_or(HELP)?);
                }
                Some((key, value))
                    if key.eq_ignore_ascii_case("read") || key.eq_ignore_ascii_case("write") =>
                {
                    const HELP: &str =
                        "Use one threshold per direction, such as read:>=1MiB/s write:0.";
                    let rate = if key.eq_ignore_ascii_case("read") {
                        &mut filter.read
                    } else {
                        &mut filter.write
                    };
                    if rate.is_some() {
                        return Err(HELP);
                    }
                    *rate = Some(Limit::parse(value, byte_rate).ok_or(HELP)?);
                }
                Some((key, value)) if key.eq_ignore_ascii_case("io") => {
                    const HELP: &str = "Use one total storage rate, such as io:>512KiB/s.";
                    if filter.io.is_some() {
                        return Err(HELP);
                    }
                    filter.io =
                        Some(Limit::parse(value, |v| byte_rate(v).map(u128::from)).ok_or(HELP)?);
                }
                Some((key, value)) if key.eq_ignore_ascii_case("threads") => {
                    const HELP: &str = "Use one thread count, for example threads:>=8.";
                    if filter.threads.is_some() {
                        return Err(HELP);
                    }
                    filter.threads = Some(Limit::parse(value, thread_count).ok_or(HELP)?);
                }
                Some((key, value)) if key.eq_ignore_ascii_case("age") => {
                    const HELP: &str =
                        "Use one age in seconds, minutes, hours or days. Try age:<5m or age:>=1d.";
                    if filter.age.is_some() {
                        return Err(HELP);
                    }
                    filter.age = Some(Limit::parse(value, age_seconds).ok_or(HELP)?);
                }
                _ => filter.words.push(word.to_lowercase()),
            }
        }
        Ok(filter)
    }

    pub(super) fn includes_storage(&self) -> bool {
        self.read.is_some() || self.write.is_some() || self.io.is_some()
    }

    pub(super) fn includes_rss_change(&self) -> bool {
        self.rss_change.is_some()
    }

    pub(super) fn includes_identity(&self) -> bool {
        self.identity.is_some()
    }

    pub(super) fn matches(&self, row: &Row, old: ProcessBaseline) -> bool {
        self.pid.is_none_or(|pid| row.pid == pid)
            && self
                .identity
                .as_ref()
                .is_none_or(|identity| identity.matches(old))
            && self.parent.is_none_or(|pid| row.parent_pid == Some(pid))
            && self.state.is_none_or(|code| row.state == Some(code))
            && self
                .read
                .as_ref()
                .is_none_or(|limit| row.storage.is_some_and(|rates| limit.matches(rates.read)))
            && self
                .write
                .as_ref()
                .is_none_or(|limit| row.storage.is_some_and(|rates| limit.matches(rates.write)))
            && self.io.as_ref().is_none_or(|limit| {
                row.storage_activity()
                    .is_some_and(|rate| limit.matches(rate))
            })
            && self
                .cpu
                .as_ref()
                .is_none_or(|limit| row.cpu.is_some_and(|cpu| limit.matches(cpu)))
            && self
                .rss
                .as_ref()
                .is_none_or(|limit| limit.matches(row.resident))
            && self.rss_change.as_ref().is_none_or(|limit| {
                old.resident_bytes()
                    .is_some_and(|n| limit.matches(i128::from(row.resident) - i128::from(n)))
            })
            && self
                .threads
                .as_ref()
                .is_none_or(|limit| row.threads.is_some_and(|n| limit.matches(n.into())))
            && self
                .age
                .as_ref()
                .is_none_or(|limit| row.age_seconds.is_some_and(|n| limit.matches(n)))
            && self.words.iter().all(|word| row.folded.contains(word))
    }

    pub(super) fn includes_threads(&self) -> bool {
        self.threads.is_some()
    }

    pub(super) fn includes_age(&self) -> bool {
        self.age.is_some()
    }

    pub(super) fn coverage_note(&self, rows: &[Row], tree: bool) -> Option<String> {
        let mut notes = Vec::new();
        if self.age.is_some() && rows.iter().any(|row| row.age_seconds.is_none()) {
            notes.push(
                "Age filters skip processes that started after the sample timestamp".to_owned(),
            );
        }
        if self.cpu.is_some() && rows.iter().any(|row| row.cpu.is_none()) {
            notes.push(
                "CPU filters skip processes until two comparable samples are available".to_owned(),
            );
        }
        if self.threads.is_some() && rows.iter().any(|row| row.threads.is_none()) {
            notes.push("Processes without a thread count are excluded from matches".to_owned());
        }
        if self.state.is_some() && rows.iter().any(|row| row.state.is_none()) {
            notes.push("Processes without a reported state are excluded from matches".to_owned());
        }
        if tree || self.parent.is_some() {
            let total = rows.len();
            let known = rows.iter().filter(|row| row.parent_pid.is_some()).count();
            if known < total {
                notes.push(if known == 0 {
                    "Parent PIDs are unavailable in this sample".to_owned()
                } else {
                    format!("Parent PIDs available for {known} of {total} processes")
                });
            }
        }
        (!notes.is_empty()).then(|| notes.join("\n"))
    }
}
