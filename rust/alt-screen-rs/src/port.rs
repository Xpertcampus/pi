//! The Rust port of pi-tui's fullscreen renderer `TuiAltScreen` (`tui-alt-screen.ts`, ADR-015, research/tui.md
//! section 7 step 9), recorded through `rust/alt-screen-wrap/wrap.ts`, with what it drives: `TuiBase`'s overlays,
//! focus, input routing and frame helpers (`tui.rs`, shared with tui-core-rs), the layout, scroll views, stacks and
//! transcript search (`layout.rs`, `scroll.rs`, `stack.rs`, `search.rs`, `input.rs`, shared with layout-rs), the
//! Kitty registry (`image.rs`, shared with terminal-image-state-rs), `WheelScrollAccelerator` (`wheel.rs`, shared
//! with wheel-scroll-rs) and the flash stack. The renderer itself is in `alt.rs` (start, stop, frames, search,
//! images) and `mouse.rs` (viewport keys, mouse, scroll bar, selection, copy).
//!
//! Components live in one arena: the wrapper's nodes, plus the implicit document, its scroll view and search boxes,
//! which have no wrapper id. Nothing is scheduled, as in the wrapper: render requests are recorded and the `render`
//! op runs a frame. The fake clock is a field and moves only on `advance`. Numbers stay `f64`, as in JS.

#![forbid(unsafe_code)]

mod alt;
mod editor;
mod image;
mod input;
mod keys;
mod layout;
mod mouse;
mod scroll;
mod search;
mod stack;
mod tui;
mod utils;
mod wheel;

use std::collections::HashMap;
use std::rc::Rc;

use serde_json::{Map, Value, json};

use crate::js;
use image::Registry;
use scroll::ScrollView;
use search::SearchBox;
use stack::Entry;

/// `(s) => before + s + after`; `None` is no function (the identity where a default applies).
pub(crate) type Style = Option<(String, String)>;

pub(crate) fn styled(style: &Style, s: &str) -> String {
    match style {
        Some((a, b)) => format!("{a}{s}{b}"),
        None => s.to_string(),
    }
}

pub(crate) type R<T> = Result<T, String>;
pub(crate) type Lines = Rc<Vec<String>>;
pub(crate) type Obj = Map<String, Value>;
/// The render cache of one frame: output by component and width (`LayoutRenderCache`).
pub(crate) type RenderCache = HashMap<(usize, u64), Lines>;

pub(crate) fn defined(v: Option<&Value>) -> Option<&Value> {
    v.filter(|v| !js::is_undefined(v) && !v.is_null())
}

pub(crate) fn num(v: Option<&Value>) -> Option<f64> {
    defined(v).map(|v| js::as_number(v).unwrap_or(f64::NAN))
}

pub(crate) fn string(v: Option<&Value>) -> Option<String> {
    defined(v).and_then(Value::as_str).map(str::to_string)
}

pub(crate) fn style(v: Option<&Value>) -> Style {
    let a = defined(v)?.as_array()?;
    Some((a.first()?.as_str()?.into(), a.get(1)?.as_str()?.into()))
}

pub(crate) fn truthy(v: Option<&Value>) -> bool {
    match v.filter(|v| !js::is_undefined(v)) {
        None | Some(Value::Null | Value::Bool(false)) => false,
        Some(Value::String(s)) => !s.is_empty(),
        Some(v) => js::as_number(v).is_none_or(|n| n != 0.0 && !n.is_nan()),
    }
}

