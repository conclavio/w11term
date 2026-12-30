use super::{Changes, Field, Zeroizing};
use regex::Regex;
use std::{
    collections::{HashMap, HashSet},
    net::{IpAddr, Ipv6Addr},
    sync::LazyLock,
};

// Locate complete IPv4 candidates or just the start of an IPv6 address. A
// failed IPv6 parse must not consume the next address in a colon-delimited log.
static START: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i-u)(?:[0-9]{1,3}\.){3}[0-9]{1,3}|[a-f0-9]{1,4}:|::").unwrap());

fn boundary(rest: &str) -> bool {
    !rest.starts_with(char::is_alphanumeric)
        && !rest
            .strip_prefix('.')
            .is_some_and(|s| s.starts_with(char::is_alphanumeric))
}

fn ipv6(text: &str, start: usize) -> Option<(usize, usize, IpAddr)> {
    // Six hextets plus a dotted tail fit in 45 ASCII bytes. Allow one
    // punctuation byte. Retry later fields even on a very long run of colons.
    let rest = &text[start..];
    let len = rest
        .bytes()
        .take(46)
        .take_while(|&b| b.is_ascii_hexdigit() || matches!(b, b':' | b'.'))
        .count();
    let mut literal = &rest[..len];
    if let Some(trimmed) = literal.strip_suffix('.') {
        literal = trimmed;
    }
    let after = &rest[literal.len()..];
    if after.starts_with(char::is_alphabetic) {
        // A service or model tag may itself start with hex letters.
        let (ip, _) = literal.rsplit_once(':')?;
        if ip.ends_with(':') {
            return None;
        }
        literal = ip;
    } else if !boundary(after) {
        return None;
    } else if !literal.ends_with("::") {
        literal = literal.strip_suffix(':').unwrap_or(literal);
    }
    if literal == "::" && text[..start].ends_with(':') {
        return None;
    }
    // A dotted final component of a mapped address can be followed by a
    // port, but never by another hextet.
    if let Some((ip, port)) = literal.rsplit_once(':')
        && ip.contains('.')
        && port.bytes().all(|b| b.is_ascii_digit())
    {
        literal = ip;
    }
    let end = start + literal.len();
    // In a transport field such as tcp:443:2001:db8::1 the service number
    // could parse as a hextet. Keep it only for an explicit protocol prefix
    // and a complete, independently valid IPv6 address after the port.
    if let Some((port, ip)) = literal.split_once(':')
        && !port.is_empty()
        && port.len() <= 3
        && port.bytes().all(|b| b.is_ascii_digit())
        && ["tcp:", "udp:", "tcp6:", "udp6:"]
            .iter()
            .any(|&prefix| text[..start].ends_with(prefix))
        && let Ok(address) = ip.parse::<Ipv6Addr>()
    {
        return Some((end - ip.len(), end, address.into()));
    }
    Some((start, end, literal.parse::<Ipv6Addr>().ok()?.into()))
}

pub(super) fn recognized(text: &str) -> impl Iterator<Item = (usize, usize, IpAddr)> + '_ {
    let mut cursor = 0;
    std::iter::from_fn(move || {
        while let Some(found) = START.find_at(text, cursor) {
            let start = found.start();
            // All starts are ASCII. A field name may end with hex digits,
            // as in src:2001:db8::1. Never strip a hextet after '-' or '_'.
            cursor = start + 1;
            if text[..start].ends_with(|c: char| c.is_alphanumeric() || c == '.') {
                continue;
            }
            let address = if found.as_str().ends_with(':') {
                ipv6(text, start)
            } else if boundary(&text[found.end()..]) {
                found
                    .as_str()
                    .parse()
                    .ok()
                    .map(|ip| (start, found.end(), ip))
            } else {
                None
            };
            if let Some((first, end, ip)) = address {
                cursor = end;
                return Some((first, end, ip));
            }
        }
        None
    })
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
    if inputs.iter().any(|(_, text)| !super::fits_input(text)) {
        return Err("Shorten each field to 1 MiB before redacting.");
    }
    let mut aliases = Aliases::new(inputs.iter().map(|(_, text)| *text));
    let mut changes = Vec::new();
    for &(field, text) in inputs {
        if let Some(result) = aliases.mask(text) {
            if !super::fits_input(&result) {
                return Err("IP aliases would exceed 1 MiB. Shorten the affected field first.");
            }
            changes.push((field, result));
        }
    }
    Ok((changes, aliases.assigned.len()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use w11term::openrouter::HARD_INPUT;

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
    fn a_colon_prefix_cannot_swallow_a_later_valid_address() {
        assert_eq!(
            mask("192.0.2.1:80:192.0.2.2 tcp:443:192.0.2.1 pid:1234:192.0.2.1 eth0:1:192.0.2.1 10:20:30:192.0.2.1").unwrap(),
            Some(("ip-1:80:ip-2 tcp:443:ip-1 pid:1234:ip-1 eth0:1:ip-1 10:20:30:ip-1".into(), 2))
        );
        assert_eq!(
            mask("10:20:30:2001:db8:0:0:0:0:0:1 tcp:443:2001:db8::1 tcp:2001:db8::1").unwrap(),
            Some(("10:20:30:ip-1 tcp:443:ip-1 tcp:ip-1".into(), 1))
        );
    }

    #[test]
    fn delimiters_around_ranges_and_log_endpoints_never_leave_a_hextet_visible() {
        assert_eq!(
            mask("192.0.2.1-192.0.2.254 192.0.2.1->198.51.100.2 host-192.0.2.1 ip_192.0.2.1")
                .unwrap(),
            Some(("ip-1-ip-2 ip-1->ip-3 host-ip-1 ip_ip-1".into(), 3))
        );
        assert_eq!(
            mask("host-2001:db8::1 ip_2001:db8::1 2001:db8::1-2001:db8::2 host-fe80::1").unwrap(),
            Some(("host-ip-1 ip_ip-1 ip-1-ip-2 host-ip-3".into(), 3))
        );
        assert_eq!(
            mask("2001:db8::1: connection refused ::1: permission denied fe80::1: link down 2001:db8::1:latest ::1:domain").unwrap(),
            Some(("ip-1: connection refused ip-2: permission denied ip-3: link down ip-1:latest ip-2:domain".into(), 3))
        );
    }

    #[test]
    fn long_invalid_prefixes_do_not_hide_mapped_or_maximum_length_addresses() {
        let prefix = "10000:".repeat(800);
        let text = format!(
            "{prefix}192.0.2.1 ffff:ffff:ffff:ffff:ffff:ffff:255.255.255.255. ::ffff:192.0.2.1:80 ::ffff:c000:201"
        );
        assert_eq!(
            mask(&text).unwrap(),
            Some((format!("{prefix}ip-1 ip-2. ip-3:80 ip-3"), 3))
        );
        assert_eq!(
            mask("::badword 12:34:56 01:23:45:67:89:ab v1.2.3.4 192.0.2.1.example").unwrap(),
            None
        );
        assert_eq!(mask(&":".repeat(4096)).unwrap(), None);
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
        let source = format!("{} ::", "x".repeat(HARD_INPUT - 3));
        assert!(mask(&source).is_err());
    }
}
