//! `TuiAltScreen` (`tui-alt-screen.ts`): start and stop with their mode sequences and the exit transcript, the exit
//! restore, frames (`doRender`), Kitty upload caching, transcript search (`refreshSearch`, `applySearchHighlights`),
//! the scroll-to-end indicator and the flash stack (`components/alt-screen-flash.ts`).

use serde_json::{Value, json};

use super::image::{is_image_line, kitty_placement, placement_rows};
use super::layout::{Frame, composite_tui_line, scrollbar_geometry, strip_osc133};
use super::search::{Match, SearchIndex, match_key};
use super::tui::CURSOR_MARKER;
use super::utils::{
    ansi_len, is_js_space, js_max as max, js_min as min, slice, truncate_to_width, width_of,
};
use super::wheel::Accelerator;
use super::{Action, Kind, Obj, R, World, styled};

const ENTER_ALT_SCREEN: &str = "\x1b[?1049h";
const EXIT_ALT_SCREEN: &str = "\x1b[?1049l";
const DISABLE_AUTOWRAP: &str = "\x1b[?7l";
const ENABLE_AUTOWRAP: &str = "\x1b[?7h";
const ENABLE_BUTTON_MOTION_MOUSE: &str = "\x1b[?1000h\x1b[?1002h\x1b[?1004h\x1b[?1006h";
const ENABLE_ALL_MOTION_MOUSE: &str = "\x1b[?1000h\x1b[?1002h\x1b[?1003h\x1b[?1004h\x1b[?1006h";
pub(crate) const DISABLE_MOUSE: &str = "\x1b[?1006l\x1b[?1004l\x1b[?1003l\x1b[?1002l\x1b[?1000l";
const BEGIN_SYNC: &str = "\x1b[?2026h";
const END_SYNC: &str = "\x1b[?2026l";
const MAX_CACHED_OFFSCREEN_KITTY_IMAGES: f64 = 16.0;
const MAX_CACHED_OFFSCREEN_KITTY_TRANSMISSION_BYTES: f64 = 32.0 * 1024.0 * 1024.0;
const MAX_CACHED_OFFSCREEN_KITTY_DECODED_BYTES: f64 = 64.0 * 1024.0 * 1024.0;
const DELETE_ALL_KITTY_IMAGES: &str = "\x1b_Ga=d,d=A,q=2\x1b\\";
const DELETE_ALL_KITTY_PLACEMENTS: &str = "\x1b_Ga=d,d=a,q=2\x1b\\";

/// `CachedKittyImage`.
struct Cached {
    generation: f64,
    bytes: f64,
    decoded: f64,
}

/// `SelectionPoint`; `view` is the scroll view's node id.
#[derive(Clone, PartialEq)]
pub(crate) struct Point {
    pub(crate) row: f64,
    pub(crate) col: f64,
    pub(crate) view: Option<usize>,
    pub(crate) boundary: bool,
}