fn strings(v: Option<&Value>) -> Vec<String> {
    defined(v)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|s| s.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

/// `normalizeSize` (`components/stack.ts`).
fn normalize_size(value: Option<f64>, fallback: f64) -> Option<f64> {
    value.map(|v| {
        if v.is_finite() {
            v.floor().max(0.0)
        } else {
            fallback
        }
    })
}

/// The wrapper's leaf component.
pub(crate) struct Leaf {
    pub(crate) lines: Vec<String>,
    repeat: f64,
    focused_lines: Option<Vec<String>>,
    /// `Some` when it has `handleMouse`: what that returns.
    pub(crate) mouse: Option<Option<Obj>>,
}

/// A component of the arena.
pub(crate) enum Kind {
    Leaf(Leaf),
    Container(Vec<usize>),
    Stack {
        horizontal: bool,
        entries: Vec<Entry>,
        gap: f64,
        align: String,
    },
    Scroll(Box<ScrollView>),
    /// `TuiAltScreen`'s implicit document: the TUI's own children, rendered and hit like a `Container`.
    Document,
    Search(Box<SearchBox>),
}

/// What the wrapper adds to a component, and its wrapper id.
#[derive(Default)]
pub(crate) struct Flags {
    /// `Some` for `Focusable` components.
    pub(crate) focused: Option<bool>,
    pub(crate) input: bool,
    pub(crate) captures: bool,
    pub(crate) wants_release: bool,
    pub(crate) ext: Option<usize>,
}

/// `ChildLines` as last rendered by a container: its children and their heights.
#[derive(Clone)]
pub(crate) struct ChildLines {
    width: f64,
    children: Vec<usize>,
    heights: Vec<usize>,
}

/// What a pending timer does when it fires.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Action {
    /// A scroll view's scroll bar hide timer.
    HideScrollbar(usize),
    /// A flash entry's expiry.
    Expire(u64),
    /// The selection auto-scroll interval.
    AutoScroll,
}

struct Timer {
    seq: u64,
    due: f64,
    interval: Option<f64>,
    action: Action,
}

/// `TuiAltScreenOptions` as data.
pub(crate) struct Options {
    pub(crate) mouse: bool,
    pub(crate) match_style: Style,
    pub(crate) current_style: Style,
    pub(crate) nav: (Style, Style),
    pub(crate) end_indicator: Option<String>,
    pub(crate) open_url: bool,
    pub(crate) right_click_paste: bool,
    pub(crate) copy_on_select: bool,
    pub(crate) copy_selection: Option<Value>,
}

pub(crate) struct World {
    pub(crate) nodes: Vec<Kind>,
    pub(crate) flags: Vec<Flags>,
    pub(crate) child_lines: Vec<Option<ChildLines>>,
    by_ext: Vec<usize>,
    pub(crate) roots: Vec<usize>,
    pub(crate) document: usize,
    pub(crate) implicit: usize,
    pub(crate) layout_root: Option<usize>,
    pub(crate) env: HashMap<String, String>,
    pub(crate) platform: String,
    pub(crate) cols: f64,
    pub(crate) rows: f64,
    resize_handler: bool,
    events: Vec<Value>,
    pub(crate) now: f64,
    seq: u64,
    timers: Vec<Timer>,
    pub(crate) images: Registry,
    /// `getCapabilities().images`.
    pub(crate) caps_images: Option<String>,
    pub(crate) tui: tui::Base,
    pub(crate) alt: alt::State,
    pub(crate) opts: Options,
}

impl World {
    pub(crate) fn event(&mut self, e: Vec<Value>) {
        self.events.push(Value::Array(e));
    }

    /// `terminal.write(data)`; consecutive writes join into one event, with their count.
    pub(crate) fn write(&mut self, data: &str) {
        if let Some(Value::Array(last)) = self.events.last_mut()
            && last.first().and_then(Value::as_str) == Some("write")
            && let [_, Value::String(text), Value::Number(count)] = last.as_mut_slice()
        {
            text.push_str(data);
            *count = (count.as_u64().unwrap_or(0) + 1).into();
            return;
        }
        self.event(vec![json!("write"), json!(data), json!(1)]);
    }

    pub(crate) fn ext(&self, id: usize) -> Value {
        self.flags[id].ext.map_or(json!(-1), |e| json!(e))
    }

    /// The wrapper's `requestRender(force)` stand-in.
    pub(crate) fn request_render(&mut self) {
        self.request_render_force(false);
    }

    pub(crate) fn request_render_force(&mut self, force: bool) {
        if force {
            self.reset_render_state();
        }
        self.tui.content_changed = true;
        self.event(vec![json!("requestRender"), json!(force)]);
    }

    /// The wrapper's `requestViewRender()` stand-in.
    pub(crate) fn view_render(&mut self) {
        self.event(vec![json!("viewRender")]);
    }

    /// The wrapper's `requestImmediateRender()` stand-in.
    pub(crate) fn immediate_render(&mut self) {
        self.tui.content_changed = true;
        self.event(vec![json!("immediateRender")]);
    }

