use std::time::Duration;

/// The five system-wide series, in Health history column order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PressureSeries {
    CpuSome,
    MemorySome,
    MemoryFull,
    IoSome,
    IoFull,
}

impl PressureSeries {
    pub const ALL: [Self; 5] = [
        Self::CpuSome,
        Self::MemorySome,
        Self::MemoryFull,
        Self::IoSome,
        Self::IoFull,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::CpuSome => "CPU some",
            Self::MemorySome => "Memory some",
            Self::MemoryFull => "Memory full",
            Self::IoSome => "I/O some",
            Self::IoFull => "I/O full",
        }
    }

    pub fn readings(self, pressure: &PressureStalls) -> Option<[f64; 3]> {
        match self {
            Self::CpuSome => pressure.cpu_some,
            Self::MemorySome => pressure.memory.some,
            Self::MemoryFull => pressure.memory.full,
            Self::IoSome => pressure.io.some,
            Self::IoFull => pressure.io.full,
        }
    }

    pub fn ten_second_basis_points(self, pressure: &PressureStalls) -> Option<u16> {
        self.readings(pressure)
            .map(|[short, ..]| (short * 100.0).round() as u16)
    }
}

/// System-wide pressure stall averages reported by Linux. Each set contains
/// percentages for the 10-, 60-, and 300-second windows, in that order.
#[derive(Debug, Default, PartialEq)]
pub struct PressureStalls {
    pub cpu_some: Option<[f64; 3]>,
    pub memory: ResourceStalls,
    pub io: ResourceStalls,
}

#[derive(Debug, Default, PartialEq)]
pub struct ResourceStalls {
    pub some: Option<[f64; 3]>,
    pub full: Option<[f64; 3]>,
}

impl ResourceStalls {
    pub(super) fn record<'a>(&mut self, scope: &str, tokens: impl Iterator<Item = &'a str>) {
        let slot = match scope {
            "some" => &mut self.some,
            "full" => &mut self.full,
            _ => return,
        };
        if slot.is_none() {
            *slot = averages(tokens);
        }
    }

    pub fn available(&self) -> bool {
        self.some.is_some() || self.full.is_some()
    }
}

/// Measured pressure stall time. Missing or incomparable counters stay
/// distinct from a measured zero. Keep cumulative readings private.
#[derive(Debug, Default)]
pub struct StallTimes {
    cpu_some: Option<u64>,
    memory_some: Option<u64>,
    memory_full: Option<u64>,
    io_some: Option<u64>,
    io_full: Option<u64>,
}

impl StallTimes {
    pub fn measurements(&self) -> impl Iterator<Item = (&'static str, Duration)> {
        [
            ("CPU some", self.cpu_some),
            ("Memory some", self.memory_some),
            ("Memory full", self.memory_full),
            ("I/O some", self.io_some),
            ("I/O full", self.io_full),
        ]
        .into_iter()
        .filter_map(|(name, micros)| Some((name, Duration::from_micros(micros?))))
    }

    pub(super) fn available(&self) -> bool {
        self.measurements().next().is_some()
    }

    pub(super) fn since(&self, before: &Self, elapsed: Duration) -> Self {
        let change = |now: Option<u64>, old: Option<u64>| stall_delta(now?, old?, elapsed);
        Self {
            cpu_some: change(self.cpu_some, before.cpu_some),
            memory_some: change(self.memory_some, before.memory_some),
            memory_full: change(self.memory_full, before.memory_full),
            io_some: change(self.io_some, before.io_some),
            io_full: change(self.io_full, before.io_full),
        }
    }
}

pub(in crate::ssh) fn stall_delta(now: u64, before: u64, elapsed: Duration) -> Option<u64> {
    // Uptime has centisecond resolution and is read just before the files.
    let delta = now.checked_sub(before)?;
    (u128::from(delta) <= elapsed.as_micros() + 10_000).then_some(delta)
}

fn micros<'a>(tokens: impl Iterator<Item = &'a str>) -> Option<u64> {
    let mut values = tokens.filter_map(|field| field.strip_prefix("total="));
    let value = values.next()?;
    if values.next().is_some() || !value.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    value.parse().ok()
}

impl PressureStalls {
    pub(super) fn record<'a>(
        &mut self,
        totals: &mut StallTimes,
        mut fields: impl Iterator<Item = &'a str>,
    ) {
        let (Some(resource), Some(reading), None) = (fields.next(), fields.next(), fields.next())
        else {
            return;
        };
        let mut tokens = reading.split_ascii_whitespace();
        let (slot, total) = match (resource, tokens.next()) {
            ("cpu", Some("some")) => (&mut self.cpu_some, &mut totals.cpu_some),
            ("memory", Some("some")) => (&mut self.memory.some, &mut totals.memory_some),
            ("memory", Some("full")) => (&mut self.memory.full, &mut totals.memory_full),
            ("io", Some("some")) => (&mut self.io.some, &mut totals.io_some),
            ("io", Some("full")) => (&mut self.io.full, &mut totals.io_full),
            // System-wide CPU "full" is a compatibility placeholder.
            _ => return,
        };
        if slot.is_some() {
            // Preserve the first average but don't time an ambiguous counter.
            *total = None;
            return;
        }
        if let Some(values) = averages(tokens.clone()) {
            *slot = Some(values);
            *total = micros(tokens);
        }
    }

    pub fn available(&self) -> bool {
        self.cpu_some.is_some() || self.memory.available() || self.io.available()
    }
}

fn averages<'a>(tokens: impl Iterator<Item = &'a str>) -> Option<[f64; 3]> {
    let mut values = [None; 3];
    for token in tokens {
        let (name, value) = token.split_once('=')?;
        let index = match name {
            "avg10" => 0,
            "avg60" => 1,
            "avg300" => 2,
            _ => continue,
        };
        let parsed = value.parse::<f64>().ok()?;
        if !(0.0..=100.0).contains(&parsed) || values[index].replace(parsed).is_some() {
            return None;
        }
    }
    let [short, medium, long] = values;
    Some([short?, medium?, long?])
}
