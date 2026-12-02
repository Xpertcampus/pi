//! The Rust port of pi-tui's fullscreen layout (ADR-015), recorded through `rust/layout-wrap/wrap.ts`:
//! `layout.ts`, `layout-node.ts`, `components/scroll-view.ts` and `alt-screen-search.ts`, with the stacks
//! (`components/stack.ts`, `v-stack.ts`, `h-stack.ts`) and `Container` they lay out, the Kitty image registry they
//! read (`terminal-image.ts`) and the `Input` the search box is built on. Components live in an arena indexed by the
//! wrapper's node ids. Numbers stay `f64`, as in JS. The wrapper's fake clock is a field: time moves only on `advance`.

#![forbid(unsafe_code)]

mod editor;
mod image;
mod input;
mod keys;
mod layout;
mod scroll;
mod search;
mod stack;
mod utils;

use std::collections::HashMap;
use std::rc::Rc;

use serde_json::{Value, json};

use crate::js;
use image::Registry;
use layout::Frame;
use scroll::ScrollView;
use search::{SearchBox, SearchIndex};
use stack::Entry;

/// `(s) => before + s + after`; `None` is no function.
pub(crate) type Style = Option<(String, String)>;

pub(crate) fn styled(style: &Style, s: &str) -> String {
    match style {
        Some((a, b)) => format!("{a}{s}{b}"),
        None => s.to_string(),
    }
}

pub(crate) type R<T> = Result<T, String>;
pub(crate) type Lines = Rc<Vec<String>>;

/// A component of the tree.
enum Kind {
    /// The wrapper's `lines` leaf: the same lines at every width.
    Lines(Lines),
    Container(Vec<usize>),
    Stack {
        horizontal: bool,
        entries: Vec<Entry>,
        gap: f64,
        align: String,
    },
    Scroll(Box<ScrollView>),
}

/// A pending `setTimeout`: the scroll bar hide timer of scroll view `view`.
struct Timer {
    seq: u64,
    due: f64,
    view: usize,
}

#[derive(Default)]
pub(crate) struct World {
    nodes: Vec<Kind>,
    events: Vec<Vec<Value>>,
    now: f64,
    seq: u64,
    timers: Vec<Timer>,
    images: Registry,
    frame: Option<Frame>,
    search: Option<(SearchBox, SearchIndex)>,
}

fn defined(v: Option<&Value>) -> Option<&Value> {
    v.filter(|v| !js::is_undefined(v) && !v.is_null())
}

fn num(v: Option<&Value>) -> Option<f64> {
    defined(v).map(|v| js::as_number(v).unwrap_or(f64::NAN))
}

fn string(v: Option<&Value>) -> Option<String> {
    defined(v).and_then(Value::as_str).map(str::to_string)
}

