//! The Rust port of `packages/tui/src/wheel-scroll.ts`.

#![forbid(unsafe_code)]

use serde_json::Value;

use crate::js;

const BURST_GAP_MS: f64 = 5.0;
const GESTURE_GAP_MS: f64 = 200.0;
const REFERENCE_GAP_MS: f64 = 100.0;
const MAX_AUTO_LINES: f64 = 6.0;

fn terminal_accelerates_wheel() -> bool {
    cfg!(target_os = "macos")
        && ["SSH_CONNECTION", "SSH_CLIENT", "SSH_TTY"]
            .iter()
            .all(|k| std::env::var_os(k).is_none())
}

/// JS truthiness of a value received from JS.
fn truthy(v: &Value) -> bool {
    if let Some(n) = js::as_number(v) {
        return n != 0.0 && !n.is_nan();
    }
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::String(s) => !s.is_empty(),
        _ => !js::is_undefined(v),
    }
}

/// JS `===`: objects and arrays arrive as fresh values, so they are never identical.
fn strict_eq(a: &Value, b: &Value) -> bool {
    if let (Some(x), Some(y)) = (js::as_number(a), js::as_number(b)) {
        return x == y;
    }
    if js::is_undefined(a) || js::is_undefined(b) {
        return js::is_undefined(a) && js::is_undefined(b);
    }
    if let (Some(x), Some(y)) = (js::string_units(a), js::string_units(b)) {
        return x == y;
    }
    match (a, b) {
        (Value::Null, Value::Null) => true,
        (Value::Bool(x), Value::Bool(y)) => x == y,
        _ => false,
    }
}

/// Port of class `WheelScrollAccelerator` (`packages/tui/src/wheel-scroll.ts:35`): holds the instance state.
pub struct WheelScrollAccelerator {
    lines: Value,
    accelerate: bool,
    last_time: f64,
    last_direction: Value,
    average_gap: Option<f64>,
    carry: f64,
}

impl WheelScrollAccelerator {
    /// Port of `WheelScrollAccelerator` constructor (`packages/tui/src/wheel-scroll.ts:35`).
    pub fn new(lines: Option<Value>, accelerate: Option<Value>) -> Result<Self, String> {
        let lines = lines
            .filter(|v| !js::is_undefined(v))
            .unwrap_or_else(|| Value::from("auto"));
        let accelerate = match accelerate.filter(|v| !js::is_undefined(v)) {
            Some(v) => truthy(&v),
            None => !terminal_accelerates_wheel(),
        };
        Ok(Self {
            lines,
            accelerate,
            last_time: f64::NEG_INFINITY,
            last_direction: Value::from(0),
            average_gap: None,
            carry: 0.0,
        })
    }

    /// Port of `WheelScrollAccelerator.setLines` (`packages/tui/src/wheel-scroll.ts:48`).
    pub fn set_lines(&mut self, lines: Value) -> Result<(), String> {
        self.lines = lines;
        self.last_time = f64::NEG_INFINITY;
        self.last_direction = Value::from(0);
        self.average_gap = None;
        self.carry = 0.0;
        Ok(())
    }

    /// Port of `WheelScrollAccelerator.next` (`packages/tui/src/wheel-scroll.ts:54`).
    pub fn next(&mut self, direction: Value, now: f64) -> Result<f64, String> {
        if self.lines.as_str() != Some("auto") {
            return Ok(match js::as_number(&self.lines) {
                Some(n) if n.is_finite() => n.floor().max(1.0),
                _ => 1.0,
            });
        }
        if !self.accelerate {
            return Ok(1.0);
        }
        let gap = now - self.last_time;
        let same_gesture = strict_eq(&direction, &self.last_direction) && gap <= GESTURE_GAP_MS;
        self.last_time = now;
        self.last_direction = direction;
        if !same_gesture {
            self.average_gap = None;
            self.carry = 0.0;
            return Ok(1.0);
        }
        if gap < BURST_GAP_MS {
            return Ok(1.0);
        }
        let avg = self.average_gap.map_or(gap, |a| (a + gap) / 2.0);
        self.average_gap = Some(avg);
        let lines = MAX_AUTO_LINES.min((REFERENCE_GAP_MS / avg).max(1.0)) + self.carry;
        let whole = lines.floor();
        self.carry = lines - whole;
        Ok(whole)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scroll(a: &mut WheelScrollAccelerator, times: &[f64]) -> Vec<f64> {
        times
            .iter()
            .map(|&t| a.next(Value::from(1), t).unwrap())
            .collect()
    }

    #[test]
    fn fixed_lines() {
        let mut a =
            WheelScrollAccelerator::new(Some(Value::from(3)), Some(Value::Bool(true))).unwrap();
        assert_eq!(scroll(&mut a, &[0.0, 10.0, 1000.0]), [3.0, 3.0, 3.0]);
        a.set_lines(Value::from(0.5)).unwrap();
        assert_eq!(scroll(&mut a, &[2000.0]), [1.0]);
    }

    #[test]
    fn velocity_and_bursts() {
        let auto = || {
            WheelScrollAccelerator::new(Some(Value::from("auto")), Some(Value::Bool(true))).unwrap()
        };
        assert_eq!(
            scroll(&mut auto(), &[0.0, 20.0, 40.0, 60.0]),
            [1.0, 5.0, 5.0, 5.0]
        );
        assert_eq!(scroll(&mut auto(), &[0.0, 3.0, 6.0]), [1.0, 1.0, 1.0]);
        assert_eq!(scroll(&mut auto(), &[0.0, 30.0, 60.0]), [1.0, 3.0, 3.0]);
    }

    #[test]
    fn js_equality() {
        assert!(strict_eq(&Value::from(0), &js::number(-0.0)));
        assert!(!strict_eq(&js::number(f64::NAN), &js::number(f64::NAN)));
        assert!(!strict_eq(&serde_json::json!([1]), &serde_json::json!([1])));
        assert!(strict_eq(&js::undefined(), &js::undefined()));
        assert!(!truthy(&Value::from("")) && truthy(&serde_json::json!({})));
    }
}
