//! Pointer gestures live only in the chart scene until the user commits a pick.
use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pick {
    pub(in super::super) index: usize,
    pub(in super::super) core: Option<u32>,
    // Only a drag spanning two sampled intervals replaces the baseline.
    baseline: Option<usize>,
}

impl Pick {
    pub(in super::super) fn single(index: usize) -> Self {
        Self {
            index,
            core: None,
            baseline: None,
        }
    }

    pub(in super::super) fn apply(self, inspection: &mut Inspection) {
        inspection.selected = self.index;
        if self.baseline.is_some() {
            inspection.baseline = self.baseline;
            inspection.full_range = true;
        }
    }
}

pub(super) enum Event {
    Press(PointerEventInfo),
    Move(PointerEventInfo),
    Release(PointerEventInfo),
    Leave,
    Cancel,
}

#[derive(Clone, Copy)]
pub(super) struct Drag {
    band: usize,
    x: f64,
    start: Pick,
    preview: Pick,
}

impl Drag {
    fn pick(self, scene: &Scene, x: f64) -> Option<Pick> {
        let width = scene.widths[self.band];
        if !x.is_finite() || width <= LEFT {
            return None;
        }
        let first = self.start.index;
        let last = hit(width, x).unwrap_or(if x < f64::from(LEFT) { 0 } else { SLOTS - 1 });
        if first == last || (x - self.x).abs() < 3.0 {
            return Some(self.start);
        }

        // Snap only the endpoints inward. Keep gaps inside the chosen span.
        let mut samples = (first.min(last)..=first.max(last)).filter(|&i| scene.sampled[i]);
        let (baseline, index) = match (samples.next(), samples.next_back()) {
            (Some(a), Some(b)) if first < last => (Some(a), b),
            (Some(a), Some(b)) => (Some(b), a),
            (Some(i), None) => (None, i),
            _ => (None, last),
        };
        Some(Pick {
            index,
            baseline,
            ..self.start
        })
    }
}

impl Scene {
    pub(super) fn markers(&self) -> (usize, Option<usize>, bool) {
        if let Some(drag) = self.drag
            && drag.preview.baseline.is_some()
        {
            return (drag.preview.index, drag.preview.baseline, true);
        }
        (self.selected, self.baseline, self.full_range)
    }

