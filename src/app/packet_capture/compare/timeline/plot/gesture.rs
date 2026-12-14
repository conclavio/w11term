use super::*;
use std::ops::RangeInclusive;

// Only a release sends a selection to the comparison. Hover and drag previews
// stay local to the canvases, even when the rest of the drawer is busy.
#[derive(Clone, Copy)]
struct Drag {
    side: usize,
    start: usize,
    x: f64,
    end: usize,
}

#[derive(Clone, Copy)]
pub(super) enum Event {
    Press(PointerEventInfo),
    Move(PointerEventInfo),
    Leave,
    Release(PointerEventInfo),
    Cancel,
}

#[derive(Default)]
pub(super) struct Gesture {
    pub(super) hover: Option<usize>,
    drag: Option<Drag>,
}

impl Gesture {
    pub(super) fn preview(&self) -> Option<RangeInclusive<usize>> {
        let Drag { start, end, .. } = self.drag?;
        Some(start.min(end)..=start.max(end))
    }

    pub(super) fn pointer(
        &mut self,
        side: usize,
        width: f32,
        count: usize,
        event: Event,
    ) -> (bool, Option<RangeInclusive<usize>>) {
        use Event::*;
        if self.drag.is_some_and(|d| d.side != side) {
            return (false, None);
        }
        let old = (self.hover, self.preview());
        let width = f64::from(width);
        let hit = |x: f64| {
            (count != 0 && width.is_finite() && width > 0. && x.is_finite())
                .then(|| ((x / width * count as f64) as usize).min(count - 1))
        };
        let mut commit = None;
        match event {
            Press(p)
                if self.drag.is_none()
                    && p.is_left_button_pressed
                    && (0.0..width).contains(&p.x) =>
            {
                if let Some(start) = hit(p.x) {
                    self.hover = Some(start);
                    if p.capture_succeeded {
                        self.drag = Some(Drag {
                            side,
                            start,
                            x: p.x,
                            end: start,
                        });
                    } else {
                        commit = Some(start..=start);
                    }
                }
            }
            Move(p) | Release(p) => {
                let released = matches!(event, Release(_));
                let index = hit(p.x);
                if let Some(drag) = &mut self.drag {
                    if let Some(i) = index {
                        drag.end = if (p.x - drag.x).abs() < 3.0 {
                            drag.start
                        } else {
                            i
                        };
                        self.hover = Some(drag.end);
                        if released && !p.is_left_button_pressed {
                            commit = self.preview();
                        }
                    }
                    if released || !p.is_left_button_pressed {
                        self.drag = None;
                        self.hover = None;
                    }
                } else {
                    self.hover = index.filter(|_| (0.0..width).contains(&p.x));
                }
            }
            Cancel => *self = Self::default(),
            Leave if self.drag.is_none() => self.hover = None,
            Leave | Press(_) => (),
        }
        (old != (self.hover, self.preview()), commit)
    }
}

#[cfg(test)]
mod tests {
    use super::{Event::*, *};
    fn point(x: f64) -> PointerEventInfo {
        PointerEventInfo {
            x,
            capture_succeeded: true,
            is_left_button_pressed: true,
            ..Default::default()
        }
    }
    fn release(x: f64) -> Event {
        Release(PointerEventInfo {
            is_left_button_pressed: false,
            ..point(x)
        })
    }

    #[test]
    fn both_directions_preview_before_committing_the_same_pair_of_endpoints() {
        for (start, end) in [(35., 75.), (75., 35.)] {
            let mut g = Gesture::default();
            assert_eq!(g.pointer(1, 100., 10, Press(point(start))).1, None);
            assert_eq!(g.pointer(1, 100., 10, Move(point(end))).1, None);
            assert_eq!(g.preview(), Some(3..=7));
            assert_eq!(g.pointer(1, 100., 10, release(end)).1, Some(3..=7));
            assert!(g.preview().is_none());
        }
    }

    #[test]
    fn pointer_capture_ignores_the_other_chart_and_cancel_restores_the_old_range() {
        let mut g = Gesture::default();
        g.pointer(0, 100., 10, Press(point(22.)));
        g.pointer(0, 100., 10, Leave);
        assert_eq!(g.pointer(1, 100., 10, release(88.)), (false, None));
        g.pointer(0, 100., 10, Move(point(150.)));
        assert_eq!(g.preview(), Some(2..=9));
        assert_eq!(g.pointer(0, 100., 10, Cancel), (true, None));
        assert_eq!(g.pointer(0, 100., 10, release(88.)).1, None);
        assert!(g.preview().is_none());
    }

    #[test]
    fn click_handles_subpixel_movement_failed_capture_and_empty_geometry() {
        let mut g = Gesture::default();
        g.pointer(0, 100., 10, Press(point(19.8)));
        assert_eq!(g.pointer(0, 100., 10, release(20.2)).1, Some(1..=1));
        let p = PointerEventInfo {
            capture_succeeded: false,
            ..point(99.9)
        };
        assert_eq!(g.pointer(1, 100., 10, Press(p)).1, Some(9..=9));
        assert_eq!(g.pointer(1, 0., 10, Press(p)).1, None);
        assert_eq!(g.pointer(1, 100., 0, Press(p)).1, None);
        assert_eq!(g.pointer(1, 100., 10, Press(point(f64::NAN))).1, None);
        assert_eq!(
            g.pointer(
                1,
                100.,
                10,
                Press(PointerEventInfo {
                    is_left_button_pressed: false,
                    ..p
                })
            )
            .1,
            None
        );
    }
}
