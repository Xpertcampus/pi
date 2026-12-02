//! JS bindings for `packages/tui/src/wheel-scroll.ts`: generated from the signatures in `port.rs` by rust-anything.
//! Regenerate with `rust-anything refresh` after changing them.

use napi_derive::napi;

pub mod js;
pub mod port;

fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|s| (*s).to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown panic".into())
}

#[allow(dead_code)]
fn run<T>(f: impl FnOnce() -> Result<T, String>) -> napi::Result<T> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(result) => result.map_err(napi::Error::from_reason),
        Err(payload) => Err(napi::Error::from_reason(format!(
            "Rust panic: {}",
            panic_message(&*payload)
        ))),
    }
}

/// Class `WheelScrollAccelerator`.
#[napi(js_name = "WheelScrollAccelerator")]
pub struct WheelScrollAccelerator {
    inner: port::WheelScrollAccelerator,
}

#[napi]
impl WheelScrollAccelerator {
    #[napi(constructor)]
    pub fn new(lines: String, accelerate: String) -> napi::Result<Self> {
        run(move || {
            let lines = crate::js::from_json(&lines)?;
            let accelerate = crate::js::from_json(&accelerate)?;
            let out = port::WheelScrollAccelerator::new(lines, accelerate)?;
            Ok(Self { inner: out })
        })
    }

    #[napi(js_name = "setLines")]
    pub fn set_lines(&mut self, lines: String) -> napi::Result<()> {
        let inner = &mut self.inner;
        run(move || {
            let lines = crate::js::from_json(&lines)?;
            inner.set_lines(lines)?;
            Ok(())
        })
    }

    #[napi(js_name = "next")]
    pub fn next(&mut self, direction: String, now: f64) -> napi::Result<f64> {
        let inner = &mut self.inner;
        run(move || {
            let direction = crate::js::from_json(&direction)?;
            let out = inner.next(direction, now)?;
            Ok(out)
        })
    }
}
