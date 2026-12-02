//! The port of `ProcessTerminal` (`packages/tui/src/terminal.ts`, research/tui.md section 1 and 4): raw mode,
//! bracketed paste, the Kitty keyboard negotiation with its DA1 sentinel and modifyOtherKeys fallback, the OSC 7501
//! support query, input splitting through [`StdinBuffer`], `drainInput`, `stop` and the exit restore.
//!
//! Unix only. Mode sequences go straight to stdout, as the original writes them with `process.stdout.write`.
//! shortcut: Windows VT input, the Apple Terminal/Windows Shift+Enter native check, `PI_TUI_WRITE_LOG` and the
//! progress keepalive (`setProgress`) are not ported; add them with the slices that reach them.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use serde_json::Value;

use crate::keys;
use crate::program_status::{format_program_status, is_program_status_reply};
use crate::runtime::{self, Timer};
use crate::stdin_buffer::{Emit, StdinBuffer};

const KEYBOARD_PROTOCOL_RESPONSE_FRAGMENT_TIMEOUT_MS: f64 = 150.0;
const KITTY_KEYBOARD_PROTOCOL_QUERY: &str = "\x1b[>7u\x1b[?u";
const DEVICE_ATTRIBUTES_QUERY: &str = "\x1b[c";
/// `PROGRAM_STATUS_QUERY` (program-status.ts:22).
const PROGRAM_STATUS_QUERY: &str = "\x1b]7501;?\x1b\\";
const DEFAULT_ESCAPE_TIMEOUT_MS: f64 = 10.0;
const DEFAULT_SSH_ESCAPE_TIMEOUT_MS: f64 = 100.0;

/// `KeyboardProtocolNegotiationSequence`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Negotiation {
    KittyFlags(u32),
    DeviceAttributes,
}

/// `parseKeyboardProtocolNegotiationSequence`: `CSI ? <digits> u` or `CSI ? [digits;]* c`.
pub fn parse_negotiation(sequence: &str) -> Option<Negotiation> {
    let body = sequence.strip_prefix("\x1b[?")?;
    if let Some(digits) = body.strip_suffix('u')
        && !digits.is_empty()
        && digits.bytes().all(|b| b.is_ascii_digit())
    {
        // `Number.parseInt` of a long digit run is a huge number, never 0: saturate.
        return Some(Negotiation::KittyFlags(digits.parse().unwrap_or(u32::MAX)));
    }
    let params = body.strip_suffix('c')?;
    params
        .bytes()
        .all(|b| b.is_ascii_digit() || b == b';')
        .then_some(Negotiation::DeviceAttributes)
}

/// `isKeyboardProtocolNegotiationSequencePrefix`: `\x1b[` or `\x1b[?[\d;]*`.
fn is_negotiation_prefix(sequence: &str) -> bool {
    sequence == "\x1b["
        || sequence
            .strip_prefix("\x1b[?")
            .is_some_and(|p| p.bytes().all(|b| b.is_ascii_digit() || b == b';'))
}

/// `resolveEscapeTimeoutMs`.
pub fn resolve_escape_timeout_ms(env: &dyn Fn(&str) -> Option<String>) -> f64 {
    let configured = env("PI_TUI_ESC_TIMEOUT").map_or(0.0, |v| js_number(&v));
    if configured.is_finite() && configured > 0.0 {
        return configured;
    }
    let set = |k| env(k).is_some_and(|v| !v.is_empty());
    if set("SSH_CONNECTION") || set("SSH_TTY") {
        return DEFAULT_SSH_ESCAPE_TIMEOUT_MS;
    }
    DEFAULT_ESCAPE_TIMEOUT_MS
}

/// `Number(s)` for the strings an env var holds: trimmed, empty is 0, else a decimal or NaN.
fn js_number(s: &str) -> f64 {
    let t = s.trim();
    if t.is_empty() {
        return 0.0;
    }
    t.parse().unwrap_or(f64::NAN)
}

