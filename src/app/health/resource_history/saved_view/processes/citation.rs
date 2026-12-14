//! Resolve a reviewed alias against its original process sample, even when
//! the current chart has moved. No process lookup on the live host.
use super::*;

impl TerminalApp {
    pub(in crate::app) fn cited_process_view(
        &self,
        expected: &Arc<()>,
        review: IntervalReview,
        number: usize,
    ) -> Option<View> {
        let Some(saved::ViewState::History(State::Ready {
            loaded,
            baseline_picker: None,
            ..
        })) = &self.health.saved
        else {
            return None;
        };
        if !self.health.open
            || !Arc::ptr_eq(expected, &loaded.analysis)
            || !review.processes
            || !available(loaded, review.inspection)
        {
            return None;
        }
        let window = &loaded.doc.window;
        let identity = Aliases::new(window).resolve(number)?;
        let peaks = endpoints(window, review.inspection);
        let (age, baseline) = review.offsets();
        let mut rows = Vec::new();
        let mut matched = false;
        for (side, offset, slot) in [
            ("Pinned", baseline, peaks[0]),
            ("Selected", Some(age), peaks[1]),
        ] {
            let Some(offset) = offset else { continue };
            let time = if offset == 0 {
                "Latest".into()
            } else {
                format!("{offset} s before latest")
            };
            rows.push(KeyedView::new(
                side,
                TextBlock::new().text(format!("{side} · {time}")),
            ));
            for (metric, cpu) in [("CPU", true), ("RSS", false)] {
                let sample = slot.and_then(|p| {
                    if cpu {
                        p.cpu.as_ref()
                    } else {
                        p.memory.as_ref()
                    }
                });
                let process = sample
                    .and_then(|r| r.rows.iter().find(|row| (row.pid, row.started) == identity));
                matched |= process.is_some();
                let line = match (sample, process) {
                    (_, Some(row)) => format!("{metric} · {} · {}", row.value(cpu), row.name),
                    (None, _) => format!("{metric} · No sample"),
                    _ => format!("{metric} · Not listed"),
                };
                rows.push(KeyedView::new(
                    format!("{side}-{metric}"),
                    StackPanel::new().children((
                        TextBlock::new()
                            .text(line)
                            .text_wrapping(TextWrapping::Wrap),
                        sample.map_or_else(View::empty, |ranking| caption(&stamp(ranking)).into()),
                    )),
                ));
            }
        }
        matched.then(|| {
            Border::new()
                .padding(Thickness::xy(10., 8.))
                .background(Color::rgb(35, 37, 41))
                .content(StackPanel::new().spacing(5.).children((
                    caption(&format!("Local process P{number} · PID {}", identity.0)),
                    StackPanel::new().spacing(5.).keyed_children(rows),
                )))
        })
    }
}
