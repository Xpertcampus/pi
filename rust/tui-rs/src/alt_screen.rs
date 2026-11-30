//! `TuiAltScreen` (`packages/tui/src/tui-alt-screen.ts`, research/tui.md section 1): the fullscreen renderer on the
//! alternate screen, with its own viewport over a layout root. Shared with alt-screen-rs (copied from
//! rust/alt-screen-rs/src/port/alt.rs, gated byte for byte there): start, stop (preserving the screen or printing the
//! document), the exit restore parts and the frame writer.
//!
//! shortcut: mouse (wheel, selection, copy, scroll bar drags), transcript search, flashes, the scroll-to-end
//! indicator, Kitty and iTerm2 images and the viewport keys are not ported. Their input is still consumed as the
//! original consumes it (focus reports, mouse reports, the `tui.altScreen.*` keys), so it never reaches the editor.

use std::rc::{Rc, Weak};

use crate::keys;
use crate::layout::{ScrollView, ScrollViewOptions, Scrollbar, render_layout_frame};
use crate::terminal::ProcessTerminal;
use crate::tui::{
    CURSOR_MARKER, Component, ComponentRef, ListenerResult, Renderer, StopOptions, Tui,
    apply_line_resets, extract_cursor_position, is_image_line, strip_osc133,
};
use crate::utils::{slice, width_of};

const ENTER_ALT_SCREEN: &str = "\x1b[?1049h";
const EXIT_ALT_SCREEN: &str = "\x1b[?1049l";
const DISABLE_AUTOWRAP: &str = "\x1b[?7l";
const ENABLE_AUTOWRAP: &str = "\x1b[?7h";
const ENABLE_BUTTON_MOTION_MOUSE: &str = "\x1b[?1000h\x1b[?1002h\x1b[?1004h\x1b[?1006h";
const ENABLE_ALL_MOTION_MOUSE: &str = "\x1b[?1000h\x1b[?1002h\x1b[?1003h\x1b[?1004h\x1b[?1006h";
pub(crate) const DISABLE_MOUSE: &str = "\x1b[?1006l\x1b[?1004l\x1b[?1003l\x1b[?1002l\x1b[?1000l";
const BEGIN_SYNCHRONIZED_OUTPUT: &str = "\x1b[?2026h";
const END_SYNCHRONIZED_OUTPUT: &str = "\x1b[?2026l";

/// The children of the `TuiAltScreen` itself: its implicit document when no layout root is set.
struct ImplicitDocument(Weak<Tui>);

impl Component for ImplicitDocument {
    fn render(&self, width: f64) -> Vec<String> {
        self.0
            .upgrade()
            .map_or_else(Vec::new, |t| t.render_children(width))
    }

    fn invalidate(&self) {
        if let Some(t) = self.0.upgrade() {
            for child in t.child_list() {
                child.invalidate();
            }
        }
    }
}

/// The state of `TuiAltScreen`.
pub struct AltScreen {
    previous_screen: Vec<String>,
    previous_screen_width: f64,
    previous_screen_height: f64,
    layout_root: Option<ComponentRef>,
    primary_scroll_view: Option<Rc<ScrollView>>,
    implicit_scroll_view: Rc<ScrollView>,
    alt_screen_active: bool,
    mouse_enabled: bool,
}

impl AltScreen {
    pub(crate) fn new(tui: Weak<Tui>) -> AltScreen {
        let document: ComponentRef = Rc::new(ImplicitDocument(tui));
        AltScreen {
            previous_screen: Vec::new(),
            previous_screen_width: 0.0,
            previous_screen_height: 0.0,
            layout_root: None,
            primary_scroll_view: None,
            implicit_scroll_view: ScrollView::new(
                document,
                ScrollViewOptions {
                    follow_end: true,
                    primary: true,
                    scrollbar: Scrollbar::Hidden,
                    track_style: None,
                    thumb_style: None,
                },
            ),
            alt_screen_active: false,
            mouse_enabled: true,
        }
    }

    pub(crate) fn layout_root(&self) -> Option<ComponentRef> {
        self.layout_root.clone()
    }

    pub(crate) fn active(&self) -> bool {
        self.alt_screen_active
    }

    /// `resetRenderState()`.
    pub fn reset_render_state(&mut self) {
        self.previous_screen.clear();
        self.previous_screen_width = 0.0;
        self.previous_screen_height = 0.0;
    }

