//! JS bindings for `packages/mcp/src/oauth/`: generated from the signatures in `port.rs` by rust-anything.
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

/// `serverSpecificPath`.
#[napi(js_name = "serverSpecificPath")]
pub fn server_specific_path(path: String, server_url: String) -> napi::Result<String> {
    run(move || {
        let out = port::server_specific_path(path, server_url)?;
        Ok(out)
    })
}

/// `registeredRedirectUrls`.
#[napi(js_name = "registeredRedirectUrls")]
pub fn registered_redirect_urls(client: String) -> napi::Result<String> {
    run(move || {
        let client = crate::js::from_json(&client)?;
        let out = port::registered_redirect_urls(client)?;
        crate::js::to_json(&out)
    })
}

/// `loopbackSettings`.
#[napi(js_name = "loopbackSettings")]
pub fn loopback_settings(settings: String) -> napi::Result<String> {
    run(move || {
        let settings = crate::js::from_json(&settings)?;
        let out = port::loopback_settings(settings)?;
        crate::js::to_json(&out)
    })
}

/// `selectResource`.
#[napi(js_name = "selectResource")]
pub fn select_resource(server_url: String, metadata: String) -> napi::Result<String> {
    run(move || {
        let server_url = crate::js::from_json(&server_url)?;
        let metadata = crate::js::from_json(&metadata)?;
        let out = port::select_resource(server_url, metadata)?;
        crate::js::to_json(&out)
    })
}

/// `stepUpScope`.
#[napi(js_name = "stepUpScope")]
pub fn step_up_scope(
    granted: Option<String>,
    challenged: Option<String>,
) -> napi::Result<napi::bindgen_prelude::Either<String, ()>> {
    run(move || {
        let out = port::step_up_scope(granted, challenged)?;
        Ok(out.map_or(
            napi::bindgen_prelude::Either::B(()),
            napi::bindgen_prelude::Either::A,
        ))
    })
}

/// `responseFromRedirectUrl`.
#[napi(js_name = "responseFromRedirectUrl")]
pub fn response_from_redirect_url(input: String, authorization: String) -> napi::Result<String> {
    run(move || {
        let authorization = crate::js::from_json(&authorization)?;
        let out = port::response_from_redirect_url(input, authorization)?;
        crate::js::to_json(&out)
    })
}

/// `parseProtectedResourceMetadata`.
#[napi(js_name = "parseProtectedResourceMetadata")]
pub fn parse_protected_resource_metadata(value: String) -> napi::Result<String> {
    run(move || {
        let value = crate::js::from_json(&value)?;
        let out = port::parse_protected_resource_metadata(value)?;
        crate::js::to_json(&out)
    })
}

/// `parseAuthorizationServerMetadata`.
#[napi(js_name = "parseAuthorizationServerMetadata")]
pub fn parse_authorization_server_metadata(value: String) -> napi::Result<String> {
    run(move || {
        let value = crate::js::from_json(&value)?;
        let out = port::parse_authorization_server_metadata(value)?;
        crate::js::to_json(&out)
    })
}

/// `parseOAuthTokens`.
#[napi(js_name = "parseOAuthTokens")]
pub fn parse_o_auth_tokens(value: String) -> napi::Result<String> {
    run(move || {
        let value = crate::js::from_json(&value)?;
        let out = port::parse_o_auth_tokens(value)?;
        crate::js::to_json(&out)
    })
}

/// `parseClientInformation`.
#[napi(js_name = "parseClientInformation")]
pub fn parse_client_information(value: String) -> napi::Result<String> {
    run(move || {
        let value = crate::js::from_json(&value)?;
        let out = port::parse_client_information(value)?;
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

/// `serverSpecificPath` over the binary wire.
#[napi(js_name = "serverSpecificPathWire")]
pub fn server_specific_path_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let path: String = r.string16()?;
        let server_url: String = r.string16()?;
        let out = &port::server_specific_path(path, server_url)?;
        w.string16(out);
        Ok(())
    })
}

static S_REGISTERED_REDIRECT_URLS_0: wire::Schema = wire::Schema::Dyn;
static S_REGISTERED_REDIRECT_URLS_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Str16);

/// `registeredRedirectUrls` over the binary wire.
#[napi(js_name = "registeredRedirectUrlsWire")]
pub fn registered_redirect_urls_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let client: Value = wire::read_value(r, &S_REGISTERED_REDIRECT_URLS_0)?;
        let out = &port::registered_redirect_urls(client)?;
        wire::write_value(w, out, &S_REGISTERED_REDIRECT_URLS_OUT)?;
        Ok(())
    })
}

static S_LOOPBACK_SETTINGS_0: wire::Schema = wire::Schema::Dyn;
static S_LOOPBACK_SETTINGS_OUT: wire::Schema = wire::Schema::Obj(&[
    ("url", wire::Schema::Str16),
    ("host", wire::Schema::Str16),
    ("redirectHost", wire::Schema::Str16),
    ("port", wire::Schema::OptJs(&wire::Schema::Num)),
    ("path", wire::Schema::Str16),
    (
        "fixedRedirectUrl",
        wire::Schema::OptJs(&wire::Schema::Str16),
    ),
]);

/// `loopbackSettings` over the binary wire.
#[napi(js_name = "loopbackSettingsWire")]
pub fn loopback_settings_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let settings: Value = wire::read_value(r, &S_LOOPBACK_SETTINGS_0)?;
        let out = &port::loopback_settings(settings)?;
        wire::write_value(w, out, &S_LOOPBACK_SETTINGS_OUT)?;
        Ok(())
    })
}

