//! The Rust port of pi-tui's `StdinBuffer` (`packages/tui/src/stdin-buffer.ts`, ADR-015), recorded through
//! `rust/stdin-buffer-wrap/wrap.ts`. Strings are UTF-16 code units, as in JS: text outside escape sequences is
//! emitted one code unit at a time, so an emoji arrives as two lone surrogates. The wrapper's fake clock is a
//! field here: time moves only on `advance`, and the one pending timeout is its due time.

#![forbid(unsafe_code)]

use crate::js;
use crate::utf16::index_of;
use serde_json::Value;

const ESC: u16 = 0x1b;
const DEFAULT_SEQUENCE_TIMEOUT_MS: f64 = 50.0;
const DEFAULT_ESCAPE_TIMEOUT_MS: f64 = 10.0;
const PASTE_START: &[u16] = &[
    ESC,
    b'[' as u16,
    b'2' as u16,
    b'0' as u16,
    b'0' as u16,
    b'~' as u16,
];
const PASTE_END: &[u16] = &[
    ESC,
    b'[' as u16,
    b'2' as u16,
    b'0' as u16,
    b'1' as u16,
    b'~' as u16,
];

fn at(s: &[u16], i: usize) -> u16 {
    s.get(i).copied().unwrap_or(0xffff)
}

fn is_digit(u: u16) -> bool {
    (b'0' as u16..=b'9' as u16).contains(&u)
}

/// The number of ASCII digits at the start of `s`.
fn digits(s: &[u16]) -> usize {
    s.iter().take_while(|&&u| is_digit(u)).count()
}

fn starts(s: &[u16], prefix: &str) -> bool {
    let p: Vec<u16> = prefix.encode_utf16().collect();
    s.starts_with(&p)
}

/// `TERMINAL_REPLY_HEADER_PATTERN`:
/// `/^\x1b(?:\](?:1[01];|4;\d{1,3};|7501;\?)|P>\||_G(?:[a-z]=\d+,)*[a-z]=\d+;)/`.
fn is_reply_header(s: &[u16]) -> bool {
    if starts(s, "\x1b]10;")
        || starts(s, "\x1b]11;")
        || starts(s, "\x1b]7501;?")
        || starts(s, "\x1bP>|")
    {
        return true;
    }
    if starts(s, "\x1b]4;") {
        let n = digits(&s[4..]);
        return (1..=3).contains(&n) && at(s, 4 + n) == b';' as u16;
    }
    if !starts(s, "\x1b_G") {
        return false;
    }
    let mut i = 3;
    loop {
        if !(b'a' as u16..=b'z' as u16).contains(&at(s, i)) || at(s, i + 1) != b'=' as u16 {
            return false;
        }
        let n = digits(&s[(i + 2).min(s.len())..]);
        if n == 0 {
            return false;
        }
        i += 2 + n;
        match at(s, i) {
            u if u == b';' as u16 => return true,
            u if u == b',' as u16 => i += 1,
            _ => return false,
        }
    }
}

fn is_control_string(s: &[u16]) -> bool {
    s.len() >= 2 && s[0] == ESC && b"]P_".iter().any(|&c| s[1] == c as u16)
}

#[derive(PartialEq)]
enum Status {
    Complete,
    Incomplete,
}

fn ends_with_st(s: &[u16]) -> bool {
    s.ends_with(&[ESC, b'\\' as u16])
}

/// `isCompleteSequence` for data that starts with ESC.
fn is_complete_sequence(data: &[u16]) -> Status {
    use Status::*;
    let done = |b: bool| if b { Complete } else { Incomplete };
    if data.len() == 1 {
        return Incomplete;
    }
    match data[1] {
        0x5b if at(data, 2) == b'M' as u16 => done(data.len() >= 6),
        0x5b => is_complete_csi(data),
        0x5d => done(ends_with_st(data) || data.ends_with(&[0x07])),
        0x50 | 0x5f => done(ends_with_st(data)),
        0x4f => done(data.len() >= 3),
        _ => Complete,
    }
}

/// `isCompleteCsiSequence`: a final byte 0x40-0x7E, and for SGR mouse `<digits;digits;digits[Mm]`.
fn is_complete_csi(data: &[u16]) -> Status {
    if data.len() < 3 {
        return Status::Incomplete;
    }
    let payload = &data[2..];
    let last = payload[payload.len() - 1];
    if !(0x40..=0x7e).contains(&last) {
        return Status::Incomplete;
    }
    if payload[0] != b'<' as u16 {
        return Status::Complete;
    }
    let body = &payload[1..payload.len() - 1];
    let parts: Vec<&[u16]> = body.split(|&u| u == b';' as u16).collect();
    let mouse = (last == b'M' as u16 || last == b'm' as u16)
        && parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.iter().all(|&u| is_digit(u)));
    if mouse {
        Status::Complete
    } else {
        Status::Incomplete
    }
}