fn style(v: Option<&Value>) -> Style {
    let a = defined(v)?.as_array()?;
    Some((a.first()?.as_str()?.into(), a.get(1)?.as_str()?.into()))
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

impl World {
    fn event(&mut self, e: Vec<Value>) {
        self.events.push(e);
    }

    fn request_render(&mut self) {
        self.event(vec![json!("requestRender")]);
    }

    /// `setTimeout(fn, ms)` with Node's coercion: a delay outside [1, 2^31 - 1] becomes 1 ms.
    fn set_timeout(&mut self, ms: f64, view: usize) -> u64 {
        let delay = if (1.0..=2_147_483_647.0).contains(&ms) {
            ms
        } else {
            1.0
        };
        self.seq += 1;
        let (seq, due) = (self.seq, self.now + delay);
        self.timers.push(Timer { seq, due, view });
        seq
    }

    fn clear_timeout(&mut self, seq: u64) {
        self.timers.retain(|t| t.seq != seq);
    }

    fn advance(&mut self, ms: f64) {
        let end = self.now + ms;
        while let Some(i) = (0..self.timers.len())
            .filter(|&i| self.timers[i].due <= end)
            .min_by(|&a, &b| {
                let (a, b) = (&self.timers[a], &self.timers[b]);
                a.due.total_cmp(&b.due).then(a.seq.cmp(&b.seq))
            })
        {
            let t = self.timers.remove(i);
            self.now = t.due;
            self.scrollbar_hide_timeout(t.view);
        }
        self.now = self.now.max(end);
    }

    fn build(&mut self, n: &Value) -> R<usize> {
        let id = self.nodes.len();
        self.nodes.push(Kind::Container(Vec::new()));
        let children = defined(n.get("children")).and_then(Value::as_array);
        let kind = match n.get("type").and_then(Value::as_str) {
            Some("lines") => Kind::Lines(Rc::new(strings(n.get("lines")))),
            Some("container") => {
                let mut kids = Vec::new();
                for k in children.into_iter().flatten() {
                    kids.push(self.build(k.get("entry").unwrap_or(k))?);
                }
                Kind::Container(kids)
            }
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
            _ => {
                let fallback = json!({ "type": "lines" });
                let child = self.build(defined(n.get("child")).unwrap_or(&fallback))?;
                Kind::Scroll(Box::new(ScrollView::new(
                    child,
                    n,
                    style(n.get("track")),
                    style(n.get("thumb")),
                )?))
            }
        };
        self.nodes[id] = kind;
        Ok(id)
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

    /// `component.render(width)`.
    fn render(&mut self, id: usize, width: f64) -> R<Lines> {
        match &self.nodes[id] {
            Kind::Lines(lines) => {
                let lines = lines.clone();
                self.event(vec![json!("rendered"), json!(id), js::number(width)]);
                Ok(lines)
            }
            Kind::Container(children) => {
                let mut lines = Vec::new();
                for c in children.clone() {
                    lines.extend(self.render(c, width)?.iter().cloned());
                }
                Ok(Rc::new(lines))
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
        }
    }

    fn scroll_view(&mut self, id: usize) -> R<&mut ScrollView> {
        match self.nodes.get_mut(id) {
            Some(Kind::Scroll(view)) => Ok(view),
            _ => Err(format!("TypeError: node {id} is not a ScrollView")),
        }
    }

    fn op(&mut self, o: &Value) -> R<()> {
        let id = num(o.get("id")).map_or(0, |n| n as usize);
        let n = || num(o.get("n")).unwrap_or(f64::NAN);
        let at = |k| num(o.get(k)).unwrap_or(f64::NAN);
        match o.get("op").and_then(Value::as_str).unwrap_or_default() {
            "frame" => {
                let reuse = o.get("reuse").and_then(Value::as_bool) == Some(true);
                let previous = self.frame.take().filter(|_| reuse).map(|f| f.cache);
                let frame = self.render_frame(at("width"), at("height"), previous)?;
                let primary = frame.primary.map_or(Value::Null, |p| json!(p));
                let boxes = frame.boxes_json();
                self.event(vec![json!("frame"), json!(frame.lines), primary, boxes]);
                self.frame = Some(frame);
            }
            "render" => {
                let lines = self.render(id, at("width"))?;
                self.event(vec![json!("render"), json!(*lines)]);
            }
            "setLines" => {
                if let Some(Kind::Lines(lines)) = self.nodes.get_mut(id) {
                    *lines = Rc::new(strings(o.get("lines")));
                }
            }
            "add" => self.add(id, o.get("child").unwrap_or(&Value::Null))?,
            "remove" => {
                let target = num(o.get("target")).map_or(usize::MAX, |n| n as usize);
                match &mut self.nodes[id] {
                    Kind::Container(children) => children.retain(|&c| c != target),
                    Kind::Stack { entries, .. } => entries.retain(|e| e.component != target),
                    Kind::Scroll(_) => {
                        return Err("Error: ScrollView child cannot be removed".into());
                    }
                    Kind::Lines(_) => {}
                }
            }
            "clear" => match &mut self.nodes[id] {
                Kind::Container(children) => children.clear(),
                Kind::Stack { entries, .. } => entries.clear(),
                Kind::Scroll(_) => return Err("Error: ScrollView child cannot be cleared".into()),
                Kind::Lines(_) => {}
            },
            "scrollBy" => {
                let rest = self.scroll_by(id, n())?;
                self.event(vec![json!("scrollBy"), js::number(rest)]);
            }
            "scrollTo" => {
                let disable = o.get("disableFollow").and_then(Value::as_bool) == Some(true);
                self.scroll_to(id, n(), disable)?;
            }
            "scrollToStart" => self.scroll_to_start(id)?,
            "scrollToEnd" => self.scroll_to_end(id)?,
            "setScrollbar" => {
                let mode = string(o.get("scrollbar")).unwrap_or_default();
                self.set_scrollbar(id, scroll::Mode::parse(&mode))?;
            }
            "setScrollbarActive" => {
                let active = o.get("active").and_then(Value::as_bool) == Some(true);
                self.set_scrollbar_active(id, active)?;
            }
            "state" => {
                let v = self.scroll_view(id)?;
                let state = vec![
                    json!("state"),
                    js::number(v.scroll_top),
                    json!(v.following_end),
                    js::number(v.viewport_height),
                    json!(v.scrollbar.name()),
                    json!(v.is_scrollbar_visible()),
                    json!(v.active),
                ];
                self.event(state);
            }
            "advance" => self.advance(at("ms")),
            "register" => self
                .images
                .register(o.get("metadata").unwrap_or(&Value::Null)),
            op @ ("boxesAt" | "scrollViewsAt") => {
                let (x, y) = (at("x"), at("y"));
                let ids = self.frame.as_ref().map(|f| {
                    if op == "boxesAt" {
                        f.boxes_at(x, y)
                    } else {
                        f.scroll_views_at(x, y)
                    }
                });
                self.event(vec![json!(op), ids.map_or(Value::Null, |ids| json!(ids))]);
            }
            "scrollbarAt" => {
                let hidden = o.get("hidden").and_then(Value::as_bool) == Some(true);
                let geometry = self.scrollbar_at(id, hidden);
                self.event(vec![json!("scrollbarAt"), geometry]);
            }
            _ => return self.search_op(o),
        }
        Ok(())
    }

    fn add(&mut self, id: usize, child: &Value) -> R<()> {
        if matches!(self.nodes[id], Kind::Scroll(_)) {
            // `addChild` throws only after the child is built.
            self.entry(child)?;
            return Err("Error: ScrollView has exactly one child".into());
        }
        let entry = self.entry(child)?;
        match &mut self.nodes[id] {
            Kind::Container(children) => children.push(entry.component),
            Kind::Stack { entries, .. } => entries.push(entry),
            _ => {}
        }
        Ok(())
    }

    fn scrollbar_at(&self, id: usize, hidden: bool) -> Value {
        let Some(frame) = &self.frame else {
            return Value::Null;
        };
        let Some(Kind::Scroll(view)) = self.nodes.get(id) else {
            return Value::Null;
        };
        frame
            .scroll_view_box(id)
            .and_then(|b| layout::scrollbar_geometry(b, view, hidden))
            .map_or(Value::Null, |g| g.json())
    }
}

/// Port of `layout` (`rust/layout-wrap/wrap.ts:130`).
pub fn layout(
    tree: serde_json::Value,
    ops: Vec<serde_json::Value>,
) -> Result<Vec<Vec<serde_json::Value>>, String> {
    let mut world = World::default();
    world.build(&tree)?;
    for o in &ops {
        world.op(o)?;
    }
    Ok(world.events)
}

/// The render cache of one frame: output by component and width (`LayoutRenderCache`).
pub(crate) type RenderCache = HashMap<(usize, u64), Lines>;

#[cfg(test)]
mod tests {
    use super::*;

    fn run(tree: Value, ops: Value) -> Vec<Vec<Value>> {
        let ops = ops.as_array().cloned().unwrap_or_default();
        layout(tree, ops).unwrap_or_else(|e| unreachable!("{e}"))
    }

    #[test]
    fn scroll_view_clips_and_follows() {
        let tree = json!({"type": "scroll", "follow": "end", "child": {"type": "lines", "lines": ["a", "b", "c", "d"]}});
        let out = run(
            tree,
            json!([{"op": "frame", "width": 3, "height": 2}, {"op": "state", "id": 0}]),
        );
        assert_eq!(out[1][1], json!(["c", "d"]));
        assert_eq!(
            out[2],
            vec![
                json!("state"),
                json!(2),
                json!(true),
                json!(2),
                json!("hidden"),
                json!(false),
                json!(false)
            ]
        );
    }

    #[test]
    fn scroll_view_refuses_children() {
        let tree = json!({"type": "scroll", "child": {"type": "lines"}});
        let ops = vec![json!({"op": "clear"})];
        assert_eq!(
            layout(tree, ops),
            Err("Error: ScrollView child cannot be cleared".into())
        );
    }
}
