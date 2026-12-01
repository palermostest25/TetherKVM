//! Relative-motion and scroll accumulation.
//!
//! Raw mouse deltas arrive at the device rate (often 1000 Hz) while the
//! serial link can carry far fewer packets. Deltas are summed between
//! packets, fractional parts are carried so slow movements are never lost,
//! and large movements are split into ±127 steps (the chip's limit).

#[derive(Debug, Clone)]
pub struct RelAccumulator {
    pub sensitivity: f64,
    carry_x: f64,
    carry_y: f64,
    pend_x: i32,
    pend_y: i32,
    /// Cap on the backlog so a stalled link cannot fling the cursor later.
    pub max_backlog: i32,
}

impl Default for RelAccumulator {
    fn default() -> Self {
        Self {
            sensitivity: 1.0,
            carry_x: 0.0,
            carry_y: 0.0,
            pend_x: 0,
            pend_y: 0,
            max_backlog: 2048,
        }
    }
}

impl RelAccumulator {
    pub fn new(sensitivity: f64) -> Self {
        Self {
            sensitivity,
            ..Default::default()
        }
    }

    pub fn add(&mut self, dx: f64, dy: f64) {
        if !dx.is_finite() || !dy.is_finite() {
            return;
        }
        let fx = dx * self.sensitivity + self.carry_x;
        let fy = dy * self.sensitivity + self.carry_y;
        let ix = fx.trunc();
        let iy = fy.trunc();
        self.carry_x = fx - ix;
        self.carry_y = fy - iy;
        let cap = self.max_backlog;
        self.pend_x = (self.pend_x as i64 + ix as i64).clamp(-cap as i64, cap as i64) as i32;
        self.pend_y = (self.pend_y as i64 + iy as i64).clamp(-cap as i64, cap as i64) as i32;
    }

    pub fn has_pending(&self) -> bool {
        self.pend_x != 0 || self.pend_y != 0
    }

    pub fn pending(&self) -> (i32, i32) {
        (self.pend_x, self.pend_y)
    }

    /// Take the next chunk (each axis within ±127).
    pub fn take_step(&mut self) -> Option<(i8, i8)> {
        if !self.has_pending() {
            return None;
        }
        let sx = self.pend_x.clamp(-127, 127);
        let sy = self.pend_y.clamp(-127, 127);
        self.pend_x -= sx;
        self.pend_y -= sy;
        Some((sx as i8, sy as i8))
    }

    pub fn clear(&mut self) {
        self.pend_x = 0;
        self.pend_y = 0;
        self.carry_x = 0.0;
        self.carry_y = 0.0;
    }
}

/// A scroll input as reported by the windowing system.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ScrollInput {
    /// Wheel notches (positive y = away from the user / scroll up).
    Lines { x: f64, y: f64 },
    /// Smooth scrolling in pixels (trackpads; positive y = scroll up).
    Pixels { x: f64, y: f64 },
}

#[derive(Debug, Clone)]
pub struct ScrollAccumulator {
    /// Wheel detents sent per notch.
    pub sensitivity: f64,
    /// Pixels of smooth scrolling that make up one detent.
    pub pixels_per_detent: f64,
    pub invert: bool,
    acc_x: f64,
    acc_y: f64,
}

impl Default for ScrollAccumulator {
    fn default() -> Self {
        Self {
            sensitivity: 1.0,
            pixels_per_detent: 40.0,
            invert: false,
            acc_x: 0.0,
            acc_y: 0.0,
        }
    }
}

impl ScrollAccumulator {
    pub fn add(&mut self, input: ScrollInput) {
        let (x, y) = match input {
            ScrollInput::Lines { x, y } => (x * self.sensitivity, y * self.sensitivity),
            ScrollInput::Pixels { x, y } => {
                let ppd = self.pixels_per_detent.max(1.0);
                (x / ppd * self.sensitivity, y / ppd * self.sensitivity)
            }
        };
        if !x.is_finite() || !y.is_finite() {
            return;
        }
        let sign = if self.invert { -1.0 } else { 1.0 };
        self.acc_x = (self.acc_x + x * sign).clamp(-1000.0, 1000.0);
        self.acc_y = (self.acc_y + y * sign).clamp(-1000.0, 1000.0);
    }

    /// Whole vertical detents ready to send (positive = up), within ±127.
    pub fn take_vertical(&mut self) -> i8 {
        let n = self.acc_y.trunc().clamp(-127.0, 127.0);
        self.acc_y -= n;
        n as i8
    }

    /// Whole horizontal detents (positive = right).
    pub fn take_horizontal(&mut self) -> i8 {
        let n = self.acc_x.trunc().clamp(-127.0, 127.0);
        self.acc_x -= n;
        n as i8
    }

    pub fn clear(&mut self) {
        self.acc_x = 0.0;
        self.acc_y = 0.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sub_pixel_motion_is_not_lost() {
        let mut a = RelAccumulator::new(0.25);
        for _ in 0..8 {
            a.add(1.0, -1.0);
        }
        assert_eq!(a.pending(), (2, -2));
    }

    #[test]
    fn large_motion_is_split() {
        let mut a = RelAccumulator::new(1.0);
        a.add(300.0, -10.0);
        assert_eq!(a.take_step(), Some((127, -10)));
        assert_eq!(a.take_step(), Some((127, 0)));
        assert_eq!(a.take_step(), Some((46, 0)));
        assert_eq!(a.take_step(), None);
    }

    #[test]
    fn backlog_is_capped_and_bad_input_ignored() {
        let mut a = RelAccumulator::new(1.0);
        for _ in 0..1000 {
            a.add(1000.0, 0.0);
        }
        assert_eq!(a.pending().0, 2048);
        a.add(f64::NAN, 1.0);
        assert_eq!(a.pending(), (2048, 0));
        a.clear();
        assert!(!a.has_pending());
    }

    #[test]
    fn scroll_lines_and_invert() {
        let mut s = ScrollAccumulator {
            sensitivity: 2.0,
            ..Default::default()
        };
        s.add(ScrollInput::Lines { x: 0.0, y: 1.0 });
        assert_eq!(s.take_vertical(), 2);
        s.invert = true;
        s.add(ScrollInput::Lines { x: 0.0, y: 1.0 });
        assert_eq!(s.take_vertical(), -2);
        assert_eq!(s.take_vertical(), 0);
    }

    #[test]
    fn smooth_scroll_accumulates() {
        let mut s = ScrollAccumulator::default();
        for _ in 0..3 {
            s.add(ScrollInput::Pixels { x: 0.0, y: 15.0 });
        }
        assert_eq!(s.take_vertical(), 1);
        s.add(ScrollInput::Pixels { x: -90.0, y: 0.0 });
        assert_eq!(s.take_horizontal(), -2);
        s.add(ScrollInput::Lines { x: 0.0, y: 1e9 });
        assert_eq!(s.take_vertical(), 127);
    }
}
