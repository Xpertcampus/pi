//! JS bindings for `packages/tui/src/keybindings.ts`: generated from the signatures in `port.rs` by rust-anything.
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

/// Class `KeybindingsManager`.
#[napi(js_name = "KeybindingsManager")]
pub struct KeybindingsManager {
    inner: port::KeybindingsManager,
}

#[napi]
impl KeybindingsManager {
    #[napi(constructor)]
    pub fn new(definitions: String, user_bindings: String) -> napi::Result<Self> {
        run(move || {
            let definitions = crate::js::from_json(&definitions)?;
            let user_bindings = crate::js::from_json(&user_bindings)?;
            let out = port::KeybindingsManager::new(definitions, user_bindings)?;
            Ok(Self { inner: out })
        })
    }

    #[napi(js_name = "matches")]
    pub fn matches(&mut self, data: String, keybinding: String) -> napi::Result<bool> {
        let inner = &mut self.inner;
        run(move || {
            let keybinding = crate::js::from_json(&keybinding)?;
            let out = inner.matches(data, keybinding)?;
            Ok(out)
        })
    }

    #[napi(js_name = "getKeys")]
    pub fn get_keys(&mut self, keybinding: String) -> napi::Result<String> {
        let inner = &mut self.inner;
        run(move || {
            let keybinding = crate::js::from_json(&keybinding)?;
            let out = inner.get_keys(keybinding)?;
            crate::js::to_json(&out)
        })
    }

    #[napi(js_name = "getDefinition")]
    pub fn get_definition(&mut self, keybinding: String) -> napi::Result<String> {
        let inner = &mut self.inner;
        run(move || {
            let keybinding = crate::js::from_json(&keybinding)?;
            let out = inner.get_definition(keybinding)?;
            crate::js::to_json(&out)
        })
    }

    #[napi(js_name = "getConflicts")]
    pub fn get_conflicts(&mut self) -> napi::Result<String> {
        let inner = &mut self.inner;
        run(move || {
            let out = inner.get_conflicts()?;
            crate::js::to_json(&out)
        })
    }

    #[napi(js_name = "setUserBindings")]
    pub fn set_user_bindings(&mut self, user_bindings: String) -> napi::Result<()> {
        let inner = &mut self.inner;
        run(move || {
            let user_bindings = crate::js::from_json(&user_bindings)?;
            inner.set_user_bindings(user_bindings)?;
            Ok(())
        })
    }

    #[napi(js_name = "getUserBindings")]
    pub fn get_user_bindings(&mut self) -> napi::Result<String> {
        let inner = &mut self.inner;
        run(move || {
            let out = inner.get_user_bindings()?;
            crate::js::to_json(&out)
        })
    }

    #[napi(js_name = "getResolvedBindings")]
    pub fn get_resolved_bindings(&mut self) -> napi::Result<String> {
        let inner = &mut self.inner;
        run(move || {
            let out = inner.get_resolved_bindings()?;
            crate::js::to_json(&out)
        })
    }
}
