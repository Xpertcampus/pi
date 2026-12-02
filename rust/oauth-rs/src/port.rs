//! The Rust port of the data-in/data-out part of `packages/mcp/src/oauth/`: metadata, token and
//! client-registration parsing (`types.ts`), resource selection (`discovery.ts`), loopback and
//! redirect-URI helpers (`client-settings.ts`, `loopback.ts`) and step-up scopes (`flow.ts`).
//! Network I/O, live objects, callbacks, unpinnable randomness and URL-returning exports stay in TS
//! (see `rust-anything.json`).

#![forbid(unsafe_code)]

use base64::Engine as _;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use url::{Url, quirks};

use crate::js;

// shared with protocol-rs: `typeof v === "string"`, a plain string or a `$utf16` marker.
fn is_string(v: &Value) -> bool {
    v.is_string() || (v.is_object() && js::string_units(v).is_some())
}

// shared with protocol-rs: `isObject` (`protocol/jsonrpc.ts:89`), a non-null, non-array object
// that is not one of the wire's markers for undefined, numbers and strings.
fn as_object(v: &Value) -> Option<&Map<String, Value>> {
    let map = v.as_object()?;
    (!js::is_undefined(v) && js::as_number(v).is_none() && !is_string(v)).then_some(map)
}

// shared with protocol-rs: JS `String(v)`.
fn js_string(v: &Value) -> String {
    match v {
        Value::Null => "null".into(),
        Value::Bool(b) => b.to_string(),
        Value::String(s) => s.clone(),
        Value::Array(items) => items
            .iter()
            .map(|x| {
                if x.is_null() || js::is_undefined(x) {
                    String::new()
                } else {
                    js_string(x)
                }
            })
            .collect::<Vec<_>>()
            .join(","),
        _ if js::is_undefined(v) => "undefined".into(),
        _ if js::as_number(v).is_some() => {
            js::number_to_string(js::as_number(v).unwrap_or(f64::NAN))
        }
        // The URL parser replaces lone surrogates with U+FFFD, as this does.
        _ if is_string(v) => String::from_utf16_lossy(&js::string_units(v).unwrap_or_default()),
        _ => "[object Object]".into(),
    }
}

/// JS truthiness.
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::String(s) => !s.is_empty(),
        _ if js::is_undefined(v) => false,
        _ => match js::as_number(v) {
            Some(n) => n != 0.0 && !n.is_nan(),
            None => !js::string_units(v).is_some_and(|u| u.is_empty()),
        },
    }
}

/// `v.prop`: undefined on primitives and arrays, a TypeError on null and undefined.
fn prop(v: &Value, name: &str) -> Result<Value, String> {
    if v.is_null() || js::is_undefined(v) {
        let kind = if v.is_null() { "null" } else { "undefined" };
        return Err(format!(
            "TypeError: Cannot read properties of {kind} (reading '{name}')"
        ));
    }
    Ok(as_object(v)
        .and_then(|m| m.get(name).cloned())
        .unwrap_or_else(js::undefined))
}

fn get(m: &Map<String, Value>, name: &str) -> Value {
    m.get(name).cloned().unwrap_or_else(js::undefined)
}

/// `new URL(String(v))`.
fn parse_url(v: &Value) -> Result<Url, String> {
    Url::parse(&js_string(v)).map_err(|_| "TypeError: Invalid URL".to_string())
}

/// JS `\s` and what `String.prototype.trim` removes (WhiteSpace and LineTerminator).
fn is_js_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

/// `url.searchParams.get(name)`.
fn search_param(url: &Url, name: &str) -> Option<String> {
    url.query_pairs()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.into_owned())
}

fn href_without_hash(v: &Value) -> Result<Url, String> {
    let mut url = parse_url(v)?;
    quirks::set_hash(&mut url, "");
    Ok(url)
}

/// Port of `serverSpecificPath` (`packages/mcp/src/oauth/client-settings.ts:158`).
pub fn server_specific_path(path: String, server_url: String) -> Result<String, String> {
    let path = path.strip_suffix('/').unwrap_or(&path);
    // `callbackId`: the first 9 bytes of the SHA-256 of the URL without its fragment, base64url.
    let url = href_without_hash(&Value::String(server_url))?;
    let digest = Sha256::digest(url.as_str().as_bytes());
    let id = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(&digest[..9]);
    Ok(format!("{path}/{id}"))
}

