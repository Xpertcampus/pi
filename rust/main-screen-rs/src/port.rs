//! The Rust port of `packages/tui/src/tui-main-screen.ts` (`TuiMainScreen`, the main-screen differential renderer;
//! ADR-015, research/tui.md section 7 step 8), recorded through `rust/main-screen-wrap/wrap.ts`: `doRender` with its
//! full and partial redraws, Kitty image blocks and deletion, the 1 MiB `BoundedTerminalWriter`, hardware cursor
//! placement, the crash log of a line wider than the terminal, the redraw debug log, `beforeTerminalStop`, and
//! `captureRenderState`/`restoreRenderState`. From `TuiBase` (`tui.ts`): the overlay stack, focus and overlay focus
//! restore, `compositeOverlays`, `resolveFakeCursors`, `extractCursorPosition`, `applyLineResets`, `stop`, `renderNow`
//! and the exit restore handler. Scheduling (`requestRender` timers) and `start()` are step 10.
//!
//! The terminal is a recorder: consecutive writes join into one `["write", data, chunks]` event. The file system is
//! a map of the wrapper's temp dir (`<dir>`), with Node's error messages for the failures it can hit. The Kitty image
//! registry is `terminal-image.ts`'s, filled by `register` ops (tui-core-rs assumes it empty).

#![forbid(unsafe_code)]

mod utils;

use std::collections::BTreeMap;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value, json};

use crate::js;
use utils::{extract_segments, normalize_terminal_output, slice, spaces, width_of};

// recorded-literal: the original spells it "\x1b[0m\x1b]8;;\x07" (tui.ts:479)
const SEGMENT_RESET: &str = "\x1b[0m\x1b]8;;\x07";
const CURSOR_MARKER: &str = "\x1b_pi:c\x07";
const FAKE_CURSOR_START: &str = "\x1b_pi:fc\x07";
const FAKE_CURSOR_END: &str = "\x1b_pi:/fc\x07";
const KITTY_PREFIX: &str = "\x1b_G";
// recorded-literal: the original spells it "\x1b]1337;File=" (terminal-image.ts:220)
const ITERM2_PREFIX: &str = "\x1b]1337;File=";
/// `MAX_RENDER_WRITE_CHARS`, in UTF-16 code units.
const MAX_RENDER_WRITE_CHARS: usize = 1024 * 1024;
/// The wrapper's `new Date().toISOString()`.
const NOW_ISO: &str = "2026-11-28T00:00:00.000Z";

type R<T> = Result<T, String>;
type Obj = Map<String, Value>;

/// JS `Math.max` / `Math.min` of two numbers: NaN wins.
fn max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.max(b)
    }
}

fn min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.min(b)
    }
}

fn defined(v: Option<&Value>) -> Option<&Value> {
    v.filter(|v| !js::is_undefined(v))
}

fn num(v: Option<&Value>) -> Option<f64> {
    defined(v).map(|v| js::as_number(v).unwrap_or(f64::NAN))
}

fn int(v: Option<&Value>) -> i64 {
    num(v).unwrap_or(0.0) as i64
}

fn truthy(v: Option<&Value>) -> bool {
    match defined(v) {
        None | Some(Value::Null | Value::Bool(false)) => false,
        Some(Value::String(s)) => !s.is_empty(),
        Some(v) => js::as_number(v).is_none_or(|n| n != 0.0 && !n.is_nan()),
    }
}

fn strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|s| s.as_str().unwrap_or_default().to_string())
                .collect()
        })
        .unwrap_or_default()
}

// ---- terminal-image.ts, shared with terminal-image-state-rs ----

fn is_image_line(line: &str) -> bool {
    line.contains(KITTY_PREFIX) || line.contains(ITERM2_PREFIX)
}

/// The first `,`-separated control `key=<digits>` (`/(?:^|,)key=(\d+)(?:,|$)/`), parsed.
fn control_number(controls: &str, key: &str) -> Option<f64> {
    controls.split(',').find_map(|c| {
        let digits = c.strip_prefix(key)?.strip_prefix('=')?;
        (!digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
            .then(|| digits.parse().ok())
            .flatten()
    })
}

/// `/\x1b_G([^;]*);/`'s group.
fn kitty_controls(line: &str) -> Option<&str> {
    let start = line.find(KITTY_PREFIX)? + 3;
    line[start..]
        .find(';')
        .map(|semi| &line[start..start + semi])
}

static KITTY_SEQUENCE: LazyLock<Regex> = LazyLock::new(|| {
    // INFALLIBLE: a constant pattern.
    Regex::new(r"\x1b_G[^\x1b]*\x1b\\").unwrap()
});
static ITERM2_SEQUENCE: LazyLock<Regex> = LazyLock::new(|| {
    // INFALLIBLE: a constant pattern; JS `\d` without `u` is ASCII.
    Regex::new(r"(?:\x1b\[[0-9]+A)?\x1b\]1337;File=[^\x07]*\x07").unwrap()
});

/// `stripImageSequences`.
fn strip_image_sequences(line: &str) -> String {
    let kitty = KITTY_SEQUENCE.replace_all(line, "");
    ITERM2_SEQUENCE.replace_all(&kitty, "").into_owned()
}

/// `deleteKittyImage`.
fn delete_kitty_image(id: f64) -> String {
    format!("\x1b_Ga=d,d=I,i={},q=2\x1b\\", js::number_to_string(id))
}

/// `registerKittyImageMetadata`'s map (insertion order, at most 1000) and `maxKittyImageRows`.
#[derive(Default)]
struct Registry {
    images: Vec<(Option<f64>, Obj)>,
    max_rows: f64,
}

impl Registry {
    fn register(&mut self, metadata: &Obj) {
        self.max_rows = max(self.max_rows, num(metadata.get("rows")).unwrap_or(f64::NAN));
        let key = defined(metadata.get("imageId")).and_then(js::as_number);
        self.images.retain(|(k, _)| *k != key);
        self.images.push((key, metadata.clone()));
        if self.images.len() > 1000 {
            self.images.remove(0);
        }
    }

    /// A registered image's field, looked up by the controls' `i=`.
    fn field(&self, controls: &str, k: &str) -> Option<f64> {
        let id = control_number(controls, "i")?;
        let (_, meta) = self.images.iter().find(|(key, _)| *key == Some(id))?;
        num(meta.get(k))
    }

    /// `getImageLineExtent` as `(firstRow, lastRow, startCol, endCol)`.
    fn extent(&self, line: &str) -> Option<(f64, f64, f64, f64)> {
        if let Some(kitty_start) = line.find(KITTY_PREFIX) {
            let controls = kitty_controls(line).unwrap_or("");
            let columns = control_number(controls, "c").or_else(|| self.field(controls, "columns"));
            let rows = kitty_controls(line).map_or(1.0, |c| {
                control_number(c, "r")
                    .filter(|&r| r > 0.0)
                    .or_else(|| self.field(c, "rows"))
                    .unwrap_or(1.0)
            });
            let start_col = width_of(&line[..kitty_start]);
            return Some((
                0.0,
                rows - 1.0,
                start_col,
                start_col + columns.unwrap_or(f64::INFINITY),
            ));
        }
        let iterm2_start = line.find(ITERM2_PREFIX)?;
        let before = &line[..iterm2_start];
        let digits = before.strip_suffix('A').map_or(0, |b| {
            b.bytes().rev().take_while(u8::is_ascii_digit).count()
        });
        let move_up =
            (digits > 0 && before[..before.len() - 1 - digits].ends_with("\x1b[")).then(|| {
                (
                    before.len() - 3 - digits,
                    &before[before.len() - 1 - digits..before.len() - 1],
                )
            });
        let rest = &line[iterm2_start..];
        let width = rest.match_indices("width=").find_map(|(w, _)| {
            if w == 0 || !matches!(rest.as_bytes()[w - 1], b';' | b'=') {
                return None;
            }
            let tail = &rest[w + 6..];
            let n = tail.bytes().take_while(u8::is_ascii_digit).count();
            (n > 0 && matches!(tail.as_bytes().get(n), Some(b';' | b':')))
                .then(|| tail[..n].parse::<f64>().ok())
                .flatten()
        });
        let start_col = width_of(move_up.map_or(before, |(esc, _)| &before[..esc]));
        let first_row = move_up.map_or(0.0, |(_, d)| -d.parse::<f64>().unwrap_or(f64::NAN));
        Some((
            first_row,
            0.0,
            start_col,
            start_col + width.unwrap_or(f64::INFINITY),
        ))
    }
}

// ---- tui-main-screen.ts module functions ----

/// `OSC133_ZONE_PREFIX` (`/^(?:\x1b\]133;[ABC](?:\x07|\x1b\\))+/`) removed.
fn strip_osc133(mut line: &str) -> &str {
    while let Some(rest) = line.strip_prefix("\x1b]133;") {
        let Some(rest) = rest.strip_prefix(['A', 'B', 'C']) else {
            break;
        };
        match rest
            .strip_prefix('\x07')
            .or_else(|| rest.strip_prefix("\x1b\\"))
        {
            Some(rest) => line = rest,
            None => break,
        }
    }
    line
}

/// JS `Number(string)` for the header values: trimmed decimal, `0x`/`0o`/`0b` integers, `""` is 0.
fn js_number(s: &str) -> f64 {
    let s = s.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
    if s.is_empty() {
        return 0.0;
    }
    for (prefix, radix) in [
        ("0x", 16),
        ("0X", 16),
        ("0o", 8),
        ("0O", 8),
        ("0b", 2),
        ("0B", 2),
    ] {
        if let Some(digits) = s.strip_prefix(prefix) {
            return u64::from_str_radix(digits, radix).map_or(f64::NAN, |v| v as f64);
        }
    }
    let unsigned = s.strip_prefix(['+', '-']).unwrap_or(s);
    if unsigned == "Infinity" {
        return if s.starts_with('-') {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        };
    }
    if !unsigned
        .bytes()
        .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'e' | b'E' | b'+' | b'-'))
    {
        return f64::NAN;
    }
    s.parse().unwrap_or(f64::NAN)
}

