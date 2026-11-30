//! `TuiBase` (`packages/tui/src/tui.ts:595-1678`, research/tui.md section 1): the component tree, focus, input
//! routing, the render scheduler, the terminal colour query, start/stop and the exit restore. The two renderers
//! (`TuiMainScreen` in [`crate::main_screen`], `TuiAltScreen` in [`crate::alt_screen`]) are a [`Renderer`] inside
//! one [`Tui`], since Rust has no abstract base class.
//!
//! Components follow the JS object model: shared (`Rc`), with interior mutability, so a component's handler may
//! call back into the interactive mode that owns it. No borrow is held across a component call.
//!
//! shortcut: overlays (`showOverlay`, `compositeOverlays`, overlay focus restore), mouse dispatch, the debug key
//! and the SIGTSTP listener are not ported; the slices that open dialogs and suspend add them.

use std::cell::{Cell, RefCell};
use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::time::Instant;

use serde_json::Value;

use crate::alt_screen::AltScreen;
use crate::layout::LayoutNode;
use crate::main_screen::MainScreen;
use crate::runtime::{self, Deferred, Timer};
use crate::terminal::{Env, ProcessTerminal};
use crate::terminal_colors::{parse_osc_color_response, parse_terminal_color_scheme_report};
use crate::{keys, utils};

/// `CURSOR_MARKER`: an APC the focused component writes at its cursor; never reaches the terminal.
pub const CURSOR_MARKER: &str = "\x1b_pi:c\x07";
pub const FAKE_CURSOR_START: &str = "\x1b_pi:fc\x07";
pub const FAKE_CURSOR_END: &str = "\x1b_pi:/fc\x07";
// recorded-literal: the original spells it "\x1b[0m\x1b]8;;\x07" (tui.ts:479)
pub const SEGMENT_RESET: &str = "\x1b[0m\x1b]8;;\x07";
const MIN_RENDER_INTERVAL_MS: f64 = 16.0;
const TERMINAL_PALETTE_SIZE: usize = 16;
const TERMINAL_COLOR_REPLY_COUNT: usize = 2 + TERMINAL_PALETTE_SIZE;

/// `renderFakeCursor`.
pub fn render_fake_cursor(text: &str) -> String {
    format!("{FAKE_CURSOR_START}{text}{FAKE_CURSOR_END}")
}

/// `Component` (tui.ts:124), with `Focusable` and the layout node folded in. Widths are JS numbers.
pub trait Component {
    fn render(&self, width: f64) -> Vec<String>;
    /// Whether the component has `handleInput`.
    fn accepts_input(&self) -> bool {
        false
    }
    /// `handleInput(data)`, with the data as UTF-16 code units (lone surrogates included, trap 15).
    fn handle_input(&self, _data: &[u16]) {}
    fn wants_key_release(&self) -> bool {
        false
    }
    fn captures_viewport_input(&self) -> bool {
        false
    }
    fn invalidate(&self) {}
    /// `focused = value` on a `Focusable`; others ignore it.
    fn set_focused(&self, _focused: bool) {}
    /// `getLayoutNode(component)`.
    fn layout_node(&self) -> Option<LayoutNode> {
        None
    }
    /// `children` of a `Container`, for `containsComponent`.
    fn children(&self) -> Vec<ComponentRef> {
        Vec::new()
    }
}

pub type ComponentRef = Rc<dyn Component>;

/// JS `===` on components.
pub fn same(a: &ComponentRef, b: &ComponentRef) -> bool {
    std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b))
}

/// `Container`.
/// shortcut: `renderChildLines` keeps no previous `ChildLines`; output is the same, only long transcripts copy more.
#[derive(Default)]
pub struct Container {
    children: RefCell<Vec<ComponentRef>>,
}

impl Container {
    pub fn new() -> Rc<Container> {
        Rc::new(Container::default())
    }

    pub fn add_child(&self, component: ComponentRef) {
        self.children.borrow_mut().push(component);
    }

    pub fn remove_child(&self, component: &ComponentRef) {
        let mut children = self.children.borrow_mut();
        if let Some(i) = children.iter().position(|c| same(c, component)) {
            children.remove(i);
        }
    }

    pub fn clear(&self) {
        self.children.borrow_mut().clear();
    }

    pub fn len(&self) -> usize {
        self.children.borrow().len()
    }

    pub fn is_empty(&self) -> bool {
        self.children.borrow().is_empty()
    }

    pub fn child_list(&self) -> Vec<ComponentRef> {
        self.children.borrow().clone()
    }
}

