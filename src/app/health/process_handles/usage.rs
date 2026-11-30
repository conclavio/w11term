use super::*;
use w11term::ssh::health::process_handles::{DescriptorUsage, OpenFileLimit};

pub(super) fn count(usage: DescriptorUsage) -> String {
    if usage.complete {
        usage.count.to_string()
    } else {
        format!("at least {}", usage.count)
    }
}

fn limit(limit: Option<OpenFileLimit>) -> String {
    match limit {
        Some(OpenFileLimit::Finite(value)) => value.to_string(),
        Some(OpenFileLimit::Unlimited) => "Unlimited".into(),
        None => "Unavailable".into(),
    }
}

pub(super) fn rows(current: &ProcessHandles, baseline: Option<&Snapshot>) -> Vec<KeyedView> {
    let before = baseline.and_then(|sample| sample.handles.usage);
    let mut rows = Vec::new();
    let counts = match (before, current.usage) {
        (Some(before), Some(after)) => {
            let mut label = format!("Before {} · After {}", count(before), count(after));
            if before.complete && after.complete {
                let change = i64::from(after.count) - i64::from(before.count);
                label.push_str(&format!(" · Change {change:+}"));
            }
            label
        }
        (Some(before), None) => format!("Before {} · After unavailable", count(before)),
        (None, Some(after)) if baseline.is_some() => {
            format!("Before unavailable · After {}", count(after))
        }
        (None, Some(after)) => count(after),
        (None, None) => return rows,
    };
    rows.push(KeyedView::new(
        "descriptor-usage",
        caption(&format!("Open descriptors · {counts}")),
    ));
    if let Some(usage) = current.usage
        && (usage.soft_limit.is_some() || usage.hard_limit.is_some())
    {
        rows.push(KeyedView::new(
            "descriptor-limits",
            caption(&format!(
                "Open-file limits · Soft {} · Hard {}",
                limit(usage.soft_limit),
                limit(usage.hard_limit)
            )),
        ));
    }
    rows
}