/// `parseKittyImageHeader`: `(ids, rows)`.
fn parse_kitty_image_header(line: &str) -> Option<(Vec<f64>, f64)> {
    let params = kitty_controls(line)?;
    let mut ids = Vec::new();
    let mut rows = 1.0;
    for param in params.split(',') {
        let mut kv = param.splitn(3, '=');
        let key = kv.next().unwrap_or("");
        let Some(value) = kv.next() else { continue };
        let v = js_number(value);
        if v.fract() != 0.0 || !v.is_finite() || v <= 0.0 || v > f64::from(u32::MAX) {
            continue;
        }
        match key {
            "i" => ids.push(v),
            "r" => rows = v,
            _ => {}
        }
    }
    Some((ids, rows))
}

fn kitty_ids(line: &str) -> Vec<f64> {
    parse_kitty_image_header(line).map_or_else(Vec::new, |(ids, _)| ids)
}

/// `getKittyImageReservedRows`.
fn reserved_rows(lines: &[String], index: usize, max_index: i64) -> i64 {
    let rows = lines
        .get(index)
        .and_then(|l| parse_kitty_image_header(l))
        .map_or(1.0, |(_, r)| r);
    if rows <= 1.0 {
        return 1;
    }
    let max_rows = (rows as i64)
        .min(max_index - index as i64 + 1)
        .min((lines.len() - index) as i64);
    let mut reserved = 1;
    while reserved < max_rows {
        let line = &lines[index + reserved as usize];
        if is_image_line(line) || width_of(line) > 0.0 {
            break;
        }
        reserved += 1;
    }
    reserved
}

/// `collectKittyImageIds`: a `Set`, in insertion order.
fn collect_kitty_ids(lines: &[String]) -> Vec<f64> {
    let mut ids = Vec::new();
    for id in lines.iter().flat_map(|l| kitty_ids(l)) {
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    ids
}

/// `computeLineDiff`.
fn line_diff(target: i64, hardware_row: i64, prev_viewport_top: i64, viewport_top: i64) -> i64 {
    (target - viewport_top) - (hardware_row - prev_viewport_top)
}

fn move_by(diff: i64) -> String {
    match diff {
        d if d > 0 => format!("\x1b[{d}B"),
        d if d < 0 => format!("\x1b[{}A", -d),
        _ => String::new(),
    }
}

// ---- tui.ts module functions, shared with tui-core-rs ----

/// Port of `compositeTuiLine` (`packages/tui/src/tui.ts:482`), shared with tui-core-rs.
fn composite_tui_line(
    base: &str,
    overlay: &str,
    start: f64,
    overlay_width: f64,
    total: f64,
) -> R<String> {
    if is_image_line(base) {
        return Ok(base.to_string());
    }
    let after_start = start + overlay_width;
    let (before, before_width, after, after_width) =
        extract_segments(base, start, after_start, total - after_start, true);
    let (text, width) = slice(overlay, 0.0, overlay_width, true);
    let before_pad = max(0.0, start - before_width);
    let overlay_pad = max(0.0, overlay_width - width);
    let actual_before = max(start, before_width);
    let actual_overlay = max(overlay_width, width);
    let after_pad = max(
        0.0,
        max(0.0, total - actual_before - actual_overlay) - after_width,
    );
    let result = format!(
        "{before}{}{SEGMENT_RESET}{text}{}{SEGMENT_RESET}{after}{}",
        spaces(before_pad)?,
        spaces(overlay_pad)?,
        spaces(after_pad)?
    );
    Ok(if width_of(&result) <= total {
        result
    } else {
        slice(&result, 0.0, total, true).0
    })
}

/// `FOCUSED_FAKE_CURSOR` (`/(CURSOR_MARKER)FAKE_CURSOR_START(.*?)(?:FAKE_CURSOR_END|$)/s`) replaced by `$1$2`,
/// shared with tui-core-rs.
fn drop_focused_fake_cursor(line: &str) -> String {
    let opener = format!("{CURSOR_MARKER}{FAKE_CURSOR_START}");
    let Some(at) = line.find(&opener) else {
        return line.to_string();
    };
    let text_start = at + opener.len();
    let (text_end, end) = line[text_start..]
        .find(FAKE_CURSOR_END)
        .map_or((line.len(), line.len()), |i| {
            (text_start + i, text_start + i + FAKE_CURSOR_END.len())
        });
    format!(
        "{}{CURSOR_MARKER}{}{}",
        &line[..at],
        &line[text_start..text_end],
        &line[end..]
    )
}

/// `parseSizeValue`: a number, or `<digits>[.<digits>]%` of `reference`. Shared with tui-core-rs.
fn parse_size_value(value: Option<&Value>, reference: f64) -> Option<f64> {
    match defined(value)? {
        Value::String(s) => percent(s).map(|p| (reference * p / 100.0).floor()),
        v => Some(js::as_number(v).unwrap_or(f64::NAN)),
    }
}

/// The number of `/^(\d+(?:\.\d+)?)%$/`.
fn percent(s: &str) -> Option<f64> {
    let n = s.strip_suffix('%')?;
    let (int, frac) = n.split_once('.').unwrap_or((n, "1"));
    let digits = |d: &str| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit());
    (digits(int) && digits(frac))
        .then(|| n.parse().ok())
        .flatten()
}

fn anchor_row(anchor: &str, height: f64, avail: f64, margin_top: f64) -> f64 {
    match anchor {
        "top-left" | "top-center" | "top-right" => margin_top,
        "bottom-left" | "bottom-center" | "bottom-right" => margin_top + avail - height,
        _ => margin_top + ((avail - height) / 2.0).floor(),
    }
}

fn anchor_col(anchor: &str, width: f64, avail: f64, margin_left: f64) -> f64 {
    match anchor {
        "top-left" | "left-center" | "bottom-left" => margin_left,
        "top-right" | "right-center" | "bottom-right" => margin_left + avail - width,
        _ => margin_left + ((avail - width) / 2.0).floor(),
    }
}