/// Port of `registeredRedirectUrls` (`packages/mcp/src/oauth/client-settings.ts:170`).
pub fn registered_redirect_urls(client: Value) -> Result<Value, String> {
    if !truthy(&client) {
        return Ok(json!([]));
    }
    if let Value::Array(_) = client {
        return Ok(json!([]));
    }
    let Some(m) = as_object(&client) else {
        return Err(format!(
            "TypeError: Cannot use 'in' operator to search for 'redirect_uris' in {}",
            js_string(&client)
        ));
    };
    Ok(m.get("redirect_uris").cloned().unwrap_or_else(|| json!([])))
}

const DEFAULT_REDIRECT_URL: &str = "http://127.0.0.1/callback";

/// Port of `loopbackSettings` (`packages/mcp/src/oauth/client-settings.ts:209`).
pub fn loopback_settings(settings: Value) -> Result<Value, String> {
    let callback_url = prop(&settings, "callbackUrl")?;
    let callback_port = prop(&settings, "callbackPort")?;
    let configured = if callback_url.is_null() || js::is_undefined(&callback_url) {
        Value::String(DEFAULT_REDIRECT_URL.into())
    } else {
        callback_url.clone()
    };
    let mut url = parse_url(&configured)?;
    let hostname = quirks::hostname(&url);
    let address = hostname.strip_prefix('[').unwrap_or(hostname);
    let address = address.strip_suffix(']').unwrap_or(address).to_string();
    let url_port = quirks::port(&url).to_string();
    let port = if url_port.is_empty() {
        callback_port
    } else {
        js::number(url_port.parse::<f64>().unwrap_or(f64::NAN))
    };
    let fixed = if !url_port.is_empty() {
        // A configured URI with a port is sent exactly as written.
        callback_url
    } else if !js::is_undefined(&port) {
        // The setter keeps the URL as it was when the text is no valid port.
        let _ = quirks::set_port(&mut url, &js_string(&port));
        Value::String(url.as_str().into())
    } else {
        js::undefined()
    };
    let host = if address == "localhost" {
        "127.0.0.1".to_string()
    } else {
        address.clone()
    };
    Ok(json!({
        "url": configured,
        "host": host,
        "redirectHost": address,
        "port": port,
        "path": quirks::pathname(&url),
        "fixedRedirectUrl": fixed,
    }))
}

/// Port of `selectResource` (`packages/mcp/src/oauth/discovery.ts:202`).
pub fn select_resource(server_url: Value, metadata: Value) -> Result<Value, String> {
    if !truthy(&metadata) {
        return Ok(js::undefined());
    }
    let requested = href_without_hash(&server_url)?;
    let resource = prop(&metadata, "resource")?;
    let configured = parse_url(&resource)?;
    let mismatch = || {
        format!(
            "Protected resource {} does not match MCP server {}",
            js_string(&resource),
            requested.as_str()
        )
    };
    if quirks::origin(&requested) != quirks::origin(&configured) {
        return Err(mismatch());
    }
    let slash = |p: &str| {
        if p.ends_with('/') {
            p.to_string()
        } else {
            format!("{p}/")
        }
    };
    if !slash(quirks::pathname(&requested)).starts_with(&slash(quirks::pathname(&configured))) {
        return Err(mismatch());
    }
    Ok(resource)
}

/// Port of `stepUpScope` (`packages/mcp/src/oauth/flow.ts:327`).
pub fn step_up_scope(
    granted: Option<String>,
    challenged: Option<String>,
) -> Result<Option<String>, String> {
    let Some(challenged) = challenged.filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let mut scopes: Vec<&str> = Vec::new();
    for scope in granted.iter().chain([&challenged]) {
        for s in scope.split(is_js_space).filter(|s| !s.is_empty()) {
            if !scopes.contains(&s) {
                scopes.push(s);
            }
        }
    }
    Ok(Some(scopes.join(" ")))
}