    /// `setTimeout(fn, ms)` / `setInterval(fn, ms)` on the fake clock: a delay outside [1, 2^31 - 1] becomes 1 ms.
    pub(crate) fn set_timer(&mut self, ms: f64, action: Action, repeat: bool) -> u64 {
        let delay = if (1.0..=2_147_483_647.0).contains(&ms) {
            ms
        } else {
            1.0
        };
        self.seq += 1;
        let (seq, due) = (self.seq, self.now + delay);
        self.timers.push(Timer {
            seq,
            due,
            interval: repeat.then_some(delay),
            action,
        });
        seq
    }

    pub(crate) fn set_timeout(&mut self, ms: f64, action: Action) -> u64 {
        self.set_timer(ms, action, false)
    }

    pub(crate) fn clear_timeout(&mut self, seq: u64) {
        self.timers.retain(|t| t.seq != seq);
    }

    fn advance(&mut self, ms: f64) -> R<()> {
        let end = self.now + ms;
        while let Some(i) = (0..self.timers.len())
            .filter(|&i| self.timers[i].due <= end)
            .min_by(|&a, &b| {
                let (a, b) = (&self.timers[a], &self.timers[b]);
                a.due.total_cmp(&b.due).then(a.seq.cmp(&b.seq))
            })
        {
            self.now = self.timers[i].due;
            let action = self.timers[i].action;
            match self.timers[i].interval {
                Some(every) => self.timers[i].due = self.now + every,
                None => {
                    self.timers.remove(i);
                }
            }
            match action {
                Action::HideScrollbar(view) => self.scrollbar_hide_timeout(view),
                Action::Expire(id) => self.expire_flash(id),
                Action::AutoScroll => self.auto_scroll_selection()?,
            }
        }
        self.now = self.now.max(end);
        Ok(())
    }

    fn push(&mut self, kind: Kind, flags: Flags) -> usize {
        self.nodes.push(kind);
        self.flags.push(flags);
        self.child_lines.push(None);
        self.nodes.len() - 1
    }

    /// Builds a wrapper node; ids continue in preorder.
    fn build(&mut self, n: &Value) -> R<usize> {
        let ext = self.by_ext.len();
        let flag = |k: &str| truthy(n.get(k));
        let id = self.push(
            Kind::Container(Vec::new()),
            Flags {
                focused: flag("focusable").then_some(false),
                input: flag("input"),
                captures: flag("capturesViewportInput"),
                wants_release: flag("wantsKeyRelease"),
                ext: Some(ext),
            },
        );
        self.by_ext.push(id);
        let children = defined(n.get("children")).and_then(Value::as_array);
        let kind = match string(n.get("type")).as_deref() {
            Some(t @ ("vstack" | "hstack")) => {
                let mut entries = Vec::new();
                for k in children.into_iter().flatten() {
                    entries.push(self.entry(k)?);
                }
                Kind::Stack {
                    horizontal: t == "hstack",
                    entries,
                    gap: normalize_size(num(n.get("gap")), 0.0).unwrap_or(0.0),
                    align: string(n.get("align")).unwrap_or_else(|| "stretch".into()),
                }
            }
            Some("scroll") => {
                let empty = json!({});
                let child = self.build(defined(n.get("child")).unwrap_or(&empty))?;
                Kind::Scroll(Box::new(ScrollView::new(
                    child,
                    n,
                    style(n.get("track")),
                    style(n.get("thumb")),
                )?))
            }
            Some("container") => self.container(children)?,
            _ if children.is_some() => self.container(children)?,
            _ => Kind::Leaf(Leaf {
                lines: strings(n.get("lines")),
                repeat: num(n.get("repeat")).unwrap_or(1.0),
                focused_lines: defined(n.get("focusedLines")).map(|l| strings(Some(l))),
                mouse: n
                    .get("mouse")
                    .filter(|v| !js::is_undefined(v))
                    .map(|m| m.as_object().cloned()),
            }),
        };
        self.nodes[id] = kind;
        Ok(id)
    }

    fn container(&mut self, children: Option<&Vec<Value>>) -> R<Kind> {
        let mut kids = Vec::new();
        for k in children.into_iter().flatten() {
            kids.push(self.build(defined(k.get("entry")).unwrap_or(k))?);
        }
        Ok(Kind::Container(kids))
    }

