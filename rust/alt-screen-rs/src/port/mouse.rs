//! `TuiAltScreen`'s input side (`tui-alt-screen.ts`): viewport keys (`handleViewportInput`), wheel and SGR/X10 mouse
//! parsing, mouse dispatch to overlays and layout components with capture and click counts, the scroll bar (hover,
//! press, drag), the scroll-to-end indicator click, right-click paste, text selection (character, word and line
//! granularity, auto-scroll at the edges), OSC 8 clicks and copy (OSC 52 or the `copySelection` callback).

use serde_json::{Value, json};

use super::alt::{Click, ComponentClick, Granularity, Point, Range};
use super::editor::intl_words;
use super::image::is_image_line;
use super::layout::{Frame, scrollbar_geometry};
use super::utils::{
    ansi_len, grapheme_cell_range, js_max as max, js_min as min, osc8_link_at_column, slice,
    strip_terminal_sequences, width_of,
};
use super::{Kind, Obj, R, World, keys, num, truthy};
use crate::js;

const PAGE_SCROLL_OVERLAP: f64 = 4.0;
const ALT_WHEEL_SCROLL_MULTIPLIER: f64 = 5.0;
const DOUBLE_CLICK_INTERVAL_MS: f64 = 500.0;
const COPY_ERROR_FLASH_DURATION_MS: f64 = 5000.0;
const FOCUS_IN: &str = "\x1b[I";
const FOCUS_OUT: &str = "\x1b[O";
/// iTerm2's default "characters considered part of a word".
const WORD_JOINERS: [&str; 7] = ["/", "-", "+", "\\", "~", "_", "."];

/// `SgrMouseEvent`.
#[derive(Clone, Copy)]
struct Sgr {
    button: f64,
    x: f64,
    y: f64,
    release: bool,
}

/// `(button & bit) !== 0`, with JS's 32-bit bitwise operators.
fn bit(button: f64, mask: i64) -> bool {
    (to_int32(button) & mask) != 0
}

fn to_int32(x: f64) -> i64 {
    if !x.is_finite() {
        return 0;
    }
    i64::from(x.trunc().rem_euclid(4_294_967_296.0) as u32 as i32)
}

/// `/^\x1b\[<(\d+);(\d+);(\d+)([Mm])$/`: button, x, y and the final byte.
fn parse_sgr(data: &str) -> Option<(f64, f64, f64, bool)> {
    let body = data.strip_prefix("\x1b[<")?;
    let (body, release) = match body.strip_suffix('M') {
        Some(b) => (b, false),
        None => (body.strip_suffix('m')?, true),
    };
    let mut parts = body.split(';');
    let mut next = || {
        let p = parts.next()?;
        (!p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())).then(|| p.parse::<f64>().ok())?
    };
    let (b, x, y) = (next()?, next()?, next()?);
    parts.next().is_none().then_some((b, x, y, release))
}

/// `data.length === 6 && data.startsWith("\x1b[M")`: the three code units after the prefix.
fn parse_x10(data: &str) -> Option<[f64; 3]> {
    let units: Vec<u16> = data.encode_utf16().collect();
    (units.len() == 6 && units[..3] == [0x1b, 0x5b, 0x4d]).then(|| {
        [
            f64::from(units[3]),
            f64::from(units[4]),
            f64::from(units[5]),
        ]
    })
}

/// `parseWheelEvent`: direction, x, y, button.
fn parse_wheel(data: &str) -> Option<(f64, f64, f64, f64)> {
    let (button, x, y) = if let Some((b, x, y, _)) = parse_sgr(data) {
        (b, x - 1.0, y - 1.0)
    } else {
        let [b, x, y] = parse_x10(data)?;
        (b - 32.0, x - 33.0, y - 33.0)
    };
    if !bit(button, 64) {
        return None;
    }
    let direction = match to_int32(button) & 3 {
        0 => -1.0,
        1 => 1.0,
        _ => return None,
    };
    Some((direction, x, y, button))
}

fn decode_button(button: f64) -> &'static str {
    match to_int32(button) & 3 {
        0 => "left",
        1 => "middle",
        2 => "right",
        _ => "none",
    }
}

fn field(o: &Obj, k: &str) -> f64 {
    num(o.get(k)).unwrap_or(f64::NAN)
}

impl World {
    fn binding(data: &str, id: &str) -> bool {
        let keys: &[&str] = match id {
            "pageUp" => &["pageUp"],
            "pageDown" => &["pageDown"],
            "previousPrompt" => &["ctrl+shift+up", "ctrl+up"],
            "nextPrompt" => &["ctrl+shift+down", "ctrl+down"],
            "search" => &["ctrl+shift+f"],
            "searchNext" => &["enter", "ctrl+g"],
            "searchPrevious" => &["shift+enter", "ctrl+shift+g"],
            "searchClose" => &["escape"],
            "top" => &["ctrl+home"],
            "bottom" => &["ctrl+end"],
            _ => &[],
        };
        keys.iter().any(|key| {
            keys::parse_key_id(key)
                .is_some_and(|(key, modifier)| keys::matches_key_str(data, &key, modifier))
        })
    }

    fn search_overlay_focused(&self) -> bool {
        self.alt
            .search
            .as_ref()
            .and_then(|s| s.overlay)
            .is_some_and(|e| self.entry_focused(e))
    }

    /// `shouldDeferViewportInput`.
    fn should_defer_viewport_input(&self) -> bool {
        if self.tui.focused.is_some_and(|f| self.flags[f].captures) {
            return true;
        }
        self.is_overlay_focused() && !self.search_overlay_focused()
    }