impl Component for Container {
    fn render(&self, width: f64) -> Vec<String> {
        let children = self.child_list();
        children.iter().flat_map(|c| c.render(width)).collect()
    }

    fn invalidate(&self) {
        for child in self.child_list() {
            child.invalidate();
        }
    }

    fn children(&self) -> Vec<ComponentRef> {
        self.child_list()
    }
}

/// `FOCUSED_FAKE_CURSOR` (`/(CURSOR_MARKER)FAKE_CURSOR_START(.*?)(?:FAKE_CURSOR_END|$)/s`) replaced by `$1$2`.
// shared with alt-screen-rs (rust/alt-screen-rs/src/port/tui.rs)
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

/// `isImageLine` (terminal-image.ts): a Kitty or iTerm2 image sequence.
pub fn is_image_line(line: &str) -> bool {
    line.contains("\x1b_G") || line.contains("\x1b]1337;File=")
}

/// `extractCursorPosition`: the last marker in the bottom `height` lines, stripped; `(row, col)`.
pub fn extract_cursor_position(lines: &mut [String], height: f64) -> Option<(usize, f64)> {
    let viewport_top = utils::js_max(0.0, lines.len() as f64 - height);
    for row in (0..lines.len()).rev() {
        if (row as f64) < viewport_top {
            break;
        }
        if let Some(at) = lines[row].find(CURSOR_MARKER) {
            let col = utils::width_of(&lines[row][..at]);
            lines[row] = lines[row].replace(CURSOR_MARKER, "");
            return Some((row, col));
        }
    }
    None
}

/// `applyLineResets`: every non-image line ends in `SEGMENT_RESET` (trap 5).
pub fn apply_line_resets(lines: Vec<String>) -> Vec<String> {
    lines
        .into_iter()
        .map(|line| {
            if is_image_line(&line) {
                line
            } else {
                utils::normalize_terminal_output(&line.replace(CURSOR_MARKER, "")) + SEGMENT_RESET
            }
        })
        .collect()
}

/// `OSC133_ZONE_PREFIX` (`/^(?:\x1b\]133;[ABC](?:\x07|\x1b\\))+/`) removed.
pub fn strip_osc133(mut line: &str) -> &str {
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

/// An sRGB colour a terminal reported.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgb {
    pub r: f64,
    pub g: f64,
    pub b: f64,
}

/// `TerminalColors`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TerminalColors {
    pub foreground: Option<Rgb>,
    pub background: Option<Rgb>,
    /// Only when all 16 replied.
    pub palette: Option<Vec<Rgb>>,
}

type Deliver = Rc<dyn Fn(TerminalColors)>;

/// `PendingTerminalColorQuery`.
struct ColorQuery {
    foreground: Option<Rgb>,
    background: Option<Rgb>,
    palette: [Option<Rgb>; TERMINAL_PALETTE_SIZE],
    replied: HashSet<String>,
    deliver: Option<Deliver>,
    timer: Option<Timer>,
}

impl ColorQuery {
    fn result(&self) -> TerminalColors {
        let palette = self.palette.iter().copied().collect::<Option<Vec<Rgb>>>();
        TerminalColors {
            foreground: self.foreground,
            background: self.background,
            palette,
        }
    }
}

/// What an input listener did with the input (`TuiInputListenerResult`).
pub enum ListenerResult {
    Pass,
    Consume,
    Replace(Vec<u16>),
}

type InputListener = Rc<dyn Fn(&[u16]) -> ListenerResult>;
type SchemeListener = Rc<dyn Fn(&str)>;
type ColorQueries = RefCell<VecDeque<Rc<RefCell<ColorQuery>>>>;

/// `TuiStopOptions`.
#[derive(Clone, Copy, Default)]
pub struct StopOptions {
    pub preserve_screen: bool,
}

/// The two renderers of `TuiBase`.
pub enum Renderer {
    Main(MainScreen),
    Alt(Box<AltScreen>),
}

/// `TuiMode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TuiMode {
    Regular,
    Fullscreen,
}