type InputHandler = Rc<dyn Fn(&[u16])>;
/// `process.env` as a lookup.
pub type Env = dyn Fn(&str) -> Option<String>;

#[derive(Default)]
struct State {
    was_raw: bool,
    input_handler: Option<InputHandler>,
    resize_listener: Option<u64>,
    kitty_protocol_active: bool,
    modify_other_keys_active: bool,
    keyboard_protocol_pushed: bool,
    /// DA1 replies owed to keyboard protocol queries. Later DA1 replies answer other queries and are forwarded.
    pending_keyboard_protocol_device_attributes: u32,
    keyboard_protocol_negotiation_buffer: String,
    keyboard_protocol_buffer_flush_timer: Option<Timer>,
    stdin_buffer: Option<StdinBuffer>,
    stdin_buffer_timer: Option<Timer>,
    stdin_data_listener: Option<u64>,
    /// Latest program status, kept across stop() so start() can report it again.
    program_status: Option<Value>,
    program_status_supported: bool,
    program_status_query_pending: bool,
}

/// `ProcessTerminal`: the real terminal on stdin/stdout.
pub struct ProcessTerminal {
    st: RefCell<State>,
    this: Weak<ProcessTerminal>,
    env: Box<Env>,
    /// `process.stdout.write`; tests capture it.
    out: Box<dyn Fn(&str)>,
}

impl ProcessTerminal {
    /// `env` is `process.env` as the terminal reads it (`PI_PROGRAM_STATUS`, `PI_TUI_ESC_TIMEOUT`, SSH, sizes).
    pub fn new(env: impl Fn(&str) -> Option<String> + 'static) -> Rc<ProcessTerminal> {
        Self::with_output(env, runtime::write_stdout)
    }

    pub(crate) fn with_output(
        env: impl Fn(&str) -> Option<String> + 'static,
        out: impl Fn(&str) + 'static,
    ) -> Rc<ProcessTerminal> {
        Rc::new_cyclic(|this| ProcessTerminal {
            st: RefCell::default(),
            this: this.clone(),
            env: Box::new(env),
            out: Box::new(out),
        })
    }

    pub fn kitty_protocol_active(&self) -> bool {
        self.st.borrow().kitty_protocol_active
    }

    pub fn modify_other_keys_active(&self) -> bool {
        self.st.borrow().modify_other_keys_active
    }

    /// `start(onInput, onResize)`.
    pub fn start(&self, on_input: impl Fn(&[u16]) + 'static, on_resize: impl Fn() + 'static) {
        {
            let mut st = self.st.borrow_mut();
            st.input_handler = Some(Rc::new(on_input));
            st.was_raw = runtime::is_raw();
        }
        runtime::set_raw_mode(true);
        runtime::stdin_resume();
        // Enable bracketed paste mode - terminal will wrap pastes in \x1b[200~ ... \x1b[201~
        (self.out)("\x1b[?2004h");
        let listener = runtime::on_resize(on_resize);
        self.st.borrow_mut().resize_listener = Some(listener);
        // Refresh terminal dimensions - they may be stale after suspend/resume (SIGWINCH is lost while stopped).
        runtime::kill_self(runtime::SIGWINCH);
        self.query_and_enable_kitty_protocol();
    }

    /// `setupStdinBuffer` and its listener: chunks go through the buffer, sequences to [`Self::on_sequence`].
    fn setup_stdin_buffer(&self) {
        let escape = resolve_escape_timeout_ms(&*self.env);
        self.st.borrow_mut().stdin_buffer = Some(StdinBuffer::new(escape));
        let this = self.this.clone();
        let id = runtime::on_stdin_data(move |data: &str| {
            if let Some(t) = this.upgrade() {
                let units: Vec<u16> = data.encode_utf16().collect();
                t.buffer_call(|b| b.process(&units));
            }
        });
        self.st.borrow_mut().stdin_data_listener = Some(id);
    }

