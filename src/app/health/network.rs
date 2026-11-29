use super::*;
use w11term::ssh::health::NetworkSample;

pub(super) fn summary(sample: Option<&NetworkSample>) -> String {
    let Some(sample) = sample else {
        return "Network counters unavailable".into();
    };
    let count = sample.names().len();
    let label = if count == 1 {
        "interface"
    } else {
        "interfaces"
    };
    let coverage = if sample.partial { " · Partial" } else { "" };
    format!("{count} {label}{coverage}")
}

pub(super) fn rows(sample: &NetworkSample, previous: Option<&Reading>) -> VirtualSource {
    let prior_sample = previous.and_then(|reading| reading.snapshot.network.as_ref());
    let revision = previous
        .and_then(|reading| reading.network.as_ref())
        .map_or(0, |rows| {
            let changed = prior_sample.is_none_or(|prior| prior.names().ne(sample.names()));
            rows.key_revision().wrapping_add(u64::from(changed))
        });
    let keys: Rc<[String]> = sample.names().map(|name| format!("{name:?}")).collect();
    let data: Vec<_> = sample
        .names()
        .map(|name| {
            let name_label = diagnostics::safe_text(&String::from_utf8_lossy(name));
            let reading = prior_sample
                .and_then(|prior| sample.rates(prior, name))
                .map_or_else(
                    || "Measuring traffic…".into(),
                    |(receive, transmit)| {
                        format!("RX {}/s · TX {}/s", bytes(receive), bytes(transmit))
                    },
                );
            (name_label, reading)
        })
        .collect();
    VirtualSource::new(
        revision,
        data.len(),
        move |index| keys[index].clone(),
        move |index| {
            let (name, reading) = &data[index];
            StackPanel::new().spacing(2.0).children((
                caption(name),
                caption(reading).automation_name(format!("{name} · {reading}")),
            ))
        },
    )
}

pub(super) fn view(reading: &Reading) -> View {
    let Some(rows) = &reading.network else {
        return caption("This Linux host did not report network counters.").into();
    };
    if rows.is_empty() {
        return caption("This sample contains no interface readings.").into();
    }
    StackPanel::new().spacing(5.0).children((
        caption("Receive and transmit rates since the previous sample"),
        ItemsRepeater::new().virtual_source(rows.clone()),
    ))
}