    /// A stack child (`StackEntry` or a plain component), with `Stack.addChild`'s normalization.
    fn entry(&mut self, k: &Value) -> R<Entry> {
        let Some(node) = defined(k.get("entry")) else {
            return Ok(Entry::plain(self.build(k)?));
        };
        let component = self.build(node)?;
        let (w, h) = (num(k.get("visible")), num(k.get("visibleRows")));
        Ok(Entry {
            component,
            basis: defined(k.get("basis")).cloned(),
            grow: normalize_size(num(k.get("grow")), 0.0),
            shrink: normalize_size(num(k.get("shrink")), 1.0),
            min_size: normalize_size(num(k.get("minSize")), 0.0),
            max_size: normalize_size(num(k.get("maxSize")), stack::MAX_SAFE),
            visible: (w.is_some() || h.is_some()).then(|| (w.unwrap_or(0.0), h.unwrap_or(0.0))),
        })
    }

    pub(crate) fn add_search_box(&mut self) -> usize {
        let (button, hovered) = self.opts.nav.clone();
        self.push(
            Kind::Search(Box::new(SearchBox::new(button, hovered))),
            Flags {
                focused: Some(false),
                input: true,
                ..Flags::default()
            },
        )
    }

    /// `component.render(width)`.
    pub(crate) fn render(&mut self, id: usize, width: f64) -> R<Lines> {
        let focused = self.flags[id].focused == Some(true);
        match &mut self.nodes[id] {
            Kind::Leaf(leaf) => {
                let w = js::number_to_string(width);
                let lines = leaf.focused_lines.as_ref().filter(|_| focused);
                let lines: Vec<String> = lines
                    .unwrap_or(&leaf.lines)
                    .iter()
                    .map(|l| l.replace("%w", &w))
                    .collect();
                let times = if leaf.repeat >= 1.0 {
                    leaf.repeat as usize
                } else {
                    0
                };
                Ok(Rc::new(if leaf.repeat == 1.0 {
                    lines
                } else {
                    (0..times).flat_map(|_| lines.iter().cloned()).collect()
                }))
            }
            Kind::Container(children) => {
                let children = children.clone();
                self.render_child_lines(id, &children, width)
            }
            Kind::Document => {
                let roots = self.roots.clone();
                self.render_child_lines(id, &roots, width)
            }
            Kind::Stack { .. } => self.render_stack(id, width).map(Rc::new),
            Kind::Scroll(view) => {
                let (child, content_width) = (view.child, view.content_width(width));
                let lines = self.render(child, content_width)?;
                Ok(if content_width == width {
                    lines
                } else {
                    Rc::new(lines.iter().map(|l| format!("{l} ")).collect())
                })
            }
            Kind::Search(b) => b.render(width).map(Rc::new),
        }
    }

    /// Port of `renderChildLines` (`tui.ts:393`), kept as the container's `childLines`.
    fn render_child_lines(&mut self, id: usize, children: &[usize], width: f64) -> R<Lines> {
        let mut lines = Vec::new();
        let mut heights = Vec::new();
        for &c in children {
            let part = self.render(c, width)?;
            heights.push(part.len());
            lines.extend(part.iter().cloned());
        }
        self.child_lines[id] = Some(ChildLines {
            width,
            children: children.to_vec(),
            heights,
        });
        Ok(Rc::new(lines))
    }

    /// The `children` of a `Container` (stacks and scroll views are containers too), for `containsComponent`.
    pub(crate) fn children_of(&self, id: usize) -> Vec<usize> {
        match &self.nodes[id] {
            Kind::Container(children) => children.clone(),
            Kind::Stack { entries, .. } => entries.iter().map(|e| e.component).collect(),
            Kind::Scroll(view) => vec![view.child],
            Kind::Leaf(_) | Kind::Document | Kind::Search(_) => Vec::new(),
        }
    }

    pub(crate) fn is_container(&self, id: usize) -> bool {
        !matches!(
            self.nodes[id],
            Kind::Leaf(_) | Kind::Document | Kind::Search(_)
        )
    }