#[derive(Clone)]
pub(crate) struct Range {
    pub(crate) start: Point,
    pub(crate) end: Point,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Granularity {
    Character,
    Word,
    Line,
}

/// `ClickTarget`.
pub(crate) struct Click {
    pub(crate) timestamp: f64,
    pub(crate) count: f64,
    pub(crate) row: f64,
    pub(crate) view: Option<usize>,
    pub(crate) word_start: f64,
    pub(crate) word_end: f64,
}

pub(crate) struct ComponentClick {
    pub(crate) timestamp: f64,
    pub(crate) count: f64,
    pub(crate) component: usize,
    pub(crate) x: f64,
    pub(crate) y: f64,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Mode {
    Query,
    Retain,
    Next,
    Previous,
}

/// `ActiveSearch`; `component` is the search box's node, `overlay` its overlay entry.
pub(crate) struct Search {
    pub(crate) component: usize,
    index: SearchIndex,
    pub(crate) overlay: Option<usize>,
    pub(crate) query: String,
    matches: Vec<Match>,
    selected: f64,
    selected_key: Option<String>,
    anchor_row: f64,
    pub(crate) mode: Mode,
}

pub(crate) struct State {
    pub(crate) previous_screen: Vec<String>,
    previous_width: f64,
    previous_height: f64,
    pub(crate) current: Option<Frame>,
    flashes: Vec<(u64, String, u64)>,
    next_flash: u64,
    pub(crate) active: bool,
    protocol: Option<String>,
    saved_images: Option<Option<String>>,
    uploaded: Vec<(f64, Cached)>,
    pub(crate) anchor: Option<Point>,
    pub(crate) focus: Option<Point>,
    pub(crate) granularity: Granularity,
    pub(crate) initial: Option<Range>,
    pub(crate) last_click: Option<Click>,
    pub(crate) drag_pointer: Option<(f64, f64)>,
    pub(crate) auto_direction: f64,
    pub(crate) auto_timer: Option<u64>,
    pub(crate) press_active: bool,
    /// `(scroll view, grab offset)`.
    pub(crate) scrollbar_drag: Option<(usize, f64)>,
    pub(crate) scrollbar_hover: Option<usize>,
    /// `(row, column, width)`.
    pub(crate) end_rect: Option<(f64, f64, f64)>,
    pub(crate) search: Option<Search>,
    pub(crate) pressed_url: Option<String>,
    pub(crate) dragged: bool,
    pub(crate) mouse_capture: Option<Obj>,
    pub(crate) press_target: Option<Obj>,
    pub(crate) press_point: Option<(f64, f64)>,
    pub(crate) press_moved: bool,
    pub(crate) last_component_click: Option<ComponentClick>,
    pub(crate) wheel: Accelerator,
    /// Flashes whose `copySelection` promise settles after the op: `(ok, message)`.
    pub(crate) pending_copies: Vec<Value>,
}

impl State {
    pub(crate) fn new(wheel: Accelerator) -> State {
        State {
            previous_screen: Vec::new(),
            previous_width: 0.0,
            previous_height: 0.0,
            current: None,
            flashes: Vec::new(),
            next_flash: 0,
            active: false,
            protocol: None,
            saved_images: None,
            uploaded: Vec::new(),
            anchor: None,
            focus: None,
            granularity: Granularity::Character,
            initial: None,
            last_click: None,
            drag_pointer: None,
            auto_direction: 0.0,
            auto_timer: None,
            press_active: false,
            scrollbar_drag: None,
            scrollbar_hover: None,
            end_rect: None,
            search: None,
            pressed_url: None,
            dragged: false,
            mouse_capture: None,
            press_target: None,
            press_point: None,
            press_moved: false,
            last_component_click: None,
            wheel,
            pending_copies: Vec::new(),
        }
    }
}

/// `SearchHighlightRange`: `(startCol, endCol, current)`.
type HighlightRange = (f64, f64, bool);

/// `text.trim()` is empty.
fn is_blank(text: &str) -> bool {
    text.chars().all(is_js_space)
}

impl World {
    /// `getPrimaryScrollView()`.
    pub(crate) fn primary_scroll_view(&self) -> usize {
        self.alt
            .current
            .as_ref()
            .and_then(|f| f.primary)
            .unwrap_or(self.implicit)
    }

    pub(crate) fn set_layout_root(&mut self, root: Option<usize>) {
        if self.layout_root == root {
            return;
        }
        self.layout_root = root;
        self.alt.current = None;
        self.request_render();
    }

    pub(crate) fn reset_render_state(&mut self) {
        self.alt.previous_screen.clear();
        self.alt.previous_width = 0.0;
        self.alt.previous_height = 0.0;
        self.alt.current = None;
    }

    /// `TuiBase.start` with `beforeTerminalStart`.
    pub(crate) fn start(&mut self) -> R<()> {
        self.tui.stopped = false;
        self.stop_selection_auto_scroll();
        self.alt.press_active = false;
        self.stop_scrollbar_hover()?;
        self.alt.scrollbar_drag = None;
        self.dispose_flashes();
        self.alt.active = true;
        self.alt.protocol.clone_from(&self.caps_images);
        self.alt.uploaded.clear();
        if self.caps_images.as_deref() == Some("iterm2") {
            self.alt.saved_images = Some(self.caps_images.take());
            self.invalidate_all();
        }
        self.alt.anchor = None;
        self.alt.focus = None;
        self.alt.granularity = super::alt::Granularity::Character;
        self.alt.initial = None;
        self.alt.last_click = None;
        self.alt.pressed_url = None;
        self.alt.dragged = false;
        self.clear_component_mouse_gesture();
        self.alt.last_component_click = None;
        self.reset_render_state();
        let term = self
            .env
            .get("TERM")
            .map(|t| t.to_lowercase())
            .unwrap_or_default();
        let multiplexer = ["TMUX", "ZELLIJ", "STY"]
            .iter()
            .any(|k| self.env.contains_key(*k))
            || term.starts_with("tmux")
            || term.starts_with("screen");
        let mouse = match (self.opts.mouse, multiplexer) {
            (false, _) => "",
            (true, true) => ENABLE_BUTTON_MOTION_MOUSE,
            (true, false) => ENABLE_ALL_MOTION_MOUSE,
        };
        self.write(&format!(
            "{ENTER_ALT_SCREEN}{DISABLE_AUTOWRAP}{mouse}\x1b[2J\x1b[H\x1b[?25l"
        ));
        self.event(vec![json!("start")]);
        self.resize_handler = true;
        self.event(vec![json!("hideCursor")]);
        if self.caps_images.is_some() {
            self.write("\x1b[16t");
        }
        self.request_render();
        Ok(())
    }