/// A `TuiMainScreen` or `TuiAltScreen`: `TuiBase` and its renderer.
pub struct Tui {
    pub terminal: Rc<ProcessTerminal>,
    pub(crate) root: Container,
    pub(crate) this: Weak<Tui>,
    focused: RefCell<Option<ComponentRef>>,
    input_listeners: RefCell<Vec<(u64, InputListener)>>,
    next_listener: Cell<u64>,
    owns_terminal: Cell<bool>,
    render_requested: Cell<bool>,
    /// Whether a render request since the last frame may have changed component output.
    pub(crate) content_changed: Cell<bool>,
    immediate_render_scheduled: Cell<bool>,
    render_timer: Cell<Option<Timer>>,
    last_render_at: Cell<Option<Instant>>,
    show_hardware_cursor: Cell<bool>,
    pub(crate) clear_on_shrink: Cell<bool>,
    pub(crate) full_redraw_count: Cell<u64>,
    pub(crate) stopped: Cell<bool>,
    pending_color_queries: ColorQueries,
    color_scheme_listeners: RefCell<Vec<(u64, SchemeListener)>>,
    color_scheme_notifications: Cell<bool>,
    exit_listener: Cell<Option<u64>>,
    pub(crate) log_directory: Option<PathBuf>,
    pub(crate) renderer: RefCell<Renderer>,
    pub(crate) env: Rc<Env>,
    /// `onDebug`: Shift+Ctrl+D, before the focused component sees it.
    pub on_debug: RefCell<Option<Rc<dyn Fn()>>>,
}

impl Tui {
    fn new(
        terminal: Rc<ProcessTerminal>,
        show_hardware_cursor: Option<bool>,
        log_directory: Option<PathBuf>,
        env: Rc<Env>,
        renderer: impl FnOnce(&Weak<Tui>) -> Renderer,
    ) -> Rc<Tui> {
        let tui = Rc::new_cyclic(|this| Tui {
            terminal,
            root: Container::default(),
            this: this.clone(),
            focused: RefCell::default(),
            input_listeners: RefCell::default(),
            next_listener: Cell::new(0),
            owns_terminal: Cell::new(false),
            render_requested: Cell::new(false),
            content_changed: Cell::new(true),
            immediate_render_scheduled: Cell::new(false),
            render_timer: Cell::new(None),
            last_render_at: Cell::new(None),
            show_hardware_cursor: Cell::new(show_hardware_cursor.unwrap_or(false)),
            clear_on_shrink: Cell::new(false),
            full_redraw_count: Cell::new(0),
            stopped: Cell::new(false),
            on_debug: RefCell::default(),
            pending_color_queries: RefCell::default(),
            color_scheme_listeners: RefCell::default(),
            color_scheme_notifications: Cell::new(false),
            exit_listener: Cell::new(None),
            log_directory,
            renderer: RefCell::new(renderer(this)),
            env,
        });
        if tui.mode() == TuiMode::Fullscreen {
            let this = tui.this.clone();
            tui.add_input_listener(move |data| {
                this.upgrade()
                    .map_or(ListenerResult::Pass, |t| t.handle_viewport_input(data))
            });
        }
        tui
    }

    /// `new TuiMainScreen(terminal, showHardwareCursor, logDirectory)`.
    pub fn main_screen(
        terminal: Rc<ProcessTerminal>,
        show_hardware_cursor: Option<bool>,
        log_directory: Option<PathBuf>,
        env: Rc<Env>,
    ) -> Rc<Tui> {
        Tui::new(terminal, show_hardware_cursor, log_directory, env, |_| {
            Renderer::Main(MainScreen::default())
        })
    }

    /// `new TuiAltScreen(terminal, showHardwareCursor, logDirectory, options)`, with mouse on.
    pub fn alt_screen(
        terminal: Rc<ProcessTerminal>,
        show_hardware_cursor: Option<bool>,
        log_directory: Option<PathBuf>,
        env: Rc<Env>,
    ) -> Rc<Tui> {
        Tui::new(terminal, show_hardware_cursor, log_directory, env, |this| {
            Renderer::Alt(Box::new(AltScreen::new(this.clone())))
        })
    }

    /// `captureRenderState()` of a main-screen renderer.
    pub fn capture_render_state(&self) -> Option<MainScreen> {
        match &*self.renderer.borrow() {
            Renderer::Main(main) => Some(main.clone()),
            Renderer::Alt(_) => None,
        }
    }

    /// `restoreRenderState(state)` of a main-screen renderer.
    pub fn restore_render_state(&self, state: &MainScreen) {
        if let Renderer::Main(main) = &mut *self.renderer.borrow_mut() {
            main.restore_render_state(state);
        }
    }

    pub fn mode(&self) -> TuiMode {
        match &*self.renderer.borrow() {
            Renderer::Main(_) => TuiMode::Regular,
            Renderer::Alt(_) => TuiMode::Fullscreen,
        }
    }

    // ---- the tree ----

    pub fn add_child(&self, component: ComponentRef) {
        self.root.add_child(component);
    }

