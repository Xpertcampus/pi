//! JS bindings for `rust/list-input-wrap/wrap.ts`: generated from the signatures in `port.rs` by rust-anything.
//! Regenerate with `rust-anything refresh` after changing them.

use napi_derive::napi;

pub mod js;
pub mod port;
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub mod utf16;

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

/// `selectList`.
#[napi(js_name = "selectList")]
pub fn select_list(
    items: String,
    max_visible: f64,
    theme: String,
    layout: String,
    ops: String,
) -> napi::Result<String> {
    run(move || {
        let items = crate::js::from_json(&items)?;
        let theme = crate::js::from_json(&theme)?;
        let layout = crate::js::from_json(&layout)?;
        let ops = crate::js::from_json(&ops)?;
        let out = port::select_list(items, max_visible, theme, layout, ops)?;
        crate::js::to_json(&out)
    })
}

/// `settingsList`.
#[napi(js_name = "settingsList")]
pub fn settings_list(
    items: String,
    max_visible: f64,
    theme: String,
    options: String,
    ops: String,
) -> napi::Result<String> {
    run(move || {
        let items = crate::js::from_json(&items)?;
        let theme = crate::js::from_json(&theme)?;
        let options = crate::js::from_json(&options)?;
        let ops = crate::js::from_json(&ops)?;
        let out = port::settings_list(items, max_visible, theme, options, ops)?;
        crate::js::to_json(&out)
    })
}

/// `input`.
#[napi(js_name = "input")]
pub fn input(options: String, ops: String) -> napi::Result<String> {
    run(move || {
        let options = crate::js::from_json(&options)?;
        let ops = crate::js::from_json(&ops)?;
        let out = port::input(options, ops)?;
        crate::js::to_json(&out)
    })
}

// ---- the binary wire ------------------------------------------------------------------------

type WireBuffers = (
    napi::bindgen_prelude::Uint8Array,
    napi::bindgen_prelude::Uint8Array,
    napi::bindgen_prelude::Uint32Array,
);

thread_local! {
    static WIRE: std::cell::RefCell<Option<WireBuffers>> = const { std::cell::RefCell::new(None) };
    static PENDING: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static SCRATCH: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Registers the argument, result and argument-length buffers `index.cjs` uses.
#[napi(js_name = "rustAnythingWireInit")]
pub fn rust_anything_wire_init(
    input: napi::bindgen_prelude::Uint8Array,
    output: napi::bindgen_prelude::Uint8Array,
    len: napi::bindgen_prelude::Uint32Array,
) {
    WIRE.with(|w| *w.borrow_mut() = Some((input, output, len)));
}

/// Copies a result that did not fit into the (now larger) result buffer.
#[napi(js_name = "rustAnythingWireFlush")]
pub fn rust_anything_wire_flush() -> f64 {
    let bytes = PENDING.with(|p| std::mem::take(&mut *p.borrow_mut()));
    WIRE.with(|w| {
        let mut w = w.borrow_mut();
        let Some((_, output, _)) = w.as_mut() else {
            return -1.0;
        };
        // SAFETY: the call is synchronous; JS does not touch `output` until it returns.
        let out = unsafe { output.as_mut() };
        let n = bytes.len().min(out.len());
        out[..n].copy_from_slice(&bytes[..n]);
        n as f64
    })
}

/// Reads the argument bytes (`wLen[0]` of them), runs `f`, and writes its result; a negative
/// return is the size of a result that did not fit, kept for `rustAnythingWireFlush`.
fn wire_io(
    f: impl FnOnce(&mut wire::Reader, &mut wire::Writer) -> Result<(), String>,
) -> napi::Result<f64> {
    WIRE.with(|cell| {
        let mut guard = cell.borrow_mut();
        let Some((input, output, len)) = guard.as_mut() else {
            return Err(napi::Error::from_reason(
                "rust-anything: the wire buffers are not registered",
            ));
        };
        let len = (len.first().copied().unwrap_or(0) as usize).min(input.len());
        let mut w = wire::Writer(SCRATCH.with(|s| std::mem::take(&mut *s.borrow_mut())));
        w.0.clear();
        let result = run(|| f(&mut wire::Reader::new(&input[..len]), &mut w));
        let keep = |w: wire::Writer| SCRATCH.with(|s| *s.borrow_mut() = w.0);
        match result {
            // A result of another shape than the TS type: JS runs the call through JSON.
            Err(e) if e.reason.starts_with(wire::MISMATCH) => {
                keep(w);
                return Ok(f64::NAN);
            }
            Err(e) => {
                keep(w);
                let mut m = wire::Writer::default();
                m.string16(&e.reason);
                // SAFETY: the call is synchronous; JS does not touch `output` until it returns.
                let out = unsafe { output.as_mut() };
                if m.0.len() > out.len() {
                    return Err(e);
                }
                out[..m.0.len()].copy_from_slice(&m.0);
                return Ok(f64::INFINITY);
            }
            Ok(()) => {}
        }
        // SAFETY: the call is synchronous; JS does not touch `output` until it returns.
        let out = unsafe { output.as_mut() };
        let n = w.0.len();
        if n > out.len() {
            PENDING.with(|p| *p.borrow_mut() = w.0);
            return Ok(-(n as f64));
        }
        out[..n].copy_from_slice(&w.0);
        keep(w);
        Ok(n as f64)
    })
}

static S_SELECT_LIST_0: wire::Schema = wire::Schema::Dyn;
static S_SELECT_LIST_4: wire::Schema = wire::Schema::Dyn;
static S_SELECT_LIST_OUT: wire::Schema =
    wire::Schema::List(&wire::Schema::List(&wire::Schema::Dyn));

/// `selectList` over the binary wire.
#[napi(js_name = "selectListWire")]
pub fn select_list_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let items: serde_json::Value = wire::read_value(r, &S_SELECT_LIST_0)?;
        let max_visible: f64 = r.f64()?;
        let theme: Option<serde_json::Value> = wire::read_dyn_opt(r)?;
        let layout: Option<serde_json::Value> = wire::read_dyn_opt(r)?;
        let ops: serde_json::Value = wire::read_value(r, &S_SELECT_LIST_4)?;
        let out = &port::select_list(items, max_visible, theme, layout, ops)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            w.tag(1);
            w.count(x0.len());
            for x1 in x0.iter() {
                wire::write_value(w, x1, S_SELECT_LIST_OUT.inner().inner())?;
            }
        }
        Ok(())
    })
}

