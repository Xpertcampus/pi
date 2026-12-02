//! JS bindings for `rust/tui-core-wrap/wrap.ts`: generated from the signatures in `port.rs` by rust-anything.
//! Regenerate with `rust-anything refresh` after changing them.

use napi_derive::napi;

pub mod js;
pub mod port;
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;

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

/// `tui`.
#[napi(js_name = "tui")]
pub fn tui(setup: String, roots: String, ops: String) -> napi::Result<String> {
    run(move || {
        let setup = crate::js::from_json(&setup)?;
        let roots = crate::js::from_json(&roots)?;
        let ops = crate::js::from_json(&ops)?;
        let out = port::tui(setup, roots, ops)?;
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

static S_TUI_0: wire::Schema = wire::Schema::Dyn;
static S_TUI_1: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
    (
        "lines",
        wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Str16)),
    ),
    (
        "focusedLines",
        wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Str16)),
    ),
    ("focusable", wire::Schema::OptJs(&wire::Schema::Bool)),
    ("input", wire::Schema::OptJs(&wire::Schema::Bool)),
    ("wantsKeyRelease", wire::Schema::OptJs(&wire::Schema::Bool)),
    (
        "mouse",
        wire::Schema::OptJs(&wire::Schema::Obj(&[
            ("handled", wire::Schema::OptJs(&wire::Schema::Bool)),
            ("capture", wire::Schema::OptJs(&wire::Schema::Bool)),
            ("focus", wire::Schema::OptJs(&wire::Schema::Bool)),
            ("render", wire::Schema::OptJs(&wire::Schema::Bool)),
        ])),
    ),
    (
        "children",
        wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Obj(&[
            (
                "lines",
                wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Dyn)),
            ),
            (
                "focusedLines",
                wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Dyn)),
            ),
            ("focusable", wire::Schema::OptJs(&wire::Schema::Bool)),
            ("input", wire::Schema::OptJs(&wire::Schema::Bool)),
            ("wantsKeyRelease", wire::Schema::OptJs(&wire::Schema::Bool)),
            ("mouse", wire::Schema::Dyn),
            (
                "children",
                wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Dyn)),
            ),
        ]))),
    ),
]));
static S_TUI_2: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
    ("op", wire::Schema::Str16),
    ("id", wire::Schema::OptJs(&wire::Schema::Num)),
    ("to", wire::Schema::OptJs(&wire::Schema::Num)),
    (
        "node",
        wire::Schema::OptJs(&wire::Schema::Obj(&[
            (
                "lines",
                wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Str16)),
            ),
            (
                "focusedLines",
                wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Str16)),
            ),
            ("focusable", wire::Schema::OptJs(&wire::Schema::Bool)),
            ("input", wire::Schema::OptJs(&wire::Schema::Bool)),
            ("wantsKeyRelease", wire::Schema::OptJs(&wire::Schema::Bool)),
            ("mouse", wire::Schema::Dyn),
            (
                "children",
                wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Dyn)),
            ),
        ])),
    ),
    (
        "options",
        wire::Schema::OptJs(&wire::Schema::Obj(&[
            ("width", wire::Schema::Dyn),
            ("minWidth", wire::Schema::OptJs(&wire::Schema::Num)),
            ("maxHeight", wire::Schema::Dyn),
            ("anchor", wire::Schema::OptJs(&wire::Schema::Str16)),
            ("offsetX", wire::Schema::OptJs(&wire::Schema::Num)),
            ("offsetY", wire::Schema::OptJs(&wire::Schema::Num)),
            ("row", wire::Schema::Dyn),
            ("col", wire::Schema::Dyn),
            ("margin", wire::Schema::Dyn),
            (
                "visible",
                wire::Schema::OptJs(&wire::Schema::Obj(&[
                    ("cols", wire::Schema::OptJs(&wire::Schema::Num)),
                    ("rows", wire::Schema::OptJs(&wire::Schema::Num)),
                ])),
            ),
            ("nonCapturing", wire::Schema::OptJs(&wire::Schema::Bool)),
        ])),
    ),
    ("h", wire::Schema::OptJs(&wire::Schema::Num)),
    ("k", wire::Schema::OptJs(&wire::Schema::Num)),
    ("hidden", wire::Schema::OptJs(&wire::Schema::Bool)),
    ("target", wire::Schema::OptJs(&wire::Schema::Num)),
    ("data", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("consume", wire::Schema::OptJs(&wire::Schema::Bool)),
    ("cols", wire::Schema::OptJs(&wire::Schema::Num)),
    ("rows", wire::Schema::OptJs(&wire::Schema::Num)),
    ("on", wire::Schema::OptJs(&wire::Schema::Bool)),
    (
        "lines",
        wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Str16)),
    ),
    ("height", wire::Schema::OptJs(&wire::Schema::Num)),
    (
        "event",
        wire::Schema::OptJs(&wire::Schema::Obj(&[
            ("type", wire::Schema::Str16),
            ("button", wire::Schema::Str16),
            ("x", wire::Schema::Num),
            ("y", wire::Schema::Num),
            ("screenX", wire::Schema::Num),
            ("screenY", wire::Schema::Num),
            ("width", wire::Schema::Num),
            ("height", wire::Schema::Num),
            ("shift", wire::Schema::Bool),
            ("alt", wire::Schema::Bool),
            ("ctrl", wire::Schema::Bool),
            ("wheelDelta", wire::Schema::OptJs(&wire::Schema::Num)),
            ("clickCount", wire::Schema::OptJs(&wire::Schema::Num)),
        ])),
    ),
    (
        "origin",
        wire::Schema::OptJs(&wire::Schema::Obj(&[
            ("component", wire::Schema::Num),
            ("originX", wire::Schema::Num),
            ("originY", wire::Schema::Num),
            ("width", wire::Schema::Num),
            ("height", wire::Schema::Num),
        ])),
    ),
    ("text", wire::Schema::OptJs(&wire::Schema::Str16)),
]));
static S_TUI_OUT: wire::Schema = wire::Schema::List(&wire::Schema::List(&wire::Schema::Dyn));

/// `tui` over the binary wire.
#[napi(js_name = "tuiWire")]
pub fn tui_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let setup: serde_json::Value = wire::read_value(r, &S_TUI_0)?;
        let roots: Vec<serde_json::Value> = r.list(|r| wire::read_value(r, S_TUI_1.inner()))?;
        let ops: Vec<serde_json::Value> = r.list(|r| wire::read_value(r, S_TUI_2.inner()))?;
        let out = &port::tui(setup, roots, ops)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            w.tag(1);
            w.count(x0.len());
            for x1 in x0.iter() {
                wire::write_value(w, x1, S_TUI_OUT.inner().inner())?;
            }
        }
        Ok(())
    })
}
