//! `WheelScrollAccelerator` (`packages/tui/src/wheel-scroll.ts`). Shared with wheel-scroll-rs: copied from
//! rust/wheel-scroll-rs/src/port.rs, with the lines as `number | "auto"` and directions as numbers.

use serde_json::Value;

const BURST_GAP_MS: f64 = 5.0;
const GESTURE_GAP_MS: f64 = 200.0;
const REFERENCE_GAP_MS: f64 = 100.0;
const MAX_AUTO_LINES: f64 = 6.0;

/// `WheelScrollLines`: a number (`None` when not a finite number), or `"auto"`.
#[derive(Clone, Copy)]
enum Lines {
    Auto,
    Fixed(Option<f64>),
}

fn lines_of(v: Option<&Value>) -> Lines {
    match v.filter(|v| !v.is_null() && !crate::js::is_undefined(v)) {
        None => Lines::Fixed(Some(1.0)),
        Some(Value::String(s)) if s == "auto" => Lines::Auto,
        Some(v) => Lines::Fixed(v.as_f64().filter(|n| n.is_finite())),
    }
}

pub(crate) struct Accelerator {
    lines: Lines,
    accelerate: bool,
    last_time: f64,
    last_direction: f64,
    average_gap: Option<f64>,
    carry: f64,
}

impl Accelerator {
    /// `new WheelScrollAccelerator(options.wheelScrollLines ?? 1)`.
    pub(crate) fn new(lines: Option<&Value>, accelerate: bool) -> Accelerator {
        Accelerator {
            lines: lines_of(lines),
            accelerate,
            last_time: f64::NEG_INFINITY,
            last_direction: 0.0,
            average_gap: None,
            carry: 0.0,
        }
    }

    pub(crate) fn set_lines(&mut self, lines: Option<&Value>) {
        self.lines = lines_of(lines);
        self.last_time = f64::NEG_INFINITY;
        self.last_direction = 0.0;
        self.average_gap = None;
        self.carry = 0.0;
    }

    /// `next(direction, now)`: the positive line count for a wheel event.
    pub(crate) fn next(&mut self, direction: f64, now: f64) -> f64 {
        if let Lines::Fixed(n) = self.lines {
            return n.map_or(1.0, |n| n.floor().max(1.0));
        }
        if !self.accelerate {
            return 1.0;
        }
        let gap = now - self.last_time;
        let same_gesture = direction == self.last_direction && gap <= GESTURE_GAP_MS;
        self.last_time = now;
        self.last_direction = direction;
        if !same_gesture {
            self.average_gap = None;
            self.carry = 0.0;
            return 1.0;
        }
        if gap < BURST_GAP_MS {
            return 1.0;
        }
        let avg = self.average_gap.map_or(gap, |a| (a + gap) / 2.0);
        self.average_gap = Some(avg);
        let lines = MAX_AUTO_LINES.min((REFERENCE_GAP_MS / avg).max(1.0)) + self.carry;
        let whole = lines.floor();
        self.carry = lines - whole;
        whole
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn auto_accelerates_fast_spins() {
        let auto = json!("auto");
        let mut a = Accelerator::new(Some(&auto), true);
        assert_eq!(a.next(-1.0, 0.0), 1.0);
        assert_eq!(a.next(-1.0, 20.0), 5.0);
        assert_eq!(a.next(1.0, 40.0), 1.0);
        let mut fixed = Accelerator::new(Some(&json!(2.7)), true);
        assert_eq!(fixed.next(1.0, 0.0), 2.0);
    }
}