/// Port of `responseFromRedirectUrl` (`packages/mcp/src/oauth/loopback.ts:114`).
pub fn response_from_redirect_url(input: String, authorization: Value) -> Result<Value, String> {
    let url = Url::parse(input.trim_matches(is_js_space))
        .map_err(|_| "Expected the full redirect URL from the browser address bar".to_string())?;
    let redirect_url = parse_url(&prop(&authorization, "redirectUrl")?)?;
    // A server-specific redirect URI tells authorization servers apart, so it must match exactly.
    if quirks::origin(&url) != quirks::origin(&redirect_url)
        || quirks::pathname(&url) != quirks::pathname(&redirect_url)
    {
        return Err("The redirect URL does not match this sign-in's redirect URI".into());
    }
    if let Some(error) = search_param(&url, "error").filter(|e| !e.is_empty()) {
        return Err(search_param(&url, "error_description").unwrap_or(error));
    }
    let state = search_param(&url, "state");
    let expected = prop(&authorization, "state")?;
    if state
        .as_ref()
        .map_or(!expected.is_null(), |s| expected.as_str() != Some(s))
    {
        return Err("The redirect URL belongs to a different sign-in".into());
    }
    let Some(code) = search_param(&url, "code").filter(|c| !c.is_empty()) else {
        return Err("The redirect URL does not contain an authorization code".into());
    };
    let mut out = json!({ "code": code, "state": state });
    if let Some(iss) = search_param(&url, "iss").filter(|i| !i.is_empty()) {
        out["iss"] = Value::String(iss);
    }
    Ok(out)
}

// ---- types.ts: structural validation of server responses ----

fn invalid(name: &str) -> String {
    format!("Invalid {name}")
}

fn object<'a>(value: &'a Value, name: &str) -> Result<&'a Map<String, Value>, String> {
    as_object(value).ok_or_else(|| invalid(name))
}

/// `undefined`, `null` and `""` count as absent.
fn absent(v: &Value) -> bool {
    js::is_undefined(v) || v.is_null() || v.as_str() == Some("")
}

fn required_string(v: &Value, name: &str) -> Result<Value, String> {
    let non_empty = is_string(v) && js::string_units(v).is_some_and(|u| !u.is_empty());
    if non_empty {
        Ok(v.clone())
    } else {
        Err(invalid(name))
    }
}

fn optional_string(v: &Value, name: &str) -> Result<Value, String> {
    if absent(v) {
        Ok(js::undefined())
    } else {
        required_string(v, name)
    }
}

fn optional_strings(v: &Value, name: &str) -> Result<Option<Vec<Value>>, String> {
    if js::is_undefined(v) || v.is_null() {
        return Ok(None);
    }
    match v {
        Value::Array(items) if items.iter().all(is_string) => Ok(Some(items.clone())),
        _ => Err(invalid(name)),
    }
}

fn strings_or_undefined(v: Option<Vec<Value>>) -> Value {
    v.map_or_else(js::undefined, Value::Array)
}

/// Only `http:` and `https:` URLs: the authorization endpoint is opened with the platform URL
/// handler, so a `file:` or custom protocol URL would launch local programs.
fn safe_url(v: &Value, name: &str) -> Result<Value, String> {
    let text = required_string(v, name)?;
    match parse_url(&text) {
        Ok(url) if matches!(url.scheme(), "http" | "https") => Ok(text),
        _ => Err(invalid(name)),
    }
}

fn optional_url(v: &Value, name: &str) -> Result<Value, String> {
    if absent(v) {
        Ok(js::undefined())
    } else {
        safe_url(v, name)
    }
}

fn boolean_or_undefined(v: &Value) -> Value {
    if v.is_boolean() {
        v.clone()
    } else {
        js::undefined()
    }
}

/// `compact({ ...base, ...fields })`: fields replace keys in place or append, then every
/// `undefined` value is dropped.
fn compact(base: Map<String, Value>, fields: Vec<(&str, Value)>) -> Value {
    let mut out = base;
    for (k, v) in fields {
        out.insert(k.to_string(), v);
    }
    out.retain(|_, v| !js::is_undefined(v));
    Value::Object(out)
}