/// `resolveOverlayLayout`: `(width, row, col, maxHeight)`. Shared with tui-core-rs.
fn resolve_overlay_layout(
    opt: &Obj,
    overlay_height: f64,
    term_width: f64,
    term_height: f64,
) -> (f64, f64, f64, Option<f64>) {
    let margin = defined(opt.get("margin"));
    let side = |k: &str| {
        max(
            0.0,
            match margin {
                Some(Value::Object(m)) => num(m.get(k)).unwrap_or(0.0),
                Some(v) => js::as_number(v).unwrap_or(0.0),
                None => 0.0,
            },
        )
    };
    let (top, right, bottom, left) = (side("top"), side("right"), side("bottom"), side("left"));
    let avail_width = max(1.0, term_width - left - right);
    let avail_height = max(1.0, term_height - top - bottom);

    let mut width =
        parse_size_value(opt.get("width"), term_width).unwrap_or_else(|| min(80.0, avail_width));
    if let Some(min_width) = num(opt.get("minWidth")) {
        width = max(width, min_width);
    }
    width = max(1.0, min(width, avail_width));
    let max_height =
        parse_size_value(opt.get("maxHeight"), term_height).map(|h| max(1.0, min(h, avail_height)));
    let effective_height = max_height.map_or(overlay_height, |h| min(overlay_height, h));

    let anchor = defined(opt.get("anchor"))
        .and_then(Value::as_str)
        .unwrap_or("center");
    let mut row = match defined(opt.get("row")) {
        Some(Value::String(s)) => match percent(s) {
            Some(p) => top + (max(0.0, avail_height - effective_height) * (p / 100.0)).floor(),
            None => anchor_row("center", effective_height, avail_height, top),
        },
        Some(v) => js::as_number(v).unwrap_or(f64::NAN),
        None => anchor_row(anchor, effective_height, avail_height, top),
    };
    let mut col = match defined(opt.get("col")) {
        Some(Value::String(s)) => match percent(s) {
            Some(p) => left + (max(0.0, avail_width - width) * (p / 100.0)).floor(),
            None => anchor_col("center", width, avail_width, left),
        },
        Some(v) => js::as_number(v).unwrap_or(f64::NAN),
        None => anchor_col(anchor, width, avail_width, left),
    };
    if let Some(dy) = num(opt.get("offsetY")) {
        row += dy;
    }
    if let Some(dx) = num(opt.get("offsetX")) {
        col += dx;
    }
    row = max(top, min(row, term_height - bottom - effective_height));
    col = max(left, min(col, term_width - right - width));
    (width, row, col, max_height)
}

// ---- the fake terminal, the temp dir, the 1 MiB writer ----

/// The terminal calls of the current op.
#[derive(Default)]
struct Term {
    events: Vec<Value>,
}

impl Term {
    fn write(&mut self, data: &str) {
        if let Some(Value::Array(last)) = self.events.last_mut()
            && last.first().and_then(Value::as_str) == Some("write")
            && let [_, Value::String(s), count] = last.as_mut_slice()
        {
            s.push_str(data);
            *count = json!(count.as_u64().unwrap_or(0) + 1);
            return;
        }
        self.events.push(json!(["write", data, 1]));
    }

    fn call(&mut self, name: &str) {
        self.events.push(json!([name]));
    }
}

/// `BoundedTerminalWriter`: chunks of at most 1 MiB UTF-16 code units, never splitting a surrogate pair.
#[derive(Default)]
struct Writer {
    buffer: String,
    units: usize,
}

impl Writer {
    fn append(&mut self, term: &mut Term, value: &str) {
        for c in value.chars() {
            if self.units + c.len_utf16() > MAX_RENDER_WRITE_CHARS {
                self.flush(term);
            }
            self.buffer.push(c);
            self.units += c.len_utf16();
            if self.units == MAX_RENDER_WRITE_CHARS {
                self.flush(term);
            }
        }
    }

    fn flush(&mut self, term: &mut Term) {
        if !self.buffer.is_empty() {
            term.write(&self.buffer);
            self.buffer.clear();
            self.units = 0;
        }
    }
}

/// The wrapper's temp dir: paths relative to `<dir>`, `None` for a directory.
#[derive(Default)]
struct Fs {
    entries: BTreeMap<String, Option<String>>,
}

impl Fs {
    /// `mkdirSync(path, { recursive: true })`.
    fn mkdir(&mut self, rel: &str) -> R<()> {
        let parts: Vec<&str> = rel.split('/').collect();
        for i in 1..=parts.len() {
            let prefix = parts[..i].join("/");
            if let Some(Some(_)) = self.entries.get(&prefix) {
                let code = if i == parts.len() {
                    "EEXIST: file already exists"
                } else {
                    "ENOTDIR: not a directory"
                };
                return Err(format!("{code}, mkdir '<dir>/{rel}'"));
            }
        }
        for i in 1..=parts.len() {
            self.entries.entry(parts[..i].join("/")).or_insert(None);
        }
        Ok(())
    }

    /// `writeFileSync` (`append` false) or `appendFileSync` into an existing directory.
    fn write(&mut self, rel: &str, data: &str, append: bool) -> R<()> {
        match self.entries.get_mut(rel) {
            Some(None) => Err(format!(
                "EISDIR: illegal operation on a directory, open '<dir>/{rel}'"
            )),
            Some(Some(old)) if append => {
                old.push_str(data);
                Ok(())
            }
            _ => {
                self.entries.insert(rel.to_string(), Some(data.to_string()));
                Ok(())
            }
        }
    }

    /// The wrapper's listing: depth first, names sorted.
    fn listing(&self) -> Value {
        let mut paths: Vec<(&String, &Option<String>)> = self.entries.iter().collect();
        paths.sort_by(|a, b| a.0.split('/').cmp(b.0.split('/')));
        let mut files = Obj::new();
        for (p, content) in paths {
            match content {
                None => files.insert(format!("{p}/"), Value::Null),
                Some(c) => files.insert(p.clone(), json!(c)),
            };
        }
        Value::Object(files)
    }
}

// ---- components, overlays and the renderer ----

enum Kind {
    Leaf {
        lines: Vec<String>,
        focused_lines: Option<Vec<String>>,
        repeat: usize,
    },
    Container(Vec<usize>),
}

struct Comp {
    kind: Kind,
    /// `Some` for `Focusable` components.
    focused: Option<bool>,
}

struct Entry {
    component: usize,
    options: Obj,
    pre_focus: Option<usize>,
    hidden: bool,
    focus_order: u64,
}

#[derive(Clone, Copy, PartialEq)]
enum Resume {
    RestoreOverlay,
    FocusTarget(Option<usize>),
}

#[derive(Clone, Copy, PartialEq)]
enum Restore {
    Inactive,
    Eligible(usize),
    Blocked {
        overlay: usize,
        blocked_by: usize,
        resume: Resume,
    },
}

impl Restore {
    fn overlay(self) -> Option<usize> {
        match self {
            Restore::Inactive => None,
            Restore::Eligible(o) | Restore::Blocked { overlay: o, .. } => Some(o),
        }
    }
}

/// `TuiMainScreenRenderState` and the Kitty ids of `previousLines`.
#[derive(Default)]
struct Screen {
    previous_lines: Vec<String>,
    previous_kitty_ids: Vec<f64>,
    previous_width: i64,
    previous_height: i64,
    cursor_row: i64,
    hardware_cursor_row: i64,
    max_lines_rendered: i64,
    previous_viewport_top: i64,
}

struct World {
    comps: Vec<Comp>,
    roots: Vec<usize>,
    cols: f64,
    rows: f64,
    show_hardware_cursor: bool,
    clear_on_shrink: bool,
    stopped: bool,
    full_redraw_count: u64,
    focused: Option<usize>,
    /// Every overlay entry ever shown, by handle index; `stack` holds those still on the overlay stack.
    entries: Vec<Entry>,
    stack: Vec<usize>,
    focus_order_counter: u64,
    restore: Restore,
    screen: Screen,
    registry: Registry,
    termux: bool,
    debug_redraw: bool,
    log_directory: Option<String>,
    fs: Fs,
    term: Term,
}