    fn delete_kitty_images(&self) -> &'static str {
        if self.alt.protocol.as_deref() == Some("kitty") {
            DELETE_ALL_KITTY_IMAGES
        } else {
            ""
        }
    }

    /// `TuiBase.stop` with `beforeTerminalStop` and `afterTerminalStop`.
    pub(crate) fn stop(&mut self, preserve_screen: bool) -> R<()> {
        self.tui.stopped = true;
        self.close_search();
        self.stop_selection_auto_scroll();
        self.alt.press_active = false;
        self.stop_scrollbar_hover()?;
        self.alt.scrollbar_drag = None;
        self.clear_component_mouse_gesture();
        self.dispose_flashes();
        if self.alt.active {
            let mouse = if self.opts.mouse { DISABLE_MOUSE } else { "" };
            let delete = self.delete_kitty_images();
            self.write(&format!(
                "{BEGIN_SYNC}{delete}{mouse}{ENABLE_AUTOWRAP}{END_SYNC}"
            ));
            self.alt.uploaded.clear();
        }
        self.event(vec![json!("showCursor")]);
        self.event(vec![json!("stop")]);
        if !self.alt.active {
            return Ok(());
        }
        self.alt.active = false;
        if preserve_screen {
            self.write(&format!("{BEGIN_SYNC}{EXIT_ALT_SCREEN}\x1b[?25h{END_SYNC}"));
        } else {
            let width = max(1.0, self.cols);
            let root = self.layout_root.unwrap_or(self.document);
            let rendered = (*self.render(root, width)?).clone();
            let lines: Vec<String> = self
                .resolve_fake_cursors(rendered)
                .into_iter()
                .map(|l| strip_osc133(&l).replace(CURSOR_MARKER, ""))
                .collect();
            let document: Vec<String> = World::apply_line_resets(lines)
                .into_iter()
                .map(|l| cut(l, width))
                .collect();
            let mut buffer = format!("{BEGIN_SYNC}{EXIT_ALT_SCREEN}{DISABLE_AUTOWRAP}");
            for (row, line) in document.iter().enumerate() {
                if row > 0 {
                    buffer.push_str("\r\n");
                }
                buffer.push_str("\r\x1b[2K");
                buffer.push_str(line);
            }
            buffer.push_str(&format!("\x1b[0m{ENABLE_AUTOWRAP}\r\n\x1b[?25h{END_SYNC}"));
            self.write(&buffer);
        }
        if let Some(saved) = self.alt.saved_images.take() {
            self.caps_images = saved;
        }
        Ok(())
    }

    /// The `process.on("exit")` handler: `terminal.restoreOnExit(prefix, suffix)` unless stopped.
    pub(crate) fn exit_restore(&mut self) {
        if self.tui.stopped {
            return;
        }
        let (prefix, suffix) = if self.alt.active {
            let mouse = if self.opts.mouse { DISABLE_MOUSE } else { "" };
            (
                format!("{END_SYNC}{mouse}{ENABLE_AUTOWRAP}\x1b[?25h"),
                format!("{EXIT_ALT_SCREEN}\x1b[?25h"),
            )
        } else {
            ("\x1b[?25h".to_string(), String::new())
        };
        self.event(vec![json!("restoreOnExit"), json!(prefix), json!(suffix)]);
    }