    pub(crate) fn clear_component_mouse_gesture(&mut self) {
        self.alt.mouse_capture = None;
        self.alt.press_target = None;
        self.alt.press_point = None;
        self.alt.press_moved = false;
    }

    fn primary_viewport_height(&self) -> f64 {
        self.view(self.primary_scroll_view())
            .map_or(0.0, |v| v.viewport_height)
    }

    /// `handleViewportInput`: whether it consumed the input.
    pub(crate) fn handle_viewport_input(&mut self, data: &str) -> R<bool> {
        if data == FOCUS_OUT {
            let had = self.alt.press_active;
            let had_non_empty = had && self.selection_bounds().is_some();
            self.alt.press_active = false;
            self.stop_selection_auto_scroll();
            self.stop_scrollbar_hover()?;
            if self.set_search_hover(None) {
                self.request_render();
            }
            self.alt.scrollbar_drag = None;
            self.alt.pressed_url = None;
            self.alt.dragged = false;
            self.clear_component_mouse_gesture();
            self.alt.last_component_click = None;
            if had {
                self.alt.anchor = None;
                self.alt.focus = None;
                self.alt.granularity = Granularity::Character;
                self.alt.initial = None;
                if had_non_empty {
                    self.request_render();
                }
            }
            self.alt.last_click = None;
            return Ok(true);
        }
        if data == FOCUS_IN {
            return Ok(true);
        }
        if let Some((direction, x, y, button)) = parse_wheel(data) {
            let lines = self.alt.wheel.next(direction, self.now);
            let delta = direction
                * if bit(button, 8) {
                    lines * ALT_WHEEL_SCROLL_MULTIPLIER
                } else {
                    lines
                };
            let event = self.mouse_event("wheel", button, x, y, Some(delta), None);
            let (hit, result) = self.dispatch_mouse_to_overlay(&event)?;
            let result = match result {
                Some(r) => Some(r),
                None if !hit => self.dispatch_mouse_to_layout(&event)?,
                None => None,
            };
            if let Some(result) = result {
                if self.apply_mouse_dispatch_result(&event, &result) {
                    self.request_render();
                }
                return Ok(true);
            }
            self.route_wheel(x, y, delta)?;
            return Ok(true);
        }
        if let Some((button, x, y, release)) = parse_sgr(data) {
            self.handle_mouse_event(Sgr {
                button,
                x: x - 1.0,
                y: y - 1.0,
                release,
            })?;
            return Ok(true);
        }
        if parse_x10(data).is_some() {
            return Ok(true);
        }
        let release = keys::is_key_release(data);
        if World::binding(data, "search") {
            if !release {
                self.toggle_search();
            }
            return Ok(true);
        }
        if self.search_overlay_focused() {
            for (id, direction) in [("searchNext", 1.0), ("searchPrevious", -1.0)] {
                if World::binding(data, id) {
                    if !release {
                        self.navigate_search(direction);
                    }
                    return Ok(true);
                }
            }
            if World::binding(data, "searchClose") {
                if !release {
                    self.close_search();
                }
                return Ok(true);
            }
        }
        if self.should_defer_viewport_input() {
            return Ok(false);
        }
        let page = max(1.0, self.primary_viewport_height() - PAGE_SCROLL_OVERLAP);
        for (id, lines) in [("pageUp", -page), ("pageDown", page)] {
            if World::binding(data, id) {
                if !release {
                    self.scroll_viewport_by(lines)?;
                }
                return Ok(true);
            }
        }
        for (id, direction) in [("previousPrompt", -1.0), ("nextPrompt", 1.0)] {
            if World::binding(data, id) {
                if !release {
                    self.scroll_to_prompt(direction)?;
                }
                return Ok(true);
            }
        }
        if World::binding(data, "top") {
            if !release {
                self.scroll_to_top()?;
            }
            return Ok(true);
        }
        if World::binding(data, "bottom") {
            if !release {
                self.scroll_to_bottom()?;
            }
            return Ok(true);
        }
        Ok(false)
    }

    pub(crate) fn scroll_viewport_by(&mut self, lines: f64) -> R<()> {
        let view = self.primary_scroll_view();
        self.scroll_by(view, lines)?;
        self.view_render();
        Ok(())
    }

    pub(crate) fn scroll_to_top(&mut self) -> R<()> {
        let view = self.primary_scroll_view();
        self.scroll_to_start(view)?;
        self.view_render();
        Ok(())
    }

    pub(crate) fn scroll_to_bottom(&mut self) -> R<()> {
        let view = self.primary_scroll_view();
        self.scroll_to_end(view)?;
        self.view_render();
        Ok(())
    }

    /// `scrollToPrompt`: the next or previous row that starts with OSC 133 `A`.
    fn scroll_to_prompt(&mut self, direction: f64) -> R<()> {
        let Some(frame) = &self.alt.current else {
            return Ok(());
        };
        let view = self.primary_scroll_view();
        let Some(lines) = frame.scroll_content(view) else {
            return Ok(());
        };
        let mut row = self.view(view).map_or(0.0, |v| v.scroll_top) + direction;
        while row >= 0.0 && row < lines.len() as f64 {
            let line = &lines[row as usize];
            let prompt = line
                .strip_prefix("\x1b]133;A")
                .is_some_and(|r| r.starts_with('\x07') || r.starts_with("\x1b\\"));
            if prompt {
                self.scroll_to(view, row, false)?;
                self.view_render();
                return Ok(());
            }
            row += direction;
        }
        Ok(())
    }