static S_SETTINGS_LIST_0: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
    ("id", wire::Schema::Str16),
    ("label", wire::Schema::Str16),
    ("description", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("currentValue", wire::Schema::Str16),
    (
        "values",
        wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Str16)),
    ),
    (
        "submenu",
        wire::Schema::OptJs(&wire::Schema::Obj(&[
            ("values", wire::Schema::List(&wire::Schema::Str16)),
            ("maxVisible", wire::Schema::OptJs(&wire::Schema::Num)),
            ("navigateTo", wire::Schema::OptJs(&wire::Schema::Str16)),
            (
                "cancelNavigateTo",
                wire::Schema::OptJs(&wire::Schema::Str16),
            ),
        ])),
    ),
]));
static S_SETTINGS_LIST_3: wire::Schema = wire::Schema::Dyn;
static S_SETTINGS_LIST_4: wire::Schema = wire::Schema::Dyn;
static S_SETTINGS_LIST_OUT: wire::Schema =
    wire::Schema::List(&wire::Schema::List(&wire::Schema::Dyn));

/// `settingsList` over the binary wire.
#[napi(js_name = "settingsListWire")]
pub fn settings_list_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let items: Vec<serde_json::Value> =
            r.list(|r| wire::read_value(r, S_SETTINGS_LIST_0.inner()))?;
        let max_visible: f64 = r.f64()?;
        let theme: Option<serde_json::Value> = wire::read_dyn_opt(r)?;
        let options: serde_json::Value = wire::read_value(r, &S_SETTINGS_LIST_3)?;
        let ops: serde_json::Value = wire::read_value(r, &S_SETTINGS_LIST_4)?;
        let out = &port::settings_list(items, max_visible, theme, options, ops)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            w.tag(1);
            w.count(x0.len());
            for x1 in x0.iter() {
                wire::write_value(w, x1, S_SETTINGS_LIST_OUT.inner().inner())?;
            }
        }
        Ok(())
    })
}

static S_INPUT_1: wire::Schema = wire::Schema::Dyn;
static S_INPUT_OUT: wire::Schema = wire::Schema::List(&wire::Schema::List(&wire::Schema::Dyn));

/// `input` over the binary wire.
#[napi(js_name = "inputWire")]
pub fn input_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let options: Option<serde_json::Value> = wire::read_dyn_opt(r)?;
        let ops: serde_json::Value = wire::read_value(r, &S_INPUT_1)?;
        let out = &port::input(options, ops)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            w.tag(1);
            w.count(x0.len());
            for x1 in x0.iter() {
                wire::write_value(w, x1, S_INPUT_OUT.inner().inner())?;
            }
        }
        Ok(())
    })
}
