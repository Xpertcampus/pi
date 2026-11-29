//! The Rust port of the pure parts of `packages/tui/src/tui.ts` (ADR-015, research/tui.md section 7 step 7), recorded
//! through `rust/tui-core-wrap/wrap.ts`: `TuiBase`'s overlay stack and handles, `resolveOverlayLayout`,
//! `compositeOverlays`, `hideImagesUnderOverlay`, overlay visibility and focus rules with focus restore, `setFocus`,
//! mouse dispatch to overlays, input routing (`handleTerminalInput` without terminal colour queries),
//! `extractCursorPosition`, `resolveFakeCursors`, `applyLineResets`, and the module functions `renderFakeCursor`,
//! `retargetMouseEvent` and `isFocusable`. `Container`, `renderChildLines`, `dispatchMouseToChildLines`,
//! `dispatchMouseEvent` and `compositeTuiLine` are shared with components-rs.
//!
//! Components and overlay entries live in arenas: a component id is the wrapper's node id, an entry id is its
//! handle's index. Widths stay `f64`, as in JS. The image helpers assume an empty Kitty image registry, as
//! nothing in this unit registers images: `getMaxKittyImageRows()` is 0 and no line's columns or rows are
//! looked up.

#![forbid(unsafe_code)]

mod keys;
mod utils;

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

fn truthy(v: Option<&Value>) -> bool {
    match defined(v) {
        None | Some(Value::Null | Value::Bool(false)) => false,
        Some(Value::String(s)) => !s.is_empty(),
        Some(v) => js::as_number(v).is_none_or(|n| n != 0.0 && !n.is_nan()),
    }
}