/// `parseUnmodifiedKittyPrintableCodepoint`: `/^\x1b\[(\d+)(?::\d*)?(?::\d+)?u$/`, codepoint >= 32.
fn kitty_printable(s: &[u16]) -> Option<f64> {
    if !starts(s, "\x1b[") {
        return None;
    }
    let n = digits(&s[2..]);
    let mut i = 2 + n;
    if n == 0 {
        return None;
    }
    if at(s, i) == b':' as u16 {
        i += 1 + digits(&s[i + 1..]);
        if at(s, i) == b':' as u16 {
            let m = digits(&s[i + 1..]);
            if m == 0 {
                return None;
            }
            i += 1 + m;
        }
    }
    if at(s, i) != b'u' as u16 || i + 1 != s.len() {
        return None;
    }
    let cp: f64 = String::from_utf16_lossy(&s[2..2 + n]).parse().ok()?;
    (cp >= 32.0).then_some(cp)
}

/// `extractCompleteSequences`: the complete sequences at the start of `buffer`, and the rest.
fn extract_complete_sequences(buffer: &[u16]) -> (Vec<Vec<u16>>, Vec<u16>) {
    let mut sequences = Vec::new();
    let mut pos = 0;
    while pos < buffer.len() {
        let remaining = &buffer[pos..];
        if remaining[0] != ESC {
            sequences.push(vec![remaining[0]]);
            pos += 1;
            continue;
        }
        let terminal_reply = is_control_string(remaining) && is_reply_header(remaining);
        let mut seq_end = 1;
        while seq_end <= remaining.len() {
            if terminal_reply && seq_end > 2 {
                let c = remaining[seq_end - 1];
                if c == 0x18 || c == 0x1a {
                    // CAN and SUB cancel the string, not subsequent keyboard input.
                    pos += seq_end;
                    break;
                }
                if c == ESC && seq_end < remaining.len() && remaining[seq_end] != b'\\' as u16 {
                    // A new escape sequence aborts an unterminated reply.
                    pos += seq_end - 1;
                    break;
                }
            }
            let candidate = &remaining[..seq_end];
            if is_complete_sequence(candidate) == Status::Complete {
                // WezTerm's Kitty Escape press arrives as a raw ESC before the next sequence.
                if candidate == [ESC, ESC]
                    && b"[]OP_".iter().any(|&c| at(remaining, seq_end) == c as u16)
                {
                    sequences.push(vec![ESC]);
                    pos += 1;
                    break;
                }
                sequences.push(candidate.to_vec());
                pos += seq_end;
                break;
            }
            seq_end += 1;
        }
        if seq_end > remaining.len() {
            return (sequences, remaining.to_vec());
        }
    }
    (sequences, Vec::new())
}

/// JS `Math.max(a, b)`: NaN wins.
fn js_max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.max(b)
    }
}

/// `Number(v)` for the values options and ops carry.
fn to_number(v: &Value) -> f64 {
    match v {
        Value::Null => 0.0,
        Value::Bool(b) => f64::from(u8::from(*b)),
        Value::String(s) if s.trim().is_empty() => 0.0,
        Value::String(s) => s.trim().parse().unwrap_or(f64::NAN),
        _ => js::as_number(v).unwrap_or(f64::NAN),
    }
}

/// A defined value: present and not `undefined`.
fn defined(v: Option<&Value>) -> Option<&Value> {
    v.filter(|v| !js::is_undefined(v))
}

/// `StdinBuffer` with the wrapper's fake clock, collecting the wrapper's events.
pub struct StdinBuffer {
    buffer: Vec<u16>,
    timeout_ms: Value,
    escape_timeout_ms: Value,
    paste_mode: bool,
    paste_buffer: Vec<u16>,
    paste_tail: Vec<u16>,
    pending_kitty: Option<f64>,
    /// The pending timeout's due time on the fake clock.
    timer: Option<f64>,
    now: f64,
    events: Vec<Value>,
}

/// The wrapper's lossless string: the string when well-formed, else its code units.
fn payload(units: &[u16]) -> Value {
    String::from_utf16(units).map_or_else(|_| Value::from(units.to_vec()), Value::from)
}

