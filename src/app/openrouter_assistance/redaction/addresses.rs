use super::{Changes, Field, Zeroizing};
use regex::Regex;
use std::{collections::HashMap, net::IpAddr, sync::LazyLock};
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

// Share aliases only within this edit. Reserve names in every selected
// field up front, including names that occur after the first raw address.
pub(super) fn mask_fields(inputs: &[(Field, &str)]) -> Result<(Changes, usize), &'static str> {
    if inputs.iter().any(|(_, text)| text.len() > MAX_INPUT) {
        return Err("Shorten each field to 16 KiB before redacting.");
    }
    let mut aliases = HashMap::new();
    let mut next = 1;
    let mut changes = Vec::new();
    for &(field, text) in inputs {
        let mut result = Zeroizing::new(String::new());
        let mut from = 0;
        for (start, end, ip) in recognized(text) {
            let alias = aliases.entry(ip).or_insert_with(|| {
                loop {
                    let name = format!("ip-{next}");
                    next += 1;
                    if !inputs.iter().any(|(_, text)| text.contains(&name)) {
                        break name;
                    }
                }
            });
            result.push_str(&text[from..start]);
            result.push_str(alias);
            from = end;
        }
        if from != 0 {
            result.push_str(&text[from..]);
            if result.len() > MAX_INPUT {
                return Err("IP aliases would exceed 16 KiB. Shorten the affected field first.");
            }
            changes.push((field, result));
        }
    }
    Ok((changes, aliases.len()))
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