/// Port of `parseProtectedResourceMetadata` (`packages/mcp/src/oauth/types.ts:145`).
pub fn parse_protected_resource_metadata(value: Value) -> Result<Value, String> {
    let input = object(&value, "OAuth protected resource metadata")?;
    let resource = safe_url(
        &get(input, "resource"),
        "OAuth protected resource metadata resource",
    )?;
    let servers = optional_strings(
        &get(input, "authorization_servers"),
        "authorization_servers",
    )?
    .map(|urls| {
        urls.iter()
            .map(|u| safe_url(u, "authorization server URL"))
            .collect::<Result<Vec<_>, _>>()
    })
    .transpose()?;
    let scopes = optional_strings(&get(input, "scopes_supported"), "scopes_supported")?;
    Ok(compact(
        input.clone(),
        vec![
            ("resource", resource),
            ("authorization_servers", strings_or_undefined(servers)),
            ("scopes_supported", strings_or_undefined(scopes)),
        ],
    ))
}

/// Port of `parseAuthorizationServerMetadata` (`packages/mcp/src/oauth/types.ts:157`).
pub fn parse_authorization_server_metadata(value: Value) -> Result<Value, String> {
    let input = object(&value, "authorization server metadata")?;
    let f = |k: &str| get(input, k);
    let Some(response_types) =
        optional_strings(&f("response_types_supported"), "response_types_supported")?
    else {
        return Err(invalid("response_types_supported"));
    };
    let strings = |k: &str| optional_strings(&f(k), k).map(strings_or_undefined);
    let fields = vec![
        (
            "issuer",
            safe_url(&f("issuer"), "authorization server issuer")?,
        ),
        (
            "authorization_endpoint",
            safe_url(&f("authorization_endpoint"), "authorization endpoint")?,
        ),
        (
            "token_endpoint",
            safe_url(&f("token_endpoint"), "token endpoint")?,
        ),
        (
            "registration_endpoint",
            optional_url(&f("registration_endpoint"), "registration endpoint")?,
        ),
        ("scopes_supported", strings("scopes_supported")?),
        ("response_types_supported", Value::Array(response_types)),
        ("grant_types_supported", strings("grant_types_supported")?),
        (
            "token_endpoint_auth_methods_supported",
            strings("token_endpoint_auth_methods_supported")?,
        ),
        (
            "code_challenge_methods_supported",
            strings("code_challenge_methods_supported")?,
        ),
        (
            "client_id_metadata_document_supported",
            boolean_or_undefined(&f("client_id_metadata_document_supported")),
        ),
        (
            "authorization_response_iss_parameter_supported",
            boolean_or_undefined(&f("authorization_response_iss_parameter_supported")),
        ),
    ];
    Ok(compact(input.clone(), fields))
}

/// JS `Number(v)` for the values JSON can carry.
fn to_number(v: &Value) -> f64 {
    match v {
        Value::Null => 0.0,
        Value::Bool(b) => f64::from(u8::from(*b)),
        Value::String(s) => string_to_number(s),
        Value::Array(_) => string_to_number(&js_string(v)),
        _ => js::as_number(v).unwrap_or(f64::NAN),
    }
}