    /// Runs `f` on the stdin buffer, reschedules its timeout, then hands its emits on in order.
    fn buffer_call(&self, f: impl FnOnce(&mut StdinBuffer)) {
        let (emits, delay, old_timer) = {
            let mut st = self.st.borrow_mut();
            let Some(buffer) = st.stdin_buffer.as_mut() else {
                return;
            };
            f(buffer);
            let emits = std::mem::take(&mut buffer.events);
            let delay = buffer.timer;
            (emits, delay, st.stdin_buffer_timer.take())
        };
        if let Some(timer) = old_timer {
            runtime::clear_timeout(timer);
        }
        if let Some(ms) = delay {
            let this = self.this.clone();
            let timer = runtime::set_timeout(ms, move || {
                if let Some(t) = this.upgrade() {
                    t.st.borrow_mut().stdin_buffer_timer = None;
                    t.buffer_call(StdinBuffer::on_timeout);
                }
            });
            self.st.borrow_mut().stdin_buffer_timer = Some(timer);
        }
        for emit in emits {
            match emit {
                Emit::Data(sequence) => self.on_sequence(&sequence),
                // Re-wrap paste content with bracketed paste markers for existing editor handling.
                Emit::Paste(content) => {
                    let handler = self.st.borrow().input_handler.clone();
                    if let Some(handler) = handler {
                        let mut wrapped: Vec<u16> = "\x1b[200~".encode_utf16().collect();
                        wrapped.extend_from_slice(&content);
                        wrapped.extend("\x1b[201~".encode_utf16());
                        handler(&wrapped);
                    }
                }
            }
        }
    }

    /// The buffer's `data` listener.
    fn on_sequence(&self, sequence: &[u16]) {
        let text = String::from_utf16_lossy(sequence);
        if is_program_status_reply(text.clone()).unwrap_or(false) {
            let pending = self.st.borrow().program_status_query_pending;
            if pending {
                let mut st = self.st.borrow_mut();
                st.program_status_query_pending = false;
                st.program_status_supported = true;
                drop(st);
                self.write_program_status();
            }
            return;
        }
        match self.read_negotiation(&text) {
            ReadNegotiation::Pending => {
                // Wait briefly for the rest of a split Kitty response.
                self.schedule_negotiation_buffer_flush();
            }
            ReadNegotiation::Parsed(parsed, full) => {
                if !self.handle_negotiation(parsed) {
                    self.forward_input(&full.encode_utf16().collect::<Vec<_>>());
                }
            }
            ReadNegotiation::None => self.forward_input(sequence),
        }
    }

    /// `queryAndEnableKittyProtocol`.
    fn query_and_enable_kitty_protocol(&self) {
        self.setup_stdin_buffer();
        let query = {
            let mut st = self.st.borrow_mut();
            st.keyboard_protocol_pushed = true;
            st.pending_keyboard_protocol_device_attributes += 1;
            st.keyboard_protocol_negotiation_buffer.clear();
            if let Some(timer) = st.keyboard_protocol_buffer_flush_timer.take() {
                runtime::clear_timeout(timer);
            }
            let override_ = (self.env)("PI_PROGRAM_STATUS");
            st.program_status_supported = override_.as_deref() == Some("1");
            st.program_status_query_pending = !matches!(override_.as_deref(), Some("1" | "0"));
            if st.program_status_query_pending {
                PROGRAM_STATUS_QUERY
            } else {
                ""
            }
        };
        (self.out)(&format!(
            "{KITTY_KEYBOARD_PROTOCOL_QUERY}{query}{DEVICE_ATTRIBUTES_QUERY}"
        ));
        self.write_program_status();
    }