impl World {
    fn request_render(&mut self) {
        self.term.events.push(json!(["requestRender", false]));
    }

    /// `hideTerminalCursor`.
    fn hide_terminal_cursor(&mut self) {
        if !self.stopped {
            self.term.call("hideCursor");
        }
    }

    fn build(&mut self, n: &Value) -> usize {
        let id = self.comps.len();
        self.comps.push(Comp {
            kind: Kind::Container(Vec::new()),
            focused: truthy(n.get("focusable")).then_some(false),
        });
        let kind = if let Some(kids) = n.get("children").and_then(Value::as_array) {
            Kind::Container(kids.iter().map(|k| self.build(k)).collect())
        } else {
            Kind::Leaf {
                lines: strings(n.get("lines")),
                focused_lines: n.get("focusedLines").map(|l| strings(Some(l))),
                repeat: num(n.get("repeat")).map_or(1, |r| r as usize),
            }
        };
        self.comps[id].kind = kind;
        id
    }

    fn render(&self, id: usize, width: f64) -> Vec<String> {
        let focused = self.comps[id].focused == Some(true);
        match &self.comps[id].kind {
            Kind::Leaf {
                lines,
                focused_lines,
                repeat,
            } => {
                let w = js::number_to_string(width);
                let lines = focused_lines.as_ref().filter(|_| focused).unwrap_or(lines);
                let once: Vec<String> = lines.iter().map(|l| l.replace("%w", &w)).collect();
                (0..*repeat).flat_map(|_| once.iter().cloned()).collect()
            }
            Kind::Container(children) => children
                .iter()
                .flat_map(|&c| self.render(c, width))
                .collect(),
        }
    }

    fn render_roots(&self, width: f64) -> Vec<String> {
        self.roots
            .iter()
            .flat_map(|&r| self.render(r, width))
            .collect()
    }

    // ---- overlay focus, shared with tui-core-rs ----

    fn contains_component(&self, root: usize, target: usize) -> bool {
        root == target
            || match &self.comps[root].kind {
                Kind::Container(children) => {
                    children.iter().any(|&c| self.contains_component(c, target))
                }
                Kind::Leaf { .. } => false,
            }
    }

    fn is_component_mounted(&self, c: usize) -> bool {
        self.roots.iter().any(|&r| self.contains_component(r, c))
    }

    fn non_capturing(&self, e: usize) -> bool {
        truthy(self.entries[e].options.get("nonCapturing"))
    }

    /// `isOverlayVisible`; `visible` is the smallest terminal size the overlay shows at.
    fn is_overlay_visible(&self, e: usize) -> bool {
        let entry = &self.entries[e];
        if entry.hidden {
            return false;
        }
        match defined(entry.options.get("visible")).and_then(Value::as_object) {
            Some(v) => {
                self.cols >= num(v.get("cols")).unwrap_or(0.0)
                    && self.rows >= num(v.get("rows")).unwrap_or(0.0)
            }
            None => true,
        }
    }

    fn topmost_visible_overlay(&self) -> Option<usize> {
        let mut topmost: Option<usize> = None;
        for &e in &self.stack {
            if self.non_capturing(e) || !self.is_overlay_visible(e) {
                continue;
            }
            if topmost.is_none_or(|t| self.entries[e].focus_order > self.entries[t].focus_order) {
                topmost = Some(e);
            }
        }
        topmost
    }

    fn find_entry(&self, c: Option<usize>, visible: bool) -> Option<usize> {
        let c = c?;
        self.stack
            .iter()
            .copied()
            .find(|&e| self.entries[e].component == c && (!visible || self.is_overlay_visible(e)))
    }

    fn visible_restore(&self) -> Restore {
        match self.restore.overlay() {
            Some(o) if !self.stack.contains(&o) || !self.is_overlay_visible(o) => Restore::Inactive,
            _ => self.restore,
        }
    }

    fn clear_restore_for(&mut self, e: usize) {
        if self.restore.overlay() == Some(e) {
            self.restore = Restore::Inactive;
        }
    }

    fn resolve_blocked_resume(&mut self, overlay: usize, resume: Resume) -> Option<usize> {
        match resume {
            Resume::RestoreOverlay => Some(self.entries[overlay].component),
            Resume::FocusTarget(t) => {
                self.restore = Restore::Inactive;
                t
            }
        }
    }

    fn is_overlay_focus_ancestor(&self, e: usize, c: usize) -> bool {
        let mut visited = Vec::new();
        let mut current = self.entries[e].pre_focus;
        while let Some(cur) = current.filter(|cur| !visited.contains(cur)) {
            visited.push(cur);
            if cur == c {
                return true;
            }
            current = self
                .find_entry(Some(cur), false)
                .and_then(|o| self.entries[o].pre_focus);
        }
        false
    }

    fn retarget_pre_focus(&mut self, removed: usize) {
        let (component, pre_focus) = (
            self.entries[removed].component,
            self.entries[removed].pre_focus,
        );
        for &e in &self.stack {
            if e != removed && self.entries[e].pre_focus == Some(component) {
                self.entries[e].pre_focus = pre_focus;
            }
        }
    }

    /// `setFocus` (`setFocusInternal` with the `"clear"` restore policy).
    fn set_focus(&mut self, component: Option<usize>) {
        let previous = self.focused;
        let mut next = component;
        let previous_overlay = self.find_entry(previous, true);
        let next_is_overlay = self.find_entry(next, false).is_some();
        let restore = self.visible_restore();
        match (next, restore) {
            (Some(n), _) if !next_is_overlay => match restore {
                Restore::Blocked {
                    overlay,
                    blocked_by,
                    resume,
                } if Some(blocked_by) == previous => {
                    if matches!(resume, Resume::FocusTarget(_))
                        || !self.is_component_mounted(blocked_by)
                    {
                        next = self.resolve_blocked_resume(overlay, resume);
                    } else {
                        self.restore = Restore::Blocked {
                            overlay,
                            blocked_by: n,
                            resume,
                        };
                    }
                }
                _ => {
                    if let Some(p) = previous_overlay
                        && restore.overlay() == Some(p)
                        && !self.is_overlay_focus_ancestor(p, n)
                    {
                        self.restore = Restore::Blocked {
                            overlay: p,
                            blocked_by: n,
                            resume: Resume::RestoreOverlay,
                        };
                    }
                }
            },
            (
                None,
                Restore::Blocked {
                    overlay,
                    blocked_by,
                    resume,
                },
            ) if Some(blocked_by) == previous => {
                next = self.resolve_blocked_resume(overlay, resume);
            }
            (None, _) => self.restore = Restore::Inactive,
            _ => {}
        }
        if let Some(p) = self.focused
            && self.comps[p].focused.is_some()
        {
            self.comps[p].focused = Some(false);
        }
        self.focused = next;
        if let Some(n) = next
            && self.comps[n].focused.is_some()
        {
            self.comps[n].focused = Some(true);
        }
        if let Some(e) = self.find_entry(next, true) {
            self.restore = Restore::Eligible(e);
        }
    }

    fn show_overlay(&mut self, component: usize, options: Obj) {
        self.focus_order_counter += 1;
        let e = self.entries.len();
        self.entries.push(Entry {
            component,
            options,
            pre_focus: self.focused,
            hidden: false,
            focus_order: self.focus_order_counter,
        });
        self.stack.push(e);
        if !self.non_capturing(e) && self.is_overlay_visible(e) {
            self.set_focus(Some(component));
        }
        self.hide_terminal_cursor();
        self.request_render();
    }

    /// Takes entry `e` off the stack (`hide` and `hideOverlay`).
    fn remove_overlay(&mut self, e: usize, index: usize) {
        self.clear_restore_for(e);
        self.retarget_pre_focus(e);
        self.stack.remove(index);
        let Entry {
            component,
            pre_focus,
            ..
        } = self.entries[e];
        if self.focused == Some(component) {
            let top = self.topmost_visible_overlay();
            self.set_focus(top.map(|t| self.entries[t].component).or(pre_focus));
        }
        if self.stack.is_empty() {
            self.hide_terminal_cursor();
        }
        self.request_render();
    }