    /// Runs the promise jobs left after an op: flashes of `copySelection` results.
    pub(crate) fn settle(&mut self) {
        for result in std::mem::take(&mut self.alt.pending_copies) {
            self.copy_result_flash(&result);
        }
    }

    // ---- flashes (`AltScreenFlashContainer`) ----

    pub(crate) fn flash(&mut self, message: &str, duration: Option<f64>) {
        let id = self.alt.next_flash;
        self.alt.next_flash += 1;
        let timer = self.set_timeout(max(0.0, duration.unwrap_or(1000.0)), Action::Expire(id));
        self.alt.flashes.push((id, message.to_string(), timer));
        self.request_render();
    }

    pub(crate) fn expire_flash(&mut self, id: u64) {
        let Some(index) = self.alt.flashes.iter().position(|f| f.0 == id) else {
            return;
        };
        self.alt.flashes.remove(index);
        self.request_render();
    }

    fn dispose_flashes(&mut self) {
        for (_, _, timer) in std::mem::take(&mut self.alt.flashes) {
            self.clear_timeout(timer);
        }
    }

    fn composite_flashes(&self, screen: Vec<String>, width: f64, height: f64) -> R<Vec<String>> {
        let mut flash_lines = Vec::new();
        for (_, message, _) in &self.alt.flashes {
            let message =
                truncate_to_width(format!(" {message} "), width, Some(String::new()), None)?;
            flash_lines.push(format!("\x1b[7m{message}\x1b[27m"));
        }
        let skip = flash_lines.len().saturating_sub(height.max(0.0) as usize);
        let flash_lines = &flash_lines[skip..];
        if flash_lines.is_empty() {
            return Ok(screen);
        }
        let mut result = screen;
        while (result.len() as f64) < height {
            result.push(String::new());
        }
        for (row, line) in flash_lines.iter().enumerate() {
            let w = width_of(line);
            if w == 0.0 {
                continue;
            }
            result[row] = composite_tui_line(&result[row], line, width - w, w, width)?;
        }
        Ok(result)
    }

    // ---- search ----

    pub(crate) fn toggle_search(&mut self) {
        if self.alt.search.is_some() {
            self.close_search();
            return;
        }
        let component = self.add_search_box();
        let anchor_row = self
            .view(self.primary_scroll_view())
            .map_or(0.0, |v| v.scroll_top);
        self.alt.search = Some(Search {
            component,
            index: SearchIndex::default(),
            overlay: None,
            query: String::new(),
            matches: Vec::new(),
            selected: -1.0,
            selected_key: None,
            anchor_row,
            mode: Mode::Query,
        });
        let options = json!({ "anchor": "top-right", "width": "40%", "minWidth": 32, "margin": 1 });
        let options = options.as_object().cloned().unwrap_or_default();
        let entry = self.show_overlay(component, options);
        if let Some(s) = &mut self.alt.search {
            s.overlay = Some(entry);
        }
    }

    pub(crate) fn close_search(&mut self) {
        let Some(search) = self.alt.search.take() else {
            return;
        };
        if let Some(e) = search.overlay {
            self.hide_entry(e);
        }
        self.request_render();
    }

    /// The search box's `handleInput`, with `onQueryChange` (`updateSearchQuery`).
    pub(crate) fn search_box_input(&mut self, id: usize, data: &str) -> R<()> {
        let Kind::Search(b) = &mut self.nodes[id] else {
            return Ok(());
        };
        let Some(query) = b.handle_input(data)? else {
            return Ok(());
        };
        let primary_top = self
            .view(self.primary_scroll_view())
            .map_or(0.0, |v| v.scroll_top);
        let Some(search) = &mut self.alt.search else {
            return Ok(());
        };
        if search.component != id || query == search.query {
            return Ok(());
        }
        let selected = (search.selected >= 0.0)
            .then(|| search.matches.get(search.selected as usize))
            .flatten();
        search.anchor_row = selected
            .and_then(|m| m.first())
            .map_or(primary_top, |s| s.row);
        search.query = query;
        search.mode = Mode::Query;
        let component = search.component;
        self.set_search_result(component, -1.0, 0.0);
        self.request_render();
        Ok(())
    }

    fn set_search_result(&mut self, component: usize, index: f64, count: f64) {
        if let Kind::Search(b) = &mut self.nodes[component] {
            b.set_result(index, count);
        }
    }