    /// `handleKeyboardProtocolNegotiationSequence`: whether the reply was consumed.
    fn handle_negotiation(&self, negotiation: Negotiation) -> bool {
        self.clear_negotiation_buffer();
        if negotiation == Negotiation::DeviceAttributes {
            let mut st = self.st.borrow_mut();
            if st.pending_keyboard_protocol_device_attributes == 0 {
                return false;
            }
            st.pending_keyboard_protocol_device_attributes -= 1;
            // The last owed DA answers the latest query, which got no program status reply first.
            if st.pending_keyboard_protocol_device_attributes == 0 {
                st.program_status_query_pending = false;
            }
        }
        if let Negotiation::KittyFlags(flags) = negotiation {
            if flags != 0 {
                self.disable_modify_other_keys();
                let mut st = self.st.borrow_mut();
                if !st.kitty_protocol_active {
                    st.kitty_protocol_active = true;
                    let _ = keys::set_kitty_protocol_active(true);
                }
            } else {
                self.enable_modify_other_keys();
            }
            return true;
        }
        if !self.st.borrow().kitty_protocol_active {
            self.enable_modify_other_keys();
        }
        true
    }

    /// `readKeyboardProtocolNegotiationSequence`.
    fn read_negotiation(&self, sequence: &str) -> ReadNegotiation {
        let buffered = self
            .st
            .borrow()
            .keyboard_protocol_negotiation_buffer
            .clone();
        if !buffered.is_empty() {
            let joined = buffered + sequence;
            if let Some(parsed) = parse_negotiation(&joined) {
                self.clear_negotiation_buffer();
                return ReadNegotiation::Parsed(parsed, joined);
            }
            if is_negotiation_prefix(&joined) {
                self.set_negotiation_buffer(joined);
                return ReadNegotiation::Pending;
            }
            self.flush_negotiation_buffer_as_input();
        }
        if let Some(parsed) = parse_negotiation(sequence) {
            return ReadNegotiation::Parsed(parsed, sequence.to_string());
        }
        if is_negotiation_prefix(sequence) {
            self.set_negotiation_buffer(sequence.to_string());
            return ReadNegotiation::Pending;
        }
        ReadNegotiation::None
    }

    fn set_negotiation_buffer(&self, sequence: String) {
        let mut st = self.st.borrow_mut();
        if let Some(timer) = st.keyboard_protocol_buffer_flush_timer.take() {
            runtime::clear_timeout(timer);
        }
        st.keyboard_protocol_negotiation_buffer = sequence;
    }

    fn clear_negotiation_buffer(&self) {
        let mut st = self.st.borrow_mut();
        if let Some(timer) = st.keyboard_protocol_buffer_flush_timer.take() {
            runtime::clear_timeout(timer);
        }
        st.keyboard_protocol_negotiation_buffer.clear();
    }

    fn flush_negotiation_buffer_as_input(&self) {
        let sequence = self
            .st
            .borrow()
            .keyboard_protocol_negotiation_buffer
            .clone();
        if sequence.is_empty() {
            return;
        }
        self.clear_negotiation_buffer();
        self.forward_input(&sequence.encode_utf16().collect::<Vec<_>>());
    }

    fn schedule_negotiation_buffer_flush(&self) {
        let st = self.st.borrow();
        if st.keyboard_protocol_negotiation_buffer.is_empty()
            || st.keyboard_protocol_buffer_flush_timer.is_some()
        {
            return;
        }
        drop(st);
        let this = self.this.clone();
        let timer =
            runtime::set_timeout(KEYBOARD_PROTOCOL_RESPONSE_FRAGMENT_TIMEOUT_MS, move || {
                if let Some(t) = this.upgrade() {
                    t.st.borrow_mut().keyboard_protocol_buffer_flush_timer = None;
                    t.flush_negotiation_buffer_as_input();
                }
            });
        self.st.borrow_mut().keyboard_protocol_buffer_flush_timer = Some(timer);
    }

    /// `forwardInputSequence`.
    fn forward_input(&self, sequence: &[u16]) {
        let handler = self.st.borrow().input_handler.clone();
        if let Some(handler) = handler {
            handler(sequence);
        }
    }

