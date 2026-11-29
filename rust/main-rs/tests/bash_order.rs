//! Bash output order: stdout written before stderr arrives first, as with Node's event loop.
use main_rs::port::slice::tools::{ToolContext, execute};
use serde_json::json;

#[test]
fn stdout_then_stderr_keeps_write_order() {
    let dir = std::env::temp_dir();
    let mut ctx = ToolContext::new(&dir);
    let args = json!({"command": "echo out; echo err >&2"});
    for i in 0..200 {
        let outcome = execute("bash", &args, &mut ctx).expect("bash is ported");
        let text = outcome.result["content"][0]["text"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        assert!(text.starts_with("out\nerr"), "run {i}: {text:?}");
    }
}