    pub fn clear(&self) {
        self.root.clear();
    }

    pub fn child_list(&self) -> Vec<ComponentRef> {
        self.root.child_list()
    }

    /// `TuiBase.render` (the `Container`'s): the children's lines.
    pub(crate) fn render_children(&self, width: f64) -> Vec<String> {
        self.root.render(width)
    }

    /// `render(width)`: the alternate screen's layout root when it has one (`TuiAltScreen`), else the children.
    pub fn render(&self, width: f64) -> Vec<String> {
        let layout_root = match &*self.renderer.borrow() {
            Renderer::Alt(alt) => alt.layout_root(),
            Renderer::Main(_) => None,
        };
        match layout_root {
            Some(root) => root.render(width),
            None => self.render_children(width),
        }
    }

    /// `getMountedRoots()`.
    fn mounted_roots(&self) -> Vec<ComponentRef> {
        if let Renderer::Alt(alt) = &*self.renderer.borrow()
            && let Some(root) = alt.layout_root()
        {
            return vec![root];
        }
        self.child_list()
    }

    /// `invalidate()`: every mounted root.
    pub fn invalidate(&self) {
        for root in self.mounted_roots() {
            root.invalidate();
        }
    }

    pub fn get_show_hardware_cursor(&self) -> bool {
        self.show_hardware_cursor.get()
    }

    pub fn set_show_hardware_cursor(&self, enabled: bool) {
        if self.show_hardware_cursor.get() == enabled {
            return;
        }
        self.show_hardware_cursor.set(enabled);
        if !enabled {
            self.hide_terminal_cursor();
        }
        self.request_render(false);
    }

    pub fn get_clear_on_shrink(&self) -> bool {
        self.clear_on_shrink.get()
    }

    pub fn set_clear_on_shrink(&self, enabled: bool) {
        self.clear_on_shrink.set(enabled);
    }

    pub fn get_focused_component(&self) -> Option<ComponentRef> {
        self.focused.borrow().clone()
    }

    /// `setFocus(component)`, without overlays.
    pub fn set_focus(&self, component: Option<ComponentRef>) {
        // Focused components draw a cursor, so a focus change must not reuse earlier output.
        self.content_changed.set(true);
        let previous = self.focused.replace(component.clone());
        if let Some(p) = previous {
            p.set_focused(false);
        }
        if let Some(c) = component {
            c.set_focused(true);
        }
    }

    pub fn has_overlay_entries(&self) -> bool {
        false
    }

    /// Hide the cursor while running. After stop(), the shell owns the cursor and it must stay visible.
    fn hide_terminal_cursor(&self) {
        if !self.stopped.get() {
            self.terminal.hide_cursor();
        }
    }

    pub fn add_input_listener(&self, listener: impl Fn(&[u16]) -> ListenerResult + 'static) -> u64 {
        let id = self.next_listener.get() + 1;
        self.next_listener.set(id);
        self.input_listeners
            .borrow_mut()
            .push((id, Rc::new(listener)));
        id
    }

    pub fn remove_input_listener(&self, id: u64) {
        self.input_listeners.borrow_mut().retain(|(i, _)| *i != id);
    }

    pub fn on_terminal_color_scheme_change(&self, listener: impl Fn(&str) + 'static) -> u64 {
        let id = self.next_listener.get() + 1;
        self.next_listener.set(id);
        self.color_scheme_listeners
            .borrow_mut()
            .push((id, Rc::new(listener)));
        id
    }

    pub fn off_terminal_color_scheme_change(&self, id: u64) {
        self.color_scheme_listeners
            .borrow_mut()
            .retain(|(i, _)| *i != id);
    }

    pub fn set_terminal_color_scheme_notifications(&self, enabled: bool) {
        if self.color_scheme_notifications.get() == enabled {
            return;
        }
        self.color_scheme_notifications.set(enabled);
        if !self.stopped.get() {
            self.terminal.write(if enabled {
                "\x1b[?2031h"
            } else {
                "\x1b[?2031l"
            });
        }
    }

    // ---- start and stop ----

