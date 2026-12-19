//! Local, name-free observations for the two built-in interface checks.
use super::{HealthCheckSummary, ReviewedCheck, centiseconds, clean_stdout, counter};
use crate::{
    diagnostic_text::bytes,
    ssh::health::{NamedInterface, comparable_interval, units_per_second},
};
use std::time::Duration;

pub fn summarize_interface_check(
    command: &str,
    check: &ReviewedCheck,
) -> Option<HealthCheckSummary> {
    // The header is just a lookup hint. Require the entire reviewed script.
    let (name, header) = command
        .strip_prefix("/bin/sh -c '# Interface ")?
        .split_once(" index ")?;
    let index = header.split_once(" - ")?.0.parse().ok()?;
    let interface = NamedInterface::new(name, index)?;
    let stdout = clean_stdout(check)?.strip_suffix('\n')?;
    if stdout.len() > 1024 || !stdout.is_ascii() {
        return None;
    }
    let [link, traffic] = interface.scratchpad_checks();
    let mut fields = Fields(stdout.split('\n'));
    let (title, summary) = if command == link {
        ("Link settings", fields.link()?)
    } else if command == traffic {
        ("Traffic and packet counters", fields.traffic()?)
    } else {
        return None;
    };
    fields.0.next().is_none().then(|| HealthCheckSummary {
        label: format!("{name} · {title}"),
        summary,
    })
}

struct Fields<'a>(std::str::Split<'a, char>);

impl<'a> Fields<'a> {
    fn next(&mut self, key: &str) -> Option<&'a str> {
        let (field, value) = self.0.next()?.split_once('=')?;
        (field == key).then_some(value)
    }

    fn link(&mut self) -> Option<String> {
        let state = self.next("operstate")?;
        if !matches!(
            state,
            "up" | "down"
                | "unknown"
                | "dormant"
                | "lowerlayerdown"
                | "notpresent"
                | "testing"
                | "unavailable"
        ) {
            return None;
        }
        let carrier = match self.next("carrier")? {
            "1" => "present",
            "0" => "absent",
            "unavailable" => "unavailable",
            _ => return None,
        };
        let mtu = setting(self.next("mtu")?, "")?;
        let speed = match self.next("speed")? {
            "-1" | "4294967295" => "unknown".to_owned(),
            speed => setting(speed, " Mbps")?,
        };
        let duplex = self.next("duplex")?;
        if !matches!(duplex, "half" | "full" | "unknown" | "unavailable") {
            return None;
        }
        let queue = setting(self.next("tx_queue_len")?, "")?;
        Some(format!(
            "Link {state} · Carrier {carrier} · MTU {mtu} · Speed {speed} · Duplex {duplex} · TX queue length {queue}"
        ))
    }

    fn sample(&mut self) -> Option<(Duration, [u64; 8])> {
        let uptime = centiseconds(self.next("uptime")?)?;
        let fields = [
            "rx_bytes",
            "rx_packets",
            "rx_errors",
            "rx_dropped",
            "tx_bytes",
            "tx_packets",
            "tx_errors",
            "tx_dropped",
        ];
        let mut values = [0; 8];
        for (value, key) in values.iter_mut().zip(fields) {
            *value = counter(self.next(key)?)?;
        }
        Some((Duration::from_millis(uptime.checked_mul(10)?), values))
    }

    fn traffic(&mut self) -> Option<String> {
        let (start, before) = self.sample()?;
        let (end, mut delta) = self.sample()?;
        let elapsed = comparable_interval(end, start)?;
        for (value, old) in delta.iter_mut().zip(before) {
            *value = value.checked_sub(old)?;
        }
        let [
            rx,
            rx_packets,
            rx_errors,
            rx_drops,
            tx,
            tx_packets,
            tx_errors,
            tx_drops,
        ] = delta;
        let rate = |value: u64| units_per_second(u128::from(value), elapsed).map(bytes);
        Some(format!(
            "Traffic over {:.2} s · RX {}/s, packets {rx_packets}, errors {rx_errors}, drops {rx_drops} · TX {}/s, packets {tx_packets}, errors {tx_errors}, drops {tx_drops}",
            elapsed.as_secs_f64(),
            rate(rx)?,
            rate(tx)?
        ))
    }
}

fn setting(value: &str, suffix: &str) -> Option<String> {
    if value == "unavailable" {
        return Some(value.to_owned());
    }
    let number = u32::try_from(counter(value)?).ok()?;
    Some(format!("{number}{suffix}"))
}

#[cfg(test)]
mod tests {
    use super::{NamedInterface, summarize_interface_check};
    use crate::ssh::triage::intervals::tests::complete;