    fn enable_modify_other_keys(&self) {
        let mut st = self.st.borrow_mut();
        if st.kitty_protocol_active || st.modify_other_keys_active {
            return;
        }
        (self.out)("\x1b[>4;2m");
        st.modify_other_keys_active = true;
    }

    fn disable_modify_other_keys(&self) {
        let mut st = self.st.borrow_mut();
        if !st.modify_other_keys_active {
            return;
        }
        (self.out)("\x1b[>4;0m");
        st.modify_other_keys_active = false;
    }

    /// Pops the Kitty flags (when pushed) as `drainInput` and `stop` do.
    fn pop_keyboard_protocol(&self) {
        let pop = {
            let mut st = self.st.borrow_mut();
            let pop = st.keyboard_protocol_pushed || st.kitty_protocol_active;
            if pop {
                st.keyboard_protocol_pushed = false;
                st.kitty_protocol_active = false;
            }
            pop
        };
        self.clear_negotiation_buffer();
        if pop {
            (self.out)("\x1b[<u");
            let _ = keys::set_kitty_protocol_active(false);
        }
    }

    /// `drainInput(maxMs, idleMs)`: stop the keyboard protocols, then swallow input until `idle_ms` pass without
    /// any or `max_ms` in all.
    pub async fn drain_input(&self, max_ms: f64, idle_ms: f64) {
        // Disable Kitty keyboard protocol first so any late key releases do not generate new Kitty sequences.
        let shouldpop = {
            let st = self.st.borrow();
            st.keyboard_protocol_pushed || st.kitty_protocol_active
        };
        self.clear_negotiation_buffer();
        if shouldpop {
            self.pop_keyboard_protocol();
        }
        self.disable_modify_other_keys();

        let previous = self.st.borrow_mut().input_handler.take();
        let last_data = Rc::new(std::cell::Cell::new(std::time::Instant::now()));
        let seen = last_data.clone();
        let listener = runtime::on_stdin_data(move |_| seen.set(std::time::Instant::now()));
        let end = std::time::Instant::now() + std::time::Duration::from_secs_f64(max_ms / 1000.0);
        loop {
            let now = std::time::Instant::now();
            if now >= end {
                break;
            }
            let time_left = (end - now).as_secs_f64() * 1000.0;
            if (now - last_data.get()).as_secs_f64() * 1000.0 >= idle_ms {
                break;
            }
            runtime::sleep(idle_ms.min(time_left)).await;
        }
        runtime::off_stdin_data(listener);
        self.st.borrow_mut().input_handler = previous;
    }

    /// `stop()`.
    pub fn stop(&self) {
        // Remove the status while stopped, for example after exit or while suspended. start() reports it again.
        let clear = {
            let mut st = self.st.borrow_mut();
            let clear = st.program_status_supported && st.program_status.is_some();
            st.program_status_supported = false;
            st.program_status_query_pending = false;
            clear
        };
        if clear {
            let _ = format_program_status(serde_json::json!({ "state": "clear" }))
                .map(|s| (self.out)(&s));
        }
        // Disable bracketed paste mode
        (self.out)("\x1b[?2004l");
        // Disable Kitty keyboard protocol if not already done by drainInput()
        self.pop_keyboard_protocol();
        self.disable_modify_other_keys();
        let (listener, resize, timer, was_raw) = {
            let mut st = self.st.borrow_mut();
            st.stdin_buffer = None;
            st.input_handler = None;
            (
                st.stdin_data_listener.take(),
                st.resize_listener.take(),
                st.stdin_buffer_timer.take(),
                st.was_raw,
            )
        };
        if let Some(timer) = timer {
            runtime::clear_timeout(timer);
        }
        if let Some(id) = listener {
            runtime::off_stdin_data(id);
        }
        if let Some(id) = resize {
            runtime::off_resize(id);
        }
        // Pause stdin so buffered input (e.g. Ctrl+D) is not re-read after raw mode is disabled.
        runtime::stdin_pause();
        runtime::set_raw_mode(was_raw);
    }