    /// `start()`.
    pub fn start(&self) {
        self.stopped.set(false);
        if let Some(id) = self.exit_listener.take() {
            runtime::off_exit(id);
        }
        let this = self.this.clone();
        self.exit_listener.set(Some(runtime::on_exit(move || {
            if let Some(t) = this.upgrade() {
                t.exit_restore();
            }
        })));
        self.owns_terminal.set(true);
        self.before_terminal_start();
        let (input, resize) = (self.this.clone(), self.this.clone());
        self.terminal.start(
            move |data| {
                if let Some(t) = input.upgrade() {
                    t.handle_terminal_input(data);
                }
            },
            move || {
                if let Some(t) = resize.upgrade() {
                    t.request_render(false);
                }
            },
        );
        self.terminal.hide_cursor();
        if self.color_scheme_notifications.get() {
            self.terminal.write("\x1b[?2031h");
        }
        // queryCellSize: only with image support, which this port declines (`getCapabilities().images` is null).
        self.request_render(false);
    }

    /// `stop(options)`.
    pub fn stop(&self, options: StopOptions) {
        self.stopped.set(true);
        if let Some(id) = self.exit_listener.take() {
            runtime::off_exit(id);
        }
        self.cancel_render_timer();
        if self.color_scheme_notifications.get() {
            self.terminal.write("\x1b[?2031l");
        }
        self.before_terminal_stop(options);
        self.terminal.show_cursor();
        self.terminal.stop();
        self.after_terminal_stop(options);
        self.owns_terminal.set(false);
    }

    fn before_terminal_start(&self) {
        if let Renderer::Alt(alt) = &mut *self.renderer.borrow_mut() {
            alt.before_terminal_start(&self.terminal, &*self.env);
        }
    }

    fn before_terminal_stop(&self, options: StopOptions) {
        match &mut *self.renderer.borrow_mut() {
            Renderer::Main(main) => main.before_terminal_stop(&self.terminal, options),
            Renderer::Alt(alt) => alt.before_terminal_stop(&self.terminal),
        }
    }

    fn after_terminal_stop(&self, options: StopOptions) {
        let alt_active = match &*self.renderer.borrow() {
            Renderer::Alt(alt) => alt.active(),
            Renderer::Main(_) => false,
        };
        if alt_active {
            crate::alt_screen::after_terminal_stop(self, options);
        }
    }

    /// `getExitRestorePrefix()` and `getExitRestoreSuffix()`.
    fn exit_restore_parts(&self) -> (String, String) {
        let prefix = format!(
            "{}\x1b[?25h",
            if self.color_scheme_notifications.get() {
                "\x1b[?2031l"
            } else {
                ""
            }
        );
        match &*self.renderer.borrow() {
            Renderer::Alt(alt) if alt.active() => (
                format!(
                    "\x1b[?2026l{}\x1b[?7h{prefix}",
                    crate::alt_screen::DISABLE_MOUSE
                ),
                "\x1b[?1049l\x1b[?25h".to_string(),
            ),
            _ => (prefix, String::new()),
        }
    }

    /// The `exit` listener: restore the terminal when the process exits without `stop()` (#11170).
    fn exit_restore(&self) {
        if self.stopped.get() {
            return;
        }
        let (before, after) = self.exit_restore_parts();
        self.terminal.restore_on_exit(&before, &after);
    }

    // ---- scheduling (tui.ts:1143-1211) ----

    fn reset_render_state(&self) {
        match &mut *self.renderer.borrow_mut() {
            Renderer::Main(main) => main.reset_render_state(),
            Renderer::Alt(alt) => alt.reset_render_state(),
        }
    }

    /// `renderNow(force)`: a frame now.
    pub fn render_now(&self, force: bool) {
        if force {
            self.reset_render_state();
        }
        self.content_changed.set(true);
        self.render_requested.set(false);
        self.cancel_render_timer();
        self.last_render_at.set(Some(Instant::now()));
        self.do_render();
    }

    /// `requestRender(force)`: a throttled frame on the next tick, or with `force` a full redraw on the next tick.
    pub fn request_render(&self, force: bool) {
        if force {
            self.reset_render_state();
            self.request_immediate_render();
            return;
        }
        self.content_changed.set(true);
        self.request_view_render();
    }

    /// `requestViewRender()`: a frame for a change that leaves component output unchanged.
    pub(crate) fn request_view_render(&self) {
        if self.render_requested.get() {
            return;
        }
        self.render_requested.set(true);
        let this = self.this.clone();
        runtime::next_tick(move || {
            if let Some(t) = this.upgrade() {
                t.schedule_render();
            }
        });
    }