    fn set_search_hover(&mut self, direction: Option<f64>) -> bool {
        let Some(component) = self.alt.search.as_ref().map(|s| s.component) else {
            return false;
        };
        match &mut self.nodes[component] {
            Kind::Search(b) => b.set_hovered(direction),
            _ => false,
        }
    }

    fn search_direction_at(&self, x: f64, y: f64) -> Option<f64> {
        let search = self.alt.search.as_ref()?;
        let [row, col, width, height] = self.entry_bounds(search.overlay?)?;
        if x < col || x >= col + width || y < row || y >= row + height {
            return None;
        }
        match &self.nodes[search.component] {
            Kind::Search(b) => b.direction_at(y - row, x - col),
            _ => None,
        }
    }

    /// `handleSearchMouseEvent`.
    fn handle_search_mouse_event(&mut self, e: Sgr) -> bool {
        if self.alt.search.is_none() {
            return false;
        }
        let direction = self.search_direction_at(e.x, e.y);
        if self.set_search_hover(direction) {
            self.request_render();
        }
        let Some(direction) = direction else {
            return false;
        };
        if e.release || bit(e.button, 32) || bit(e.button, 3) {
            return false;
        }
        self.navigate_search(direction);
        true
    }

    /// `createMouseEvent`.
    fn mouse_event(
        &self,
        kind: &str,
        button: f64,
        x: f64,
        y: f64,
        wheel_delta: Option<f64>,
        click_count: Option<f64>,
    ) -> Obj {
        let mut o = Obj::new();
        let decoded = if kind == "wheel" {
            "none"
        } else {
            decode_button(button)
        };
        o.insert("type".into(), json!(kind));
        o.insert("button".into(), json!(decoded));
        for (k, v) in [("x", x), ("y", y), ("screenX", x), ("screenY", y)] {
            o.insert(k.into(), js::number(v));
        }
        o.insert("width".into(), js::number(max(1.0, self.cols)));
        o.insert("height".into(), js::number(max(1.0, self.rows)));
        o.insert("shift".into(), json!(bit(button, 4)));
        o.insert("alt".into(), json!(bit(button, 8)));
        o.insert("ctrl".into(), json!(bit(button, 16)));
        if let Some(d) = wheel_delta {
            o.insert("wheelDelta".into(), js::number(d));
        }
        if let Some(c) = click_count {
            o.insert("clickCount".into(), js::number(c));
        }
        o
    }

    /// `dispatchMouseToLayout`.
    fn dispatch_mouse_to_layout(&mut self, event: &Obj) -> R<Option<Obj>> {
        let Some(frame) = &self.alt.current else {
            return Ok(None);
        };
        let boxes = frame.boxes_rect_at(field(event, "screenX"), field(event, "screenY"));
        let mut visited = Vec::new();
        for (component, x, y, w, h) in boxes {
            if visited.contains(&component) {
                continue;
            }
            let layout_node = matches!(self.nodes[component], Kind::Stack { .. } | Kind::Scroll(_));
            if layout_node && self.has_container_mouse(component) {
                continue;
            }
            visited.push(component);
            let mut e = event.clone();
            e.insert("x".into(), js::number(field(event, "screenX") - x));
            e.insert("y".into(), js::number(field(event, "screenY") - y));
            e.insert("width".into(), js::number(w));
            e.insert("height".into(), js::number(h));
            if let Some(result) = self.dispatch(component, e)? {
                return Ok(Some(result));
            }
        }
        Ok(None)
    }

    /// `applyMouseDispatchResult`: whether to render.
    fn apply_mouse_dispatch_result(&mut self, event: &Obj, result: &Obj) -> bool {
        let target = result.get("target").and_then(Value::as_object);
        let component = |k: &Value| k.as_u64().map(|c| c as usize);
        let raw = result
            .get("focusTarget")
            .and_then(component)
            .or_else(|| target.and_then(|t| t.get("component")).and_then(component));
        let focus_target = raw.map(|c| self.resolve_mouse_focus_target(c));
        let focus = result.get("focus") == Some(&Value::Bool(true));
        let focus_changed = focus && self.tui.focused != focus_target;
        if truthy(result.get("focus")) {
            self.set_focus(focus_target);
        }
        if truthy(result.get("capture")) {
            self.alt.mouse_capture = target.cloned();
        }
        match result
            .get("render")
            .filter(|v| !v.is_null() && !js::is_undefined(v))
        {
            Some(r) => truthy(Some(r)),
            None => {
                focus_changed
                    || matches!(
                        event.get("type").and_then(Value::as_str),
                        Some("press" | "click" | "drag" | "wheel")
                    )
            }
        }
    }

    fn dispatch_mouse_to_target(&mut self, event: &Obj, target: &Obj) -> R<Option<Obj>> {
        let component = target
            .get("component")
            .and_then(Value::as_u64)
            .unwrap_or_default() as usize;
        let e = super::tui::retarget_mouse_event(event.clone(), target);
        self.dispatch(component, e)
    }

    fn component_click_count(&mut self, target: &Obj, x: f64, y: f64) -> f64 {
        let component = target
            .get("component")
            .and_then(Value::as_u64)
            .unwrap_or_default() as usize;
        let now = self.now;
        let count = match &self.alt.last_component_click {
            Some(p)
                if now - p.timestamp <= DOUBLE_CLICK_INTERVAL_MS
                    && p.component == component
                    && p.x == x
                    && p.y == y =>
            {
                p.count % 3.0 + 1.0
            }
            _ => 1.0,
        };
        self.alt.last_component_click = Some(ComponentClick {
            timestamp: now,
            count,
            component,
            x,
            y,
        });
        count
    }