/// JS `StringToNumber`: decimal literals, `Infinity`, and `0x`/`0o`/`0b` integers, after trimming.
fn string_to_number(s: &str) -> f64 {
    let s = s.trim_matches(is_js_space);
    if s.is_empty() {
        return 0.0;
    }
    let radix = match s.get(..2) {
        Some("0x" | "0X") => 16,
        Some("0o" | "0O") => 8,
        Some("0b" | "0B") => 2,
        _ => 0,
    };
    if radix != 0 {
        let digits = &s[2..];
        if digits.is_empty() || !digits.chars().all(|c| c.is_digit(radix)) {
            return f64::NAN;
        }
        return digits.chars().fold(0.0, |n, c| {
            n * f64::from(radix) + f64::from(c.to_digit(radix).unwrap_or(0))
        });
    }
    let unsigned = s.strip_prefix(['+', '-']).unwrap_or(s);
    if unsigned == "Infinity" {
        return if s.starts_with('-') {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        };
    }
    // Rust's parser also takes `inf` and `nan`: accept only the JS decimal grammar.
    let (mantissa, exponent) = match unsigned.find(['e', 'E']) {
        Some(i) => (&unsigned[..i], Some(&unsigned[i + 1..])),
        None => (unsigned, None),
    };
    let (int, frac) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let digits = |t: &str| t.bytes().all(|b| b.is_ascii_digit());
    let exp_ok = exponent.is_none_or(|e| {
        let e = e.strip_prefix(['+', '-']).unwrap_or(e);
        !e.is_empty() && digits(e)
    });
    if (int.is_empty() && frac.is_empty()) || !digits(int) || !digits(frac) || !exp_ok {
        return f64::NAN;
    }
    s.parse().unwrap_or(f64::NAN)
}

/// Port of `parseOAuthTokens` (`packages/mcp/src/oauth/types.ts:189`).
pub fn parse_o_auth_tokens(value: Value) -> Result<Value, String> {
    let input = object(&value, "OAuth token response")?;
    let f = |k: &str| get(input, k);
    // `Number(null)` is 0, which would mark the token as expired at once.
    let expires = f("expires_in");
    let expires = if absent(&expires) {
        js::undefined()
    } else {
        let n = to_number(&expires);
        if !n.is_finite() {
            return Err(invalid("expires_in"));
        }
        js::number(n)
    };
    let fields = vec![
        (
            "access_token",
            required_string(&f("access_token"), "access_token")?,
        ),
        (
            "token_type",
            required_string(&f("token_type"), "token_type")?,
        ),
        ("expires_in", expires),
        ("scope", optional_string(&f("scope"), "scope")?),
        (
            "refresh_token",
            optional_string(&f("refresh_token"), "refresh_token")?,
        ),
        ("id_token", optional_string(&f("id_token"), "id_token")?),
    ];
    Ok(compact(Map::new(), fields))
}

/// Port of `parseClientInformation` (`packages/mcp/src/oauth/types.ts:204`).
pub fn parse_client_information(value: Value) -> Result<Value, String> {
    let input = object(&value, "OAuth client registration response")?;
    let f = |k: &str| get(input, k);
    let number_or_undefined = |k: &str| {
        let v = f(k);
        if js::as_number(&v).is_some() {
            v
        } else {
            js::undefined()
        }
    };
    let fields = vec![
        ("client_id", required_string(&f("client_id"), "client_id")?),
        (
            "client_secret",
            optional_string(&f("client_secret"), "client_secret")?,
        ),
        (
            "client_id_issued_at",
            number_or_undefined("client_id_issued_at"),
        ),
        (
            "client_secret_expires_at",
            number_or_undefined("client_secret_expires_at"),
        ),
        (
            "redirect_uris",
            Value::Array(
                optional_strings(&f("redirect_uris"), "redirect_uris")?.unwrap_or_default(),
            ),
        ),
    ];
    Ok(compact(input.clone(), fields))
}

#[cfg(test)]
mod tests {
    use super::*;

    const AS: &str = "https://auth.example.com";

    fn as_metadata() -> Value {
        json!({
            "issuer": AS,
            "authorization_endpoint": "https://auth.example.com/authorize",
            "token_endpoint": "https://auth.example.com/token",
            "response_types_supported": ["code"],
        })
    }

