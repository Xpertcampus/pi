//! JS bindings for `packages/mcp/src/protocol/`: generated from the signatures in `port.rs` by rust-anything.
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

/// `toLlmContent`.
#[napi(js_name = "toLlmContent")]
pub fn to_llm_content(result: String) -> napi::Result<String> {
    run(move || {
        let result = crate::js::from_json(&result)?;
        let out = port::to_llm_content(result)?;
        crate::js::to_json(&out)
    })
}

/// `normalizeOwnRequestId`.
#[napi(js_name = "normalizeOwnRequestId")]
pub fn normalize_own_request_id(id: String) -> napi::Result<String> {
    run(move || {
        let id = crate::js::from_json(&id)?;
        let out = port::normalize_own_request_id(id)?;
        crate::js::to_json(&out)
    })
}

/// `isObject`.
#[napi(js_name = "isObject")]
pub fn is_object(value: String) -> napi::Result<bool> {
    run(move || {
        let value = crate::js::from_json(&value)?;
        let out = port::is_object(value)?;
        Ok(out)
    })
}

/// `isJsonRpcId`.
#[napi(js_name = "isJsonRpcId")]
pub fn is_json_rpc_id(value: String) -> napi::Result<bool> {
    run(move || {
        let value = crate::js::from_json(&value)?;
        let out = port::is_json_rpc_id(value)?;
        Ok(out)
    })
}

/// `isJsonRpcRequest`.
#[napi(js_name = "isJsonRpcRequest")]
pub fn is_json_rpc_request(message: String) -> napi::Result<bool> {
    run(move || {
        let message = crate::js::from_json(&message)?;
        let out = port::is_json_rpc_request(message)?;
        Ok(out)
    })
}

/// `isJsonRpcNotification`.
#[napi(js_name = "isJsonRpcNotification")]
pub fn is_json_rpc_notification(message: String) -> napi::Result<bool> {
    run(move || {
        let message = crate::js::from_json(&message)?;
        let out = port::is_json_rpc_notification(message)?;
        Ok(out)
    })
}

/// `isJsonRpcResponse`.
#[napi(js_name = "isJsonRpcResponse")]
pub fn is_json_rpc_response(message: String) -> napi::Result<bool> {
    run(move || {
        let message = crate::js::from_json(&message)?;
        let out = port::is_json_rpc_response(message)?;
        Ok(out)
    })
}

/// `parseJsonRpcMessage`.
#[napi(js_name = "parseJsonRpcMessage")]
pub fn parse_json_rpc_message(value: String) -> napi::Result<String> {
    run(move || {
        let value = crate::js::from_json(&value)?;
        let out = port::parse_json_rpc_message(value)?;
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

static S_TO_LLM_CONTENT_0: wire::Schema = wire::Schema::Dyn;
static S_TO_LLM_CONTENT_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Dyn);

/// `toLlmContent` over the binary wire.
#[napi(js_name = "toLlmContentWire")]
pub fn to_llm_content_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let result: serde_json::Value = wire::read_value(r, &S_TO_LLM_CONTENT_0)?;
        let out = &port::to_llm_content(result)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            wire::write_value(w, x0, S_TO_LLM_CONTENT_OUT.inner())?;
        }
        Ok(())
    })
}

static S_NORMALIZE_OWN_REQUEST_ID_0: wire::Schema = wire::Schema::Dyn;
static S_NORMALIZE_OWN_REQUEST_ID_OUT: wire::Schema = wire::Schema::Dyn;

/// `normalizeOwnRequestId` over the binary wire.
#[napi(js_name = "normalizeOwnRequestIdWire")]
pub fn normalize_own_request_id_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let id: serde_json::Value = wire::read_value(r, &S_NORMALIZE_OWN_REQUEST_ID_0)?;
        let out = &port::normalize_own_request_id(id)?;
        wire::write_value(w, out, &S_NORMALIZE_OWN_REQUEST_ID_OUT)?;
        Ok(())
    })
}

static S_IS_OBJECT_0: wire::Schema = wire::Schema::Dyn;

/// `isObject` over the binary wire.
#[napi(js_name = "isObjectWire")]
pub fn is_object_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let value: serde_json::Value = wire::read_value(r, &S_IS_OBJECT_0)?;
        let out = &port::is_object(value)?;
        wire::write_dyn(w, &serde_json::to_value(out).map_err(|e| e.to_string())?);
        Ok(())
    })
}

static S_IS_JSON_RPC_ID_0: wire::Schema = wire::Schema::Dyn;

/// `isJsonRpcId` over the binary wire.
#[napi(js_name = "isJsonRpcIdWire")]
pub fn is_json_rpc_id_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let value: serde_json::Value = wire::read_value(r, &S_IS_JSON_RPC_ID_0)?;
        let out = &port::is_json_rpc_id(value)?;
        wire::write_dyn(w, &serde_json::to_value(out).map_err(|e| e.to_string())?);
        Ok(())
    })
}

static S_IS_JSON_RPC_REQUEST_0: wire::Schema = wire::Schema::Dyn;

/// `isJsonRpcRequest` over the binary wire.
#[napi(js_name = "isJsonRpcRequestWire")]
pub fn is_json_rpc_request_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let message: serde_json::Value = wire::read_value(r, &S_IS_JSON_RPC_REQUEST_0)?;
        let out = &port::is_json_rpc_request(message)?;
        wire::write_dyn(w, &serde_json::to_value(out).map_err(|e| e.to_string())?);
        Ok(())
    })
}

static S_IS_JSON_RPC_NOTIFICATION_0: wire::Schema = wire::Schema::Dyn;

/// `isJsonRpcNotification` over the binary wire.
#[napi(js_name = "isJsonRpcNotificationWire")]
pub fn is_json_rpc_notification_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let message: serde_json::Value = wire::read_value(r, &S_IS_JSON_RPC_NOTIFICATION_0)?;
        let out = &port::is_json_rpc_notification(message)?;
        wire::write_dyn(w, &serde_json::to_value(out).map_err(|e| e.to_string())?);
        Ok(())
    })
}

static S_IS_JSON_RPC_RESPONSE_0: wire::Schema = wire::Schema::Dyn;

/// `isJsonRpcResponse` over the binary wire.
#[napi(js_name = "isJsonRpcResponseWire")]
pub fn is_json_rpc_response_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let message: serde_json::Value = wire::read_value(r, &S_IS_JSON_RPC_RESPONSE_0)?;
        let out = &port::is_json_rpc_response(message)?;
        wire::write_dyn(w, &serde_json::to_value(out).map_err(|e| e.to_string())?);
        Ok(())
    })
}

static S_PARSE_JSON_RPC_MESSAGE_0: wire::Schema = wire::Schema::Dyn;
static S_PARSE_JSON_RPC_MESSAGE_OUT: wire::Schema = wire::Schema::Dyn;

/// `parseJsonRpcMessage` over the binary wire.
#[napi(js_name = "parseJsonRpcMessageWire")]
pub fn parse_json_rpc_message_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let value: serde_json::Value = wire::read_value(r, &S_PARSE_JSON_RPC_MESSAGE_0)?;
        let out = &port::parse_json_rpc_message(value)?;
        wire::write_value(w, out, &S_PARSE_JSON_RPC_MESSAGE_OUT)?;
        Ok(())
    })
}