    fn request_immediate_render(&self) {
        self.content_changed.set(true);
        self.cancel_render_timer();
        self.render_requested.set(true);
        if self.immediate_render_scheduled.get() {
            return;
        }
        self.immediate_render_scheduled.set(true);
        let this = self.this.clone();
        runtime::next_tick(move || {
            let Some(t) = this.upgrade() else { return };
            t.immediate_render_scheduled.set(false);
            if t.stopped.get() || !t.render_requested.get() {
                return;
            }
            // A previously queued scheduleRender() can create a timer before this callback runs. User input must
            // preempt that throttled frame.
            t.cancel_render_timer();
            t.render_requested.set(false);
            t.last_render_at.set(Some(Instant::now()));
            t.do_render();
        });
    }

    fn cancel_render_timer(&self) {
        if let Some(timer) = self.render_timer.take() {
            runtime::clear_timeout(timer);
        }
    }

    /// The delay `scheduleRender` waits: `max(0, 16 - (performance.now() - lastRenderAt))`.
    fn throttle_delay(&self) -> f64 {
        throttle_delay(self.last_render_at.get(), Instant::now())
    }

    fn schedule_render(&self) {
        if self.stopped.get() || self.render_timer.get().is_some() || !self.render_requested.get() {
            return;
        }
        let this = self.this.clone();
        let timer = runtime::set_timeout(self.throttle_delay(), move || {
            let Some(t) = this.upgrade() else { return };
            t.render_timer.set(None);
            if t.stopped.get() || !t.render_requested.get() {
                return;
            }
            t.render_requested.set(false);
            t.last_render_at.set(Some(Instant::now()));
            t.do_render();
            if t.render_requested.get() {
                t.schedule_render();
            }
        });
        self.render_timer.set(Some(timer));
    }

    fn do_render(&self) {
        let main = matches!(&*self.renderer.borrow(), Renderer::Main(_));
        if main {
            crate::main_screen::do_render(self);
        } else {
            crate::alt_screen::do_render(self);
        }
    }

    // ---- input (tui.ts:1213-1289) ----

    fn handle_terminal_input(&self, data: &[u16]) {
        let text = String::from_utf16_lossy(data);
        if self.consume_terminal_color_response(&text) {
            return;
        }
        if self.consume_terminal_color_scheme_report(&text) {
            return;
        }
        let listeners: Vec<InputListener> = self
            .input_listeners
            .borrow()
            .iter()
            .map(|(_, l)| l.clone())
            .collect();
        let mut current = data.to_vec();
        if !listeners.is_empty() {
            for listener in listeners {
                match listener(&current) {
                    ListenerResult::Consume => return,
                    ListenerResult::Replace(d) => current = d,
                    ListenerResult::Pass => {}
                }
            }
            if current.is_empty() {
                return;
            }
        }
        let text = String::from_utf16_lossy(&current);
        if let Some(changed) = parse_cell_size_response(&text) {
            // shortcut: `setCellDimensions` is left out: the cell size is only used for images, which are declined.
            if changed {
                self.invalidate();
                self.request_render(false);
            }
            return;
        }
        // Global debug key handler (Shift+Ctrl+D)
        let on_debug = self.on_debug.borrow().clone();
        if let Some(on_debug) = on_debug.filter(|_| keys::matches_key(&text, "shift+ctrl+d")) {
            on_debug();
            return;
        }
        // Pass input to focused component (including Ctrl+C); it decides how to handle Ctrl+C.
        let Some(focused) = self.get_focused_component() else {
            return;
        };
        if focused.accepts_input() {
            // Filter out key release events unless component opts in
            if keys::is_key_release(&text) && !focused.wants_key_release() {
                return;
            }
            focused.handle_input(&current);
            // Keyboard input is latency-sensitive: avoid the throttled timer path.
            self.request_immediate_render();
        }
    }

    fn handle_viewport_input(&self, data: &[u16]) -> ListenerResult {
        crate::alt_screen::handle_viewport_input(self, data)
    }

    fn consume_terminal_color_response(&self, data: &str) -> bool {
        let Some(query) = self.pending_color_queries.borrow().front().cloned() else {
            return false;
        };
        if is_device_attributes_response(data) {
            self.pending_color_queries.borrow_mut().pop_front();
            complete_color_query(&query);
            return true;
        }
        let Ok(Some(response)) = parse_osc_color_response(data.to_string()) else {
            return false;
        };
        let target = &response["target"];
        let rgb = &response["rgb"];
        let rgb = Rgb {
            r: rgb["r"].as_f64().unwrap_or(f64::NAN),
            g: rgb["g"].as_f64().unwrap_or(f64::NAN),
            b: rgb["b"].as_f64().unwrap_or(f64::NAN),
        };
        let key = match target {
            Value::String(s) => s.clone(),
            v => crate::js::number_to_string(v.as_f64().unwrap_or(f64::NAN)),
        };
        let complete = {
            let mut q = query.borrow_mut();
            if q.deliver.is_none() || q.replied.contains(&key) {
                return true;
            }
            q.replied.insert(key);
            match target.as_str() {
                Some("foreground") => q.foreground = Some(rgb),
                Some("background") => q.background = Some(rgb),
                _ => {
                    if let Some(i) = target.as_f64()
                        && i >= 0.0
                        && (i as usize) < TERMINAL_PALETTE_SIZE
                    {
                        q.palette[i as usize] = Some(rgb);
                    }
                }
            }
            q.replied.len() == TERMINAL_COLOR_REPLY_COUNT
        };
        if complete {
            complete_color_query(&query);
        }
        true
    }