impl StdinBuffer {
    fn new(options: Option<&Value>) -> Result<StdinBuffer, String> {
        let opt = |k: &str, d: f64| match options {
            Some(Value::Null) => {
                Err("TypeError: Cannot read properties of null (reading 'timeout')".to_string())
            }
            o => Ok(defined(o.and_then(|o| o.get(k)))
                .filter(|v| !v.is_null())
                .cloned()
                .unwrap_or(Value::from(d))),
        };
        Ok(StdinBuffer {
            buffer: Vec::new(),
            timeout_ms: opt("timeout", DEFAULT_SEQUENCE_TIMEOUT_MS)?,
            escape_timeout_ms: opt("escapeTimeout", DEFAULT_ESCAPE_TIMEOUT_MS)?,
            paste_mode: false,
            paste_buffer: Vec::new(),
            paste_tail: Vec::new(),
            pending_kitty: None,
            timer: None,
            now: 0.0,
            events: Vec::new(),
        })
    }

    fn emit(&mut self, name: &str, s: &[u16]) {
        self.events
            .push(Value::from(vec![Value::from(name), payload(s)]));
    }

    /// `process(Buffer.from(bytes))`: a single high byte becomes ESC + (byte - 128), else UTF-8 with U+FFFD.
    pub fn process_bytes(&mut self, bytes: &[u8]) {
        let str: Vec<u16> = match bytes {
            [b] if *b > 127 => vec![ESC, u16::from(b - 128)],
            _ => String::from_utf8_lossy(bytes).encode_utf16().collect(),
        };
        self.process(&str);
    }

    pub fn process(&mut self, str: &[u16]) {
        self.timer = None;
        if str.is_empty() && self.buffer.is_empty() {
            self.emit_data_sequence(&[]);
            return;
        }
        self.buffer.extend_from_slice(str);

        if self.paste_mode {
            // Only the new text is searched, so a large paste is not rescanned per chunk.
            let searched = [self.paste_tail.as_slice(), &self.buffer].concat();
            let end = index_of(&searched, PASTE_END, 0)
                .map(|f| self.paste_buffer.len() - self.paste_tail.len() + f);
            self.paste_buffer.append(&mut self.buffer);
            self.paste_tail =
                searched[searched.len().saturating_sub(PASTE_END.len() - 1)..].to_vec();
            if let Some(end) = end {
                self.finish_paste(end);
            }
            return;
        }

        if let Some(start) = index_of(&self.buffer, PASTE_START, 0) {
            if start > 0 {
                for sequence in extract_complete_sequences(&self.buffer[..start]).0 {
                    self.emit_data_sequence(&sequence);
                }
            }
            self.pending_kitty = None;
            self.paste_buffer = self.buffer.split_off(start + PASTE_START.len());
            self.buffer.clear();
            self.paste_mode = true;
            let tail_start = self.paste_buffer.len().saturating_sub(PASTE_END.len() - 1);
            self.paste_tail = self.paste_buffer[tail_start..].to_vec();
            if let Some(end) = index_of(&self.paste_buffer, PASTE_END, 0) {
                self.finish_paste(end);
            }
            return;
        }

        let (sequences, remainder) = extract_complete_sequences(&self.buffer);
        self.buffer = remainder;
        for sequence in sequences {
            self.emit_data_sequence(&sequence);
        }
        // A recognizable reply header waits for its terminator, with no timeout.
        if !self.buffer.is_empty() && !is_reply_header(&self.buffer) {
            let ms = if self.buffer == [ESC] {
                &self.escape_timeout_ms
            } else {
                &self.timeout_ms
            };
            // Node's setTimeout: a delay outside [1, 2^31 - 1] (or NaN) becomes 1 ms.
            let d = to_number(ms);
            self.timer = Some(
                self.now
                    + if (1.0..=2_147_483_647.0).contains(&d) {
                        d
                    } else {
                        1.0
                    },
            );
        }
    }

    fn finish_paste(&mut self, end: usize) {
        let mut pasted = std::mem::take(&mut self.paste_buffer);
        let remaining = pasted.split_off(end + PASTE_END.len());
        pasted.truncate(end);
        self.paste_mode = false;
        self.paste_tail.clear();
        self.pending_kitty = None;
        self.emit("paste", &pasted);
        if !remaining.is_empty() {
            self.process(&remaining);
        }
    }

    /// The timeout's callback: flush, recovering an Alt key from a flushed control-string prefix.
    fn on_timeout(&mut self) {
        for sequence in self.flush() {
            if sequence.len() > 2 && is_control_string(&sequence) {
                self.emit_data_sequence(&sequence[..2]);
                self.process(&sequence[2..]);
            } else {
                self.emit_data_sequence(&sequence);
            }
        }
    }

    fn emit_data_sequence(&mut self, sequence: &[u16]) {
        let raw = match sequence {
            [u] => Some(f64::from(*u)),
            _ => None,
        };
        if raw.is_some() && raw == self.pending_kitty {
            self.pending_kitty = None;
            return;
        }
        self.pending_kitty = kitty_printable(sequence);
        self.emit("data", sequence);
    }

