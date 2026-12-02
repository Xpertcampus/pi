//! The Rust port of `packages/coding-agent/src/main.ts`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `createSessionManager` (`packages/coding-agent/src/main.ts:400`).
pub async fn create_session_manager(
    parsed: serde_json::Value,
    cwd: String,
    session_dir: Option<String>,
    settings_manager: serde_json::Value,
) -> Result<serde_json::Value, String> {
    let _ = (&parsed, &cwd, &session_dir, &settings_manager);
    unimplemented!("port `createSessionManager` from packages/coding-agent/src/main.ts")
}

pub mod slice;