    fn consume_terminal_color_scheme_report(&self, data: &str) -> bool {
        let Ok(Some(scheme)) = parse_terminal_color_scheme_report(data.to_string()) else {
            return false;
        };
        let listeners: Vec<_> = self
            .color_scheme_listeners
            .borrow()
            .iter()
            .map(|(_, l)| l.clone())
            .collect();
        for listener in listeners {
            listener(&scheme);
        }
        true
    }

    /// `queryTerminalColors({ timeoutMs, onLateReply })`: OSC 10, 11 and 4;0-15, then DA1 as the end marker.
    pub fn query_terminal_colors(
        &self,
        timeout_ms: f64,
        on_late_reply: Option<Rc<dyn Fn(TerminalColors)>>,
    ) -> Deferred<TerminalColors> {
        let promise = Deferred::default();
        let resolve = promise.clone();
        let query = Rc::new(RefCell::new(ColorQuery {
            foreground: None,
            background: None,
            palette: [None; TERMINAL_PALETTE_SIZE],
            replied: HashSet::new(),
            deliver: Some(Rc::new(move |c| resolve.resolve(c))),
            timer: None,
        }));
        let timed_out = query.clone();
        let resolve = promise.clone();
        // Resolve with the replies so far, and keep collecting late replies for `onLateReply`.
        let timer = runtime::set_timeout(timeout_ms, move || {
            let result = {
                let mut q = timed_out.borrow_mut();
                q.deliver = on_late_reply.clone();
                q.result()
            };
            resolve.resolve(result);
        });
        query.borrow_mut().timer = Some(timer);
        self.pending_color_queries.borrow_mut().push_back(query);
        let mut sequence = String::from("\x1b]10;?\x07\x1b]11;?\x07");
        for i in 0..TERMINAL_PALETTE_SIZE {
            sequence += &format!("\x1b]4;{i};?\x07");
        }
        sequence += "\x1b[c";
        self.terminal.write(&sequence);
        promise
    }

