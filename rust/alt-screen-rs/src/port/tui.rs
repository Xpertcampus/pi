//! `TuiBase` (`packages/tui/src/tui.ts`) as the alternate screen uses it: the overlay stack and its handles,
//! `resolveOverlayLayout`, `compositeOverlays`, `hideImagesUnderOverlay`, overlay visibility and focus with focus
//! restore, `setFocus`, `dispatchMouseEvent`, `Container.handleMouse`, mouse dispatch to overlays, input routing,
//! `extractCursorPosition`, `resolveFakeCursors` and `applyLineResets`. Shared with tui-core-rs: copied from
//! rust/tui-core-rs/src/port.rs, on this crate's arena, with the Kitty registry connected (tui-core-rs assumes it
//! empty) and `hideTerminalCursor` honouring `stopped`.

use serde_json::{Value, json};

use super::image::{image_extent, is_image_line, strip_image_sequences};
use super::layout::composite_tui_line;
use super::utils::{js_max as max, js_min as min, normalize_terminal_output, slice, width_of};
use super::{Kind, Obj, R, World, defined, num, truthy};
use crate::js;

pub(crate) const CURSOR_MARKER: &str = "\x1b_pi:c\x07";
const FAKE_CURSOR_START: &str = "\x1b_pi:fc\x07";
const FAKE_CURSOR_END: &str = "\x1b_pi:/fc\x07";
// recorded-literal: the original spells it "\x1b[0m\x1b]8;;\x07" (tui.ts:479)
pub(crate) const SEGMENT_RESET: &str = "\x1b[0m\x1b]8;;\x07";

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
pub(crate) fn retarget_mouse_event(mut event: Obj, target: &Obj) -> Obj {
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

pub(crate) struct Entry {
    pub(crate) component: usize,
    options: Obj,
    pre_focus: Option<usize>,
    hidden: bool,
    focus_order: u64,
    /// `[row, col, width, height]`.
    pub(crate) bounds: Option<[f64; 4]>,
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

/// `TuiBase`'s state.
pub(crate) struct Base {
    pub(crate) show_hardware_cursor: bool,
    pub(crate) focused: Option<usize>,
    /// Every overlay entry ever shown; `handles` maps the wrapper's handles to them, `stack` holds those still shown.
    pub(crate) entries: Vec<Entry>,
    pub(crate) handles: Vec<usize>,
    pub(crate) stack: Vec<usize>,
    focus_order_counter: u64,
    layouts: Vec<Layout>,
    restore: Restore,
    pub(crate) stopped: bool,
    pub(crate) content_changed: bool,
    pub(crate) full_redraws: f64,
}

impl Base {
    pub(crate) fn new(show_hardware_cursor: Option<bool>) -> Base {
        Base {
            show_hardware_cursor: show_hardware_cursor.unwrap_or(false),
            focused: None,
            entries: Vec::new(),
            handles: Vec::new(),
            stack: Vec::new(),
            focus_order_counter: 0,
            layouts: Vec::new(),
            restore: Restore::Inactive,
            stopped: false,
            content_changed: true,
            full_redraws: 0.0,
        }
    }
}

impl World {
    pub(crate) fn hide_terminal_cursor(&mut self) {
        if !self.tui.stopped {
            self.event(vec![json!("hideCursor")]);
        }
    }

    /// Port of `dispatchMouseEvent` (`tui.ts:86`).
    pub(crate) fn dispatch(&mut self, id: usize, event: Obj) -> R<Option<Obj>> {
        let Some(mut result) = self.handle_mouse(id, event.clone())? else {
            return Ok(None);
        };
        if result.contains_key("target") {
            if truthy(result.get("focus")) && self.flags[id].input {
                result.insert("focusTarget".into(), json!(id));
            }
            return Ok(Some(result));
        }
        let (handled, capture, focus) = (
            truthy(result.get("handled")),
            truthy(result.get("capture")),
            truthy(result.get("focus")),
        );
        if !handled && !capture && !focus {
            return Ok(None);
        }
        result.insert("handled".into(), Value::Bool(true));
        if focus {
            result.insert("focusTarget".into(), json!(id));
        }
        let field = |k: &str| num(event.get(k)).unwrap_or(f64::NAN);
        let copy = |k: &str| {
            event
                .get(k)
                .filter(|v| !js::is_undefined(v))
                .cloned()
                .unwrap_or_else(js::undefined)
        };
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
        Ok(Some(result))
    }

    /// Whether `component.handleMouse` is `Container.prototype.handleMouse` (every container kind here).
    pub(crate) fn has_container_mouse(&self, id: usize) -> bool {
        self.is_container(id)
    }

    /// `handleMouse`: a leaf's recorded result, `Container.handleMouse` (`tui.ts:460`), or the implicit document's.
    fn handle_mouse(&mut self, id: usize, event: Obj) -> R<Option<Obj>> {
        let field = |k: &str| num(event.get(k)).unwrap_or(f64::NAN);
        let children = match &self.nodes[id] {
            Kind::Leaf(leaf) => {
                let Some(result) = leaf.mouse.clone() else {
                    return Ok(None);
                };
                let ext = self.ext(id);
                self.event(vec![json!("mouse"), ext, Value::Object(event)]);
                return Ok(result);
            }
            Kind::Search(_) => return Ok(None),
            Kind::Document => self.roots.clone(),
            _ => self.children_of(id),
        };
        let (y, width) = (field("y"), field("width"));
        if y < 0.0 || y >= field("height") {
            return Ok(None);
        }
        let cached = self.child_lines[id]
            .as_ref()
            .filter(|l| l.width == width)
            .map(|l| (l.children.clone(), l.heights.clone()));
        let (children, heights) = match cached {
            Some(c) => c,
            None => {
                let mut heights = Vec::new();
                for &c in &children {
                    heights.push(self.render(c, width)?.len());
                }
                (children, heights)
            }
        };
        let Some(mut result) = self.dispatch_to_child_lines(&children, &heights, event)? else {
            return Ok(None);
        };
        // The implicit document is the TUI itself, which has no `handleInput`.
        if truthy(result.get("focus")) && self.flags[id].input {
            result.insert("focusTarget".into(), json!(id));
        }
        Ok(Some(result))
    }

    /// Port of `dispatchMouseToChildLines` (`tui.ts:416`).
    fn dispatch_to_child_lines(
        &mut self,
        children: &[usize],
        heights: &[usize],
        mut event: Obj,
    ) -> R<Option<Obj>> {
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
        Ok(None)
    }

    fn contains_component(&self, root: usize, target: usize) -> bool {
        root == target
            || (self.is_container(root)
                && self
                    .children_of(root)
                    .iter()
                    .any(|&c| self.contains_component(c, target)))
    }

    fn is_component_mounted(&self, c: usize) -> bool {
        self.mounted_roots()
            .iter()
            .any(|&r| self.contains_component(r, c))
    }

    fn non_capturing(&self, e: usize) -> bool {
        truthy(self.tui.entries[e].options.get("nonCapturing"))
    }

    /// `isOverlayVisible`; `visible` is the smallest terminal size the overlay shows at.
    fn is_overlay_visible(&self, e: usize) -> bool {
        let entry = &self.tui.entries[e];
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
        for &e in &self.tui.stack {
            if self.non_capturing(e) || !self.is_overlay_visible(e) {
                continue;
            }
            if topmost
                .is_none_or(|t| self.tui.entries[e].focus_order > self.tui.entries[t].focus_order)
            {
                topmost = Some(e);
            }
        }
        topmost
    }

    fn find_entry(&self, c: Option<usize>, visible: bool) -> Option<usize> {
        let c = c?;
        self.tui.stack.iter().copied().find(|&e| {
            self.tui.entries[e].component == c && (!visible || self.is_overlay_visible(e))
        })
    }

    pub(crate) fn is_overlay_focused(&self) -> bool {
        self.find_entry(self.tui.focused, true).is_some()
    }

    pub(crate) fn has_overlay(&self) -> bool {
        self.tui.stack.iter().any(|&e| self.is_overlay_visible(e))
    }

    /// The handle's `isFocused()`.
    pub(crate) fn entry_focused(&self, e: usize) -> bool {
        self.tui.focused == Some(self.tui.entries[e].component)
    }

    /// The handle's `getBounds()`.
    pub(crate) fn entry_bounds(&self, e: usize) -> Option<[f64; 4]> {
        if !self.tui.stack.contains(&e) || !self.is_overlay_visible(e) {
            return None;
        }
        self.tui.entries[e].bounds
    }

    fn visible_restore(&self) -> Restore {
        match self.tui.restore.overlay() {
            Some(o) if !self.tui.stack.contains(&o) || !self.is_overlay_visible(o) => {
                Restore::Inactive
            }
            _ => self.tui.restore,
        }
    }

    fn clear_restore_for(&mut self, e: usize) {
        if self.tui.restore.overlay() == Some(e) {
            self.tui.restore = Restore::Inactive;
        }
    }

    fn resolve_blocked_resume(&mut self, overlay: usize, resume: Resume) -> Option<usize> {
        match resume {
            Resume::RestoreOverlay => Some(self.tui.entries[overlay].component),
            Resume::FocusTarget(t) => {
                self.tui.restore = Restore::Inactive;
                t
            }
        }
    }

    fn is_overlay_focus_ancestor(&self, e: usize, c: usize) -> bool {
        let mut visited = Vec::new();
        let mut current = self.tui.entries[e].pre_focus;
        while let Some(cur) = current.filter(|cur| !visited.contains(cur)) {
            visited.push(cur);
            if cur == c {
                return true;
            }
            current = self
                .find_entry(Some(cur), false)
                .and_then(|o| self.tui.entries[o].pre_focus);
        }
        false
    }

    fn retarget_pre_focus(&mut self, removed: usize) {
        let (component, pre_focus) = (
            self.tui.entries[removed].component,
            self.tui.entries[removed].pre_focus,
        );
        for &e in &self.tui.stack {
            if e != removed && self.tui.entries[e].pre_focus == Some(component) {
                self.tui.entries[e].pre_focus = pre_focus;
            }
        }
    }

    pub(crate) fn set_focus(&mut self, c: Option<usize>) {
        self.set_focus_internal(c, true);
    }

    fn set_focused_flag(&mut self, id: usize, focused: bool) {
        if self.flags[id].focused.is_some() {
            self.flags[id].focused = Some(focused);
            if let Kind::Search(b) = &mut self.nodes[id] {
                b.set_focused(focused);
            }
        }
    }

    /// `setFocusInternal`; `clear` is the `"clear"` overlay focus restore policy.
    fn set_focus_internal(&mut self, component: Option<usize>, clear: bool) {
        // Focused components draw a cursor, so a focus change must not reuse earlier output.
        self.tui.content_changed = true;
        let previous = self.tui.focused;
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
                        self.tui.restore = Restore::Blocked {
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
                        self.tui.restore = Restore::Blocked {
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
            (None, _) if clear => self.tui.restore = Restore::Inactive,
            _ => {}
        }
        if let Some(p) = self.tui.focused {
            self.set_focused_flag(p, false);
        }
        self.tui.focused = next;
        if let Some(n) = next {
            self.set_focused_flag(n, true);
        }
        if let Some(e) = self.find_entry(next, true) {
            self.tui.restore = Restore::Eligible(e);
        }
    }

    /// `showOverlay`; returns the entry, whose index is also the wrapper's handle.
    pub(crate) fn show_overlay(&mut self, component: usize, options: Obj) -> usize {
        self.tui.focus_order_counter += 1;
        let e = self.tui.entries.len();
        self.tui.entries.push(Entry {
            component,
            options,
            pre_focus: self.tui.focused,
            hidden: false,
            focus_order: self.tui.focus_order_counter,
            bounds: None,
        });
        self.tui.handles.push(e);
        self.tui.stack.push(e);
        if !self.non_capturing(e) && self.is_overlay_visible(e) {
            self.set_focus(Some(component));
        }
        self.hide_terminal_cursor();
        self.request_render();
        e
    }

    /// The handle's `hide()`.
    pub(crate) fn hide_entry(&mut self, e: usize) {
        let Some(index) = self.tui.stack.iter().position(|&x| x == e) else {
            return;
        };
        self.clear_restore_for(e);
        self.retarget_pre_focus(e);
        self.tui.stack.remove(index);
        let (component, pre_focus) = (self.tui.entries[e].component, self.tui.entries[e].pre_focus);
        if self.tui.focused == Some(component) {
            let top = self.topmost_visible_overlay();
            self.set_focus(top.map(|t| self.tui.entries[t].component).or(pre_focus));
        }
        if self.tui.stack.is_empty() {
            self.hide_terminal_cursor();
        }
        self.request_render();
    }

    pub(crate) fn set_hidden(&mut self, e: usize, hidden: bool) {
        if self.tui.entries[e].hidden == hidden {
            return;
        }
        self.tui.entries[e].hidden = hidden;
        let component = self.tui.entries[e].component;
        if hidden {
            self.clear_restore_for(e);
            if self.tui.focused == Some(component) {
                let top = self.topmost_visible_overlay();
                let pre_focus = self.tui.entries[e].pre_focus;
                self.set_focus(top.map(|t| self.tui.entries[t].component).or(pre_focus));
            }
        } else if !self.non_capturing(e) && self.is_overlay_visible(e) {
            self.tui.focus_order_counter += 1;
            self.tui.entries[e].focus_order = self.tui.focus_order_counter;
            self.set_focus(Some(component));
        }
        self.request_render();
    }

    pub(crate) fn focus_overlay(&mut self, e: usize) {
        if !self.tui.stack.contains(&e) || !self.is_overlay_visible(e) {
            return;
        }
        self.tui.focus_order_counter += 1;
        self.tui.entries[e].focus_order = self.tui.focus_order_counter;
        self.set_focus(Some(self.tui.entries[e].component));
        self.request_render();
    }

    /// `unfocus`; `target` is `Some` when called with options.
    pub(crate) fn unfocus(&mut self, e: usize, target: Option<Option<usize>>) {
        let component = self.tui.entries[e].component;
        let is_focused = self.tui.focused == Some(component);
        let restore = self.tui.restore;
        if !is_focused && restore.overlay() != Some(e) {
            return;
        }
        if let Restore::Blocked {
            overlay,
            blocked_by,
            ..
        } = restore
            && overlay == e
            && self.tui.focused == Some(blocked_by)
        {
            self.tui.restore = match target {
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
                Some(t) if t != e => Some(self.tui.entries[t].component),
                _ => self.tui.entries[e].pre_focus,
            };
            self.set_focus(target.unwrap_or(fallback));
        }
        self.request_render();
    }

    pub(crate) fn resolve_mouse_focus_target(&self, c: usize) -> usize {
        self.tui
            .stack
            .iter()
            .rev()
            .find(|&&e| {
                self.is_overlay_visible(e)
                    && self.contains_component(self.tui.entries[e].component, c)
            })
            .map_or(c, |&e| self.tui.entries[e].component)
    }

    /// `dispatchMouseToOverlay`: whether an overlay is under the pointer, and its result.
    pub(crate) fn dispatch_mouse_to_overlay(&mut self, event: &Obj) -> R<(bool, Option<Obj>)> {
        let field = |k: &str| num(event.get(k)).unwrap_or(f64::NAN);
        let (sx, sy) = (field("screenX"), field("screenY"));
        let hit = self.tui.layouts.iter().rev().find(|l| {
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
            return Ok((false, None));
        };
        let component = self.tui.entries[entry].component;
        let mut e = event.clone();
        e.insert("x".into(), js::number(sx - col));
        e.insert("y".into(), js::number(sy - row));
        e.insert("width".into(), js::number(width));
        e.insert("height".into(), js::number(height));
        let result = self.dispatch(component, e)?.map(|mut r| {
            if truthy(r.get("focus")) {
                r.insert("focusTarget".into(), json!(component));
            }
            r
        });
        Ok((true, result))
    }

    /// `resolveFakeCursors`.
    pub(crate) fn resolve_fake_cursors(&self, lines: Vec<String>) -> Vec<String> {
        lines
            .into_iter()
            .map(|line| {
                if !line.contains(FAKE_CURSOR_START) {
                    return line;
                }
                let resolved = if self.tui.show_hardware_cursor {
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
    pub(crate) fn composite_overlays(
        &mut self,
        lines: Vec<String>,
        term_width: f64,
        term_height: f64,
    ) -> R<Vec<String>> {
        if self.tui.stack.is_empty() {
            self.tui.layouts.clear();
            return Ok(lines);
        }
        let mut result = lines;
        for e in self.tui.stack.clone() {
            self.tui.entries[e].bounds = None;
        }
        let mut visible: Vec<usize> = self
            .tui
            .stack
            .iter()
            .copied()
            .filter(|&e| self.is_overlay_visible(e))
            .collect();
        visible.sort_by_key(|&e| self.tui.entries[e].focus_order);
        let mut rendered = Vec::new();
        let mut min_lines_needed = result.len() as f64;
        for e in visible {
            let options = self.tui.entries[e].options.clone();
            let (width, _, _, max_height) =
                resolve_overlay_layout(&options, 0.0, term_width, term_height);
            let lines = self.render(self.tui.entries[e].component, width)?;
            let mut overlay_lines = self.resolve_fake_cursors((*lines).clone());
            if let Some(h) = max_height
                && overlay_lines.len() as f64 > h
            {
                overlay_lines.truncate(h.max(0.0) as usize);
            }
            let height = overlay_lines.len() as f64;
            let (_, row, col, _) =
                resolve_overlay_layout(&options, height, term_width, term_height);
            self.tui.entries[e].bounds = Some([row, col, width, height]);
            min_lines_needed = max(min_lines_needed, row + height);
            rendered.push((e, overlay_lines, row, col, width));
        }
        self.tui.layouts = rendered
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
            if i.fract() == 0.0 && i >= 0.0 && (i as usize) < lines.len() {
                Ok(i as usize)
            } else {
                Err("TypeError: Cannot read properties of undefined".into())
            }
        };
        for (_, overlay_lines, row, col, w) in &rendered {
            let height = overlay_lines.len() as f64;
            // `hideImagesUnderOverlay`.
            if height != 0.0 {
                let mut index = max(0.0, viewport_start - self.images.max_rows);
                while index < result.len() as f64 {
                    let i = line_at(&result, index)?;
                    if let Some((first, last, start_col, end_col)) =
                        image_extent(&self.images, &result[i])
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

    /// `extractCursorPosition`: `(row, col)`, with the markers stripped from that row.
    pub(crate) fn extract_cursor_position(
        lines: &mut [String],
        height: f64,
    ) -> Option<(usize, f64)> {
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
    pub(crate) fn apply_line_resets(lines: Vec<String>) -> Vec<String> {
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

    /// `handleTerminalInput`. No colour query is pending, so `consumeTerminalColorResponse` takes nothing, and no
    /// colour scheme listener or debug handler is registered.
    pub(crate) fn handle_terminal_input(&mut self, data: String) -> R<()> {
        if parse_color_scheme_report(&data) {
            return Ok(());
        }
        if self.handle_viewport_input(&data)? {
            return Ok(());
        }
        if data.is_empty() {
            return Ok(());
        }
        if let Some((height, width)) = parse_cell_size_response(&data) {
            if height > 0.0 && width > 0.0 {
                self.invalidate_all();
                self.request_render();
            }
            return Ok(());
        }
        if let Some(e) = self.find_entry(self.tui.focused, false)
            && !self.is_overlay_visible(e)
        {
            match self.topmost_visible_overlay() {
                Some(top) => self.set_focus(Some(self.tui.entries[top].component)),
                None => self.set_focus_internal(self.tui.entries[e].pre_focus, false),
            }
        }
        if self.find_entry(self.tui.focused, false).is_none() {
            match self.visible_restore() {
                Restore::Eligible(o) => self.set_focus(Some(self.tui.entries[o].component)),
                Restore::Blocked {
                    overlay,
                    blocked_by,
                    resume,
                } if Some(blocked_by) != self.tui.focused => match resume {
                    Resume::RestoreOverlay => {
                        self.set_focus(Some(self.tui.entries[overlay].component));
                    }
                    Resume::FocusTarget(t) => {
                        self.tui.restore = Restore::Inactive;
                        self.set_focus(t);
                    }
                },
                _ => {}
            }
        }
        if let Some(f) = self.tui.focused
            && self.flags[f].input
        {
            if super::keys::is_key_release(&data) && !self.flags[f].wants_release {
                return Ok(());
            }
            if matches!(self.nodes[f], Kind::Search(_)) {
                self.search_box_input(f, &data)?;
            } else {
                let ext = self.ext(f);
                self.event(vec![json!("input"), ext, json!(data)]);
            }
            self.immediate_render();
        }
        Ok(())
    }
}

/// `parseTerminalColorSchemeReport` (`/^(?:\x1b\[\?997;(1|2)n)+$/`) matched, shared with terminal-colors-rs.
fn parse_color_scheme_report(data: &str) -> bool {
    let mut rest = data;
    let mut any = false;
    while let Some(tail) = rest.strip_prefix("\x1b[?997;") {
        let Some(tail) = tail.strip_prefix(['1', '2']) else {
            return false;
        };
        let Some(tail) = tail.strip_prefix('n') else {
            return false;
        };
        rest = tail;
        any = true;
    }
    rest.is_empty() && any
}

/// `/^\x1b\[6;(\d+);(\d+)t$/`, parsed: `(height, width)`.
fn parse_cell_size_response(data: &str) -> Option<(f64, f64)> {
    let body = data.strip_prefix("\x1b[6;")?.strip_suffix('t')?;
    let (h, w) = body.split_once(';')?;
    let digits = |d: &str| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit());
    (digits(h) && digits(w)).then(|| Some((h.parse().ok()?, w.parse().ok()?)))?
}