fn id_or_null(v: Option<usize>) -> Value {
    v.map_or(Value::Null, |i| json!(i))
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

// ---- terminal-image.ts helpers, shared with terminal-image-rs and terminal-image-state-rs ----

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

/// `getImageLineExtent` as `(firstRow, lastRow, startCol, endCol)`, with an empty Kitty image registry.
fn image_extent(line: &str) -> Option<(f64, f64, f64, f64)> {
    if let Some(kitty_start) = line.find(KITTY_PREFIX) {
        // `/\x1b_G([^;]*);/`: from the first prefix to the next `;`.
        let controls = line[kitty_start + 3..]
            .find(';')
            .map_or("", |semi| &line[kitty_start + 3..kitty_start + 3 + semi]);
        let columns = control_number(controls, "c").unwrap_or(f64::INFINITY);
        let rows = control_number(controls, "r")
            .filter(|&r| r > 0.0)
            .unwrap_or(1.0);
        let start_col = width_of(&line[..kitty_start]);
        return Some((0.0, rows - 1.0, start_col, start_col + columns));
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

// ---- tui.ts module functions ----

/// Port of `compositeTuiLine` (`packages/tui/src/tui.ts:482`), shared with components-rs.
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

/// `FOCUSED_FAKE_CURSOR` (`/(CURSOR_MARKER)FAKE_CURSOR_START(.*?)(?:FAKE_CURSOR_END|$)/s`) replaced by `$1$2`.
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

/// `parseSizeValue`: a number, or `<digits>[.<digits>]%` of `reference`.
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

/// `resolveOverlayLayout`: `(width, row, col, maxHeight)`.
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

/// Port of `retargetMouseEvent` (`tui.ts:115`).
fn retarget_mouse_event(mut event: Obj, target: &Obj) -> Obj {
    let f = |m: &Obj, k: &str| num(m.get(k)).unwrap_or(f64::NAN);
    let (x, y) = (
        f(&event, "screenX") - f(target, "originX"),
        f(&event, "screenY") - f(target, "originY"),
    );
    event.insert("x".into(), js::number(x));
    event.insert("y".into(), js::number(y));
    for k in ["width", "height"] {
        let v = defined(target.get(k))
            .cloned()
            .unwrap_or_else(js::undefined);
        event.insert(k.into(), v);
    }
    event
}

// ---- components and the TUI ----

/// `ChildLines`, as last rendered.
struct ChildLines {
    width: f64,
    children: Vec<usize>,
    parts: Vec<Vec<String>>,
}

enum Kind {
    Leaf {
        lines: Vec<String>,
        focused_lines: Option<Vec<String>>,
        /// `Some` when it has `handleMouse`: what that returns.
        mouse: Option<Option<Obj>>,
    },
    Container {
        children: Vec<usize>,
        child_lines: Option<ChildLines>,
    },
}

struct Comp {
    kind: Kind,
    /// `Some` for `Focusable` components.
    focused: Option<bool>,
    input: bool,
    wants_key_release: bool,
}

struct Entry {
    component: usize,
    options: Obj,
    pre_focus: Option<usize>,
    hidden: bool,
    focus_order: u64,
    bounds: Option<[f64; 4]>,
}

struct Layout {
    entry: usize,
    row: f64,
    col: f64,
    width: f64,
    height: f64,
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

struct Listener {
    consume: Option<bool>,
    data: Option<String>,
    active: bool,
}

struct World {
    comps: Vec<Comp>,
    roots: Vec<usize>,
    cols: f64,
    rows: f64,
    show_hardware_cursor: bool,
    focused: Option<usize>,
    /// Every overlay entry ever shown, by handle index; `stack` holds those still on the overlay stack.
    entries: Vec<Entry>,
    stack: Vec<usize>,
    focus_order_counter: u64,
    layouts: Vec<Layout>,
    restore: Restore,
    listeners: Vec<Listener>,
    debug: bool,
    scheme_listeners: usize,
    cell_dimensions: (f64, f64),
    events: Vec<Vec<Value>>,
}

impl World {
    fn event(&mut self, e: Vec<Value>) {
        self.events.push(e);
    }

    fn request_render(&mut self) {
        self.event(vec![json!("requestRender"), json!(false)]);
    }

    fn hide_terminal_cursor(&mut self) {
        self.event(vec![json!("hideCursor")]);
    }

    fn build(&mut self, n: &Value) -> usize {
        let id = self.comps.len();
        let flag = |k: &str| truthy(n.get(k));
        self.comps.push(Comp {
            kind: Kind::Container {
                children: Vec::new(),
                child_lines: None,
            },
            focused: flag("focusable").then_some(false),
            input: flag("input"),
            wants_key_release: flag("wantsKeyRelease"),
        });
        let kind = if let Some(kids) = n.get("children").and_then(Value::as_array) {
            Kind::Container {
                children: kids.iter().map(|k| self.build(k)).collect(),
                child_lines: None,
            }
        } else {
            Kind::Leaf {
                lines: strings(n.get("lines")),
                focused_lines: n.get("focusedLines").map(|l| strings(Some(l))),
                mouse: defined(n.get("mouse")).map(|m| m.as_object().cloned()),
            }
        };
        self.comps[id].kind = kind;
        id
    }

    fn render(&mut self, id: usize, width: f64) -> Vec<String> {
        let focused = self.comps[id].focused == Some(true);
        match &self.comps[id].kind {
            Kind::Leaf {
                lines,
                focused_lines,
                ..
            } => {
                let w = js::number_to_string(width);
                let lines = focused_lines.as_ref().filter(|_| focused).unwrap_or(lines);
                lines.iter().map(|l| l.replace("%w", &w)).collect()
            }
            Kind::Container { children, .. } => {
                let layout = self.render_child_lines(&children.clone(), width);
                let lines = layout.parts.concat();
                if let Kind::Container { child_lines, .. } = &mut self.comps[id].kind {
                    *child_lines = Some(layout);
                }
                lines
            }
        }
    }

    /// Port of `renderChildLines` (`tui.ts:393`), shared with components-rs. Lines are data here, so returning
    /// the previous object when nothing changed is not observable.
    fn render_child_lines(&mut self, children: &[usize], width: f64) -> ChildLines {
        let parts = children.iter().map(|&c| self.render(c, width)).collect();
        ChildLines {
            width,
            children: children.to_vec(),
            parts,
        }
    }

    fn invalidate(&mut self, id: usize) {
        match &self.comps[id].kind {
            Kind::Leaf { .. } => self.event(vec![json!("invalidate"), json!(id)]),
            Kind::Container { children, .. } => {
                for c in children.clone() {
                    self.invalidate(c);
                }
            }
        }
    }

    /// Port of `dispatchMouseEvent` (`tui.ts:86`), shared with components-rs.
    fn dispatch(&mut self, id: usize, event: Obj) -> Option<Obj> {
        let mut result = self.handle_mouse(id, event.clone())?;
        if result.contains_key("target") {
            if truthy(result.get("focus")) && self.comps[id].input {
                result.insert("focusTarget".into(), json!(id));
            }
            return Some(result);
        }
        let (handled, capture, focus) = (
            truthy(result.get("handled")),
            truthy(result.get("capture")),
            truthy(result.get("focus")),
        );
        if !handled && !capture && !focus {
            return None;
        }
        result.insert("handled".into(), Value::Bool(true));
        if focus {
            result.insert("focusTarget".into(), json!(id));
        }
        let field = |k: &str| num(event.get(k)).unwrap_or(f64::NAN);
        let copy = |k: &str| defined(event.get(k)).cloned().unwrap_or_else(js::undefined);
        result.insert(
            "target".into(),
            json!({
                "component": id,
                "originX": js::number(field("screenX") - field("x")),
                "originY": js::number(field("screenY") - field("y")),
                "width": copy("width"),
                "height": copy("height"),
            }),
        );
        Some(result)
    }

    /// `handleMouse`: a leaf's recorded result, or `Container.handleMouse` (`tui.ts:460`).
    fn handle_mouse(&mut self, id: usize, event: Obj) -> Option<Obj> {
        let field = |k: &str| num(event.get(k)).unwrap_or(f64::NAN);
        match &self.comps[id].kind {
            Kind::Leaf { mouse: None, .. } => None,
            Kind::Leaf {
                mouse: Some(result),
                ..
            } => {
                let result = result.clone();
                self.event(vec![json!("mouse"), json!(id), Value::Object(event)]);
                result
            }
            Kind::Container {
                children,
                child_lines,
            } => {
                let (y, width) = (field("y"), field("width"));
                if y < 0.0 || y >= field("height") {
                    return None;
                }
                let cached = child_lines
                    .as_ref()
                    .filter(|l| l.width == width)
                    .map(|l| (l.children.clone(), l.parts.iter().map(Vec::len).collect()));
                let children = children.clone();
                let (children, parts): (Vec<usize>, Vec<usize>) = match cached {
                    Some(c) => c,
                    None => {
                        let layout = self.render_child_lines(&children, width);
                        (layout.children, layout.parts.iter().map(Vec::len).collect())
                    }
                };
                let mut result = self.dispatch_to_child_lines(&children, &parts, event)?;
                if truthy(result.get("focus")) && self.comps[id].input {
                    result.insert("focusTarget".into(), json!(id));
                }
                Some(result)
            }
        }
    }

    /// Port of `dispatchMouseToChildLines` (`tui.ts:416`), shared with components-rs.
    fn dispatch_to_child_lines(
        &mut self,
        children: &[usize],
        heights: &[usize],
        mut event: Obj,
    ) -> Option<Obj> {
        let y = num(event.get("y")).unwrap_or(f64::NAN);
        let mut child_y = 0.0;
        for (&child, &h) in children.iter().zip(heights) {
            let h = h as f64;
            if y >= child_y && y < child_y + h {
                event.insert("y".into(), js::number(y - child_y));
                event.insert("height".into(), js::number(h));
                return self.dispatch(child, event);
            }
            child_y += h;
        }
        None
    }

    fn contains_component(&self, root: usize, target: usize) -> bool {
        root == target
            || match &self.comps[root].kind {
                Kind::Container { children, .. } => {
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

    fn is_overlay_focused(&self) -> bool {
        self.find_entry(self.focused, true).is_some()
    }

    fn has_overlay(&self) -> bool {
        self.stack.iter().any(|&e| self.is_overlay_visible(e))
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

    fn set_focus(&mut self, c: Option<usize>) {
        self.set_focus_internal(c, true);
    }

    /// `setFocusInternal`; `clear` is the `"clear"` overlay focus restore policy.
    fn set_focus_internal(&mut self, component: Option<usize>, clear: bool) {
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
            (None, _) if clear => self.restore = Restore::Inactive,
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
            bounds: None,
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

    fn resolve_mouse_focus_target(&self, c: usize) -> usize {
        self.stack
            .iter()
            .rev()
            .find(|&&e| {
                self.is_overlay_visible(e) && self.contains_component(self.entries[e].component, c)
            })
            .map_or(c, |&e| self.entries[e].component)
    }

    /// `dispatchMouseToOverlay`: whether an overlay is under the pointer, and its result.
    fn dispatch_mouse_to_overlay(&mut self, event: &Obj) -> (bool, Option<Obj>) {
        let field = |k: &str| num(event.get(k)).unwrap_or(f64::NAN);
        let (sx, sy) = (field("screenX"), field("screenY"));
        let hit = self.layouts.iter().rev().find(|l| {
            !(sx < l.col || sx >= l.col + l.width || sy < l.row || sy >= l.row + l.height)
        });
        let Some(&Layout {
            entry,
            row,
            col,
            width,
            height,
        }) = hit
        else {
            return (false, None);
        };
        let component = self.entries[entry].component;
        let mut e = event.clone();
        e.insert("x".into(), js::number(sx - col));
        e.insert("y".into(), js::number(sy - row));
        e.insert("width".into(), js::number(width));
        e.insert("height".into(), js::number(height));
        let result = self.dispatch(component, e).map(|mut r| {
            if truthy(r.get("focus")) {
                r.insert("focusTarget".into(), json!(component));
            }
            r
        });
        (true, result)
    }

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

    /// `compositeOverlays`.
    fn composite_overlays(
        &mut self,
        lines: Vec<String>,
        term_width: f64,
        term_height: f64,
    ) -> R<Vec<String>> {
        if self.stack.is_empty() {
            self.layouts.clear();
            return Ok(lines);
        }
        let mut result = lines;
        for &e in &self.stack {
            self.entries[e].bounds = None;
        }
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
            let options = self.entries[e].options.clone();
            let (width, _, _, max_height) =
                resolve_overlay_layout(&options, 0.0, term_width, term_height);
            let lines = self.render(self.entries[e].component, width);
            let mut overlay_lines = self.resolve_fake_cursors(lines);
            if let Some(h) = max_height
                && overlay_lines.len() as f64 > h
            {
                overlay_lines.truncate(h.max(0.0) as usize);
            }
            let height = overlay_lines.len() as f64;
            let (_, row, col, _) =
                resolve_overlay_layout(&options, height, term_width, term_height);
            self.entries[e].bounds = Some([row, col, width, height]);
            min_lines_needed = max(min_lines_needed, row + height);
            rendered.push((e, overlay_lines, row, col, width));
        }
        self.layouts = rendered
            .iter()
            .map(|(e, l, row, col, width)| Layout {
                entry: *e,
                row: *row,
                col: *col,
                width: *width,
                height: l.len() as f64,
            })
            .collect();
        let working_height = max(max(result.len() as f64, term_height), min_lines_needed);
        while (result.len() as f64) < working_height {
            result.push(String::new());
        }
        let viewport_start = max(0.0, working_height - term_height);
        // JS reads `lines[fractionalIndex]` as undefined, and the line helpers then throw on it.
        let line_at = |lines: &[String], i: f64| -> R<usize> {
            if i.fract() == 0.0 {
                Ok(i as usize)
            } else {
                Err("TypeError: Cannot read properties of undefined".into())
            }
            .and_then(|i| {
                if i < lines.len() {
                    Ok(i)
                } else {
                    Err("TypeError: Cannot read properties of undefined".into())
                }
            })
        };
        for (_, overlay_lines, row, col, w) in &rendered {
            let height = overlay_lines.len() as f64;
            // `hideImagesUnderOverlay`; `getMaxKittyImageRows()` is 0 without registered images.
            if height != 0.0 {
                let mut index = max(0.0, viewport_start);
                while index < result.len() as f64 {
                    let i = line_at(&result, index)?;
                    if let Some((first, last, start_col, end_col)) = image_extent(&result[i]) {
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

    /// `extractCursorPosition`: `(row, col)`, with the markers stripped from that row.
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

    /// `applyLineResets`.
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

    fn render_roots(&mut self, width: f64) -> Vec<String> {
        let roots = self.roots.clone();
        roots.iter().flat_map(|&r| self.render(r, width)).collect()
    }

    /// `handleTerminalInput`. No colour query is pending, so `consumeTerminalColorResponse` takes nothing.
    fn handle_terminal_input(&mut self, data: String) {
        if let Some(scheme) = parse_color_scheme_report(&data) {
            for _ in 0..self.scheme_listeners {
                self.event(vec![json!("scheme"), json!(scheme)]);
            }
            return;
        }
        let mut data = data;
        if self.listeners.iter().any(|l| l.active) {
            for k in 0..self.listeners.len() {
                if !self.listeners[k].active {
                    continue;
                }
                self.event(vec![json!("listener"), json!(k), json!(data)]);
                if self.listeners[k].consume == Some(true) {
                    return;
                }
                if let Some(d) = &self.listeners[k].data {
                    data.clone_from(d);
                }
            }
            if data.is_empty() {
                return;
            }
        }
        if let Some((height, width)) = parse_cell_size_response(&data) {
            if height > 0.0 && width > 0.0 {
                self.cell_dimensions = (width, height);
                for r in self.roots.clone() {
                    self.invalidate(r);
                }
                for e in self.stack.clone() {
                    self.invalidate(self.entries[e].component);
                }
                self.request_render();
            }
            return;
        }
        if keys::is_debug_key(&data) && self.debug {
            self.event(vec![json!("debug")]);
            return;
        }
        if let Some(e) = self.find_entry(self.focused, false)
            && !self.is_overlay_visible(e)
        {
            match self.topmost_visible_overlay() {
                Some(top) => self.set_focus(Some(self.entries[top].component)),
                None => self.set_focus_internal(self.entries[e].pre_focus, false),
            }
        }
        if self.find_entry(self.focused, false).is_none() {
            match self.visible_restore() {
                Restore::Eligible(o) => self.set_focus(Some(self.entries[o].component)),
                Restore::Blocked {
                    overlay,
                    blocked_by,
                    resume,
                } if Some(blocked_by) != self.focused => match resume {
                    Resume::RestoreOverlay => {
                        self.set_focus(Some(self.entries[overlay].component));
                    }
                    Resume::FocusTarget(t) => {
                        self.restore = Restore::Inactive;
                        self.set_focus(t);
                    }
                },
                _ => {}
            }
        }
        if let Some(f) = self.focused
            && self.comps[f].input
        {
            if keys::is_key_release(&data) && !self.comps[f].wants_key_release {
                return;
            }
            self.event(vec![json!("input"), json!(f), json!(data)]);
            self.event(vec![json!("immediateRender")]);
        }
    }

    fn state(&self) -> Vec<Value> {
        let focused: Vec<usize> = (0..self.comps.len())
            .filter(|&i| self.comps[i].focused == Some(true))
            .collect();
        vec![
            json!("state"),
            id_or_null(self.focused),
            json!(focused),
            json!(self.is_overlay_focused()),
            json!(self.has_overlay()),
        ]
    }

    fn op(&mut self, o: &Value) -> R<()> {
        let field = |k: &str| num(o.get(k));
        let count = self.comps.len();
        let id = |k: &str| -> R<Option<usize>> {
            match field(k).filter(|_| !matches!(o.get(k), Some(Value::Null))) {
                None => Ok(None),
                Some(n) if n >= 0.0 && n.fract() == 0.0 && (n as usize) < count => {
                    Ok(Some(n as usize))
                }
                Some(_) => Err("TypeError: Cannot read properties of undefined".into()),
            }
        };
        let need = |v: Option<usize>| {
            v.ok_or_else(|| "TypeError: Cannot read properties of undefined".to_string())
        };
        let h = field("h").unwrap_or(0.0);
        let handle = (h >= 0.0 && h.fract() == 0.0 && (h as usize) < self.entries.len())
            .then_some(h as usize)
            .ok_or_else(|| "TypeError: Cannot read properties of undefined".to_string());
        let lines = || strings(o.get("lines"));
        let event_arg = || {
            o.get("event")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default()
        };
        let mouse_result = |r: Option<Obj>| r.map_or(Value::Null, Value::Object);
        match o.get("op").and_then(Value::as_str).unwrap_or("") {
            "add" => {
                let node = o.get("node").cloned().unwrap_or(Value::Null);
                let to = id("to")?;
                let c = self.build(&node);
                match to {
                    None => self.roots.push(c),
                    Some(t) => {
                        if let Kind::Container { children, .. } = &mut self.comps[t].kind {
                            children.push(c);
                        }
                    }
                }
            }
            "remove" => {
                let c = need(id("id")?)?;
                let children = match id("to")? {
                    None => &mut self.roots,
                    Some(t) => match &mut self.comps[t].kind {
                        Kind::Container { children, .. } => children,
                        Kind::Leaf { .. } => return Ok(()),
                    },
                };
                if let Some(i) = children.iter().position(|&x| x == c) {
                    children.remove(i);
                }
            }
            "setLines" => {
                let new = lines();
                if let Kind::Leaf { lines, .. } = &mut self.comps[need(id("id")?)?].kind {
                    *lines = new;
                }
            }
            "show" => {
                let c = need(id("id")?)?;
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
                    Some(_) => Some(id("target")?),
                };
                self.unfocus(handle?, target);
            }
            "isHidden" => {
                let hidden = self.entries[handle?].hidden;
                self.event(vec![json!("isHidden"), json!(hidden)]);
            }
            "isFocused" => {
                let focused = self.focused == Some(self.entries[handle?].component);
                self.event(vec![json!("isFocused"), json!(focused)]);
            }
            "getBounds" => {
                let e = handle?;
                let bounds = match self.entries[e].bounds {
                    Some([row, col, width, height])
                        if self.stack.contains(&e) && self.is_overlay_visible(e) =>
                    {
                        json!({ "row": js::number(row), "col": js::number(col), "width": js::number(width), "height": js::number(height) })
                    }
                    _ => Value::Null,
                };
                self.event(vec![json!("getBounds"), bounds]);
            }
            "hideOverlay" => {
                if let Some(&e) = self.stack.last() {
                    self.remove_overlay(e, self.stack.len() - 1);
                }
            }
            "setFocus" => {
                let c = id("id")?;
                self.set_focus(c);
            }
            "state" => {
                let s = self.state();
                self.event(s);
            }
            "input" => {
                let data = o.get("data").and_then(Value::as_str).unwrap_or_default();
                self.handle_terminal_input(data.to_string());
            }
            "listen" => self.listeners.push(Listener {
                consume: defined(o.get("consume")).map(|v| truthy(Some(v))),
                data: defined(o.get("data"))
                    .and_then(Value::as_str)
                    .map(str::to_string),
                active: true,
            }),
            "unlisten" => {
                let k = field("k").unwrap_or(f64::NAN);
                match self.listeners.get_mut(k as usize).filter(|_| k >= 0.0) {
                    Some(l) => l.active = false,
                    None => return Err("TypeError: listeners[o.k] is not a function".into()),
                }
            }
            "debug" => self.debug = true,
            "scheme" => self.scheme_listeners += 1,
            "resize" => {
                self.cols = field("cols").unwrap_or(f64::NAN);
                self.rows = field("rows").unwrap_or(f64::NAN);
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
            "invalidate" => {
                for r in self.roots.clone() {
                    self.invalidate(r);
                }
                for e in self.stack.clone() {
                    self.invalidate(self.entries[e].component);
                }
            }
            "render" => {
                let lines = self.render_roots(field("cols").unwrap_or(self.cols));
                self.event(vec![json!("render"), json!(lines)]);
            }
            "frame" => {
                let (w, h) = (self.cols, self.rows);
                let rendered = self.render_roots(w);
                let mut lines = self.resolve_fake_cursors(rendered);
                if !self.stack.is_empty() {
                    lines = self.composite_overlays(lines, w, h)?;
                }
                let cursor = Self::extract_cursor_position(&mut lines, h);
                let lines = Self::apply_line_resets(lines);
                self.event(vec![json!("frame"), json!(lines), cursor_value(cursor)]);
            }
            "fakeCursors" => {
                let lines = self.resolve_fake_cursors(lines());
                self.event(vec![json!("fakeCursors"), json!(lines)]);
            }
            "composite" => {
                let (w, h) = (
                    field("cols").unwrap_or(self.cols),
                    field("rows").unwrap_or(self.rows),
                );
                let lines = self.composite_overlays(lines(), w, h)?;
                self.event(vec![json!("composite"), json!(lines)]);
            }
            "cursor" => {
                let mut lines = lines();
                let cursor =
                    Self::extract_cursor_position(&mut lines, field("height").unwrap_or(self.rows));
                self.event(vec![json!("cursor"), cursor_value(cursor), json!(lines)]);
            }
            "resets" => {
                let lines = Self::apply_line_resets(lines());
                self.event(vec![json!("resets"), json!(lines)]);
            }
            "mouse" => {
                let r = self.dispatch(need(id("id")?)?, event_arg());
                self.event(vec![json!("mouse"), mouse_result(r)]);
            }
            "mouseOverlay" => {
                let (hit, r) = self.dispatch_mouse_to_overlay(&event_arg());
                self.event(vec![json!("mouseOverlay"), json!(hit), mouse_result(r)]);
            }
            "focusTarget" => {
                let c = self.resolve_mouse_focus_target(need(id("id")?)?);
                self.event(vec![json!("focusTarget"), json!(c)]);
            }
            "retarget" => {
                let origin = o
                    .get("origin")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                let e = retarget_mouse_event(event_arg(), &origin);
                self.event(vec![json!("retarget"), Value::Object(e)]);
            }
            "fakeCursor" => {
                let text = o.get("text").and_then(Value::as_str).unwrap_or_default();
                let s = format!("{FAKE_CURSOR_START}{text}{FAKE_CURSOR_END}");
                self.event(vec![json!("fakeCursor"), json!(s)]);
            }
            "isFocusable" => {
                let f = id("id")?.is_some_and(|c| self.comps[c].focused.is_some());
                self.event(vec![json!("isFocusable"), json!(f)]);
            }
            "cellSize" => {
                let (w, h) = self.cell_dimensions;
                self.event(vec![
                    json!("cellSize"),
                    json!({ "widthPx": js::number(w), "heightPx": js::number(h) }),
                ]);
            }
            _ => {}
        }
        Ok(())
    }
}

fn cursor_value(c: Option<(usize, f64)>) -> Value {
    c.map_or(
        Value::Null,
        |(row, col)| json!({ "row": row, "col": js::number(col) }),
    )
}

/// `parseTerminalColorSchemeReport` (`/^(?:\x1b\[\?997;(1|2)n)+$/`), shared with terminal-colors-rs.
fn parse_color_scheme_report(data: &str) -> Option<&'static str> {
    let mut rest = data;
    let mut last = None;
    while let Some(tail) = rest.strip_prefix("\x1b[?997;") {
        let (digit, tail) = (tail.as_bytes().first()?, tail.get(1..)?);
        if !matches!(digit, b'1' | b'2') {
            return None;
        }
        rest = tail.strip_prefix('n')?;
        last = Some(*digit);
    }
    (rest.is_empty() && last.is_some()).then(|| if last == Some(b'2') { "light" } else { "dark" })
}

/// `/^\x1b\[6;(\d+);(\d+)t$/`, parsed: `(height, width)`.
fn parse_cell_size_response(data: &str) -> Option<(f64, f64)> {
    let body = data.strip_prefix("\x1b[6;")?.strip_suffix('t')?;
    let (h, w) = body.split_once(';')?;
    let digits = |d: &str| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit());
    (digits(h) && digits(w)).then(|| Some((h.parse().ok()?, w.parse().ok()?)))?
}

/// Port of `tui` (`rust/tui-core-wrap/wrap.ts:174`).
pub fn tui(
    setup: serde_json::Value,
    roots: Vec<serde_json::Value>,
    ops: Vec<serde_json::Value>,
) -> Result<Vec<Vec<serde_json::Value>>, String> {
    let mut world = World {
        comps: Vec::new(),
        roots: Vec::new(),
        cols: num(setup.get("cols")).unwrap_or(f64::NAN),
        rows: num(setup.get("rows")).unwrap_or(f64::NAN),
        show_hardware_cursor: truthy(setup.get("showHardwareCursor")),
        focused: None,
        entries: Vec::new(),
        stack: Vec::new(),
        focus_order_counter: 0,
        layouts: Vec::new(),
        restore: Restore::Inactive,
        listeners: Vec::new(),
        debug: false,
        scheme_listeners: 0,
        cell_dimensions: (9.0, 18.0),
        events: Vec::new(),
    };
    for r in &roots {
        let c = world.build(r);
        world.roots.push(c);
    }
    for o in &ops {
        world.op(o)?;
    }
    Ok(world.events)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_matches_the_js_pattern() {
        assert_eq!(percent("50%"), Some(50.0));
        assert_eq!(percent("12.5%"), Some(12.5));
        for bad in ["50", " 5%", "-10%", "x%", "5.%", ".5%", "%"] {
            assert_eq!(percent(bad), None, "{bad}");
        }
    }

    #[test]
    fn focused_fake_cursor_is_dropped_up_to_its_end() {
        let line = format!("a{CURSOR_MARKER}{FAKE_CURSOR_START}x{FAKE_CURSOR_END}b");
        assert_eq!(
            drop_focused_fake_cursor(&line),
            format!("a{CURSOR_MARKER}xb")
        );
        let open = format!("{CURSOR_MARKER}{FAKE_CURSOR_START}tail");
        assert_eq!(
            drop_focused_fake_cursor(&open),
            format!("{CURSOR_MARKER}tail")
        );
    }

    #[test]
    fn reports_and_replies_parse_like_the_regexes() {
        assert_eq!(
            parse_color_scheme_report("\x1b[?997;1n\x1b[?997;2n"),
            Some("light")
        );
        assert_eq!(parse_color_scheme_report("\x1b[?997;3n"), None);
        assert_eq!(parse_color_scheme_report(""), None);
        assert_eq!(parse_cell_size_response("\x1b[6;18;9t"), Some((18.0, 9.0)));
        assert_eq!(parse_cell_size_response("\x1b[6;18t"), None);
        assert_eq!(parse_cell_size_response("\x1b[6;18;9tx"), None);
    }
}