    pub(crate) fn navigate_search(&mut self, direction: f64) {
        let Some(search) = &mut self.alt.search else {
            return;
        };
        if search.query.is_empty() {
            return;
        }
        search.mode = if direction < 0.0 {
            Mode::Previous
        } else {
            Mode::Next
        };
        self.request_render();
    }

    /// `refreshSearch`: whether it scrolled to reveal the selected match.
    fn refresh_search(&mut self, layout: &Frame) -> R<bool> {
        let Some(search) = &self.alt.search else {
            return Ok(false);
        };
        let view = layout.primary.unwrap_or(self.implicit);
        let lines = layout
            .scroll_view_box(view)
            .and_then(|b| b.scroll_content.clone());
        let component = search.component;
        let Some(lines) = lines.filter(|_| !is_blank(&search.query)) else {
            if let Some(s) = &mut self.alt.search {
                s.matches.clear();
                s.selected = -1.0;
                s.selected_key = None;
                s.mode = Mode::Retain;
            }
            self.set_search_result(component, -1.0, 0.0);
            return Ok(false);
        };
        let Some(search) = &mut self.alt.search else {
            return Ok(false);
        };
        let reveal = search.mode != Mode::Retain;
        let query = search.query.clone();
        let changed = search.index.search(&lines, &query)?;
        search.matches = search.index.matches.clone();
        if !changed && search.mode == Mode::Retain {
            return Ok(false);
        }
        let matches = &search.matches;
        let n = matches.len() as f64;
        let exact = if changed {
            search.selected_key.as_ref().map_or(-1.0, |key| {
                matches
                    .iter()
                    .position(|m| &match_key(m) == key)
                    .map_or(-1.0, |i| i as f64)
            })
        } else {
            search.selected
        };
        let mut selected = -1.0;
        if !matches.is_empty() {
            let base = || {
                if exact >= 0.0 {
                    exact
                } else {
                    min(search.selected, n - 1.0)
                }
            };
            selected = match search.mode {
                Mode::Query => {
                    let first_row = |m: &Match| m.first().map_or(0.0, |s| s.row);
                    let low = matches.partition_point(|m| first_row(m) < search.anchor_row);
                    if low < matches.len() { low as f64 } else { 0.0 }
                }
                Mode::Next => {
                    let b = base();
                    if b < 0.0 { 0.0 } else { (b + 1.0) % n }
                }
                Mode::Previous => {
                    let b = base();
                    if b < 0.0 { n - 1.0 } else { (b - 1.0 + n) % n }
                }
                Mode::Retain => {
                    if exact >= 0.0 {
                        exact
                    } else {
                        min(max(0.0, search.selected), n - 1.0)
                    }
                }
            };
        }
        search.selected = selected;
        let chosen = (selected >= 0.0)
            .then(|| search.matches.get(selected as usize))
            .flatten()
            .cloned();
        search.selected_key = chosen.as_ref().map(match_key);
        search.mode = Mode::Retain;
        self.set_search_result(component, selected, n);
        if !reveal {
            return Ok(false);
        }
        let (Some(first), Some(last)) = (
            chosen.as_ref().and_then(|m| m.first()),
            chosen.as_ref().and_then(|m| m.last()),
        ) else {
            return Ok(false);
        };
        let (first_row, last_row) = (first.row, last.row);
        let Some(v) = self.view(view) else {
            return Ok(false);
        };
        if layout.scroll_view_box(view).is_none() || v.viewport_height <= 0.0 {
            return Ok(false);
        }
        let before = v.scroll_top;
        let bottom = before + v.viewport_height - 1.0;
        let mut target = before;
        if first_row < before || last_row > bottom {
            target = first_row - (v.viewport_height / 3.0).floor();
        }
        self.scroll_to(view, target, true)?;
        Ok(self.view(view).is_some_and(|v| v.scroll_top != before))
    }

    fn search_text_highlight(&self, text: &str, current: bool) -> String {
        let apply = |t: &str| match (current, &self.opts) {
            (true, o) if o.current_style.is_some() => styled(&o.current_style, t),
            (true, _) => format!("\x1b[1;7m{t}\x1b[22;27m"),
            (false, o) if o.match_style.is_some() => styled(&o.match_style, t),
            (false, _) => format!("\x1b[4m{t}\x1b[24m"),
        };
        let bytes = text.as_bytes();
        let mut result = String::new();
        let (mut plain_start, mut index) = (0, 0);
        while index < bytes.len() {
            let n = ansi_len(bytes, index);
            if n == 0 {
                index += 1;
                continue;
            }
            if index > plain_start {
                result.push_str(&apply(&text[plain_start..index]));
            }
            result.push_str(&text[index..index + n]);
            index += n;
            plain_start = index;
        }
        if plain_start < text.len() {
            result.push_str(&apply(&text[plain_start..]));
        }
        result
    }