    /// `beforeTerminalStart()`: the alternate screen, autowrap off, mouse on (button motion only under
    /// multiplexers, trap 20), cleared, cursor hidden.
    pub(crate) fn before_terminal_start(
        &mut self,
        terminal: &ProcessTerminal,
        env: &crate::terminal::Env,
    ) {
        self.alt_screen_active = true;
        self.reset_render_state();
        let term = env("TERM").unwrap_or_default().to_lowercase();
        let mouse = if env("TMUX").is_some()
            || env("ZELLIJ").is_some()
            || env("STY").is_some()
            || term.starts_with("tmux")
            || term.starts_with("screen")
        {
            ENABLE_BUTTON_MOTION_MOUSE
        } else {
            ENABLE_ALL_MOTION_MOUSE
        };
        terminal.write(&format!(
            "{ENTER_ALT_SCREEN}{DISABLE_AUTOWRAP}{}\x1b[2J\x1b[H\x1b[?25l",
            if self.mouse_enabled { mouse } else { "" }
        ));
    }

    /// `beforeTerminalStop()`: mouse off and autowrap back, in one synchronized write.
    pub(crate) fn before_terminal_stop(&mut self, terminal: &ProcessTerminal) {
        if !self.alt_screen_active {
            return;
        }
        terminal.write(&format!(
            "{BEGIN_SYNCHRONIZED_OUTPUT}{}{ENABLE_AUTOWRAP}{END_SYNCHRONIZED_OUTPUT}",
            if self.mouse_enabled {
                DISABLE_MOUSE
            } else {
                ""
            }
        ));
    }
}

impl Tui {
    /// `setLayoutRoot(component)`.
    pub fn set_layout_root(&self, component: Option<ComponentRef>) {
        {
            let mut renderer = self.renderer.borrow_mut();
            let Renderer::Alt(alt) = &mut *renderer else {
                return;
            };
            let same = match (&alt.layout_root, &component) {
                (Some(a), Some(b)) => crate::tui::same(a, b),
                (None, None) => true,
                _ => false,
            };
            if same {
                return;
            }
            alt.layout_root = component;
            alt.primary_scroll_view = None;
        }
        self.request_render(false);
    }
}

/// `afterTerminalStop(options)`: leave the alternate screen, or print the whole document into the main screen.
pub(crate) fn after_terminal_stop(tui: &Tui, options: StopOptions) {
    let root = {
        let mut renderer = tui.renderer.borrow_mut();
        let Renderer::Alt(alt) = &mut *renderer else {
            return;
        };
        if !alt.alt_screen_active {
            return;
        }
        alt.alt_screen_active = false;
        alt.layout_root.clone()
    };
    if options.preserve_screen {
        tui.terminal.write(&format!(
            "{BEGIN_SYNCHRONIZED_OUTPUT}{EXIT_ALT_SCREEN}\x1b[?25h{END_SYNCHRONIZED_OUTPUT}"
        ));
        return;
    }
    let width = tui.terminal.columns().max(1.0);
    let rendered = root.map_or_else(|| tui.render_children(width), |r| r.render(width));
    let document: Vec<String> = tui
        .resolve_fake_cursors(rendered)
        .into_iter()
        .map(|l| strip_osc133(&l).replace(CURSOR_MARKER, ""))
        .collect();
    let document: Vec<String> = apply_line_resets(document)
        .into_iter()
        .map(|l| {
            if is_image_line(&l) || width_of(&l) <= width {
                l
            } else {
                slice(&l, 0.0, width, true).0
            }
        })
        .collect();
    let mut buffer = format!("{BEGIN_SYNCHRONIZED_OUTPUT}{EXIT_ALT_SCREEN}{DISABLE_AUTOWRAP}");
    for (row, line) in document.iter().enumerate() {
        if row > 0 {
            buffer += "\r\n";
        }
        buffer += "\r\x1b[2K";
        buffer += line;
    }
    buffer += &format!("\x1b[0m{ENABLE_AUTOWRAP}\r\n\x1b[?25h{END_SYNCHRONIZED_OUTPUT}");
    tui.terminal.write(&buffer);
}