    pub fn flush(&mut self) -> Vec<Vec<u16>> {
        self.timer = None;
        if self.buffer.is_empty() {
            return Vec::new();
        }
        self.pending_kitty = None;
        vec![std::mem::take(&mut self.buffer)]
    }

    pub fn clear(&mut self) {
        self.timer = None;
        self.buffer.clear();
        self.paste_mode = false;
        self.paste_buffer.clear();
        self.paste_tail.clear();
        self.pending_kitty = None;
    }

    /// Moves the fake clock by `ms`, firing the timeout when it falls due.
    pub fn advance(&mut self, ms: f64) {
        let end = self.now + ms;
        while let Some(due) = self.timer.filter(|&due| due <= end) {
            self.timer = None;
            self.now = due;
            self.on_timeout();
        }
        self.now = js_max(self.now, end);
    }
}

/// `Buffer.from(array)`: each value as a `Uint8Array` element.
fn to_uint8(v: &Value) -> u8 {
    let n = to_number(v);
    if n.is_finite() {
        n.trunc().rem_euclid(256.0) as u8
    } else {
        0
    }
}

/// Port of `stdinBuffer` (`rust/stdin-buffer-wrap/wrap.ts:30`).
pub fn stdin_buffer(
    options: serde_json::Value,
    ops: serde_json::Value,
) -> Result<Vec<serde_json::Value>, String> {
    let options = Some(&options).filter(|o| !js::is_undefined(o));
    let mut b = StdinBuffer::new(options)?;
    // `for (const op of ops)`: a string iterates characters, which carry no op fields.
    let ops = match &ops {
        Value::Array(ops) => ops.as_slice(),
        Value::String(_) => &[],
        _ => return Err("TypeError: ops is not iterable".into()),
    };
    for op in ops {
        if op.is_null() || js::is_undefined(op) {
            return Err("TypeError: Cannot read properties of null (reading 'process')".into());
        }
        if let Some(text) = defined(op.get("process")) {
            let units = js::string_units(text).ok_or("TypeError: process() takes a string")?;
            b.process(&units);
        } else if let Some(bytes) = defined(op.get("bytes")) {
            let bytes: Vec<u8> = bytes
                .as_array()
                .ok_or("TypeError: bytes")?
                .iter()
                .map(to_uint8)
                .collect();
            b.process_bytes(&bytes);
        } else if let Some(ms) = defined(op.get("advance")) {
            b.advance(to_number(ms));
        } else {
            match defined(op.get("call")).and_then(Value::as_str) {
                Some("flush") => {
                    let flushed: Vec<Value> = b.flush().iter().map(|s| payload(s)).collect();
                    b.events.push(serde_json::json!(["flush", flushed]));
                }
                Some("getBuffer") => {
                    let buffered = payload(&b.buffer);
                    b.events.push(serde_json::json!(["getBuffer", buffered]));
                }
                Some("clear" | "destroy") => b.clear(),
                _ => {}
            }
        }
    }
    Ok(b.events)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    fn data(b: &StdinBuffer) -> Vec<Value> {
        b.events.clone()
    }

    #[test]
    fn splits_text_into_code_units_and_waits_for_escape() {
        let mut b = StdinBuffer::new(None).unwrap_or_else(|e| unreachable!("{e}"));
        b.process(&u("a😀\x1b"));
        assert_eq!(b.events.len(), 3);
        assert_eq!(b.events[1], serde_json::json!(["data", [0xd83d]]));
        b.advance(9.0);
        assert_eq!(b.events.len(), 3);
        b.advance(1.0);
        assert_eq!(data(&b)[3], serde_json::json!(["data", "\x1b"]));
    }

    #[test]
    fn paste_end_split_across_chunks() {
        let mut b = StdinBuffer::new(None).unwrap_or_else(|e| unreachable!("{e}"));
        for c in u("\x1b[200~ab\x1b[201~c") {
            b.process(&[c]);
        }
        assert_eq!(
            data(&b),
            vec![
                serde_json::json!(["paste", "ab"]),
                serde_json::json!(["data", "c"])
            ]
        );
    }

    #[test]
    fn headers_and_kitty() {
        assert!(is_reply_header(&u("\x1b_Gi=1,a=22;")));
        assert!(!is_reply_header(&u("\x1b]4;1234;")));
        assert_eq!(kitty_printable(&u("\x1b[97::3u")), Some(97.0));
        assert_eq!(kitty_printable(&u("\x1b[97;1u")), None);
    }
}
