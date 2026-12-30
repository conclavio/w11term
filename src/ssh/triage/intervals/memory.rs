//! The five counters selected by the /proc/vmstat replacement. Paging
//! traffic is in KiB, while the swap counters are pages, not bytes.
const KEYS: [&str; 5] = ["pgpgin", "pgpgout", "pswpin", "pswpout", "pgmajfault"];

fn snapshot(lines: &mut std::iter::Enumerate<std::str::Lines<'_>>) -> Option<[(u64, usize); 5]> {
    let mut samples = [(0, 0); KEYS.len()];
    for _ in KEYS {
        let (line, text) = lines.next()?;
        let mut fields = text.split_ascii_whitespace();
        let key = fields.next()?;
        let index = KEYS.iter().position(|&k| k == key)?;
        if samples[index].1 != 0 {
            return None;
        }
        samples[index] = (super::counter(fields.next()?)?, line + 1);
        if fields.next().is_some() {
            return None;
        }
    }
    Some(samples)
}

pub(super) fn summarize(text: &str) -> Option<super::Observation> {
    let mut lines = text.lines().enumerate();
    let first = snapshot(&mut lines)?;
    let last = snapshot(&mut lines)?;
    if lines.next().is_some() {
        return None;
    }
    let mut delta = [0; KEYS.len()];
    let mut pairs = [[0; 2]; KEYS.len()];
    for (index, ((start, before), (now, after))) in first.into_iter().zip(last).enumerate() {
        delta[index] = now.checked_sub(start)?;
        pairs[index] = [before, after];
    }
    let [page_in, page_out, swap_in, swap_out, major] = delta;
    Some(super::Observation::plain(None, format!(
        "Swap in {swap_in} pages · Swap out {swap_out} pages · Major faults {major} · Paging in {page_in} KiB · Paging out {page_out} KiB · stdout lines 1–5 and 6–10"
    )).paired(pairs))
}

#[cfg(test)]
mod tests {
    use super::*;

    const START: &str = "pgpgin 10\npgpgout 20\npswpin 30\npswpout 40\npgmajfault 50\n";
    const END: &str = "pgmajfault 59\npgpgout 28\npswpin 37\npswpout 46\npgpgin 15\n";

    #[test]
    fn matches_fields_across_samples_and_preserves_units() {
        let observation = summarize(&format!("{START}{END}")).unwrap();
        assert_eq!(observation.pairs, [[1, 10], [2, 7], [3, 8], [4, 9], [5, 6]]);
        assert_eq!(
            observation.value,
            "Swap in 7 pages · Swap out 6 pages · Major faults 9 · Paging in 5 KiB · Paging out 8 KiB · stdout lines 1–5 and 6–10"
        );
    }

    #[test]
    fn rejects_partial_ambiguous_and_reset_counters() {
        for bad in [
            END.replace("pgpgin 15\n", ""),
            END.replace("pgpgin", "pswpin"),
            END.replace("pswpout", "pgfault"),
            END.replace("59", "49"),
            END.replace("28", "28 1"),
            END.replace("37", "+37"),
            END.repeat(2),
        ] {
            assert!(summarize(&format!("{START}{bad}")).is_none());
        }
    }
}
