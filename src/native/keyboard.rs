use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShiftSide {
    Left,
    Right,
}
impl ShiftSide {
    fn index(self) -> usize {
        match self {
            Self::Left => 0,
            Self::Right => 1,
        }
    }
}
struct Press {
    side: ShiftSide,
    started: Instant,
    dirty: bool,
}
pub struct TapDetector {
    held: [bool; 2],
    press: Option<Press>,
    last: Option<(ShiftSide, Instant)>,
    enabled: [bool; 2],
    interval: Duration,
    hold: Duration,
}
impl Default for TapDetector {
    fn default() -> Self {
        Self {
            held: [false; 2],
            press: None,
            last: None,
            enabled: [true; 2],
            interval: Duration::from_millis(400),
            hold: Duration::from_millis(500),
        }
    }
}
impl TapDetector {
    pub fn configure(&mut self, capture: bool, toggle: bool, interval: u32, hold: u32) {
        *self = Self {
            enabled: [capture, toggle],
            interval: Duration::from_millis(interval.into()),
            hold: Duration::from_millis(hold.into()),
            ..Self::default()
        };
    }
    pub fn key(
        &mut self,
        side: Option<ShiftSide>,
        down: bool,
        modifiers: bool,
        now: Instant,
    ) -> Option<ShiftSide> {
        let Some(side) = side else {
            if down {
                if let Some(press) = &mut self.press {
                    press.dirty = true;
                }
                self.last = None;
            }
            return None;
        };
        let index = side.index();
        if down {
            if self.held[index] {
                return None; // Repeat is not another press or another tap.
            }
            self.held[index] = true;
            if let Some(press) = &mut self.press {
                press.dirty = true; // Both sides held cancels the sequence.
                self.last = None;
            } else {
                self.press = Some(Press {
                    side,
                    started: now,
                    dirty: modifiers || self.held[1 - index],
                });
            }
            return None;
        }
        if !self.held[index] {
            return None;
        }
        self.held[index] = false;
        let Some(press) = self.press.take() else {
            self.last = None;
            return None;
        };
        if press.side != side
            || press.dirty
            || modifiers
            || self.held[1 - index]
            || now.duration_since(press.started) > self.hold
        {
            self.last = None;
            return None;
        }
        if self.last.is_some_and(|(last_side, released)| {
            last_side == side && now.duration_since(released) <= self.interval
        }) {
            self.last = None;
            self.enabled[index].then_some(side)
        } else {
            self.last = Some((side, now));
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn tap(d: &mut TapDetector, side: ShiftSide, base: Instant, ms: u64) -> Option<ShiftSide> {
        assert_eq!(
            d.key(Some(side), true, false, base + Duration::from_millis(ms)),
            None
        );
        d.key(
            Some(side),
            false,
            false,
            base + Duration::from_millis(ms + 30),
        )
    }
    #[test]
    fn sides_do_not_combine_and_each_pair_emits_once() {
        let base = Instant::now();
        let mut d = TapDetector::default();
        assert_eq!(tap(&mut d, ShiftSide::Left, base, 0), None);
        assert_eq!(tap(&mut d, ShiftSide::Right, base, 80), None);
        assert_eq!(
            tap(&mut d, ShiftSide::Right, base, 160),
            Some(ShiftSide::Right)
        );
        assert_eq!(tap(&mut d, ShiftSide::Right, base, 240), None);
        assert_eq!(tap(&mut d, ShiftSide::Left, base, 320), None);
        assert_eq!(
            tap(&mut d, ShiftSide::Left, base, 400),
            Some(ShiftSide::Left)
        );
    }
    #[test]
    fn typing_modifiers_long_holds_and_simultaneous_sides_cancel() {
        let base = Instant::now();
        for mode in 0..4 {
            let mut d = TapDetector::default();
            tap(&mut d, ShiftSide::Left, base, 0);
            d.key(
                Some(ShiftSide::Left),
                true,
                mode == 1,
                base + Duration::from_millis(80),
            );
            if mode == 0 {
                d.key(None, true, false, base + Duration::from_millis(90));
            }
            if mode == 3 {
                d.key(
                    Some(ShiftSide::Right),
                    true,
                    false,
                    base + Duration::from_millis(90),
                );
            }
            let end = if mode == 2 { 700 } else { 110 };
            assert_eq!(
                d.key(
                    Some(ShiftSide::Left),
                    false,
                    false,
                    base + Duration::from_millis(end)
                ),
                None
            );
            if mode == 3 {
                d.key(
                    Some(ShiftSide::Right),
                    false,
                    false,
                    base + Duration::from_millis(120),
                );
            }
            assert_eq!(tap(&mut d, ShiftSide::Left, base, end + 40), None);
        }
    }
    #[test]
    fn repeat_timeout_disable_and_reconfiguration_are_safe() {
        let base = Instant::now();
        let mut d = TapDetector::default();
        d.key(Some(ShiftSide::Left), true, false, base);
        d.key(
            Some(ShiftSide::Left),
            true,
            false,
            base + Duration::from_millis(10),
        );
        assert_eq!(
            d.key(
                Some(ShiftSide::Left),
                false,
                false,
                base + Duration::from_millis(30)
            ),
            None
        );
        assert_eq!(tap(&mut d, ShiftSide::Left, base, 600), None);
        d.configure(false, true, 400, 500);
        assert_eq!(tap(&mut d, ShiftSide::Left, base, 700), None);
        assert_eq!(tap(&mut d, ShiftSide::Left, base, 780), None);
        assert_eq!(tap(&mut d, ShiftSide::Right, base, 860), None);
        assert_eq!(
            tap(&mut d, ShiftSide::Right, base, 940),
            Some(ShiftSide::Right)
        );
        d.configure(true, true, 150, 100);
        assert_eq!(tap(&mut d, ShiftSide::Left, base, 1020), None);
        assert_eq!(tap(&mut d, ShiftSide::Left, base, 1250), None);
        assert_eq!(
            tap(&mut d, ShiftSide::Left, base, 1330),
            Some(ShiftSide::Left)
        );
    }
}