    pub(crate) fn clear_text_selection(&mut self) {
        self.stop_selection_auto_scroll();
        self.alt.press_active = false;
        self.alt.anchor = None;
        self.alt.focus = None;
        self.alt.granularity = Granularity::Character;
        self.alt.initial = None;
        self.alt.pressed_url = None;
        self.alt.dragged = false;
    }

    /// `handleMouseEvent`.
    fn handle_mouse_event(&mut self, raw: Sgr) -> R<()> {
        let motion = bit(raw.button, 32);
        let kind = if raw.release {
            "release"
        } else if motion {
            if decode_button(raw.button) == "none" {
                "move"
            } else {
                "drag"
            }
        } else {
            "press"
        };
        let event = self.mouse_event(kind, raw.button, raw.x, raw.y, None, None);

        if let Some(target) = self
            .alt
            .mouse_capture
            .clone()
            .or_else(|| self.alt.press_target.clone())
        {
            if let Some((px, py)) = self.alt.press_point
                && (raw.x != px || raw.y != py)
            {
                self.alt.press_moved = true;
                self.alt.last_component_click = None;
            }
            let mut render = false;
            if let Some(r) = self.dispatch_mouse_to_target(&event, &target)? {
                render = self.apply_mouse_dispatch_result(&event, &r);
            }
            if raw.release {
                if !self.alt.press_moved && self.alt.press_point == Some((raw.x, raw.y)) {
                    let count = self.component_click_count(&target, raw.x, raw.y);
                    let click =
                        self.mouse_event("click", raw.button, raw.x, raw.y, None, Some(count));
                    if let Some(r) = self.dispatch_mouse_to_target(&click, &target)? {
                        render = self.apply_mouse_dispatch_result(&click, &r) || render;
                    }
                }
                self.clear_component_mouse_gesture();
            }
            if render {
                self.request_render();
            }
            return Ok(());
        }

        if self.handle_search_mouse_event(raw) {
            return Ok(());
        }
        let (hit, overlay_result) = self.dispatch_mouse_to_overlay(&event)?;
        if !hit {
            if self.handle_end_indicator_mouse_event(raw)? {
                return Ok(());
            }
            let handled = self.handle_scrollbar_mouse_event(raw)?;
            if self.alt.scrollbar_drag.is_none() {
                self.update_scrollbar_hover(raw.x, raw.y)?;
            }
            if handled {
                return Ok(());
            }
        } else {
            self.stop_scrollbar_hover()?;
        }
        let result = match overlay_result {
            Some(r) => Some(r),
            None if !hit => self.dispatch_mouse_to_layout(&event)?,
            None => None,
        };
        if let Some(result) = result {
            let render = self.apply_mouse_dispatch_result(&event, &result);
            if kind == "press" {
                self.clear_text_selection();
                self.alt.press_target = result.get("target").and_then(Value::as_object).cloned();
                self.alt.press_point = Some((raw.x, raw.y));
                self.alt.press_moved = false;
            }
            if render {
                self.request_render();
            }
            return Ok(());
        }
        if self.handle_right_click_paste(raw) {
            return Ok(());
        }
        self.handle_selection_mouse_event(raw)
    }

    /// `routeWheel`.
    fn route_wheel(&mut self, x: f64, y: f64, delta: f64) -> R<()> {
        let mut remaining = delta;
        let mut seen = Vec::new();
        let views = self
            .alt
            .current
            .as_ref()
            .map(|f| f.scroll_views_at(x, y))
            .unwrap_or_default();
        for view in views {
            seen.push(view);
            remaining = self.scroll_by(view, remaining)?;
            let contain = self.view(view).is_some_and(|v| v.contain);
            if remaining == 0.0 || contain {
                break;
            }
        }
        let primary = self.primary_scroll_view();
        if remaining != 0.0 && !seen.contains(&primary) {
            self.scroll_by(primary, remaining)?;
        }
        self.update_scrollbar_hover(x, y)?;
        self.view_render();
        Ok(())
    }

    fn handle_right_click_paste(&mut self, e: Sgr) -> bool {
        if !self.opts.right_click_paste {
            return false;
        }
        let pasting_terminal = self
            .env
            .get("TERM_PROGRAM")
            .is_some_and(|t| matches!(t.to_lowercase().as_str(), "vscode" | "tabby"));
        if self.platform != "win32" || pasting_terminal || e.release || e.button != 2.0 {
            return false;
        }
        self.event(vec![json!("rightClickPaste")]);
        true
    }

    fn handle_end_indicator_mouse_event(&mut self, e: Sgr) -> R<bool> {
        let Some((row, column, width)) = self.alt.end_rect else {
            return Ok(false);
        };
        if e.release || bit(e.button, 32) || bit(e.button, 3) {
            return Ok(false);
        }
        if e.y != row || e.x < column || e.x >= column + width {
            return Ok(false);
        }
        self.scroll_to_bottom()?;
        Ok(true)
    }

    /// `getScrollbarTargetAt`: the scroll view and its geometry
    /// `(column, trackTop, trackHeight, thumbTop, thumbHeight, maxScrollTop)`.
    fn scrollbar_target_at(&self, x: f64, y: f64, hidden_auto: bool) -> Option<(usize, [f64; 6])> {
        if self.has_overlay() {
            return None;
        }
        let frame = self.alt.current.as_ref()?;
        for view in frame.scroll_views_at(x, y) {
            let geometry = frame
                .scroll_view_box(view)
                .zip(self.view(view))
                .and_then(|(b, v)| scrollbar_geometry(b, v, hidden_auto))
                .map(|g| g.parts());
            if let Some(g) = geometry
                && x == g[0]
                && y >= g[1]
                && y < g[1] + g[2]
            {
                return Some((view, g));
            }
        }
        None
    }