    /// `component.invalidate()`.
    pub(crate) fn invalidate(&mut self, id: usize) {
        match &self.nodes[id] {
            Kind::Leaf(_) => {
                let ext = self.ext(id);
                self.event(vec![json!("invalidate"), ext]);
            }
            Kind::Document => {
                for c in self.roots.clone() {
                    self.invalidate(c);
                }
            }
            Kind::Search(_) => {}
            _ => {
                for c in self.children_of(id) {
                    self.invalidate(c);
                }
            }
        }
    }

    pub(crate) fn scroll_view(&mut self, id: usize) -> R<&mut ScrollView> {
        match self.nodes.get_mut(id) {
            Some(Kind::Scroll(view)) => Ok(view),
            _ => Err(format!("TypeError: node {id} is not a ScrollView")),
        }
    }

    pub(crate) fn view(&self, id: usize) -> Option<&ScrollView> {
        match self.nodes.get(id) {
            Some(Kind::Scroll(view)) => Some(view),
            _ => None,
        }
    }

    fn node(&self, v: Option<&Value>) -> R<Option<usize>> {
        match num(v) {
            None => Ok(None),
            Some(n) => self
                .by_ext
                .get(n as usize)
                .copied()
                .map(Some)
                .ok_or_else(|| "TypeError: Cannot read properties of undefined".into()),
        }
    }

    fn op(&mut self, o: &Value) -> R<()> {
        let at = |k| num(o.get(k)).unwrap_or(f64::NAN);
        let handle = num(o.get("h")).unwrap_or(0.0) as usize;
        match o.get("op").and_then(Value::as_str).unwrap_or_default() {
            "start" => self.start()?,
            "stop" => {
                let preserve = o.get("preserveScreen").and_then(Value::as_bool) == Some(true);
                self.stop(preserve)?;
            }
            "exit" => self.exit_restore(),
            "render" => self.do_render()?,
            "renderNow" => {
                if o.get("force").and_then(Value::as_bool) == Some(true) {
                    self.reset_render_state();
                }
                self.tui.content_changed = true;
                self.do_render()?;
            }
            "requestRender" => {
                self.request_render_force(o.get("force").and_then(Value::as_bool) == Some(true));
            }
            "input" => {
                let data = string(o.get("data")).unwrap_or_default();
                self.handle_terminal_input(data)?;
            }
            "resize" => {
                (self.cols, self.rows) = (at("cols"), at("rows"));
                if self.resize_handler {
                    self.request_render();
                }
            }
            "advance" => self.advance(at("ms"))?,
            "add" => {
                let c = self.build(o.get("node").unwrap_or(&Value::Null))?;
                match self.node(o.get("to"))? {
                    None => self.roots.push(c),
                    Some(to) => {
                        if let Kind::Container(children) = &mut self.nodes[to] {
                            children.push(c);
                        }
                    }
                }
            }
            "remove" => {
                let target = self.node(o.get("id"))?;
                match self.node(o.get("to"))? {
                    None => {
                        if let Some(i) = self.roots.iter().position(|&r| Some(r) == target) {
                            self.roots.remove(i);
                        }
                    }
                    Some(to) => {
                        if let Kind::Container(children) = &mut self.nodes[to]
                            && let Some(i) = children.iter().position(|&r| Some(r) == target)
                        {
                            children.remove(i);
                        }
                    }
                }
            }
            "build" => {
                self.build(o.get("node").unwrap_or(&Value::Null))?;
            }
            "layoutRoot" => {
                let root = self.node(o.get("id"))?;
                self.set_layout_root(root);
            }
            "setLines" => {
                let lines = strings(o.get("lines"));
                if let Some(id) = self.node(o.get("id"))?
                    && let Kind::Leaf(leaf) = &mut self.nodes[id]
                {
                    leaf.lines = lines;
                }
            }
            "show" => {
                let c = self.node(o.get("id"))?.unwrap_or(usize::MAX);
                let options = defined(o.get("options"))
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                self.show_overlay(c, options);
            }
            "hide" => self.with_handle(handle, |w, e| w.hide_entry(e))?,
            "setHidden" => {
                let hidden = o.get("hidden").and_then(Value::as_bool) == Some(true);
                self.with_handle(handle, |w, e| w.set_hidden(e, hidden))?;
            }
            "focus" => self.with_handle(handle, |w, e| w.focus_overlay(e))?,
            "unfocus" => {
                let target = match o.get("target") {
                    None => None,
                    Some(t) if js::is_undefined(t) => None,
                    Some(t) => Some(self.node(Some(t))?),
                };
                self.with_handle(handle, |w, e| w.unfocus(e, target))?;
            }
            "setFocus" => {
                let c = self.node(o.get("id"))?;
                self.set_focus(c);
            }
            "showCursor" => {
                let on = o.get("on").and_then(Value::as_bool) == Some(true);
                if self.tui.show_hardware_cursor != on {
                    self.tui.show_hardware_cursor = on;
                    if !on {
                        self.hide_terminal_cursor();
                    }
                    self.request_render();
                }
            }
            "invalidate" => self.invalidate_all(),
            "scrollBy" => self.scroll_viewport_by(at("n"))?,
            "scrollToTop" => self.scroll_to_top()?,
            "scrollToBottom" => self.scroll_to_bottom()?,
            "flash" => {
                let message = string(o.get("message")).unwrap_or_default();
                self.flash(&message, num(o.get("ms")));
            }
            "copy" => {
                let copied = self.copy_active_selection()?;
                self.event(vec![json!("copied"), json!(copied)]);
            }
            "resetSelection" => {
                self.clear_text_selection();
                self.alt.last_click = None;
            }
            "setCopyOnSelect" => {
                self.opts.copy_on_select = o.get("on").and_then(Value::as_bool) == Some(true);
            }
            "setWheelScrollLines" => self.alt.wheel.set_lines(o.get("wheel")),
            "register" => self
                .images
                .register(o.get("metadata").unwrap_or(&Value::Null)),
            "state" => {
                let primary = self.primary_scroll_view();
                let (top, following) = self
                    .view(primary)
                    .map_or((0.0, false), |v| (v.scroll_top, v.following_end));
                let active = self.active_selection_text().is_some();
                let focused = self.tui.focused.map_or(Value::Null, |f| self.ext(f));
                let state = vec![
                    json!("state"),
                    js::number(top),
                    json!(following),
                    json!(active),
                    js::number(self.tui.full_redraws),
                    focused,
                    json!(self.opts.copy_on_select),
                ];
                self.event(state);
            }
            "screen" => {
                let lines = self.alt.previous_screen.clone();
                self.event(vec![json!("screen"), json!(lines)]);
            }
            _ => {}
        }
        Ok(())
    }

