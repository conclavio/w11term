use super::{Changes, Field, Zeroizing};
use regex::Regex;
use std::{
    collections::{HashMap, HashSet},
    net::IpAddr,
    sync::LazyLock,
};
use w11term::openrouter::MAX_INPUT;

// Find candidates in terminal text. Only the standard library decides whether
// each candidate is a complete address. Ports and CIDR prefixes stay visible.
static CANDIDATES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i-u)(?:[a-f0-9]*:){2,}[a-f0-9.]*|(?:[0-9]{1,3}\.){3}[0-9]{1,3}").unwrap()
});

fn word(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '-'
}

fn address(text: &str, found: regex::Match<'_>) -> Option<(usize, usize, IpAddr)> {
    let mut start = found.start();
    let mut end = found.end();
    let raw = found.as_str();
    // A field name may end with hex digits, as in "src:2001:db8::1".
    if text[..start].ends_with(word) || (raw.starts_with(':') && !raw.starts_with("::")) {
        start += raw.find(':')? + 1;
    }
    if text[..start].ends_with('.') {
        return None;
    }
    if raw.ends_with('.') {
        end -= 1;
    }
    let rest = &text[end..];
    if rest.starts_with(word) || rest.strip_prefix('.').is_some_and(|s| s.starts_with(word)) {
        return None;
    }
    Some((start, end, text.get(start..end)?.parse().ok()?))
}

pub(super) fn recognized(text: &str) -> impl Iterator<Item = (usize, usize, IpAddr)> + '_ {
    CANDIDATES
        .find_iter(text)
        .filter_map(move |found| address(text, found))
}

// Build one mapping for a local edit. Reserve prior labels before assigning
// any new ones, including labels that occur after the first raw address.
#[derive(Default)]
pub(super) struct Aliases {
    reserved: HashSet<usize>,
    assigned: HashMap<IpAddr, String>,
    next: usize,
}

impl Aliases {
    pub(super) fn new<'a>(texts: impl IntoIterator<Item = &'a str>) -> Self {
        let mut aliases = Self::default();
        for text in texts {
            // Avoid rescanning an entire transcript for every candidate name.
            for (offset, _) in text.match_indices("ip-") {
                let mut number = 0usize;
                for b in text[offset + 3..].bytes().take_while(u8::is_ascii_digit) {
                    let Some(n) = number
                        .checked_mul(10)
                        .and_then(|x| x.checked_add((b - b'0') as usize))
                    else {
                        break;
                    };
                    if n == 0 {
                        break;
                    }
                    number = n;
                    aliases.reserved.insert(number);
                }
            }
        }
        aliases
    }

    pub(super) fn mask(&mut self, text: &str) -> Option<Zeroizing<String>> {
        let mut result = Zeroizing::new(String::new());
        let mut from = 0;
        for (start, end, ip) in recognized(text) {
            let alias = self.assigned.entry(ip).or_insert_with(|| {
                loop {
                    self.next += 1;
                    if !self.reserved.contains(&self.next) {
                        break format!("ip-{}", self.next);
                    }
                }
            });
            result.push_str(&text[from..start]);
            result.push_str(alias);
            from = end;
        }
        if from == 0 {
            return None;
        }
        result.push_str(&text[from..]);
        Some(result)
    }
}

pub(super) fn mask_fields(inputs: &[(Field, &str)]) -> Result<(Changes, usize), &'static str> {
    if inputs.iter().any(|(_, text)| text.len() > MAX_INPUT) {
        return Err("Shorten each field to 16 KiB before redacting.");
    }
    let mut aliases = Aliases::new(inputs.iter().map(|(_, text)| *text));
    let mut changes = Vec::new();
    for &(field, text) in inputs {
        if let Some(result) = aliases.mask(text) {
            if result.len() > MAX_INPUT {
                return Err("IP aliases would exceed 16 KiB. Shorten the affected field first.");
            }
            changes.push((field, result));
        }
    }
    Ok((changes, aliases.assigned.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mask(text: &str) -> Result<Option<(String, usize)>, &'static str> {
        let (mut changes, count) = mask_fields(&[(Field::Input, text)])?;
        Ok(changes.pop().map(|(_, edited)| (edited.to_string(), count)))
    }

    #[test]
    fn endpoints_share_aliases_without_losing_ports_masks_or_punctuation() {
        assert_eq!(
            mask("192.0.2.1:80 [2001:db8::1]:22 /192.0.2.1/24\r源=2001:0DB8:0:0:0:0:0:1.").unwrap(),
            Some(("ip-1:80 [ip-2]:22 /ip-1/24\r源=ip-2.".into(), 2))
        );
    }

    #[test]
    fn keeps_existing_aliases_distinct_and_handles_mapped_ipv6_and_scopes() {
        assert_eq!(
            mask("ip-1 src:2001:db8::2 ::ffff:192.0.2.1 fe80::1%eth0 [::1] ::").unwrap(),
            Some(("ip-1 src:ip-2 ip-3 ip-4%eth0 [ip-5] ip-6".into(), 5))
        );
    }

    #[test]
    fn skips_invalid_addresses_identifier_fragments_and_times() {
        assert_eq!(
            mask("localhost 25:10:40 999.0.2.1 v1.2.3.4 192.0.2.1.test 1.2.3.4.5 abc::xyz 1:2:3")
                .unwrap(),
            None
        );
    }

    #[test]
    fn never_returns_a_partial_mask_for_an_oversize_result() {
        assert!(mask(&":: ".repeat(MAX_INPUT / 3)).is_err());
    }
}