    fn set_scrollbar_hover(&mut self, view: Option<usize>) -> R<()> {
        if view == self.alt.scrollbar_hover {
            return Ok(());
        }
        if let Some(v) = self.alt.scrollbar_hover {
            self.set_scrollbar_active(v, false)?;
        }
        self.alt.scrollbar_hover = view;
        if let Some(v) = view {
            self.set_scrollbar_active(v, true)?;
        }
        Ok(())
    }

    fn update_scrollbar_hover(&mut self, x: f64, y: f64) -> R<()> {
        let target = self.scrollbar_target_at(x, y, true).map(|t| t.0);
        self.set_scrollbar_hover(target)
    }

    pub(crate) fn stop_scrollbar_hover(&mut self) -> R<()> {
        self.set_scrollbar_hover(None)
    }

    fn scroll_scrollbar_to_pointer(
        &mut self,
        view: usize,
        g: [f64; 6],
        pointer_y: f64,
        grab: f64,
    ) -> R<()> {
        let max_thumb = g[2] - g[4];
        let thumb = max(0.0, min(max_thumb, pointer_y - g[1] - grab));
        let top = if max_thumb == 0.0 {
            0.0
        } else {
            js::math_round(thumb / max_thumb * g[5])
        };
        self.scroll_to(view, top, false)
    }

    fn handle_scrollbar_mouse_event(&mut self, e: Sgr) -> R<bool> {
        if let Some((view, grab)) = self.alt.scrollbar_drag {
            if e.release {
                self.alt.scrollbar_drag = None;
                return Ok(true);
            }
            let geometry = self.alt.current.as_ref().and_then(|f| {
                let b = f.scroll_view_box(view)?;
                scrollbar_geometry(b, self.view(view)?, false).map(|g| g.parts())
            });
            if let Some(g) = geometry {
                self.scroll_scrollbar_to_pointer(view, g, e.y, grab)?;
            }
            return Ok(true);
        }
        if e.release || bit(e.button, 32) || bit(e.button, 3) {
            return Ok(false);
        }
        let Some((view, g)) = self.scrollbar_target_at(e.x, e.y, false) else {
            return Ok(false);
        };
        self.stop_selection_auto_scroll();
        self.alt.press_active = false;
        self.alt.anchor = None;
        self.alt.focus = None;
        self.alt.granularity = Granularity::Character;
        self.alt.initial = None;
        self.alt.last_click = None;
        self.alt.pressed_url = None;
        self.alt.dragged = false;
        self.set_scrollbar_hover(Some(view))?;
        let on_thumb = e.y >= g[3] && e.y < g[3] + g[4];
        let grab = if on_thumb {
            e.y - g[3]
        } else {
            (g[4] / 2.0).floor()
        };
        if !on_thumb {
            self.scroll_scrollbar_to_pointer(view, g, e.y, grab)?;
        }
        self.alt.scrollbar_drag = Some((view, grab));
        Ok(true)
    }

    /// The visible rows of a scroll view's box: `(box, visibleTop, visibleBottom)`.
    fn visible_rows(&self, frame: &Frame, view: usize) -> Option<(super::layout::Rect, f64, f64)> {
        let b = frame.scroll_view_box(view)?;
        let (r, c) = (b.rect, b.clip);
        if r.height <= 0.0 || c.height <= 0.0 {
            return None;
        }
        let top = max(max(0.0, r.y), c.y);
        let bottom = min(
            min(self.rows - 1.0, r.y + r.height - 1.0),
            c.y + c.height - 1.0,
        );
        Some((r, top, bottom))
    }

    /// `getScrollSelectionPoint`.
    fn scroll_selection_point(&self, view: usize, x: f64, y: f64) -> Option<Point> {
        let frame = self.alt.current.as_ref()?;
        let (r, top, bottom) = self.visible_rows(frame, view)?;
        if bottom < top {
            return None;
        }
        let pointer_row = max(top, min(bottom, y));
        let content_len = frame.scroll_content(view).map_or(1.0, |l| l.len() as f64);
        let max_content_row = max(0.0, content_len - 1.0);
        let scroll_top = self.view(view).map_or(0.0, |v| v.scroll_top);
        Some(Point {
            row: max(0.0, min(max_content_row, scroll_top + pointer_row - r.y)),
            col: max(0.0, min(r.width - 1.0, x - r.x)),
            view: Some(view),
            boundary: false,
        })
    }

    fn selection_point(&self, e: Sgr, view: Option<usize>) -> Point {
        if let Some(p) = view.and_then(|v| self.scroll_selection_point(v, e.x, e.y)) {
            return p;
        }
        Point {
            row: max(0.0, min(self.rows - 1.0, e.y)),
            col: max(0.0, min(self.cols - 1.0, e.x)),
            view: None,
            boundary: false,
        }
    }

    fn selection_source_line(&self, p: &Point) -> String {
        if let (Some(view), Some(frame)) = (p.view, &self.alt.current)
            && let Some(lines) = frame.scroll_content(view)
        {
            let line = (p.row >= 0.0 && p.row.fract() == 0.0)
                .then(|| lines.get(p.row as usize))
                .flatten();
            return line.cloned().unwrap_or_default();
        }
        self.screen_line(p.row).to_string()
    }