    /// An overlay handle in show order; a missing one throws, as `handles[h]!.method()` does.
    fn with_handle(&mut self, h: usize, f: impl FnOnce(&mut World, usize)) -> R<()> {
        let e = self
            .tui
            .handles
            .get(h)
            .copied()
            .ok_or_else(|| "Cannot read properties of undefined".to_string())?;
        f(self, e);
        Ok(())
    }

    /// `TuiBase.invalidate`: the mounted roots, then every overlay's component.
    pub(crate) fn invalidate_all(&mut self) {
        for r in self.mounted_roots() {
            self.invalidate(r);
        }
        for e in self.tui.stack.clone() {
            self.invalidate(self.tui.entries[e].component);
        }
    }

    /// `getMountedRoots`.
    pub(crate) fn mounted_roots(&self) -> Vec<usize> {
        self.layout_root
            .map_or_else(|| self.roots.clone(), |r| vec![r])
    }

    fn new(setup: &Value) -> R<World> {
        let mut env = HashMap::new();
        if let Some(map) = defined(setup.get("env")).and_then(Value::as_object) {
            for (k, v) in map {
                env.insert(k.clone(), v.as_str().unwrap_or_default().to_string());
            }
        }
        let platform = string(setup.get("platform")).unwrap_or_else(|| "linux".into());
        let o = defined(setup.get("options"))
            .cloned()
            .unwrap_or_else(|| json!({}));
        let nav = defined(o.get("searchNavigationButtonStyle")).and_then(Value::as_array);
        let nav = nav.map_or((None, None), |a| (style(a.first()), style(a.get(1))));
        let opts = Options {
            mouse: o.get("mouse").and_then(Value::as_bool) != Some(false),
            match_style: style(o.get("searchMatchStyle")),
            current_style: style(o.get("searchCurrentMatchStyle")),
            nav,
            end_indicator: string(o.get("scrollToEndIndicator")),
            open_url: truthy(o.get("openUrl")),
            right_click_paste: truthy(o.get("onRightClickPaste")),
            copy_on_select: o.get("copyOnSelect").and_then(Value::as_bool) != Some(false),
            copy_selection: defined(o.get("copySelection")).cloned(),
        };
        let accelerate = !(platform == "darwin"
            && !["SSH_CONNECTION", "SSH_CLIENT", "SSH_TTY"]
                .iter()
                .any(|k| env.contains_key(*k)));
        let wheel = wheel::Accelerator::new(o.get("wheelScrollLines"), accelerate);
        keys::set_windows_terminal(
            env.get("WT_SESSION").is_some_and(|v| !v.is_empty())
                && !["SSH_CONNECTION", "SSH_CLIENT", "SSH_TTY"]
                    .iter()
                    .any(|k| env.get(*k).is_some_and(|v| !v.is_empty())),
        );
        let caps_images = string(setup.get("images"));
        let mut world = World {
            nodes: Vec::new(),
            flags: Vec::new(),
            child_lines: Vec::new(),
            by_ext: Vec::new(),
            roots: Vec::new(),
            document: 0,
            implicit: 1,
            layout_root: None,
            env,
            platform,
            cols: num(setup.get("cols")).unwrap_or(f64::NAN),
            rows: num(setup.get("rows")).unwrap_or(f64::NAN),
            resize_handler: false,
            events: Vec::new(),
            now: 0.0,
            seq: 0,
            timers: Vec::new(),
            images: Registry::default(),
            caps_images,
            tui: tui::Base::new(setup.get("showHardwareCursor").and_then(Value::as_bool)),
            alt: alt::State::new(wheel),
            opts,
        };
        world.document = world.push(Kind::Document, Flags::default());
        let follow = json!({ "follow": "end", "primary": true });
        let view = ScrollView::new(world.document, &follow, None, None)?;
        world.implicit = world.push(Kind::Scroll(Box::new(view)), Flags::default());
        Ok(world)
    }
}