    fn set_hidden(&mut self, e: usize, hidden: bool) {
        if self.entries[e].hidden == hidden {
            return;
        }
        self.entries[e].hidden = hidden;
        let component = self.entries[e].component;
        if hidden {
            self.clear_restore_for(e);
            if self.focused == Some(component) {
                let top = self.topmost_visible_overlay();
                let pre_focus = self.entries[e].pre_focus;
                self.set_focus(top.map(|t| self.entries[t].component).or(pre_focus));
            }
        } else if !self.non_capturing(e) && self.is_overlay_visible(e) {
            self.focus_order_counter += 1;
            self.entries[e].focus_order = self.focus_order_counter;
            self.set_focus(Some(component));
        }
        self.request_render();
    }

    fn focus_overlay(&mut self, e: usize) {
        if !self.stack.contains(&e) || !self.is_overlay_visible(e) {
            return;
        }
        self.focus_order_counter += 1;
        self.entries[e].focus_order = self.focus_order_counter;
        self.set_focus(Some(self.entries[e].component));
        self.request_render();
    }

    /// `unfocus`; `target` is `Some` when called with options.
    fn unfocus(&mut self, e: usize, target: Option<Option<usize>>) {
        let component = self.entries[e].component;
        let is_focused = self.focused == Some(component);
        let restore = self.restore;
        if !is_focused && restore.overlay() != Some(e) {
            return;
        }
        if let Restore::Blocked {
            overlay,
            blocked_by,
            ..
        } = restore
            && overlay == e
            && self.focused == Some(blocked_by)
        {
            self.restore = match target {
                Some(t) => Restore::Blocked {
                    overlay: e,
                    blocked_by,
                    resume: Resume::FocusTarget(t),
                },
                None => Restore::Inactive,
            };
            self.request_render();
            return;
        }
        self.clear_restore_for(e);
        if is_focused || target.is_some() {
            let top = self.topmost_visible_overlay();
            let fallback = match top {
                Some(t) if t != e => Some(self.entries[t].component),
                _ => self.entries[e].pre_focus,
            };
            self.set_focus(target.unwrap_or(fallback));
        }
        self.request_render();
    }

    // ---- the frame pipeline, shared with tui-core-rs ----

    /// `resolveFakeCursors`.
    fn resolve_fake_cursors(&self, lines: Vec<String>) -> Vec<String> {
        lines
            .into_iter()
            .map(|line| {
                if !line.contains(FAKE_CURSOR_START) {
                    return line;
                }
                let resolved = if self.show_hardware_cursor {
                    drop_focused_fake_cursor(&line)
                } else {
                    line
                };
                resolved
                    .replace(FAKE_CURSOR_START, "\x1b[7m")
                    .replace(FAKE_CURSOR_END, "\x1b[27m")
            })
            .collect()
    }

    /// `compositeOverlays`, with `hideImagesUnderOverlay` over the Kitty registry.
    fn composite_overlays(
        &self,
        lines: Vec<String>,
        term_width: f64,
        term_height: f64,
    ) -> R<Vec<String>> {
        let mut result = lines;
        let mut visible: Vec<usize> = self
            .stack
            .iter()
            .copied()
            .filter(|&e| self.is_overlay_visible(e))
            .collect();
        visible.sort_by_key(|&e| self.entries[e].focus_order);
        let mut rendered = Vec::new();
        let mut min_lines_needed = result.len() as f64;
        for e in visible {
            let options = &self.entries[e].options;
            let (width, _, _, max_height) =
                resolve_overlay_layout(options, 0.0, term_width, term_height);
            let lines = self.render(self.entries[e].component, width);
            let mut overlay_lines = self.resolve_fake_cursors(lines);
            if let Some(h) = max_height
                && overlay_lines.len() as f64 > h
            {
                overlay_lines.truncate(h.max(0.0) as usize);
            }
            let height = overlay_lines.len() as f64;
            let (_, row, col, _) = resolve_overlay_layout(options, height, term_width, term_height);
            min_lines_needed = max(min_lines_needed, row + height);
            rendered.push((overlay_lines, row, col, width));
        }
        let working_height = max(max(result.len() as f64, term_height), min_lines_needed);
        while (result.len() as f64) < working_height {
            result.push(String::new());
        }
        let viewport_start = max(0.0, working_height - term_height);
        // JS reads `lines[fractionalIndex]` as undefined, and the line helpers then throw on it.
        let line_at = |lines: &[String], i: f64| -> R<usize> {
            if i.fract() == 0.0 && (i as usize) < lines.len() {
                Ok(i as usize)
            } else {
                Err("TypeError: Cannot read properties of undefined".into())
            }
        };
        for (overlay_lines, row, col, w) in &rendered {
            let height = overlay_lines.len() as f64;
            if height != 0.0 {
                let mut index = max(0.0, viewport_start - self.registry.max_rows);
                while index < result.len() as f64 {
                    let i = line_at(&result, index)?;
                    if let Some((first, last, start_col, end_col)) =
                        self.registry.extent(&result[i])
                    {
                        let first_row = index + first - viewport_start;
                        let last_row = index + last - viewport_start;
                        if first_row < row + height
                            && last_row >= *row
                            && start_col < col + w
                            && end_col > *col
                        {
                            result[i] = strip_image_sequences(&result[i]);
                        }
                    }
                    index += 1.0;
                }
            }
            for (i, line) in overlay_lines.iter().enumerate() {
                let idx = viewport_start + row + i as f64;
                if idx >= 0.0 && idx < result.len() as f64 {
                    let idx = line_at(&result, idx)?;
                    let truncated = if width_of(line) > *w {
                        slice(line, 0.0, *w, true).0
                    } else {
                        line.clone()
                    };
                    result[idx] =
                        composite_tui_line(&result[idx], &truncated, *col, *w, term_width)?;
                }
            }
        }
        Ok(result)
    }

    // ---- TuiMainScreen ----

    fn append(&mut self, out: &mut Writer, value: &str) {
        out.append(&mut self.term, value);
    }

    fn flush(&mut self, out: &mut Writer) {
        out.flush(&mut self.term);
    }

    /// `positionHardwareCursor`.
    fn position_hardware_cursor(&mut self, cursor: Option<(usize, f64)>, total: usize) {
        let Some((row, col)) = cursor.filter(|_| total > 0) else {
            self.term.call("hideCursor");
            return;
        };
        let target_row = (row as i64).min(total as i64 - 1).max(0);
        let target_col = col.max(0.0);
        let buffer = format!(
            "{}\x1b[{}G",
            move_by(target_row - self.screen.hardware_cursor_row),
            js::number_to_string(target_col + 1.0)
        );
        self.term.write(&buffer);
        self.screen.hardware_cursor_row = target_row;
        self.term.call(if self.show_hardware_cursor {
            "showCursor"
        } else {
            "hideCursor"
        });
    }

    /// `logRedraw`: appends to `pi-tui-debug.log` when `PI_TUI_DEBUG_REDRAW` is `1` and there is a log directory.
    fn log_redraw(&mut self, reason: &str, new_len: usize, height: i64) -> R<()> {
        let Some(dir) = self.log_directory.clone().filter(|_| self.debug_redraw) else {
            return Ok(());
        };
        let msg = format!(
            "[{NOW_ISO}] fullRender: {reason} (prev={}, new={new_len}, height={height})\n",
            self.screen.previous_lines.len()
        );
        self.fs.mkdir(&dir)?;
        self.fs
            .write(&format!("{dir}/pi-tui-debug.log"), &msg, true)
    }

    fn delete_kitty_images(ids: &[f64]) -> String {
        ids.iter().map(|&id| delete_kitty_image(id)).collect()
    }