    /// `getWordSelection`.
    fn word_selection(&self, p: &Point) -> Option<Range> {
        let line = strip_terminal_sequences(&self.selection_source_line(p)).into_owned();
        let units: Vec<u16> = line.encode_utf16().collect();
        let mut segments = Vec::new();
        let mut start = 0.0;
        for s in intl_words(&units) {
            let text = String::from_utf16_lossy(&s.units);
            let end = start + width_of(&text);
            let joiner = WORD_JOINERS.contains(&text.as_str());
            segments.push((start, end, s.word_like || joiner, joiner));
            start = end;
        }
        let clicked = segments.iter().position(|s| p.col >= s.0 && p.col < s.1)?;
        let can_join =
            |l: &(f64, f64, bool, bool), r: &(f64, f64, bool, bool)| l.2 && r.2 && (l.3 || r.3);
        let (mut sel_start, mut sel_end) = (segments[clicked].0, segments[clicked].1);
        let mut i = clicked;
        while i > 0 && can_join(&segments[i - 1], &segments[i]) {
            sel_start = segments[i - 1].0;
            i -= 1;
        }
        let mut i = clicked;
        while i + 1 < segments.len() && can_join(&segments[i], &segments[i + 1]) {
            sel_end = segments[i + 1].1;
            i += 1;
        }
        Some(Range {
            start: Point {
                col: sel_start,
                ..p.clone()
            },
            end: Point {
                col: sel_end,
                boundary: true,
                ..p.clone()
            },
        })
    }

    fn line_selection(&self, p: &Point) -> Range {
        Range {
            start: Point {
                col: 0.0,
                ..p.clone()
            },
            end: Point {
                col: width_of(&self.selection_source_line(p)),
                boundary: true,
                ..p.clone()
            },
        }
    }

    fn update_selection_focus(&mut self, p: Point) {
        let Some(initial) = self
            .alt
            .initial
            .clone()
            .filter(|_| self.alt.granularity != Granularity::Character)
        else {
            self.alt.focus = Some(p);
            return;
        };
        let range = if self.alt.granularity == Granularity::Word {
            self.word_selection(&p)
        } else {
            Some(self.line_selection(&p))
        };
        let Some(range) = range else {
            return;
        };
        let before = range.start.row < initial.start.row
            || (range.start.row == initial.start.row && range.start.col < initial.start.col);
        if before {
            self.alt.anchor = Some(initial.end);
            self.alt.focus = Some(range.start);
        } else {
            self.alt.anchor = Some(initial.start);
            self.alt.focus = Some(range.end);
        }
    }

    fn click_count(&mut self, p: &Point, word: Option<&Range>) -> f64 {
        let now = self.now;
        let count = match (word, &self.alt.last_click) {
            (Some(w), Some(prev))
                if now - prev.timestamp <= DOUBLE_CLICK_INTERVAL_MS
                    && prev.row == p.row
                    && prev.view == p.view
                    && prev.word_start == w.start.col
                    && prev.word_end == w.end.col =>
            {
                prev.count % 3.0 + 1.0
            }
            _ => 1.0,
        };
        self.alt.last_click = word.map(|w| Click {
            timestamp: now,
            count,
            row: p.row,
            view: p.view,
            word_start: w.start.col,
            word_end: w.end.col,
        });
        count
    }

    fn update_selection_auto_scroll(&mut self, e: Sgr) {
        let view = self.alt.anchor.as_ref().and_then(|a| a.view);
        let rows = view.and_then(|v| {
            let frame = self.alt.current.as_ref()?;
            self.visible_rows(frame, v)
        });
        let Some((_, top, bottom)) = rows else {
            self.stop_selection_auto_scroll();
            return;
        };
        self.alt.drag_pointer = Some((e.x, e.y));
        self.alt.auto_direction = if e.y <= top {
            -1.0
        } else if e.y >= bottom {
            1.0
        } else {
            0.0
        };
        if self.alt.auto_direction == 0.0 {
            self.stop_selection_auto_scroll();
            return;
        }
        if self.alt.auto_timer.is_some() {
            return;
        }
        self.alt.auto_timer = Some(self.set_timer(50.0, super::Action::AutoScroll, true));
    }

    /// The auto-scroll interval's callback (`autoScrollSelection`).
    pub(crate) fn auto_scroll_selection(&mut self) -> R<()> {
        let view = self.alt.anchor.as_ref().and_then(|a| a.view);
        let (Some(view), Some((x, y))) = (view, self.alt.drag_pointer) else {
            self.stop_selection_auto_scroll();
            return Ok(());
        };
        let direction = self.alt.auto_direction;
        if direction == 0.0 {
            self.stop_selection_auto_scroll();
            return Ok(());
        }
        let remaining = self.scroll_by(view, direction)?;
        if remaining == direction {
            self.stop_selection_auto_scroll();
            return Ok(());
        }
        if let Some(p) = self.scroll_selection_point(view, x, y) {
            self.update_selection_focus(p);
        }
        self.view_render();
        Ok(())
    }

    pub(crate) fn stop_selection_auto_scroll(&mut self) {
        if let Some(t) = self.alt.auto_timer.take() {
            self.clear_timeout(t);
        }
        self.alt.auto_direction = 0.0;
        self.alt.drag_pointer = None;
    }