/// Port of `altScreen` (`rust/alt-screen-wrap/wrap.ts:218`).
pub async fn alt_screen(
    setup: serde_json::Value,
    roots: Vec<serde_json::Value>,
    ops: Vec<serde_json::Value>,
) -> Result<Vec<Vec<serde_json::Value>>, String> {
    run(&setup, &roots, &ops)
}

fn run(setup: &Value, roots: &[Value], ops: &[Value]) -> R<Vec<Vec<Value>>> {
    let mut world = World::new(setup)?;
    for r in roots {
        let c = world.build(r)?;
        world.roots.push(c);
    }
    let mut out = Vec::new();
    for o in ops {
        world.events = vec![o.get("op").cloned().unwrap_or(Value::Null)];
        if let Err(message) = world.op(o) {
            world.event(vec![json!("error"), json!(message)]);
        }
        world.settle();
        out.push(std::mem::take(&mut world.events));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frames(setup: Value, roots: Value, ops: Value) -> Vec<Vec<Value>> {
        let roots = roots.as_array().cloned().unwrap_or_default();
        let ops = ops.as_array().cloned().unwrap_or_default();
        run(&setup, &roots, &ops).unwrap_or_else(|e| unreachable!("{e}"))
    }

    #[test]
    fn start_skips_all_motion_under_tmux() {
        let out = frames(
            json!({"cols": 10, "rows": 2, "env": {"TMUX": "1"}}),
            json!([{"lines": ["a"]}]),
            json!([{"op": "start"}]),
        );
        let write = out[0][1][1].as_str().unwrap_or_default().to_string();
        assert!(write.contains("\x1b[?1002h") && !write.contains("\x1b[?1003h"));
    }

    #[test]
    fn unchanged_frame_is_still_written() {
        let out = frames(
            json!({"cols": 10, "rows": 2}),
            json!([{"lines": ["a"]}]),
            json!([{"op": "start"}, {"op": "render"}, {"op": "render"}]),
        );
        assert_eq!(
            out[2][1],
            json!(["write", "\x1b[?2026h\x1b[?25l\x1b[?2026l", 1])
        );
    }
}