    #[test]
    fn metadata_rejects_non_http_endpoints() {
        for bad in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "custom-app://x",
            "",
            "nope",
        ] {
            let mut m = as_metadata();
            m["authorization_endpoint"] = json!(bad);
            assert_eq!(
                parse_authorization_server_metadata(m).unwrap_err(),
                "Invalid authorization endpoint"
            );
        }
        let mut m = as_metadata();
        m["registration_endpoint"] = json!("");
        m["x"] = js::undefined();
        let out = parse_authorization_server_metadata(m).unwrap();
        assert!(out.get("registration_endpoint").is_none() && out.get("x").is_none());
        let mut m = as_metadata();
        m.as_object_mut()
            .unwrap()
            .remove("response_types_supported");
        assert_eq!(
            parse_authorization_server_metadata(m).unwrap_err(),
            "Invalid response_types_supported"
        );
        // The original keeps a JSON `__proto__` key as an own property (ADR-008: only the
        // bindings drop it).
        let mut m = as_metadata();
        m["__proto__"] = json!({ "x": 1 });
        assert_eq!(
            parse_authorization_server_metadata(m).unwrap()["__proto__"],
            json!({ "x": 1 })
        );
        let prm = json!({ "resource": "https://mcp.example.com", "authorization_servers": ["file:///x"] });
        assert_eq!(
            parse_protected_resource_metadata(prm).unwrap_err(),
            "Invalid authorization server URL"
        );
    }

    #[test]
    fn tokens() {
        let t = |e: Value| {
            parse_o_auth_tokens(
                json!({ "access_token": "a", "token_type": "Bearer", "expires_in": e }),
            )
        };
        assert_eq!(t(json!("3600")).unwrap()["expires_in"], json!(3600));
        assert_eq!(t(json!([5])).unwrap()["expires_in"], json!(5));
        assert_eq!(t(json!("0x10")).unwrap()["expires_in"], json!(16));
        assert!(t(json!(null)).unwrap().get("expires_in").is_none());
        for bad in ["abc", "Infinity", "inf", "nan", "1_000", "1e"] {
            assert_eq!(t(json!(bad)).unwrap_err(), "Invalid expires_in");
        }
        assert_eq!(
            parse_o_auth_tokens(json!({ "access_token": "", "token_type": "b" })).unwrap_err(),
            "Invalid access_token"
        );
    }

    #[test]
    fn resource_selection() {
        let sel = |s: &str, r: &str| select_resource(json!(s), json!({ "resource": r }));
        assert_eq!(
            sel("https://a.example/mcp/x", "https://a.example/mcp").unwrap(),
            json!("https://a.example/mcp")
        );
        assert!(sel("https://a.example/mcpx", "https://a.example/mcp").is_err());
        assert!(sel("https://a.example/mcp", "https://b.example/mcp").is_err());
        assert!(js::is_undefined(
            &select_resource(json!("x"), js::undefined()).unwrap()
        ));
    }

    #[test]
    fn redirect_and_scopes() {
        let auth = json!({ "state": "s", "redirectUrl": "http://127.0.0.1:1/cb" });
        let ok = response_from_redirect_url(
            " http://127.0.0.1:1/cb?code=c&state=s&iss=i ".into(),
            auth.clone(),
        );
        assert_eq!(
            ok.unwrap(),
            json!({ "code": "c", "state": "s", "iss": "i" })
        );
        let other = response_from_redirect_url("http://127.0.0.1:2/cb?code=c&state=s".into(), auth);
        assert_eq!(
            other.unwrap_err(),
            "The redirect URL does not match this sign-in's redirect URI"
        );
        assert_eq!(
            step_up_scope(Some("a b".into()), Some("b\u{a0}c".into())).unwrap(),
            Some("a b c".into())
        );
        assert_eq!(
            step_up_scope(Some("a".into()), Some(String::new())).unwrap(),
            None
        );
    }

    #[test]
    fn loopback_and_paths() {
        let s = loopback_settings(
            json!({ "callbackUrl": "http://localhost/cb", "callbackPort": 8080 }),
        )
        .unwrap();
        assert_eq!(s["host"], "127.0.0.1");
        assert_eq!(s["fixedRedirectUrl"], "http://localhost:8080/cb");
        let id = server_specific_path("/cb/".into(), "https://a.example/mcp#x".into()).unwrap();
        assert_eq!(id.len(), "/cb/".len() + 12);
        assert_eq!(
            id,
            server_specific_path("/cb".into(), "https://a.example/mcp".into()).unwrap()
        );
        assert_eq!(
            registered_redirect_urls(js::undefined()).unwrap(),
            json!([])
        );
        assert!(registered_redirect_urls(json!("x")).is_err());
    }
}
