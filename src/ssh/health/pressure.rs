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

impl PressureStalls {
    pub(super) fn record<'a>(&mut self, mut fields: impl Iterator<Item = &'a str>) {
        let (Some(resource), Some(reading), None) = (fields.next(), fields.next(), fields.next())
        else {
            return;
        };
        let mut tokens = reading.split_ascii_whitespace();
        let slot = match (resource, tokens.next()) {
            ("cpu", Some("some")) => &mut self.cpu_some,
            ("memory", Some("some")) => &mut self.memory.some,
            ("memory", Some("full")) => &mut self.memory.full,
            ("io", Some("some")) => &mut self.io.some,
            ("io", Some("full")) => &mut self.io.full,
            // System-wide CPU "full" is a compatibility placeholder.
            _ => return,
        };
        if slot.is_none() {
            *slot = averages(tokens);
        }
    }

    pub fn available(&self) -> bool {
        [
            self.cpu_some,
            self.memory.some,
            self.memory.full,
            self.io.some,
            self.io.full,
        ]
        .into_iter()
        .any(|reading| reading.is_some())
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