    fn apply_search_highlights(&self, screen: Vec<String>, layout: &Frame) -> Vec<String> {
        let Some(search) = &self.alt.search else {
            return screen;
        };
        if search.selected < 0.0 || search.matches.is_empty() {
            return screen;
        }
        let view_id = layout.primary.unwrap_or(self.implicit);
        let (Some(b), Some(view)) = (layout.scroll_view_box(view_id), self.view(view_id)) else {
            return screen;
        };
        let scrollbar = scrollbar_geometry(b, view, false).map(|g| g.column);
        let (r, c) = (b.rect, b.clip);
        let len = screen.len() as f64;
        let min_row = max(max(0.0, r.y), c.y);
        let max_row = min(min(len, r.y + r.height), c.y + c.height);
        let min_col = max(max(0.0, r.x), c.x);
        let max_col = min(
            min(min(self.cols, r.x + r.width), c.x + c.width),
            scrollbar.unwrap_or(f64::INFINITY),
        );
        let top = view.scroll_top;
        let min_content = top + min_row - r.y;
        let max_content = top + max_row - r.y - 1.0;
        let low = search
            .matches
            .partition_point(|m| m.last().map_or(-1.0, |s| s.row) < min_content);
        let mut by_row: Vec<(f64, Vec<HighlightRange>)> = Vec::new();
        for (index, m) in search.matches.iter().enumerate().skip(low) {
            if m.first().map_or(0.0, |s| s.row) > max_content {
                break;
            }
            for s in m {
                let row = r.y + s.row - top;
                if row < min_row || row >= max_row {
                    continue;
                }
                let start = max(min_col, r.x + s.start_col);
                let end = min(max_col, r.x + s.end_col);
                if end <= start {
                    continue;
                }
                let current = index as f64 == search.selected;
                match by_row.iter_mut().find(|(r, _)| *r == row) {
                    Some((_, ranges)) => ranges.push((start, end, current)),
                    None => by_row.push((row, vec![(start, end, current)])),
                }
            }
        }
        let mut result = screen;
        for (row, mut ranges) in by_row {
            let Some(line) = result.get(row as usize) else {
                continue;
            };
            if is_image_line(line) {
                continue;
            }
            let mut line = line.clone();
            let line_width = width_of(&line);
            ranges.sort_by(|a, b| b.0.total_cmp(&a.0));
            for (start, end, current) in ranges {
                let (start, end) = (min(start, line_width), min(end, line_width));
                if end <= start {
                    continue;
                }
                let before = slice(&line, 0.0, start, true).0;
                let highlighted = slice(&line, start, end - start, true).0;
                let after = slice(&line, end, max(0.0, line_width - end), true).0;
                line = format!(
                    "{before}{}{after}",
                    self.search_text_highlight(&highlighted, current)
                );
            }
            result[row as usize] = line;
        }
        result
    }

    fn composite_end_indicator(
        &mut self,
        screen: Vec<String>,
        layout: &Frame,
        width: f64,
    ) -> R<Vec<String>> {
        self.alt.end_rect = None;
        let view_id = layout.primary.unwrap_or(self.implicit);
        let Some(label) = self.opts.end_indicator.clone() else {
            return Ok(screen);
        };
        let Some(view) = self.view(view_id) else {
            return Ok(screen);
        };
        if !view.follow_end || view.following_end {
            return Ok(screen);
        }
        let Some(b) = layout.scroll_view_box(view_id) else {
            return Ok(screen);
        };
        let clip = b.clip;
        if clip.width <= 0.0 || clip.height <= 0.0 {
            return Ok(screen);
        }
        let row = clip.y + clip.height - 1.0;
        if row >= screen.len() as f64 || is_image_line(&screen[row as usize]) {
            return Ok(screen);
        }
        let scrollbar = scrollbar_geometry(b, view, false).map(|g| g.column);
        let label = truncate_to_width(label, clip.width, Some(String::new()), None)?;
        let label_width = width_of(&label);
        let column = clip.x + ((clip.width - label_width) / 2.0).floor();
        let right = scrollbar.unwrap_or(clip.x + clip.width);
        let text = truncate_to_width(label, max(0.0, right - column), Some(String::new()), None)?;
        let text_width = width_of(&text);
        if text_width == 0.0 {
            return Ok(screen);
        }
        let mut result = screen;
        let r = row as usize;
        result[r] = composite_tui_line(&result[r], &text, column, text_width, width)?;
        self.alt.end_rect = Some((row, column, text_width));
        Ok(result)
    }