    /// `handleSelectionMouseEvent`.
    fn handle_selection_mouse_event(&mut self, e: Sgr) -> R<()> {
        let button = to_int32(e.button) & 3;
        if button != 0 && !(e.release && button == 3) {
            return Ok(());
        }
        let anchor_view = self.alt.anchor.as_ref().and_then(|a| a.view);
        let point = self.selection_point(e, anchor_view);
        if e.release {
            if !self.alt.press_active {
                return Ok(());
            }
            self.alt.press_active = false;
            self.stop_selection_auto_scroll();
            if self.alt.anchor.is_none() {
                return Ok(());
            }
            self.update_selection_focus(point.clone());
            let is_click = !self.alt.dragged
                && self.alt.anchor.as_ref().is_some_and(|a| {
                    a.view == point.view && a.row == point.row && a.col == point.col
                });
            let clicked_url = if is_click {
                self.alt.pressed_url.take()
            } else {
                None
            };
            self.alt.pressed_url = None;
            if let Some(url) = clicked_url.filter(|_| self.opts.open_url) {
                self.alt.anchor = None;
                self.alt.focus = None;
                self.event(vec![json!("openUrl"), json!(url)]);
                self.request_render();
                return Ok(());
            }
            if is_click {
                let count = self.alt.last_click.as_ref().map_or(1.0, |c| c.count);
                let click = self.mouse_event("click", e.button, e.x, e.y, None, Some(count));
                let (hit, result) = self.dispatch_mouse_to_overlay(&click)?;
                let result = match result {
                    Some(r) => Some(r),
                    None if !hit => self.dispatch_mouse_to_layout(&click)?,
                    None => None,
                };
                if let Some(result) = result {
                    let render = self.apply_mouse_dispatch_result(&click, &result);
                    self.clear_text_selection();
                    if render {
                        self.request_render();
                    }
                    return Ok(());
                }
            }
            if self.opts.copy_on_select
                && let Some(text) = self.active_selection_text()
            {
                self.copy_text(&text, false);
            }
            self.request_render();
            return Ok(());
        }
        if bit(e.button, 32) {
            if !self.alt.press_active || self.alt.anchor.is_none() {
                return Ok(());
            }
            self.alt.dragged = true;
            self.alt.last_click = None;
            self.alt.pressed_url = None;
            self.update_selection_focus(point);
            self.update_selection_auto_scroll(e);
            self.request_render();
            return Ok(());
        }
        self.stop_selection_auto_scroll();
        self.alt.press_active = true;
        let view = if self.has_overlay() {
            None
        } else {
            self.alt
                .current
                .as_ref()
                .and_then(|f| f.scroll_views_at(e.x, e.y).first().copied())
        };
        let anchor = self.selection_point(e, view);
        let word = self.word_selection(&anchor);
        let count = self.click_count(&anchor, word.as_ref());
        let range = match count {
            2.0 => word,
            3.0 => Some(self.line_selection(&anchor)),
            _ => None,
        };
        self.alt.granularity = match (&range, count) {
            (None, _) => Granularity::Character,
            (Some(_), 2.0) => Granularity::Word,
            _ => Granularity::Line,
        };
        self.alt.anchor = Some(
            range
                .as_ref()
                .map_or_else(|| anchor.clone(), |r| r.start.clone()),
        );
        self.alt.focus = Some(range.as_ref().map_or(anchor, |r| r.end.clone()));
        self.alt.initial = range.clone();
        self.alt.dragged = false;
        self.alt.pressed_url = if range.is_some() {
            None
        } else {
            let row = max(0.0, min(self.rows - 1.0, e.y));
            let col = max(0.0, min(self.cols - 1.0, e.x));
            osc8_link_at_column(self.screen_line(row), col)
        };
        self.request_render();
        Ok(())
    }

    /// `getSelectionBounds`.
    pub(crate) fn selection_bounds(&self) -> Option<Range> {
        let (a, f) = (self.alt.anchor.as_ref()?, self.alt.focus.as_ref()?);
        if a.view != f.view {
            return None;
        }
        if a.row == f.row && a.col == f.col {
            return None;
        }
        let anchor_first = a.row < f.row || (a.row == f.row && a.col < f.col);
        Some(if anchor_first {
            Range {
                start: a.clone(),
                end: f.clone(),
            }
        } else {
            Range {
                start: f.clone(),
                end: a.clone(),
            }
        })
    }

    /// `getSelectionColumns`.
    fn selection_columns(
        line: &str,
        row: f64,
        s: &Range,
        min_col: f64,
        max_col: Option<f64>,
    ) -> (f64, f64) {
        let line_width = width_of(line);
        let max_col = max_col.unwrap_or(line_width);
        let mut start = max(0.0, min_col);
        let mut end = min(line_width, max_col);
        if row == s.start.row {
            start = grapheme_cell_range(line, s.start.col)
                .map_or_else(|| min(s.start.col, line_width), |r| r.0);
        }
        if row == s.end.row {
            end = if s.end.boundary {
                min(s.end.col, line_width)
            } else {
                grapheme_cell_range(line, s.end.col)
                    .map_or_else(|| min(s.end.col + 1.0, line_width), |r| r.1)
            };
        }
        (max(min_col, start), min(max_col, end))
    }