    /// `resolveFakeCursors`.
    pub(crate) fn resolve_fake_cursors(&self, lines: Vec<String>) -> Vec<String> {
        let show = self.show_hardware_cursor.get();
        lines
            .into_iter()
            .map(|line| {
                if !line.contains(FAKE_CURSOR_START) {
                    return line;
                }
                let resolved = if show {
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
}

/// The throttle: no delay before the first frame, else what is left of 16 ms since the last one.
fn throttle_delay(last: Option<Instant>, now: Instant) -> f64 {
    match last {
        None => 0.0,
        Some(at) => {
            (MIN_RENDER_INTERVAL_MS - now.duration_since(at).as_secs_f64() * 1000.0).max(0.0)
        }
    }
}

/// `DEVICE_ATTRIBUTES_RESPONSE_PATTERN`: `/^\x1b\[\?[\d;]*c$/`.
fn is_device_attributes_response(data: &str) -> bool {
    data.strip_prefix("\x1b[?")
        .and_then(|r| r.strip_suffix('c'))
        .is_some_and(|p| p.bytes().all(|b| b.is_ascii_digit() || b == b';'))
}

/// `/^\x1b\[6;(\d+);(\d+)t$/`: a cell size reply.
/// `consumeCellSizeResponse`'s match: `Some(changed)` for a cell size reply, where zero sizes change nothing.
fn parse_cell_size_response(data: &str) -> Option<bool> {
    let body = data.strip_prefix("\x1b[6;")?.strip_suffix('t')?;
    let (height, width) = body.split_once(';')?;
    let number = |p: &str| {
        (!p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
            .then(|| p.parse::<f64>().unwrap_or(f64::INFINITY))
    };
    let (height, width) = (number(height)?, number(width)?);
    Some(height > 0.0 && width > 0.0)
}

fn complete_color_query(query: &Rc<RefCell<ColorQuery>>) {
    let (deliver, timer, result) = {
        let mut q = query.borrow_mut();
        (q.deliver.take(), q.timer.take(), q.result())
    };
    if let Some(timer) = timer {
        runtime::clear_timeout(timer);
    }
    if let Some(deliver) = deliver {
        deliver(result);
    }
}

/// `createInteractiveTuiReference`: components hold this, and it follows the renderer interactive mode swaps in.
#[derive(Clone)]
pub struct TuiRef(Rc<RefCell<Rc<Tui>>>);

impl TuiRef {
    pub fn new(tui: Rc<Tui>) -> TuiRef {
        TuiRef(Rc::new(RefCell::new(tui)))
    }

    pub fn get(&self) -> Rc<Tui> {
        self.0.borrow().clone()
    }

    pub fn set(&self, tui: Rc<Tui>) {
        *self.0.borrow_mut() = tui;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn throttle_waits_out_sixteen_ms() {
        let now = Instant::now();
        assert_eq!(throttle_delay(None, now), 0.0);
        let d = throttle_delay(Some(now), now + Duration::from_millis(4));
        assert!((d - 12.0).abs() < 1e-6, "{d}");
        assert_eq!(
            throttle_delay(Some(now), now + Duration::from_millis(40)),
            0.0
        );
    }

    fn recording_tui() -> (Rc<Tui>, Rc<RefCell<Vec<String>>>) {
        let log = Rc::new(RefCell::new(Vec::new()));
        let out = log.clone();
        let terminal =
            ProcessTerminal::with_output(|_| None, move |s| out.borrow_mut().push(s.to_string()));
        let tui = Tui::main_screen(terminal, Some(false), None, Rc::new(|_| None));
        tui.add_child(Rc::new(crate::components::Text::new("hi", 0.0, 0.0)));
        (tui, log)
    }

    fn frames(log: &RefCell<Vec<String>>) -> usize {
        log.borrow()
            .iter()
            .filter(|w| w.contains("\x1b[?2026h"))
            .count()
    }

    #[test]
    fn render_requests_coalesce_then_throttle() {
        let (tui, log) = recording_tui();
        tui.request_render(false);
        tui.request_render(false);
        runtime::run_for(5);
        assert_eq!(frames(&log), 1, "{:?}", log.borrow());
        // A request right after a frame waits out the 16 ms throttle.
        tui.root
            .add_child(Rc::new(crate::components::Text::new("more", 0.0, 0.0)));
        tui.request_render(false);
        runtime::run_for(5);
        assert_eq!(frames(&log), 1);
        runtime::run_for(20);
        assert_eq!(frames(&log), 2);
        // Input renders on the next tick, before the throttle and cancelling its timer.
        tui.root
            .add_child(Rc::new(crate::components::Text::new("again", 0.0, 0.0)));
        tui.request_render(false);
        tui.request_immediate_render();
        runtime::run_for(1);
        assert_eq!(frames(&log), 3);
        runtime::run_for(30);
        assert_eq!(frames(&log), 3);
        // renderNow is synchronous.
        tui.root
            .add_child(Rc::new(crate::components::Text::new("now", 0.0, 0.0)));
        tui.render_now(false);
        assert_eq!(frames(&log), 4);
    }

    #[test]
    fn markers_and_resets() {
        let mut lines = vec![
            "ab".to_string(),
            format!("x{CURSOR_MARKER}y{CURSOR_MARKER}"),
            "z".to_string(),
        ];
        assert_eq!(extract_cursor_position(&mut lines, 30.0), Some((1, 1.0)));
        assert_eq!(lines[1], "xy");
        assert_eq!(
            apply_line_resets(vec!["a".into()]),
            [format!("a{SEGMENT_RESET}")]
        );
        assert_eq!(strip_osc133("\x1b]133;A\x07\x1b]133;B\x1b\\x"), "x");
        assert_eq!(
            drop_focused_fake_cursor(&format!(
                "a{CURSOR_MARKER}{FAKE_CURSOR_START} {FAKE_CURSOR_END}b"
            )),
            format!("a{CURSOR_MARKER} b")
        );
        assert!(is_device_attributes_response("\x1b[?62;22c"));
        assert_eq!(parse_cell_size_response("\x1b[6;18;9t"), Some(true));
        assert_eq!(parse_cell_size_response("\x1b[6;0;9t"), Some(false));
        assert_eq!(parse_cell_size_response("\x1b[6;18t"), None);
    }
}