    const LINK: &str =
        "operstate=up\ncarrier=1\nmtu=1450\nspeed=1000\nduplex=full\ntx_queue_len=1000\n";
    const FIRST: &str = concat!(
        "uptime=39212.45\nrx_bytes=8192\nrx_packets=8\nrx_errors=0\nrx_dropped=11\n",
        "tx_bytes=1000\ntx_packets=2\ntx_errors=1\ntx_dropped=0\n",
    );
    const SECOND: &str = concat!(
        "uptime=39213.70\nrx_bytes=13312\nrx_packets=12\nrx_errors=1\nrx_dropped=13\n",
        "tx_bytes=2280\ntx_packets=3\ntx_errors=1\ntx_dropped=0\n",
    );

    fn commands() -> [String; 2] {
        NamedInterface::new("eth0.25", 7319u32.try_into().unwrap())
            .unwrap()
            .scratchpad_checks()
    }

    #[test]
    fn link_keeps_identity_local_and_distinguishes_missing_settings() {
        let [link, _] = commands();
        let reading = summarize_interface_check(&link, &complete(LINK)).unwrap();
        assert_eq!(reading.label, "eth0.25 · Link settings");
        assert_eq!(
            reading.summary,
            "Link up · Carrier present · MTU 1450 · Speed 1000 Mbps · Duplex full · TX queue length 1000"
        );
        let virtual_link = "operstate=unknown\ncarrier=1\nmtu=65536\nspeed=unavailable\nduplex=unavailable\ntx_queue_len=0\n";
        let reading = summarize_interface_check(&link, &complete(virtual_link)).unwrap();
        assert!(
            reading
                .summary
                .contains("Speed unavailable · Duplex unavailable")
        );
        for speed in ["-1", "4294967295"] {
            let output = LINK.replacen("1000", speed, 1);
            assert!(
                summarize_interface_check(&link, &complete(&output))
                    .unwrap()
                    .summary
                    .contains("Speed unknown")
            );
        }
        for bad in [
            "operstate=secret",
            "carrier=2",
            "mtu=+12",
            "duplex=eth0.25",
            "speed=39999999999",
        ] {
            let (key, _) = bad.split_once('=').unwrap();
            let output = LINK.replace(LINK.lines().find(|row| row.contains(key)).unwrap(), bad);
            assert!(summarize_interface_check(&link, &complete(&output)).is_none());
        }
    }

    #[test]
    fn reports_rates_using_elapsed_uptime_and_only_counter_increases() {
        let [_, traffic] = commands();
        let reply =
            summarize_interface_check(&traffic, &complete(&format!("{FIRST}{SECOND}"))).unwrap();
        assert_eq!(reply.label, "eth0.25 · Traffic and packet counters");
        assert_eq!(
            reply.summary,
            "Traffic over 1.25 s · RX 4.0 KiB/s, packets 4, errors 1, drops 2 · TX 1.0 KiB/s, packets 1, errors 0, drops 0"
        );
        let idle = format!("{FIRST}{}", FIRST.replace("39212.45", "39213.46"));
        let summary = summarize_interface_check(&traffic, &complete(&idle))
            .unwrap()
            .summary;
        assert!(summary.contains("1.01 s · RX 0 B/s, packets 0"));
    }

    #[test]
    fn rejects_resets_out_of_order_samples_and_invalid_intervals() {
        let [_, traffic] = commands();
        for bad in [
            FIRST.to_owned(),
            SECOND.replace("39213.70", "39211.70"),
            SECOND.replace("39213.70", "39213.7"),
            SECOND.replace("39213.70", "49213.70"),
            SECOND.replace("tx_packets=3", "tx_packets=0"),
            SECOND.replace("tx_errors=1", "tx_errors=0"),
            SECOND.replace("13312", "8191"),
            SECOND.replace("rx_dropped", "rx_errors"),
            SECOND.replace("tx_dropped=0\n", ""),
        ] {
            assert!(
                summarize_interface_check(&traffic, &complete(&format!("{FIRST}{bad}"))).is_none()
            );
        }
    }

    #[test]
    fn requires_original_commands_and_clean_complete_captures() {
        let [link, traffic] = commands();
        for (command, output) in [
            (link, LINK.to_owned()),
            (traffic, format!("{FIRST}{SECOND}")),
        ] {
            let mut check = complete(&output);
            assert!(summarize_interface_check(&format!("{command} "), &check).is_none());
            assert!(
                summarize_interface_check(&command.replace("cat ifindex", "echo 7319"), &check)
                    .is_none()
            );
            assert!(summarize_interface_check(&command, &complete(output.trim_end())).is_none());
            assert!(
                summarize_interface_check(&command, &complete(&format!("{output}extra=secret\n")))
                    .is_none()
            );
            check.partial = true;
            assert!(summarize_interface_check(&command, &check).is_none());
            check.partial = false;
            check.stderr = "warning".into();
            assert!(summarize_interface_check(&command, &check).is_none());
            check.stderr.clear();
            check.exit_status = Some(82);
            assert!(summarize_interface_check(&command, &check).is_none());
        }
    }
}