    /// `restoreOnExit(before, after)`: the resets `stop()` would write, in one write.
    pub fn restore_on_exit(&self, before: &str, after: &str) {
        let st = self.st.borrow();
        let mut sequence = before.to_string();
        sequence += "\x1b[?2004l";
        if st.keyboard_protocol_pushed || st.kitty_protocol_active {
            sequence += "\x1b[<u";
        }
        if st.modify_other_keys_active {
            sequence += "\x1b[>4;0m";
        }
        sequence += after;
        (self.out)(&sequence);
    }

    pub fn write(&self, data: &str) {
        (self.out)(data);
    }

    /// `process.stdout.columns || COLUMNS || 80`.
    pub fn columns(&self) -> f64 {
        let (cols, _) = runtime::stdout_size();
        if cols > 0 {
            return f64::from(cols);
        }
        (self.env)("COLUMNS")
            .map(|v| js_number(&v))
            .filter(|n| *n != 0.0 && !n.is_nan())
            .unwrap_or(80.0)
    }

    /// `process.stdout.rows || LINES || 24`.
    pub fn rows(&self) -> f64 {
        let (_, rows) = runtime::stdout_size();
        if rows > 0 {
            return f64::from(rows);
        }
        (self.env)("LINES")
            .map(|v| js_number(&v))
            .filter(|n| *n != 0.0 && !n.is_nan())
            .unwrap_or(24.0)
    }

    pub fn hide_cursor(&self) {
        (self.out)("\x1b[?25l");
    }

    pub fn show_cursor(&self) {
        (self.out)("\x1b[?25h");
    }

    /// `setTitle`: control characters are replaced so a title cannot end the sequence early.
    pub fn set_title(&self, title: &str) {
        (self.out)(&format!(
            "\x1b]0;{}\x07",
            crate::program_status::replace_control_characters(title)
        ));
    }

    /// `setProgramStatus(status)`.
    pub fn set_program_status(&self, status: Value) {
        let clear = status.get("state").and_then(Value::as_str) == Some("clear");
        let supported = {
            let mut st = self.st.borrow_mut();
            st.program_status = (!clear).then(|| status.clone());
            st.program_status_supported
        };
        if supported && let Ok(s) = format_program_status(status) {
            (self.out)(&s);
        }
    }

    fn write_program_status(&self) {
        let status = {
            let st = self.st.borrow();
            st.program_status
                .clone()
                .filter(|_| st.program_status_supported)
        };
        if let Some(Ok(s)) = status.map(format_program_status) {
            (self.out)(&s);
        }
    }
}

enum ReadNegotiation {
    Parsed(Negotiation, String),
    Pending,
    None,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn negotiation_replies() {
        assert_eq!(
            parse_negotiation("\x1b[?7u"),
            Some(Negotiation::KittyFlags(7))
        );
        assert_eq!(
            parse_negotiation("\x1b[?0u"),
            Some(Negotiation::KittyFlags(0))
        );
        assert_eq!(
            parse_negotiation("\x1b[?62;22c"),
            Some(Negotiation::DeviceAttributes)
        );
        assert_eq!(
            parse_negotiation("\x1b[?c"),
            Some(Negotiation::DeviceAttributes)
        );
        assert_eq!(parse_negotiation("\x1b[?u"), None);
        assert_eq!(parse_negotiation("\x1b[99;5u"), None);
        assert!(is_negotiation_prefix("\x1b["));
        assert!(is_negotiation_prefix("\x1b[?62;2"));
        assert!(!is_negotiation_prefix("\x1b[A"));
    }

