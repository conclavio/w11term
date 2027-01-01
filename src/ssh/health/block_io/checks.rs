//! Read-only scratchpad checks for a device selected in a live Disk I/O sample.
use std::num::NonZeroU64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NamedBlockDevice {
    name: String,
    number: (u32, u32),
    sequence: NonZeroU64,
}

impl NamedBlockDevice {
    pub fn valid_name(name: &str) -> bool {
        name.len() <= 63
            && name
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphanumeric)
            && name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-!+".contains(&c))
    }

    pub fn new(name: &str, number: (u32, u32), sequence: u64) -> Option<Self> {
        if number.0 == 0 || !Self::valid_name(name) {
            return None;
        }
        Some(Self {
            name: name.to_owned(),
            number,
            sequence: NonZeroU64::new(sequence)?,
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn scratchpad_checks(&self) -> [String; 2] {
        let (major, minor) = self.number;
        let name = &self.name;
        let sequence = self.sequence;
        // Hold the sysfs directory across both samples. A partition has its
        // own size and counters but shares the parent disk's request queue.
        let guard = format!(
            r#"set -ef
path=/sys/dev/block/{major}:{minor}
changed() {{ echo "Block device changed since inspection" >&2; exit 82; }}
cd -P "$path" || changed
disk=.
if [ -f partition ]; then disk=..; fi
seq=diskseq
if [ ! -r "$seq" ]; then seq="$disk/diskseq"; fi
verify() {{
    [ "$path" -ef . ] && [ "${{PWD##*/}}" = "{name}" ] &&
    [ "$(cat dev)" = "{major}:{minor}" ] && [ "$(cat "$seq")" = "{sequence}" ] || changed
}}
verify"#
        );
        [
            ("Queue settings", r#"for key in size ro logical_block_size physical_block_size rotational read_ahead_kb; do
    case "$key" in size|ro) file=$key ;; *) file=$disk/queue/$key ;; esac
    IFS= read -r value 2>/dev/null < "$file" || value=unavailable
    printf "%s=%s\n" "$key" "$value"
done"#),
            ("I/O counters", r#"sample() {
    read -r uptime rest < /proc/uptime || exit 1
    read -r reads read_merges rs rt writes write_merges ws wt active busy weighted rest < stat || exit 1
    printf "uptime=%s\nreads=%s\nread_sectors=%s\nread_ms=%s\n" "$uptime" "$reads" "$rs" "$rt"
    printf "writes=%s\nwrite_sectors=%s\nwrite_ms=%s\n" "$writes" "$ws" "$wt"
    printf "in_flight=%s\nbusy_ms=%s\nweighted_ms=%s\n" "$active" "$busy" "$weighted"
}
sample
sleep 1
sample"#),
        ].map(|(title, body)| {
            let script = format!("# Block device {name} ({major}:{minor}) sequence {sequence} - {title}\n{guard}\nresult=$(\n{body}\n)\nverify\nprintf \"%s\\n\" \"$result\"");
            format!("/bin/sh -c {}", crate::ssh::triage::quote(&script))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::NamedBlockDevice;

    #[test]
    fn rejects_untracked_or_unsafe_device_names() {
        assert!(NamedBlockDevice::new("sda", (8, 0), 0).is_none());
        assert!(NamedBlockDevice::new("sda", (0, 1), 1).is_none());
        for name in [
            "",
            "-q",
            "/dev/sda",
            "..",
            "../x",
            "x$(id)",
            "bad\n",
            "a'b",
            "a b",
            "sda;id",
            &"a".repeat(64),
        ] {
            assert!(NamedBlockDevice::new(name, (8, 0), 1).is_none());
        }
    }

    #[test]
    fn device_commands_fit_review_and_verify_the_held_directory_before_and_after_reading() {
        for name in ["nvme0n1p1", "dm-0", "cciss!c0d0", "md127", &"a".repeat(63)] {
            let device = NamedBlockDevice::new(name, (259, 1), 15).unwrap();
            let [settings, counters] = device.scratchpad_checks();
            for command in [&settings, &counters] {
                crate::ssh::ReviewedCheck::validate(command).unwrap();
                assert!(command.contains("path=/sys/dev/block/259:1"));
                assert!(command.contains(&format!("= \"{name}\"")));
                assert!(command.contains("= \"15\""));
                assert!(command.contains(" -ef ."));
                assert_eq!(command.matches("\nverify\n").count(), 2);
                assert!(command.rfind("\nverify\n").unwrap() > command.find("result=$(").unwrap());
            }
            assert!(settings.contains("disk/queue/"));
            assert!(counters.contains(" < stat"));
            assert!(counters.contains("sleep 1"));
        }
    }
}