    // ---- Kitty images ----

    /// `prepareKittyScreen`: lines with cached uploads replaced by placements, and the evictions to write.
    fn prepare_kitty_screen(&mut self, screen: &[String]) -> (Vec<String>, String) {
        let mut visible: Vec<f64> = Vec::new();
        let mut lines = Vec::with_capacity(screen.len());
        for line in screen {
            let Some(p) = kitty_placement(&self.images, line) else {
                lines.push(line.clone());
                continue;
            };
            visible.push(p.image_id);
            let cached = self
                .alt
                .uploaded
                .iter()
                .position(|(id, _)| *id == p.image_id)
                .map(|i| self.alt.uploaded.remove(i).1);
            self.alt.uploaded.push((
                p.image_id,
                Cached {
                    generation: p.generation,
                    bytes: p.bytes,
                    decoded: p.decoded,
                },
            ));
            lines.push(if cached.is_some_and(|c| c.generation == p.generation) {
                p.replacement
            } else {
                line.clone()
            });
        }
        let (mut count, mut bytes, mut decoded) = (0.0, 0.0, 0.0);
        for (id, c) in &self.alt.uploaded {
            if visible.contains(id) {
                continue;
            }
            count += 1.0;
            bytes += c.bytes;
            decoded += c.decoded;
        }
        let mut evicted = String::new();
        let mut i = 0;
        while i < self.alt.uploaded.len() {
            if count <= MAX_CACHED_OFFSCREEN_KITTY_IMAGES
                && bytes <= MAX_CACHED_OFFSCREEN_KITTY_TRANSMISSION_BYTES
                && decoded <= MAX_CACHED_OFFSCREEN_KITTY_DECODED_BYTES
            {
                break;
            }
            let id = self.alt.uploaded[i].0;
            if visible.contains(&id) {
                i += 1;
                continue;
            }
            let (_, c) = self.alt.uploaded.remove(i);
            evicted.push_str(&format!(
                "\x1b_Ga=d,d=I,i={},q=2\x1b\\",
                crate::js::number_to_string(id)
            ));
            count -= 1.0;
            bytes -= c.bytes;
            decoded -= c.decoded;
        }
        (lines, evicted)
    }

    // ---- frames ----