    pub(super) fn pointer(&mut self, band: usize, event: Event) -> (bool, Option<Pick>) {
        if self.drag.is_some_and(|drag| drag.band != band) {
            return (false, None);
        }
        let before = (self.hover, self.hover_row, self.markers());
        let mut commit = None;
        match event {
            Event::Press(p) if self.drag.is_none() && p.is_left_button_pressed => {
                let Some(index) = hit(self.widths[band], p.x).filter(|_| p.y >= f64::from(HEADER))
                else {
                    return (false, None);
                };
                let mut start = Pick::single(index);
                if band == CORE_BAND {
                    let Some(page) = self.cores.as_ref() else {
                        return (false, None);
                    };
                    let Some(core) = page.core_at(p.y) else {
                        return (false, None);
                    };
                    start.core = Some(core);
                    self.hover_row = page.row_at(p.y);
                } else {
                    self.hover_row = None;
                }
                self.hover = Some(index);
                if p.capture_succeeded {
                    self.drag = Some(Drag {
                        band,
                        x: p.x,
                        start,
                        preview: start,
                    });
                } else {
                    commit = Some(start);
                }
            }
            Event::Move(p) => {
                if let Some(drag) = self.drag {
                    if let Some(preview) = drag.pick(self, p.x) {
                        self.hover = Some(preview.index);
                        self.drag = Some(Drag { preview, ..drag });
                    }
                } else {
                    self.hover = hit(self.widths[band], p.x);
                    self.hover_row = self
                        .hover
                        .filter(|_| band == CORE_BAND)
                        .and_then(|_| self.cores.as_ref()?.row_at(p.y));
                }
            }
            Event::Leave if self.drag.is_some() => (),
            Event::Leave | Event::Cancel | Event::Release(_) => {
                if let Event::Release(p) = event
                    && !p.is_left_button_pressed
                    && let Some(drag) = self.drag
                {
                    commit = drag.pick(self, p.x);
                }
                self.drag = None;
                self.hover = None;
                self.hover_row = None;
            }
            Event::Press(_) => (),
        }
        (
            before != (self.hover, self.hover_row, self.markers()),
            commit,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scene() -> Scene {
        Scene {
            sampled: std::array::from_fn(|i| matches!(i, 2 | 6 | 12)),
            widths: [276.; BANDS],
            drag: None,
            times: vec![],
            plots: std::array::from_fn(|_| None),
            cores: None,
            hover_row: None,
            selected: 12,
            baseline: Some(6),
            full_range: false,
            hover: None,
        }
    }

    fn point(x: f64) -> PointerEventInfo {
        PointerEventInfo {
            x,
            y: 30.,
            is_left_button_pressed: true,
            capture_succeeded: true,
            ..Default::default()
        }
    }

    fn release(x: f64) -> Event {
        Event::Release(PointerEventInfo {
            is_left_button_pressed: false,
            ..point(x)
        })
    }

    #[test]
    fn drag_snaps_endpoints_preserves_direction_and_commits_once() {
        let mut scene = scene();
        assert_eq!(scene.pointer(1, Event::Press(point(51.))), (true, None));
        assert_eq!(scene.pointer(1, Event::Move(point(120.))), (true, None));
        assert_eq!(scene.markers(), (6, Some(2), true));
        assert_eq!(scene.pointer(1, Event::Move(point(121.))), (false, None));
        assert_eq!(scene.pointer(1, Event::Leave), (false, None));
        assert_eq!(scene.pointer(2, Event::Cancel), (false, None));
        // Use the release position even if no move was reported there.
        let pick = scene.pointer(1, release(500.)).1.unwrap();
        assert_eq!((pick.baseline, pick.index), (Some(2), 12));
        assert_eq!(scene.pointer(1, Event::Cancel), (false, None));
        assert_eq!(scene.pointer(1, release(500.)), (false, None));
        scene.pointer(0, Event::Press(point(271.)));
        let pick = scene.pointer(0, release(-1.)).1.unwrap();
        let mut view = Inspection {
            selected: 12,
            baseline: Some(6),
            full_range: false,
            changes_only: true,
        };
        pick.apply(&mut view);
        assert_eq!((view.baseline, view.selected), (Some(12), 2));
        assert!(view.full_range && view.changes_only);
    }

    #[test]
    fn cancel_restores_markers_and_short_selections_keep_the_pin() {
        let mut scene = scene();
        scene.pointer(0, Event::Press(point(41.)));
        scene.pointer(0, Event::Move(point(271.)));
        assert_eq!(scene.markers(), (12, Some(2), true));
        assert_eq!(scene.pointer(0, Event::Cancel), (true, None));
        assert_eq!(scene.markers(), (12, Some(6), false));
        assert_eq!(scene.pointer(0, release(271.)), (false, None));
        for (from, to, index) in [(51., 51., 1), (55., 57., 1), (41., 51., 1), (41., 81., 2)] {
            scene.pointer(0, Event::Press(point(from)));
            let pick = scene.pointer(0, release(to)).1.unwrap();
            assert_eq!(pick, Pick::single(index));
            let mut view = Inspection {
                selected: 12,
                baseline: Some(6),
                full_range: false,
                changes_only: true,
            };
            pick.apply(&mut view);
            assert_eq!(view.baseline, Some(6));
            assert!(!view.full_range && view.changes_only);
        }
        let fallback = PointerEventInfo {
            capture_succeeded: false,
            ..point(61.)
        };
        assert_eq!(
            scene.pointer(0, Event::Press(fallback)).1,
            Some(Pick::single(2))
        );
        assert!(scene.pointer(0, release(271.)).1.is_none());
    }
}