    /// `expandChangedRangeForKittyImages`.
    fn expand_for_kitty_images(&self, first: i64, last: i64, new_lines: &[String]) -> (i64, i64) {
        let (mut ef, mut el) = (first, last);
        for lines in [&self.screen.previous_lines[..], new_lines] {
            for i in 0..lines.len() {
                if kitty_ids(&lines[i]).is_empty() {
                    continue;
                }
                let ii = i as i64;
                let block_end = ii + reserved_rows(lines, i, lines.len() as i64 - 1) - 1;
                if ii >= first || (ii <= last && block_end >= first) {
                    ef = ef.min(ii);
                    el = el.max(block_end);
                }
            }
        }
        (ef, el)
    }

    /// `deleteChangedKittyImages`.
    fn delete_changed_kitty_images(&self, first: i64, last: i64) -> String {
        if first < 0 || last < first {
            return String::new();
        }
        let prev = &self.screen.previous_lines;
        let max_line = last.min(prev.len() as i64 - 1);
        let mut ids = Vec::new();
        for i in first..=max_line {
            for id in kitty_ids(&prev[i as usize]) {
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
        }
        Self::delete_kitty_images(&ids)
    }

    /// `fullRender`.
    fn full_render(
        &mut self,
        clear: bool,
        new_lines: Vec<String>,
        height: i64,
        width: i64,
        cursor: Option<(usize, f64)>,
    ) {
        self.full_redraw_count += 1;
        let mut out = Writer::default();
        self.append(&mut out, "\x1b[?2026h");
        if clear {
            let deletes = Self::delete_kitty_images(&self.screen.previous_kitty_ids);
            self.append(&mut out, &deletes);
            self.append(&mut out, "\x1b[2J\x1b[H\x1b[3J");
        }
        let mut i = 0;
        while i < new_lines.len() {
            if i > 0 {
                self.append(&mut out, "\r\n");
            }
            let line = &new_lines[i];
            let reserved = if is_image_line(line) {
                reserved_rows(&new_lines, i, new_lines.len() as i64 - 1)
            } else {
                1
            };
            if reserved > 1 && reserved <= height {
                self.append(&mut out, &"\r\n".repeat(reserved as usize - 1));
                self.append(&mut out, &format!("\x1b[{}A", reserved - 1));
                self.append(&mut out, line);
                self.append(&mut out, &format!("\x1b[{}B", reserved - 1));
                i += reserved as usize;
                continue;
            }
            self.append(&mut out, line);
            i += 1;
        }
        self.append(&mut out, "\x1b[?2026l");
        self.flush(&mut out);
        let len = new_lines.len() as i64;
        self.screen.cursor_row = (len - 1).max(0);
        self.screen.hardware_cursor_row = self.screen.cursor_row;
        self.screen.max_lines_rendered = if clear {
            len
        } else {
            self.screen.max_lines_rendered.max(len)
        };
        self.screen.previous_viewport_top = (height.max(len) - height).max(0);
        self.position_hardware_cursor(cursor, new_lines.len());
        self.screen.previous_kitty_ids = collect_kitty_ids(&new_lines);
        self.screen.previous_lines = new_lines;
        self.screen.previous_width = width;
        self.screen.previous_height = height;
    }

    /// `logRedraw(reason)` then `fullRender(true)`.
    fn redraw(
        &mut self,
        reason: &str,
        new_lines: Vec<String>,
        height: i64,
        width: i64,
        cursor: Option<(usize, f64)>,
    ) -> R<()> {
        self.log_redraw(reason, new_lines.len(), height)?;
        self.full_render(true, new_lines, height, width, cursor);
        Ok(())
    }

    /// `stop` and `beforeTerminalStop`.
    fn stop(&mut self, preserve_screen: bool) {
        self.stopped = true;
        let s = &self.screen;
        if !preserve_screen && !s.previous_lines.is_empty() {
            let moves = move_by(s.previous_lines.len() as i64 - s.hardware_cursor_row);
            self.term.write(" ");
            if !moves.is_empty() {
                self.term.write(&moves);
            }
            self.term.write("\r\n");
        }
        self.term.call("showCursor");
        self.term.call("stop");
    }

    /// The width error: the crash log, `stop()`, and the error message.
    fn crash(&mut self, i: usize, new_lines: &[String], width: i64) -> String {
        let dir = self
            .log_directory
            .clone()
            .unwrap_or_else(|| "tmp".to_string());
        let path = format!("<dir>/{dir}/pi-tui-crash.log");
        let line_width = js::number_to_string(width_of(&new_lines[i]));
        let mut data = vec![
            format!("Crash at {NOW_ISO}"),
            format!("Terminal width: {width}"),
            format!("Line {i} visible width: {line_width}"),
            String::new(),
            "=== All rendered lines ===".to_string(),
        ];
        for (idx, l) in new_lines.iter().enumerate() {
            data.push(format!(
                "[{idx}] (w={}) {l}",
                js::number_to_string(width_of(l))
            ));
        }
        data.push(String::new());
        let written = self.fs.mkdir(&dir).and_then(|()| {
            self.fs
                .write(&format!("{dir}/pi-tui-crash.log"), &data.join("\n"), false)
        });
        let status = match written {
            Ok(()) => format!("Debug log written to: {path}"),
            Err(e) => format!("Could not write debug log to {path}: {e}"),
        };
        self.stop(false);
        [
            format!("Rendered line {i} exceeds terminal width ({line_width} > {width})."),
            String::new(),
            "This is likely caused by a custom TUI component not truncating its output.".into(),
            "Use visibleWidth() to measure and truncateToWidth() to truncate lines.".into(),
            String::new(),
            status,
        ]
        .join("\n")
    }

    /// `doRender`.
    fn do_render(&mut self) -> R<()> {
        if self.stopped {
            return Ok(());
        }
        let (width, height) = (self.cols as i64, self.rows as i64);
        let s = &self.screen;
        let width_changed = s.previous_width != 0 && s.previous_width != width;
        let height_changed = s.previous_height != 0 && s.previous_height != height;
        let previous_buffer_length = if s.previous_height > 0 {
            s.previous_viewport_top + s.previous_height
        } else {
            height
        };
        let mut prev_viewport_top = if height_changed {
            (previous_buffer_length - height).max(0)
        } else {
            s.previous_viewport_top
        };
        let mut viewport_top = prev_viewport_top;
        let mut hardware_row = s.hardware_cursor_row;

        let rendered = self
            .render_roots(self.cols)
            .iter()
            .map(|l| strip_osc133(l).to_string())
            .collect();
        let mut lines = self.resolve_fake_cursors(rendered);
        if !self.stack.is_empty() {
            lines = self.composite_overlays(lines, self.cols, self.rows)?;
        }
        let cursor = extract_cursor_position(&mut lines, self.rows);
        let new_lines = apply_line_resets(lines);
        let new_len = new_lines.len() as i64;
        let prev_len = self.screen.previous_lines.len() as i64;

        if prev_len == 0 && !width_changed && !height_changed {
            self.log_redraw("first render", new_lines.len(), height)?;
            self.full_render(false, new_lines, height, width, cursor);
            return Ok(());
        }
        if width_changed {
            let reason = format!(
                "terminal width changed ({} -> {width})",
                self.screen.previous_width
            );
            return self.redraw(&reason, new_lines, height, width, cursor);
        }
        if height_changed && !self.termux {
            let reason = format!(
                "terminal height changed ({} -> {height})",
                self.screen.previous_height
            );
            return self.redraw(&reason, new_lines, height, width, cursor);
        }
        if self.clear_on_shrink && new_len < self.screen.max_lines_rendered && self.stack.is_empty()
        {
            let reason = format!(
                "clearOnShrink (maxLinesRendered={})",
                self.screen.max_lines_rendered
            );
            return self.redraw(&reason, new_lines, height, width, cursor);
        }

        let (mut first, mut last) = (-1_i64, -1_i64);
        let prev = &self.screen.previous_lines;
        for i in 0..new_lines.len().max(prev.len()) {
            let old = prev.get(i).map_or("", String::as_str);
            let new = new_lines.get(i).map_or("", String::as_str);
            if old != new {
                if first == -1 {
                    first = i as i64;
                }
                last = i as i64;
            }
        }
        let appended = new_len > prev_len;
        if appended {
            if first == -1 {
                first = prev_len;
            }
            last = new_len - 1;
        }
        if first != -1 {
            (first, last) = self.expand_for_kitty_images(first, last, &new_lines);
        }
        let append_start = appended && first == prev_len && first > 0;

        if first == -1 {
            self.position_hardware_cursor(cursor, new_lines.len());
            self.screen.previous_viewport_top = prev_viewport_top;
            self.screen.previous_height = height;
            return Ok(());
        }

        if first >= new_len {
            if prev_len > new_len {
                let mut out = Writer::default();
                self.append(&mut out, "\x1b[?2026h");
                let deletes = self.delete_changed_kitty_images(first, last);
                self.append(&mut out, &deletes);
                let target_row = (new_len - 1).max(0);
                if target_row < prev_viewport_top {
                    let reason = format!(
                        "deleted lines moved viewport up ({target_row} < {prev_viewport_top})"
                    );
                    return self.redraw(&reason, new_lines, height, width, cursor);
                }
                let diff = line_diff(target_row, hardware_row, prev_viewport_top, viewport_top);
                self.append(&mut out, &move_by(diff));
                self.append(&mut out, "\r");
                let extra = prev_len - new_len;
                if extra > height {
                    let reason = format!("extraLines > height ({extra} > {height})");
                    return self.redraw(&reason, new_lines, height, width, cursor);
                }
                let clear_start = i64::from(new_len != 0);
                if extra > 0 && clear_start > 0 {
                    self.append(&mut out, &format!("\x1b[{clear_start}B"));
                }
                for i in 0..extra {
                    self.append(&mut out, "\r\x1b[2K");
                    if i < extra - 1 {
                        self.append(&mut out, "\x1b[1B");
                    }
                }
                let move_back = (extra - 1 + clear_start).max(0);
                if move_back > 0 {
                    self.append(&mut out, &format!("\x1b[{move_back}A"));
                }
                self.append(&mut out, "\x1b[?2026l");
                self.flush(&mut out);
                self.screen.cursor_row = target_row;
                self.screen.hardware_cursor_row = target_row;
            }
            self.position_hardware_cursor(cursor, new_lines.len());
            self.screen.previous_kitty_ids = collect_kitty_ids(&new_lines);
            self.screen.previous_lines = new_lines;
            self.screen.previous_width = width;
            self.screen.previous_height = height;
            self.screen.previous_viewport_top = prev_viewport_top;
            return Ok(());
        }

        if first < prev_viewport_top {
            let reason = format!("firstChanged < viewportTop ({first} < {prev_viewport_top})");
            return self.redraw(&reason, new_lines, height, width, cursor);
        }

        let mut out = Writer::default();
        self.append(&mut out, "\x1b[?2026h");
        let deletes = self.delete_changed_kitty_images(first, last);
        self.append(&mut out, &deletes);
        let prev_viewport_bottom = prev_viewport_top + height - 1;
        let move_target = if append_start { first - 1 } else { first };
        if move_target > prev_viewport_bottom {
            let current_screen_row = (hardware_row - prev_viewport_top).min(height - 1).max(0);
            let move_to_bottom = height - 1 - current_screen_row;
            if move_to_bottom > 0 {
                self.append(&mut out, &format!("\x1b[{move_to_bottom}B"));
            }
            let scroll = move_target - prev_viewport_bottom;
            self.append(&mut out, &"\r\n".repeat(scroll as usize));
            prev_viewport_top += scroll;
            viewport_top += scroll;
            hardware_row = move_target;
        }
        let diff = line_diff(move_target, hardware_row, prev_viewport_top, viewport_top);
        self.append(&mut out, &move_by(diff));
        self.append(&mut out, if append_start { "\r\n" } else { "\r" });

        let render_end = last.min(new_len - 1);
        let mut i = first;
        while i <= render_end {
            if i > first {
                self.append(&mut out, "\r\n");
            }
            let line = &new_lines[i as usize];
            let is_image = is_image_line(line);
            let reserved = if is_image {
                reserved_rows(&new_lines, i as usize, render_end)
            } else {
                1
            };
            if reserved > 1 {
                if reserved > height {
                    let reason = format!("kitty image taller than screen ({reserved} > {height})");
                    return self.redraw(&reason, new_lines, height, width, cursor);
                }
                self.append(&mut out, "\x1b[2K");
                self.append(&mut out, &"\r\n\x1b[2K".repeat(reserved as usize - 1));
                self.append(&mut out, &format!("\x1b[{}A", reserved - 1));
                self.append(&mut out, line);
                self.append(&mut out, &format!("\x1b[{}B", reserved - 1));
                i += reserved;
                continue;
            }
            self.append(&mut out, "\x1b[2K");
            if !is_image && width_of(line) > width as f64 {
                return Err(self.crash(i as usize, &new_lines, width));
            }
            self.append(&mut out, line);
            i += 1;
        }

        let mut final_row = render_end;
        if prev_len > new_len {
            if render_end < new_len - 1 {
                let move_down = new_len - 1 - render_end;
                self.append(&mut out, &format!("\x1b[{move_down}B"));
                final_row = new_len - 1;
            }
            let extra = prev_len - new_len;
            self.append(&mut out, &"\r\n\x1b[2K".repeat(extra as usize));
            self.append(&mut out, &format!("\x1b[{extra}A"));
        }
        self.append(&mut out, "\x1b[?2026l");
        self.flush(&mut out);

        self.screen.cursor_row = (new_len - 1).max(0);
        self.screen.hardware_cursor_row = final_row;
        self.screen.max_lines_rendered = self.screen.max_lines_rendered.max(new_len);
        self.screen.previous_viewport_top = prev_viewport_top.max(final_row - height + 1);
        self.position_hardware_cursor(cursor, new_lines.len());
        self.screen.previous_kitty_ids = collect_kitty_ids(&new_lines);
        self.screen.previous_lines = new_lines;
        self.screen.previous_width = width;
        self.screen.previous_height = height;
        Ok(())
    }

    fn render_state(&self) -> Value {
        let s = &self.screen;
        json!(["renderState", {
            "previousLines": s.previous_lines,
            "previousWidth": s.previous_width,
            "previousHeight": s.previous_height,
            "cursorRow": s.cursor_row,
            "hardwareCursorRow": s.hardware_cursor_row,
            "maxLinesRendered": s.max_lines_rendered,
            "previousViewportTop": s.previous_viewport_top,
        }, self.full_redraw_count])
    }

    fn op(&mut self, o: &Value) -> R<()> {
        let id = |k: &str| -> Option<usize> {
            num(o.get(k))
                .filter(|_| !matches!(o.get(k), Some(Value::Null)))
                .map(|n| n as usize)
        };
        let comp = |c: Option<usize>, count: usize| {
            c.filter(|&c| c < count)
                .ok_or_else(|| "TypeError: Cannot read properties of undefined".to_string())
        };
        let count = self.comps.len();
        let handle = int(o.get("h")) as usize;
        let handle = (handle < self.entries.len())
            .then_some(handle)
            .ok_or_else(|| "TypeError: Cannot read properties of undefined".to_string());
        match o.get("op").and_then(Value::as_str).unwrap_or("") {
            "add" => {
                let node = o.get("node").cloned().unwrap_or(Value::Null);
                let to = id("to");
                let c = self.build(&node);
                match to {
                    None => self.roots.push(c),
                    Some(t) => {
                        if let Kind::Container(children) =
                            &mut self.comps[comp(Some(t), count)?].kind
                        {
                            children.push(c);
                        }
                    }
                }
            }
            "remove" => {
                let c = comp(id("id"), count)?;
                let children = match id("to") {
                    None => &mut self.roots,
                    Some(t) => match &mut self.comps[comp(Some(t), count)?].kind {
                        Kind::Container(children) => children,
                        Kind::Leaf { .. } => return Ok(()),
                    },
                };
                if let Some(i) = children.iter().position(|&x| x == c) {
                    children.remove(i);
                }
            }
            "setLines" => {
                let new = strings(o.get("lines"));
                if let Kind::Leaf { lines, .. } = &mut self.comps[comp(id("id"), count)?].kind {
                    *lines = new;
                }
            }
            "show" => {
                let c = comp(id("id"), count)?;
                let options = o
                    .get("options")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                self.show_overlay(c, options);
            }
            "hide" => {
                let e = handle?;
                if let Some(i) = self.stack.iter().position(|&x| x == e) {
                    self.remove_overlay(e, i);
                }
            }
            "setHidden" => self.set_hidden(handle?, truthy(o.get("hidden"))),
            "focus" => self.focus_overlay(handle?),
            "unfocus" => {
                let target = match defined(o.get("target")) {
                    None => None,
                    Some(Value::Null) => Some(None),
                    Some(_) => Some(Some(comp(id("target"), count)?)),
                };
                self.unfocus(handle?, target);
            }
            "hideOverlay" => {
                if let Some(&e) = self.stack.last() {
                    self.remove_overlay(e, self.stack.len() - 1);
                }
            }
            "setFocus" => {
                let c = id("id");
                self.set_focus(c);
            }
            "resize" => {
                self.cols = num(o.get("cols")).unwrap_or(f64::NAN);
                self.rows = num(o.get("rows")).unwrap_or(f64::NAN);
            }
            "showCursor" => {
                let on = truthy(o.get("on"));
                if self.show_hardware_cursor != on {
                    self.show_hardware_cursor = on;
                    if !on {
                        self.hide_terminal_cursor();
                    }
                    self.request_render();
                }
            }
            "clearOnShrink" => self.clear_on_shrink = truthy(o.get("on")),
            "register" => {
                if let Some(m) = o.get("metadata").and_then(Value::as_object) {
                    self.registry.register(m);
                }
            }
            "render" => {
                if truthy(o.get("force")) {
                    self.screen = Screen {
                        previous_kitty_ids: std::mem::take(&mut self.screen.previous_kitty_ids),
                        previous_width: -1,
                        previous_height: -1,
                        ..Screen::default()
                    };
                }
                self.do_render()?;
            }
            "stop" => self.stop(truthy(o.get("preserveScreen"))),
            "exit" => {
                if !self.stopped {
                    self.term
                        .events
                        .push(json!(["restoreOnExit", "\x1b[?25h", ""]));
                }
            }
            "state" => {
                let s = self.render_state();
                self.term.events.push(s);
            }
            "restore" => {
                let st = o.get("state");
                let f = |k: &str| int(st.and_then(|s| s.get(k)));
                self.screen = Screen {
                    previous_lines: strings(st.and_then(|s| s.get("previousLines")))
                        .into_iter()
                        .map(|l| if is_image_line(&l) { String::new() } else { l })
                        .collect(),
                    previous_kitty_ids: Vec::new(),
                    previous_width: f("previousWidth"),
                    previous_height: f("previousHeight"),
                    cursor_row: f("cursorRow"),
                    hardware_cursor_row: f("hardwareCursorRow"),
                    max_lines_rendered: f("maxLinesRendered"),
                    previous_viewport_top: f("previousViewportTop"),
                };
            }
            _ => {}
        }
        Ok(())
    }
}

/// `extractCursorPosition`: `(row, col)`, with the markers stripped from that row. Shared with tui-core-rs.
fn extract_cursor_position(lines: &mut [String], height: f64) -> Option<(usize, f64)> {
    let viewport_top = max(0.0, lines.len() as f64 - height);
    for row in (0..lines.len()).rev() {
        if (row as f64) < viewport_top {
            break;
        }
        if let Some(at) = lines[row].find(CURSOR_MARKER) {
            let col = width_of(&lines[row][..at]);
            lines[row] = lines[row].replace(CURSOR_MARKER, "");
            return Some((row, col));
        }
    }
    None
}

/// `applyLineResets`. Shared with tui-core-rs.
fn apply_line_resets(lines: Vec<String>) -> Vec<String> {
    lines
        .into_iter()
        .map(|line| {
            if is_image_line(&line) {
                line
            } else {
                normalize_terminal_output(&line.replace(CURSOR_MARKER, "")) + SEGMENT_RESET
            }
        })
        .collect()
}

/// Port of `mainScreen` (`rust/main-screen-wrap/wrap.ts:136`).
pub fn main_screen(
    setup: serde_json::Value,
    roots: Vec<serde_json::Value>,
    ops: Vec<serde_json::Value>,
) -> Result<Vec<Vec<serde_json::Value>>, String> {
    let env = |k: &str| {
        setup
            .get("env")
            .and_then(|e| e.get(k))
            .and_then(Value::as_str)
    };
    let mut world = World {
        comps: Vec::new(),
        roots: Vec::new(),
        cols: num(setup.get("cols")).unwrap_or(f64::NAN),
        rows: num(setup.get("rows")).unwrap_or(f64::NAN),
        show_hardware_cursor: truthy(setup.get("showHardwareCursor")),
        clear_on_shrink: false,
        stopped: false,
        full_redraw_count: 0,
        focused: None,
        entries: Vec::new(),
        stack: Vec::new(),
        focus_order_counter: 0,
        restore: Restore::Inactive,
        screen: Screen::default(),
        registry: Registry::default(),
        termux: env("TERMUX_VERSION").is_some_and(|v| !v.is_empty()),
        debug_redraw: env("PI_TUI_DEBUG_REDRAW") == Some("1"),
        log_directory: setup
            .get("logDirectory")
            .and_then(Value::as_str)
            .map(str::to_string),
        fs: Fs::default(),
        term: Term::default(),
    };
    if let Some(files) = setup.get("files").and_then(Value::as_object) {
        for (p, content) in files {
            match p.strip_suffix('/') {
                Some(d) => world.fs.mkdir(d)?,
                None => {
                    if let Some((parent, _)) = p.rsplit_once('/') {
                        world.fs.mkdir(parent)?;
                    }
                    world
                        .fs
                        .write(p, content.as_str().unwrap_or_default(), false)?;
                }
            }
        }
    }
    for r in &roots {
        let c = world.build(r);
        world.roots.push(c);
    }
    let mut out = Vec::new();
    for o in &ops {
        world.term.events = vec![o.get("op").cloned().unwrap_or(Value::Null)];
        if let Err(message) = world.op(o) {
            world.term.events.push(json!(["error", message]));
        }
        out.push(std::mem::take(&mut world.term.events));
    }
    out.push(vec![json!("files"), world.fs.listing()]);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writer_splits_at_one_mebibyte_and_keeps_surrogate_pairs() {
        let mut term = Term::default();
        let mut out = Writer::default();
        out.append(&mut term, &"a".repeat(MAX_RENDER_WRITE_CHARS - 1));
        out.append(&mut term, "😀b");
        out.flush(&mut term);
        let Value::Array(e) = &term.events[0] else {
            panic!("no write")
        };
        assert_eq!(e[2], json!(2));
        assert_eq!(
            e[1].as_str().map(str::len),
            Some(MAX_RENDER_WRITE_CHARS + 4)
        );
    }

    #[test]
    fn header_numbers_follow_js_number() {
        assert_eq!(
            parse_kitty_image_header("\x1b_Gi= 7 ,r=0x3,i=1.0,i=2.5,i=,r;x"),
            Some((vec![7.0, 1.0], 3.0))
        );
        assert_eq!(parse_kitty_image_header("\x1b_Gi=1"), None);
        assert_eq!(strip_osc133("\x1b]133;A\x07\x1b]133;B\x1b\\x"), "x");
        assert_eq!(strip_osc133("\x1b]133;D\x07x"), "\x1b]133;D\x07x");
    }

    #[test]
    fn mkdir_reports_node_errors() {
        let mut fs = Fs::default();
        assert_eq!(fs.write("f", "x", false), Ok(()));
        assert_eq!(
            fs.mkdir("f/sub"),
            Err("ENOTDIR: not a directory, mkdir '<dir>/f/sub'".into())
        );
        assert_eq!(
            fs.mkdir("f"),
            Err("EEXIST: file already exists, mkdir '<dir>/f'".into())
        );
    }
}