/// `doRender()`: one synchronized write per frame, even when no row changed (trap 2).
pub(crate) fn do_render(tui: &Tui) {
    let (root, implicit) = {
        let renderer = tui.renderer.borrow();
        let Renderer::Alt(alt) = &*renderer else {
            return;
        };
        if tui.stopped.get() || !alt.alt_screen_active {
            return;
        }
        (alt.layout_root.clone(), alt.implicit_scroll_view.clone())
    };
    let width = tui.terminal.columns().max(1.0);
    let height = tui.terminal.rows().max(1.0);
    let root: ComponentRef = root.unwrap_or(implicit);
    tui.content_changed.set(false);
    let this = tui.this.clone();
    let request_view_render: Rc<dyn Fn()> = Rc::new(move || {
        if let Some(t) = this.upgrade() {
            t.request_view_render();
        }
    });
    let frame = render_layout_frame(&root, width, height, request_view_render);
    // Resolve fake cursors before compositing, which only tracks SGR codes.
    let mut screen = tui.resolve_fake_cursors(
        frame
            .lines
            .iter()
            .map(|l| strip_osc133(l).to_string())
            .collect(),
    );
    if screen.len() > height as usize {
        screen = screen.split_off(screen.len() - height as usize);
    }
    let cursor = extract_cursor_position(&mut screen, height);
    let screen: Vec<String> = apply_line_resets(screen)
        .into_iter()
        .map(|l| {
            if is_image_line(&l) || width_of(&l) <= width {
                l
            } else {
                slice(&l, 0.0, width, true).0
            }
        })
        .collect();

    let mut renderer = tui.renderer.borrow_mut();
    let Renderer::Alt(alt) = &mut *renderer else {
        return;
    };
    let full_redraw = alt.previous_screen.is_empty()
        || alt.previous_screen_width != width
        || alt.previous_screen_height != height;
    let mut buffer = String::from(BEGIN_SYNCHRONIZED_OUTPUT);
    if full_redraw {
        tui.full_redraw_count.set(tui.full_redraw_count.get() + 1);
        buffer += "\x1b[2J";
    }
    for row in 0..height as usize {
        let line = screen.get(row).map_or("", String::as_str);
        if !full_redraw && alt.previous_screen.get(row).map(String::as_str) == Some(line) {
            continue;
        }
        buffer += &format!("\x1b[{};1H\x1b[2K{line}", row + 1);
    }
    match cursor {
        Some((row, col)) => {
            buffer += &format!(
                "\x1b[{};{}H",
                row + 1,
                crate::js::number_to_string(col.min(width) + 1.0)
            );
            buffer += if tui.get_show_hardware_cursor() {
                "\x1b[?25h"
            } else {
                "\x1b[?25l"
            };
        }
        None => buffer += "\x1b[?25l",
    }
    buffer += END_SYNCHRONIZED_OUTPUT;
    tui.terminal.write(&buffer);
    alt.previous_screen = screen;
    alt.previous_screen_width = width;
    alt.previous_screen_height = height;
    alt.primary_scroll_view = frame.primary_scroll_view;
}

/// The viewport's input listener, as far as this port goes: focus reports and mouse reports are consumed, and so
/// are the `tui.altScreen.*` keys (their scrolling and search are not ported).
pub(crate) fn handle_viewport_input(tui: &Tui, data: &[u16]) -> ListenerResult {
    let text = String::from_utf16_lossy(data);
    if text == "\x1b[I" || text == "\x1b[O" {
        return ListenerResult::Consume;
    }
    if is_mouse_sequence(&text) {
        return ListenerResult::Consume;
    }
    if keys::matches_key(&text, "ctrl+shift+f") {
        return ListenerResult::Consume;
    }
    // shouldDeferViewportInput(): a focused component that captures viewport keys gets them instead.
    if tui
        .get_focused_component()
        .is_some_and(|c| c.captures_viewport_input())
    {
        return ListenerResult::Pass;
    }
    const VIEWPORT_KEYS: [&str; 6] = [
        "pageUp",
        "pageDown",
        "ctrl+shift+up",
        "ctrl+up",
        "ctrl+shift+down",
        "ctrl+down",
    ];
    // shortcut: the search keys and focused overlays apply once search and overlays are ported; the defaults above
    // match the keybindings without user overrides.
    if VIEWPORT_KEYS
        .iter()
        .chain(&["ctrl+home", "ctrl+end"])
        .any(|k| keys::matches_key(&text, k))
    {
        return ListenerResult::Consume;
    }
    ListenerResult::Pass
}

/// SGR (`CSI < b;x;y M|m`) and X10 (`CSI M` + 3 bytes) mouse reports.
fn is_mouse_sequence(data: &str) -> bool {
    if let Some(body) = data.strip_prefix("\x1b[<") {
        let Some(params) = body.strip_suffix(['M', 'm']) else {
            return false;
        };
        let parts: Vec<&str> = params.split(';').collect();
        return parts.len() == 3
            && parts
                .iter()
                .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
    }
    data.starts_with("\x1b[M") && data.chars().count() == 6
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mouse_reports() {
        assert!(is_mouse_sequence("\x1b[<0;10;5M"));
        assert!(is_mouse_sequence("\x1b[<64;1;1m"));
        assert!(!is_mouse_sequence("\x1b[<0;10M"));
        assert!(is_mouse_sequence("\x1b[M !!"));
        assert!(!is_mouse_sequence("\x1b[A"));
    }
}