    /// `getActiveSelectionText`.
    pub(crate) fn active_selection_text(&self) -> Option<String> {
        let s = self.selection_bounds()?;
        let source: Vec<String> = match s.start.view {
            Some(view) => {
                let frame = self.alt.current.as_ref()?;
                (*frame.scroll_content(view)?).clone()
            }
            None => self.alt.previous_screen.clone(),
        };
        let mut lines = Vec::new();
        let mut row = s.start.row;
        while row <= s.end.row {
            let line = (row >= 0.0 && row.fract() == 0.0)
                .then(|| source.get(row as usize))
                .flatten()
                .map_or("", String::as_str);
            let (start, end) = World::selection_columns(line, row, &s, 0.0, None);
            let text = slice(line, start, max(0.0, end - start), true).0;
            let stripped = strip_terminal_sequences(&text).into_owned();
            lines.push(
                stripped
                    .trim_end_matches(super::utils::is_js_space)
                    .to_string(),
            );
            row += 1.0;
        }
        let text = lines.join("\n");
        (!text.is_empty()).then_some(text)
    }

    /// `copyActiveSelectionToClipboard()` as the `copy` op awaits it.
    pub(crate) fn copy_active_selection(&mut self) -> R<bool> {
        let Some(text) = self.active_selection_text() else {
            return Ok(false);
        };
        Ok(self.copy_text(&text, true))
    }

    /// `copyTextToClipboard`. With a `copySelection` callback its result flashes when the promise settles: now when
    /// awaited, else after the op.
    fn copy_text(&mut self, text: &str, awaited: bool) -> bool {
        if let Some(result) = self.opts.copy_selection.clone() {
            self.event(vec![json!("copySelection"), json!(text)]);
            if awaited {
                self.copy_result_flash(&result);
            } else {
                self.alt.pending_copies.push(result.clone());
            }
            return result == Value::Bool(true);
        }
        let encoded = base64(text.as_bytes());
        self.write(&format!("\x1b]52;c;{encoded}\x07"));
        self.flash("Copied!", None);
        true
    }

    pub(crate) fn copy_result_flash(&mut self, result: &Value) {
        match result {
            Value::Bool(true) => self.flash("Copied!", None),
            Value::String(message) => {
                self.flash(&message.clone(), Some(COPY_ERROR_FLASH_DURATION_MS));
            }
            _ => self.flash("Copy failed", Some(COPY_ERROR_FLASH_DURATION_MS)),
        }
    }

    fn selection_highlight(text: &str) -> String {
        let bytes = text.as_bytes();
        let mut result = String::from("\x1b[7m");
        let mut index = 0;
        while index < bytes.len() {
            let n = ansi_len(bytes, index);
            if n == 0 {
                let c = text[index..].chars().next().map_or(1, char::len_utf8);
                result.push_str(&text[index..index + c]);
                index += c;
                continue;
            }
            let code = &text[index..index + n];
            result.push_str(code);
            if code.ends_with('m') {
                result.push_str("\x1b[7m");
            }
            index += n;
        }
        result + "\x1b[27m"
    }

    /// `applySelection`.
    pub(crate) fn apply_selection(
        &self,
        screen: Vec<String>,
        layout: Option<&Frame>,
    ) -> Vec<String> {
        let Some(s) = self.selection_bounds() else {
            return screen;
        };
        let mut sel = s.clone();
        let len = screen.len() as f64;
        let (mut min_row, mut max_row, mut min_col, mut max_col) = (0.0, len - 1.0, 0.0, self.cols);
        if let Some(view) = s.start.view {
            let Some(b) = layout.and_then(|l| l.scroll_view_box(view)) else {
                return screen;
            };
            let (r, c) = (b.rect, b.clip);
            min_row = max(max(0.0, r.y), c.y);
            max_row = min(min(len - 1.0, r.y + r.height - 1.0), c.y + c.height - 1.0);
            min_col = max(max(0.0, r.x), c.x);
            max_col = min(min(self.cols, r.x + r.width), c.x + c.width);
            let top = self.view(view).map_or(0.0, |v| v.scroll_top);
            sel.start.row = r.y + s.start.row - top;
            sel.start.col = r.x + s.start.col;
            sel.end.row = r.y + s.end.row - top;
            sel.end.col = r.x + s.end.col;
        }
        screen
            .into_iter()
            .enumerate()
            .map(|(row, line)| {
                let row = row as f64;
                if row < min_row
                    || row > max_row
                    || row < sel.start.row
                    || row > sel.end.row
                    || is_image_line(&line)
                {
                    return line;
                }
                let line_width = width_of(&line);
                let (start, end) =
                    World::selection_columns(&line, row, &sel, min_col, Some(max_col));
                if end <= start {
                    return line;
                }
                let before = slice(&line, 0.0, start, true).0;
                let selected = slice(&line, start, end - start, true).0;
                let after = slice(&line, end, max(0.0, line_width - end), true).0;
                format!("{before}{}{after}", World::selection_highlight(&selected))
            })
            .collect()
    }
}

/// `Buffer.from(text).toString("base64")`.
fn base64(data: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_buffer() {
        assert_eq!(base64(b"d"), "ZA==");
        assert_eq!(base64(b"hello"), "aGVsbG8=");
        assert_eq!(base64("世".as_bytes()), "5LiW");
    }

    #[test]
    fn mouse_reports_parse_like_the_regexes() {
        assert_eq!(parse_sgr("\x1b[<64;3;2M"), Some((64.0, 3.0, 2.0, false)));
        assert_eq!(parse_sgr("\x1b[<0;1;1m"), Some((0.0, 1.0, 1.0, true)));
        assert_eq!(parse_sgr("\x1b[<64;a;1M"), None);
        assert_eq!(parse_sgr("\x1b[<64;1;1"), None);
        assert_eq!(parse_wheel("\x1b[<65;2;3M"), Some((1.0, 1.0, 2.0, 65.0)));
        assert_eq!(parse_wheel("\x1b[<66;2;3M"), None);
    }
}