static S_SELECT_RESOURCE_0: wire::Schema = wire::Schema::Dyn;
static S_SELECT_RESOURCE_1: wire::Schema = wire::Schema::Dyn;
static S_SELECT_RESOURCE_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Str16);

/// `selectResource` over the binary wire.
#[napi(js_name = "selectResourceWire")]
pub fn select_resource_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let server_url: Value = wire::read_value(r, &S_SELECT_RESOURCE_0)?;
        let metadata: Value = wire::read_value(r, &S_SELECT_RESOURCE_1)?;
        let out = &port::select_resource(server_url, metadata)?;
        wire::write_value(w, out, &S_SELECT_RESOURCE_OUT)?;
        Ok(())
    })
}

/// `stepUpScope` over the binary wire.
#[napi(js_name = "stepUpScopeWire")]
pub fn step_up_scope_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let granted: Option<String> = r.opt_js(|r| r.string16())?;
        let challenged: Option<String> = r.opt_js(|r| r.string16())?;
        let out = &port::step_up_scope(granted, challenged)?;
        match out {
            Some(x0) => {
                w.tag(1);
                w.string16(x0);
            }
            None => w.tag(0),
        }
        Ok(())
    })
}

static S_RESPONSE_FROM_REDIRECT_URL_1: wire::Schema = wire::Schema::Dyn;
static S_RESPONSE_FROM_REDIRECT_URL_OUT: wire::Schema = wire::Schema::Obj(&[
    ("code", wire::Schema::Str16),
    ("state", wire::Schema::Str16),
    ("iss", wire::Schema::OptJs(&wire::Schema::Str16)),
]);

/// `responseFromRedirectUrl` over the binary wire.
#[napi(js_name = "responseFromRedirectUrlWire")]
pub fn response_from_redirect_url_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let input: String = r.string16()?;
        let authorization: Value = wire::read_value(r, &S_RESPONSE_FROM_REDIRECT_URL_1)?;
        let out = &port::response_from_redirect_url(input, authorization)?;
        wire::write_value(w, out, &S_RESPONSE_FROM_REDIRECT_URL_OUT)?;
        Ok(())
    })
}

static S_PARSE_PROTECTED_RESOURCE_METADATA_0: wire::Schema = wire::Schema::Dyn;
static S_PARSE_PROTECTED_RESOURCE_METADATA_OUT: wire::Schema = wire::Schema::Dyn;

/// `parseProtectedResourceMetadata` over the binary wire.
#[napi(js_name = "parseProtectedResourceMetadataWire")]
pub fn parse_protected_resource_metadata_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let value: Value = wire::read_value(r, &S_PARSE_PROTECTED_RESOURCE_METADATA_0)?;
        let out = &port::parse_protected_resource_metadata(value)?;
        wire::write_value(w, out, &S_PARSE_PROTECTED_RESOURCE_METADATA_OUT)?;
        Ok(())
    })
}

static S_PARSE_AUTHORIZATION_SERVER_METADATA_0: wire::Schema = wire::Schema::Dyn;
static S_PARSE_AUTHORIZATION_SERVER_METADATA_OUT: wire::Schema = wire::Schema::Dyn;

/// `parseAuthorizationServerMetadata` over the binary wire.
#[napi(js_name = "parseAuthorizationServerMetadataWire")]
pub fn parse_authorization_server_metadata_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let value: Value = wire::read_value(r, &S_PARSE_AUTHORIZATION_SERVER_METADATA_0)?;
        let out = &port::parse_authorization_server_metadata(value)?;
        wire::write_value(w, out, &S_PARSE_AUTHORIZATION_SERVER_METADATA_OUT)?;
        Ok(())
    })
}

static S_PARSE_O_AUTH_TOKENS_0: wire::Schema = wire::Schema::Dyn;
static S_PARSE_O_AUTH_TOKENS_OUT: wire::Schema = wire::Schema::Obj(&[
    ("access_token", wire::Schema::Str16),
    ("token_type", wire::Schema::Str16),
    ("expires_in", wire::Schema::OptJs(&wire::Schema::Num)),
    ("scope", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("refresh_token", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("id_token", wire::Schema::OptJs(&wire::Schema::Str16)),
]);

/// `parseOAuthTokens` over the binary wire.
#[napi(js_name = "parseOAuthTokensWire")]
pub fn parse_o_auth_tokens_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let value: Value = wire::read_value(r, &S_PARSE_O_AUTH_TOKENS_0)?;
        let out = &port::parse_o_auth_tokens(value)?;
        wire::write_value(w, out, &S_PARSE_O_AUTH_TOKENS_OUT)?;
        Ok(())
    })
}

static S_PARSE_CLIENT_INFORMATION_0: wire::Schema = wire::Schema::Dyn;
static S_PARSE_CLIENT_INFORMATION_OUT: wire::Schema = wire::Schema::Obj(&[
    ("client_id", wire::Schema::Str16),
    ("client_secret", wire::Schema::OptJs(&wire::Schema::Str16)),
    (
        "client_id_issued_at",
        wire::Schema::OptJs(&wire::Schema::Num),
    ),
    (
        "client_secret_expires_at",
        wire::Schema::OptJs(&wire::Schema::Num),
    ),
]);

/// `parseClientInformation` over the binary wire.
#[napi(js_name = "parseClientInformationWire")]
pub fn parse_client_information_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let value: Value = wire::read_value(r, &S_PARSE_CLIENT_INFORMATION_0)?;
        let out = &port::parse_client_information(value)?;
        wire::write_value(w, out, &S_PARSE_CLIENT_INFORMATION_OUT)?;
        Ok(())
    })
}