    /// `doRender`.
    pub(crate) fn do_render(&mut self) -> R<()> {
        if self.tui.stopped || !self.alt.active {
            return Ok(());
        }
        let width = max(1.0, self.cols);
        let height = max(1.0, self.rows);
        let root = self.layout_root.unwrap_or(self.implicit);
        let reusable = if self.tui.content_changed {
            None
        } else {
            self.alt.current.as_ref().map(|f| f.cache.clone())
        };
        self.tui.content_changed = false;
        let mut next = self.render_frame(root, width, height, reusable)?;
        if self.refresh_search(&next)? {
            next = self.render_frame(root, width, height, Some(next.cache))?;
        }
        let lines = next
            .lines
            .iter()
            .map(|l| strip_osc133(l).to_string())
            .collect();
        let mut screen = self.resolve_fake_cursors(lines);
        screen = self.apply_search_highlights(screen, &next);
        screen = self.composite_end_indicator(screen, &next, width)?;
        screen = self.composite_overlays(screen, width, height)?;
        if screen.len() as f64 > height {
            screen.drain(..screen.len() - height as usize);
        }
        screen = self.apply_selection(screen, Some(&next));
        screen = self.composite_flashes(screen, width, height)?;
        let cursor = World::extract_cursor_position(&mut screen, height);
        let screen: Vec<String> = World::apply_line_resets(screen)
            .into_iter()
            .map(|l| cut(l, width))
            .collect();

        let previous = &self.alt.previous_screen;
        let full = previous.is_empty()
            || self.alt.previous_width != width
            || self.alt.previous_height != height;
        let prev = |row: usize| previous.get(row).map_or("", String::as_str);
        let changed: Vec<bool> = screen
            .iter()
            .enumerate()
            .map(|(row, line)| previous.get(row) != Some(line))
            .collect();
        let kitty = self.alt.protocol.as_deref() == Some("kitty");
        let anchors = screen
            .iter()
            .enumerate()
            .any(|(row, line)| changed[row] && (is_image_line(line) || is_image_line(prev(row))));
        let cells = !anchors
            && kitty
            && changed.iter().any(|&c| c)
            && screen.iter().enumerate().any(|(row, line)| {
                placement_rows(&self.images, line).is_some_and(|rows| {
                    let mut covered = row as f64;
                    while covered < row as f64 + rows {
                        if changed.get(covered as usize) == Some(&true) {
                            return true;
                        }
                        covered += 1.0;
                    }
                    false
                })
            });
        let images_redraw = anchors || cells;
        let redraw_images = full || images_redraw;
        let had_uploads = !self.alt.uploaded.is_empty();
        let unchanged: Vec<bool> = (0..height as usize)
            .map(|row| {
                !full && !images_redraw && screen.get(row) == self.alt.previous_screen.get(row)
            })
            .collect();
        let (lines, evicted) = if redraw_images && kitty {
            self.prepare_kitty_screen(&screen)
        } else {
            (screen.clone(), String::new())
        };

        let mut buffer = BEGIN_SYNC.to_string();
        if full {
            self.tui.full_redraws += 1.0;
            if kitty && had_uploads {
                buffer.push_str(DELETE_ALL_KITTY_PLACEMENTS);
            } else {
                buffer.push_str(self.delete_kitty_images());
                buffer.push_str("\x1b[2J");
            }
        } else if images_redraw {
            match self.alt.protocol.as_deref() {
                Some("iterm2") => buffer.push_str("\x1b[2J"),
                Some("kitty") => buffer.push_str(DELETE_ALL_KITTY_PLACEMENTS),
                _ => {}
            }
        }
        buffer.push_str(&evicted);
        let line = |row: usize| lines.get(row).map_or("", String::as_str);
        let images_last = redraw_images && kitty && screen.iter().any(|l| is_image_line(l));
        if images_last {
            for (row, &same) in unchanged.iter().enumerate() {
                if !same {
                    buffer.push_str(&format!("\x1b[{};1H\x1b[2K", row + 1));
                }
            }
            for image_pass in [false, true] {
                for (row, &same) in unchanged.iter().enumerate() {
                    if !same && is_image_line(line(row)) == image_pass {
                        buffer.push_str(&format!("\x1b[{};1H{}", row + 1, line(row)));
                    }
                }
            }
        } else {
            for (row, &same) in unchanged.iter().enumerate() {
                if !same {
                    buffer.push_str(&format!("\x1b[{};1H\x1b[2K{}", row + 1, line(row)));
                }
            }
        }
        match cursor {
            Some((row, col)) => {
                buffer.push_str(&format!(
                    "\x1b[{};{}H",
                    row + 1,
                    crate::js::number_to_string(min(width, col) + 1.0)
                ));
                buffer.push_str(if self.tui.show_hardware_cursor {
                    "\x1b[?25h"
                } else {
                    "\x1b[?25l"
                });
            }
            None => buffer.push_str("\x1b[?25l"),
        }
        buffer.push_str(END_SYNC);
        self.write(&buffer);
        self.alt.previous_screen = screen;
        self.alt.previous_width = width;
        self.alt.previous_height = height;
        self.alt.current = Some(next);
        Ok(())
    }

    /// `getScreenLines()` without the copy.
    pub(crate) fn screen_line(&self, row: f64) -> &str {
        if row < 0.0 || row.fract() != 0.0 {
            return "";
        }
        self.alt
            .previous_screen
            .get(row as usize)
            .map_or("", String::as_str)
    }
}

/// A non-image line wider than the terminal is cut to it (`sliceByColumn(line, 0, width, true)`).
pub(crate) fn cut(line: String, width: f64) -> String {
    if is_image_line(&line) || width_of(&line) <= width {
        line
    } else {
        slice(&line, 0.0, width, true).0
    }
}