    /// A terminal whose writes and forwarded input are recorded, after the start-up query.
    fn recorded(
        env: &'static [(&'static str, &'static str)],
    ) -> (Rc<ProcessTerminal>, Rc<RefCell<Vec<String>>>) {
        let log = Rc::new(RefCell::new(Vec::new()));
        let out = log.clone();
        let t = ProcessTerminal::with_output(
            move |k| {
                env.iter()
                    .find(|(n, _)| *n == k)
                    .map(|(_, v)| v.to_string())
            },
            move |s| out.borrow_mut().push(format!("write {s:?}")),
        );
        let input = log.clone();
        t.st.borrow_mut().input_handler = Some(Rc::new(move |d: &[u16]| {
            input
                .borrow_mut()
                .push(format!("input {:?}", String::from_utf16_lossy(d)))
        }));
        t.query_and_enable_kitty_protocol();
        (t, log)
    }

    fn feed(t: &ProcessTerminal, s: &str) {
        let units: Vec<u16> = s.encode_utf16().collect();
        t.buffer_call(|b| b.process(&units));
    }

    #[test]
    fn kitty_reply_then_da1_enables_kitty_only() {
        let (t, log) = recorded(&[]);
        feed(&t, "\x1b[?7u\x1b[?62;22c");
        assert!(t.kitty_protocol_active());
        assert!(!t.modify_other_keys_active());
        // The first DA1 was owed to the keyboard query; the next one is input (the colour query's sentinel).
        feed(&t, "\x1b[?62;22c");
        assert_eq!(
            *log.borrow(),
            [
                r#"write "\u{1b}[>7u\u{1b}[?u\u{1b}]7501;?\u{1b}\\\u{1b}[c""#,
                r#"input "\u{1b}[?62;22c""#
            ]
        );
        let _ = keys::set_kitty_protocol_active(false);
    }

    #[test]
    fn da1_without_kitty_turns_on_modify_other_keys() {
        let (t, log) = recorded(&[("PI_PROGRAM_STATUS", "0")]);
        feed(&t, "\x1b[?62;22c");
        assert!(t.modify_other_keys_active());
        assert_eq!(log.borrow()[0], r#"write "\u{1b}[>7u\u{1b}[?u\u{1b}[c""#);
        assert_eq!(log.borrow()[1], r#"write "\u{1b}[>4;2m""#);
        // Flags 0 later keep it on; a non-zero report turns it off for Kitty.
        feed(&t, "\x1b[?0u");
        assert_eq!(log.borrow().len(), 2);
        feed(&t, "\x1b[?1u");
        assert_eq!(log.borrow()[2], r#"write "\u{1b}[>4;0m""#);
        assert!(t.kitty_protocol_active());
        t.stop();
        assert!(log.borrow().iter().any(|l| l == r#"write "\u{1b}[<u""#));
    }

    #[test]
    fn program_status_reply_before_da1_sends_the_status() {
        let (t, log) = recorded(&[]);
        t.set_program_status(serde_json::json!({ "state": "idle", "app": "pi" }));
        assert_eq!(log.borrow().len(), 1);
        feed(&t, "\x1b]7501;?\x1b\\");
        assert_eq!(
            log.borrow()[1],
            r#"write "\u{1b}]7501;state=idle:app=pi\u{1b}\\""#
        );
    }

    #[test]
    fn escape_timeout_from_env() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |k: &str| {
                pairs
                    .iter()
                    .find(|(n, _)| *n == k)
                    .map(|(_, v)| v.to_string())
            }
        };
        assert_eq!(resolve_escape_timeout_ms(&env(&[])), 10.0);
        assert_eq!(
            resolve_escape_timeout_ms(&env(&[("SSH_TTY", "/dev/ttys1")])),
            100.0
        );
        assert_eq!(
            resolve_escape_timeout_ms(&env(&[("PI_TUI_ESC_TIMEOUT", "25")])),
            25.0
        );
        assert_eq!(
            resolve_escape_timeout_ms(&env(&[("PI_TUI_ESC_TIMEOUT", "-1")])),
            10.0
        );
    }
}
