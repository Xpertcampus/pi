//! The interactive components of slice 1: `ThemedText` (`components/themed-text.ts`), the startup header
//! (`BuiltInHeader`/`ExpandableText` in `interactive-mode.ts`, `components/pi-logo.ts`,
//! `components/keybinding-hints.ts`), the footer (`components/footer.ts`) and `CustomEditor`
//! (`components/custom-editor.ts`), with the app keybindings' defaults (`core/keybindings.ts`).

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use serde_json::json;
use tui_rs::components::Text;
use tui_rs::editor::{Editor, Provider, SelectTheme, Wrap};
use tui_rs::runtime;
use tui_rs::tui::{Component, TuiRef};
use tui_rs::{colors, keys, utils};

use super::super::config::collate::to_fixed;
use super::super::session::FooterStats;
use super::messages::StatusIndicator;
use super::theme::{self, ColorMode};

// ---- keybindings (`core/keybindings.ts` defaults on macOS and Linux) ----

/// The default keys of an app keybinding.
pub fn app_keys(id: &str) -> &'static [&'static str] {
    match id {
        "app.interrupt" => &["escape"],
        "app.clear" => &["ctrl+c"],
        "app.exit" => &["ctrl+d"],
        "app.suspend" => &["ctrl+z"],
        "app.thinking.cycle" => &["shift+tab"],
        "app.thinking.save" => &["ctrl+s"],
        "app.model.cycleForward" => &["ctrl+p"],
        "app.model.cycleBackward" => &["shift+ctrl+p"],
        "app.model.select" => &["ctrl+l"],
        "app.models.save" => &["ctrl+s"],
        "app.models.enableAll" => &["ctrl+a"],
        "app.models.clearAll" => &["ctrl+x"],
        "app.models.toggleProvider" => &["ctrl+p"],
        "app.models.reorderUp" => &["alt+up"],
        "app.models.reorderDown" => &["alt+down"],
        "app.tree.foldOrUp" if cfg!(target_os = "macos") => &["alt+left", "ctrl+left"],
        "app.tree.foldOrUp" => &["ctrl+left", "alt+left"],
        "app.tree.unfoldOrDown" if cfg!(target_os = "macos") => &["alt+right", "ctrl+right"],
        "app.tree.unfoldOrDown" => &["ctrl+right", "alt+right"],
        "app.tree.editLabel" => &["shift+l"],
        "app.tree.toggleLabelTimestamp" => &["shift+t"],
        "app.tree.filter.default" => &["ctrl+d"],
        "app.tree.filter.noTools" => &["ctrl+t"],
        "app.tree.filter.userOnly" => &["ctrl+u"],
        "app.tree.filter.labeledOnly" => &["ctrl+l"],
        "app.tree.filter.all" => &["ctrl+a"],
        "app.tree.filter.cycleForward" => &["ctrl+o"],
        "app.tree.filter.cycleBackward" => &["shift+ctrl+o"],
        "app.session.toggleNamedFilter" => &["ctrl+n"],
        "app.session.togglePath" => &["ctrl+p"],
        "app.session.toggleSort" => &["ctrl+s"],
        "app.session.rename" => &["ctrl+r"],
        "app.session.delete" => &["ctrl+d"],
        "app.session.deleteNoninvasive" => &["ctrl+backspace"],
        "app.tools.expand" => &["ctrl+o"],
        "app.thinking.toggle" => &["ctrl+t"],
        "app.editor.external" => &["ctrl+g"],
        "app.message.copy" => &["ctrl+x"],
        "app.message.followUp" => &["alt+enter"],
        "app.message.dequeue" => &["alt+up"],
        "app.clipboard.pasteImage" => &["ctrl+v"],
        "tui.select.pageUp" => &["pageUp"],
        "tui.select.pageDown" => &["pageDown"],
        _ => &[],
    }
}

/// `keybindings.matches(data, id)`.
pub fn app_matches(data: &str, id: &str) -> bool {
    app_keys(id).iter().any(|k| keys::matches_key(data, k))
}

/// `keybindings.matches(data, id)` for an app or editor keybinding.
pub fn key_matches(data: &str, id: &str) -> bool {
    keys_of(id).iter().any(|k| keys::matches_key(data, k))
}

/// `formatKeyText` (`alt` reads `option` on macOS).
pub fn format_key_text(key: &str) -> String {
    format_key_text_with(key, false)
}

/// `formatKeyText(key, { capitalize })`.
fn format_key_text_with(key: &str, capitalize: bool) -> String {
    key.split('/')
        .map(|k| {
            k.split('+')
                .map(|part| {
                    let part = if cfg!(target_os = "macos") && part.eq_ignore_ascii_case("alt") {
                        "option"
                    } else {
                        part
                    };
                    let mut chars = part.chars();
                    match chars.next() {
                        Some(first) if capitalize => first.to_uppercase().chain(chars).collect(),
                        _ => part.to_string(),
                    }
                })
                .collect::<Vec<_>>()
                .join("+")
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// `getKeybindings().getKeys(keybinding)[0]`.
pub fn first_key(id: &str) -> Option<&'static str> {
    keys_of(id).first().copied()
}

/// `keyText(keybinding)`: an app or editor keybinding's keys.
pub fn key_text(id: &str) -> String {
    format_key_text(&keys_of(id).join("/"))
}

/// `keyDisplayText(keybinding)`: an app or editor keybinding's keys, capitalized.
pub fn key_display_text(id: &str) -> String {
    format_key_text_with(&keys_of(id).join("/"), true)
}

/// `getKeybindings().getKeys(id)`: an app keybinding's keys, else the editor's.
fn keys_of(id: &str) -> &'static [&'static str] {
    let app = app_keys(id);
    if app.is_empty() {
        tui_rs::editor::default_keys(id)
    } else {
        app
    }
}

/// `DynamicBorder` drawn in a theme colour (`border` by default).
pub struct DynamicBorder(pub &'static str);

impl Component for DynamicBorder {
    fn render(&self, width: f64) -> Vec<String> {
        let width = width.max(1.0) as usize;
        vec![theme::theme().fg(self.0, &"─".repeat(width))]
    }

    fn invalidate(&self) {}
}

/// `keyHint(keybinding, description)`.
pub fn key_hint(id: &str, description: &str) -> String {
    let t = theme::theme();
    t.fg("dim", &key_text(id)) + &t.fg("muted", &format!(" {description}"))
}

/// `rawKeyHint(key, description)`.
pub fn raw_key_hint(key: &str, description: &str) -> String {
    let t = theme::theme();
    t.fg("dim", &format_key_text(key)) + &t.fg("muted", &format!(" {description}"))
}

// ---- the logo (`components/pi-logo.ts`) ----

fn brand_ansi(r: f64, g: f64, b: f64, background: bool, mode: ColorMode) -> String {
    let color = json!({ "kind": "rgb", "r": r, "g": g, "b": b });
    let mode = match mode {
        ColorMode::TrueColor => "truecolor",
        ColorMode::Color256 => "256color",
    };
    let ansi = if background {
        colors::background_ansi(color, mode.into())
    } else {
        colors::foreground_ansi(color, mode.into())
    };
    // INFALLIBLE: a literal rgb colour always converts.
    ansi.unwrap_or_default()
}

/// `piLogoLines()`: 4 cells wide and 2 lines tall, in the brand colours at the terminal's colour mode.
pub fn pi_logo_lines() -> (String, String) {
    const RESET: &str = "\x1b[0m";
    let mode = theme::theme().color_mode();
    let coral = brand_ansi(228.0, 138.0, 122.0, false, mode);
    let blue_bg = brand_ansi(79.0, 142.0, 179.0, true, mode);
    let blue = brand_ansi(79.0, 142.0, 179.0, false, mode);
    let yellow = brand_ansi(234.0, 182.0, 93.0, false, mode);
    // The fourth cell of the top line is empty, so it is padded to the same width as the bottom line.
    let top = format!("{coral}{blue_bg}▀{RESET}{coral}▀█{RESET} ");
    let bottom = format!("{blue}█▀{RESET} {yellow}█{RESET}");
    (top, bottom)
}

// ---- ThemedText ----

/// `ThemedText`: text rebuilt from `build` after every invalidation (theme changes invalidate the UI).
pub struct ThemedText {
    text: Text,
    build: Box<dyn Fn() -> String>,
    stale: Cell<bool>,
}

impl ThemedText {
    pub fn new(build: impl Fn() -> String + 'static, padding_x: f64, padding_y: f64) -> ThemedText {
        ThemedText {
            text: Text::new("", padding_x, padding_y),
            build: Box::new(build),
            stale: Cell::new(true),
        }
    }
}

impl Component for ThemedText {
    fn render(&self, width: f64) -> Vec<String> {
        if self.stale.replace(false) {
            self.text.set_text(&(self.build)());
        }
        self.text.render(width)
    }

    fn invalidate(&self) {
        self.text.invalidate();
        self.stale.set(true);
    }
}

/// `ExpandableText` (the base of `BuiltInHeader`): a themed text with a collapsed and an expanded form.
pub struct ExpandableText {
    inner: ThemedText,
    expanded: Rc<Cell<bool>>,
}

impl ExpandableText {
    pub fn new(
        collapsed: impl Fn() -> String + 'static,
        expanded_text: impl Fn() -> String + 'static,
        expanded: bool,
        padding_x: f64,
        padding_y: f64,
    ) -> ExpandableText {
        let state = Rc::new(Cell::new(expanded));
        let s = state.clone();
        let inner = ThemedText::new(
            move || {
                if s.get() {
                    expanded_text()
                } else {
                    collapsed()
                }
            },
            padding_x,
            padding_y,
        );
        ExpandableText {
            inner,
            expanded: state,
        }
    }

    pub fn set_expanded(&self, expanded: bool) {
        self.expanded.set(expanded);
        self.inner.invalidate();
    }
}

impl Component for ExpandableText {
    fn render(&self, width: f64) -> Vec<String> {
        self.inner.render(width)
    }

    fn invalidate(&self) {
        self.inner.invalidate();
    }
}

// ---- the footer ----

/// What the footer shows of the session.
pub struct FooterData {
    pub cwd: String,
    pub home: Option<String>,
    /// The session's model (`/model` changes it).
    pub model_id: RefCell<String>,
    pub provider: RefCell<String>,
    pub reasoning: Cell<bool>,
    /// The agent's thinking level; Shift+Tab changes it.
    pub thinking_level: RefCell<String>,
    pub context_window: Cell<f64>,
    /// `session.autoCompactionEnabled`; `/settings` changes it.
    pub auto_compact: Cell<bool>,
    pub available_provider_count: Cell<usize>,
    /// `footerData.getGitBranch()`: None outside a repo.
    pub branch: RefCell<Option<String>>,
    /// `sessionManager.getSessionName()`.
    pub session_name: RefCell<Option<String>>,
}

/// `formatTokens`.
pub fn format_tokens(count: f64) -> String {
    let fixed1 = |n: f64| to_fixed(n, 1);
    if count < 1000.0 {
        tui_rs::js::number_to_string(count)
    } else if count < 10000.0 {
        format!("{}k", fixed1(count / 1000.0))
    } else if count < 1_000_000.0 {
        format!("{}k", tui_rs::js::math_round(count / 1000.0))
    } else if count < 10_000_000.0 {
        format!("{}M", fixed1(count / 1_000_000.0))
    } else {
        format!("{}M", tui_rs::js::math_round(count / 1_000_000.0))
    }
}

/// `formatCwdForFooter`.
pub fn format_cwd_for_footer(cwd: &str, home: Option<&str>) -> String {
    let Some(home) = home.filter(|h| !h.is_empty()) else {
        return cwd.to_string();
    };
    let home = home.trim_end_matches('/');
    if cwd == home {
        return "~".to_string();
    }
    match cwd.strip_prefix(home).and_then(|r| r.strip_prefix('/')) {
        Some(rest) => format!("~/{rest}"),
        None => cwd.to_string(),
    }
}

/// `FooterComponent`: the cwd line and the stats line, from the session's stats as the agent last reported them.
/// shortcut: subscription cost, routed models, the experimental marker and extension statuses are not ported;
/// `interactive::prepare` declines subscription auth.
pub struct Footer {
    pub data: FooterData,
    pub stats: RefCell<FooterStats>,
}

impl Component for Footer {
    fn render(&self, width: f64) -> Vec<String> {
        let t = theme::theme();
        let d = &self.data;
        let mut pwd = format_cwd_for_footer(&d.cwd, d.home.as_deref());
        if let Some(branch) = d.branch.borrow().as_deref().filter(|b| !b.is_empty()) {
            pwd = format!("{pwd} ({branch})");
        }
        if let Some(name) = d.session_name.borrow().as_deref().filter(|n| !n.is_empty()) {
            pwd = format!("{pwd} • {name}");
        }
        let stats = self.stats.borrow();
        // getContextUsage(): no usage for a model without a context window.
        let context_window = d.context_window.get();
        let context_percent_value = if context_window > 0.0 && !stats.context_tokens.is_nan() {
            stats.context_tokens / context_window * 100.0
        } else {
            0.0
        };
        let mut stats_parts = Vec::new();
        if stats.input != 0.0 {
            stats_parts.push(format!("↑{}", format_tokens(stats.input)));
        }
        if stats.output != 0.0 {
            stats_parts.push(format!("↓{}", format_tokens(stats.output)));
        }
        if stats.cache_read != 0.0 {
            stats_parts.push(format!("R{}", format_tokens(stats.cache_read)));
        }
        if stats.cache_write != 0.0 {
            stats_parts.push(format!("W{}", format_tokens(stats.cache_write)));
        }
        if (stats.cache_read > 0.0 || stats.cache_write > 0.0)
            && let Some(rate) = stats.latest_cache_hit_rate
        {
            stats_parts.push(format!("CH{}%", to_fixed(rate, 1)));
        }
        if stats.cost != 0.0 {
            stats_parts.push(format!("${}", to_fixed(stats.cost, 3)));
        }
        let auto = if d.auto_compact.get() { " (auto)" } else { "" };
        let display = if stats.context_tokens.is_nan() && context_window > 0.0 {
            format!("?/{}{auto}", format_tokens(context_window))
        } else {
            format!(
                "{}%/{}{auto}",
                to_fixed(context_percent_value, 1),
                format_tokens(context_window)
            )
        };
        stats_parts.push(if context_percent_value > 90.0 {
            t.fg("error", &display)
        } else if context_percent_value > 70.0 {
            t.fg("warning", &display)
        } else {
            display
        });
        let mut stats_left = stats_parts.join(" ");
        let mut stats_left_width = utils::width_of(&stats_left);
        if stats_left_width > width {
            stats_left = utils::truncate_to_width(stats_left, width, Some("...".into()), None)
                .unwrap_or_default();
            stats_left_width = utils::width_of(&stats_left);
        }
        let min_padding = 2.0;
        let model_id = d.model_id.borrow().clone();
        let mut right_without_provider = model_id.clone();
        if d.reasoning.get() {
            let level = d.thinking_level.borrow();
            right_without_provider = if *level == "off" {
                format!("{model_id} • thinking off")
            } else {
                format!("{model_id} • {level}")
            };
        }
        let mut right = right_without_provider.clone();
        if d.available_provider_count.get() > 1 {
            right = format!("({}) {right_without_provider}", d.provider.borrow());
            if stats_left_width + min_padding + utils::width_of(&right) > width {
                right = right_without_provider;
            }
        }
        let right_width = utils::width_of(&right);
        let total_needed = stats_left_width + min_padding + right_width;
        let stats_line = if total_needed <= width {
            let padding = utils::spaces(width - stats_left_width - right_width).unwrap_or_default();
            format!("{stats_left}{padding}{right}")
        } else {
            let available = width - stats_left_width - min_padding;
            if available > 0.0 {
                let truncated =
                    utils::truncate_to_width(right, available, Some(String::new()), None)
                        .unwrap_or_default();
                let truncated_width = utils::width_of(&truncated);
                let padding = utils::spaces((width - stats_left_width - truncated_width).max(0.0))
                    .unwrap_or_default();
                format!("{stats_left}{padding}{truncated}")
            } else {
                stats_left.clone()
            }
        };
        let dim_stats_left = t.fg("dim", &stats_left);
        let remainder = &stats_line[stats_left.len()..];
        let dim_remainder = t.fg("dim", remainder);
        let pwd_line =
            utils::truncate_to_width(t.fg("dim", &pwd), width, Some(t.fg("dim", "...")), None)
                .unwrap_or_default();
        vec![pwd_line, dim_stats_left + &dim_remainder]
    }
}

/// `CustomEditor.renderTopBorder` once a status indicator is embedded: the status after `── `, the overflow label
/// when it fits, else the spinner alone. `None` where the original falls back to the plain border.
fn status_top_border(
    width: f64,
    hidden_line_count: f64,
    render_in_border: impl Fn(f64) -> String,
    render_spinner_in_border: impl Fn(f64) -> String,
    border_color: impl Fn(&str) -> String,
) -> Option<String> {
    if width <= 0.0 {
        return None;
    }
    let dashes = |n: f64| "─".repeat(n.max(0.0) as usize);
    let mut status = render_in_border((width - 5.0).max(1.0));
    let mut status_width = utils::width_of(&status);
    if status_width == 0.0 {
        return None;
    }
    let overflow_label = (hidden_line_count > 0.0).then(|| {
        format!(
            " ↑ {} more ",
            tui_rs::js::number_to_string(hidden_line_count)
        )
    });
    let overflow_label_width = overflow_label.as_deref().map_or(0.0, utils::width_of);
    let overflow_start = ((width - overflow_label_width) / 2.0).floor();
    let can_fit_overflow = |status_width: f64| {
        overflow_label.is_some()
            && overflow_label_width + 2.0 <= width
            && overflow_start - (3.0 + status_width + 1.0) >= 1.0
    };
    if overflow_label.is_some() && !can_fit_overflow(status_width) {
        status = render_spinner_in_border(width);
        status_width = utils::width_of(&status);
    }
    if let Some(label) = overflow_label.as_deref()
        && can_fit_overflow(status_width)
    {
        let left_block_width = 3.0 + status_width + 1.0;
        return Some(
            border_color("── ")
                + &status
                + &border_color(&format!(
                    " {}{label}{}",
                    dashes(overflow_start - left_block_width),
                    dashes(width - overflow_start - overflow_label_width)
                )),
        );
    }
    if width >= status_width + 5.0 {
        return Some(
            border_color("── ")
                + &status
                + &border_color(&format!(" {}", dashes(width - status_width - 4.0))),
        );
    }
    status = render_spinner_in_border(width);
    status_width = utils::width_of(&status);
    let prefix_width = 3f64.min((width - status_width).max(0.0));
    Some(
        border_color(&dashes(prefix_width))
            + &status
            + &border_color(&dashes(width - prefix_width - status_width)),
    )
}

// ---- CustomEditor ----

type Handler = Rc<dyn Fn()>;
type TextHandler = RefCell<Option<Rc<dyn Fn(String)>>>;

/// `getSelectListTheme()`, with the theme as it is now.
pub fn select_list_theme() -> SelectTheme {
    let t = theme::theme();
    let wrap = |token: &str| {
        let (before, after) = t.fg_wrap(token);
        Wrap(Some((before, after)))
    };
    SelectTheme::new(wrap("accent"), wrap("muted"), wrap("muted"), wrap("muted"))
}

/// `CustomEditor`: the editor with the app's key handling in front of it.
pub struct CustomEditor {
    this: Weak<CustomEditor>,
    inner: RefCell<Editor>,
    /// The autocomplete debounce timer on the loop (the editor's timer id, the loop's timer).
    autocomplete_timer: RefCell<Option<(u64, runtime::Timer)>>,
    /// The autocomplete request chain's promise reactions are queued.
    autocomplete_queued: Cell<bool>,
    ui: TuiRef,
    /// `actionHandlers`, in insertion order.
    action_handlers: RefCell<Vec<(&'static str, Handler)>>,
    pub on_escape: RefCell<Option<Handler>>,
    pub on_ctrl_d: RefCell<Option<Handler>>,
    pub on_paste_image: RefCell<Option<Handler>>,
    pub on_submit: TextHandler,
    pub on_change: TextHandler,
    /// The original throws on a render or input error; the owner turns it into the uncaught-crash exit.
    pub on_error: TextHandler,
    /// The token `borderColor` draws with.
    border_token: RefCell<String>,
    /// `workingStatusIndicator` (`embedWorkingStatus` is on for the default editor).
    working_status_indicator: RefCell<Option<Rc<StatusIndicator>>>,
}

impl CustomEditor {
    /// `new CustomEditor(ui, getEditorTheme(), keybindings, { paddingX, autocompleteMaxVisible })`.
    pub fn new(ui: TuiRef, padding_x: f64, autocomplete_max_visible: f64) -> Rc<CustomEditor> {
        let rows = ui.get().terminal.rows();
        let (before, after) = theme::theme().fg_wrap("borderMuted");
        Rc::new_cyclic(|this| CustomEditor {
            this: this.clone(),
            inner: RefCell::new(Editor::new(
                rows,
                Wrap(Some((before, after))),
                select_list_theme(),
                padding_x,
                autocomplete_max_visible,
            )),
            autocomplete_timer: RefCell::default(),
            autocomplete_queued: Cell::new(false),
            ui,
            action_handlers: RefCell::default(),
            on_escape: RefCell::default(),
            on_ctrl_d: RefCell::default(),
            on_paste_image: RefCell::default(),
            on_submit: RefCell::default(),
            on_change: RefCell::default(),
            on_error: RefCell::default(),
            border_token: RefCell::new("borderMuted".into()),
            working_status_indicator: RefCell::default(),
        })
    }

    /// `setPaddingX(padding)`.
    pub fn set_padding_x(&self, padding: f64) {
        self.inner.borrow_mut().set_padding_x(padding);
        self.ui.get().request_render(false);
    }

    /// `setAutocompleteProvider(provider)`.
    pub fn set_autocomplete_provider(&self, provider: Box<dyn Provider>) {
        self.inner.borrow_mut().set_provider(provider);
        self.schedule_autocomplete();
    }

    /// Puts the editor's pending autocomplete work on the loop: the debounce `setTimeout`, and the request chain
    /// as promise reactions (after the `nextTick` render that input requests, as in Node).
    fn schedule_autocomplete(&self) {
        let (waiting, timer) = self.inner.borrow().pending_work();
        if waiting && !self.autocomplete_queued.replace(true) {
            let this = self.this.clone();
            runtime::spawn(async move {
                if let Some(e) = this.upgrade() {
                    e.autocomplete_queued.set(false);
                    let result = e.inner.borrow_mut().drain();
                    e.after_autocomplete(result);
                }
            });
        }
        let scheduled = self.autocomplete_timer.borrow().as_ref().map(|(id, _)| *id);
        if timer.map(|(id, _)| id) == scheduled {
            return;
        }
        if let Some((_, old)) = self.autocomplete_timer.borrow_mut().take() {
            runtime::clear_timeout(old);
        }
        if let Some((id, due)) = timer {
            let this = self.this.clone();
            let delay = due - self.inner.borrow().asy.now;
            let handle = runtime::set_timeout(delay, move || {
                let Some(e) = this.upgrade() else { return };
                e.autocomplete_timer.borrow_mut().take();
                let result = {
                    let mut inner = e.inner.borrow_mut();
                    inner.asy.now = due;
                    inner.fire_timer();
                    inner.drain()
                };
                e.after_autocomplete(result);
            });
            *self.autocomplete_timer.borrow_mut() = Some((id, handle));
        }
    }

    fn after_autocomplete(&self, result: Result<(), String>) {
        self.dispatch_events();
        if let Err(e) = result {
            self.fail(e);
        }
        self.schedule_autocomplete();
    }

    /// `borderColor(text)`.
    pub fn border_color(&self, text: &str) -> String {
        theme::theme().fg(&self.border_token.borrow(), text)
    }

    /// `setWorkingStatusIndicator(indicator)`.
    pub fn set_working_status_indicator(&self, indicator: Option<Rc<StatusIndicator>>) {
        *self.working_status_indicator.borrow_mut() = indicator;
    }

    /// `renderTopBorder(width, hiddenLineCount)` with an embedded status; `None` keeps the plain border.
    fn render_top_border(&self, width: f64, hidden_line_count: f64) -> Option<String> {
        let indicator = self.working_status_indicator.borrow().clone()?;
        status_top_border(
            width,
            hidden_line_count,
            |w| indicator.render_in_border(w),
            |w| indicator.render_spinner_in_border(w),
            |t| self.border_color(t),
        )
    }

    /// `onAction(action, handler)`: a `Map.set`, so a replaced handler keeps its place.
    pub fn on_action(&self, action: &'static str, handler: impl Fn() + 'static) {
        let mut handlers = self.action_handlers.borrow_mut();
        let handler: Handler = Rc::new(handler);
        match handlers.iter_mut().find(|(a, _)| *a == action) {
            Some(entry) => entry.1 = handler,
            None => handlers.push((action, handler)),
        }
    }

    fn handler(&self, action: &str) -> Option<Handler> {
        self.action_handlers
            .borrow()
            .iter()
            .find(|(a, _)| *a == action)
            .map(|(_, h)| h.clone())
    }

    /// `borderColor = ...`: the token the border is drawn with.
    pub fn set_border_token(&self, token: &str) {
        *self.border_token.borrow_mut() = token.to_string();
        let (before, after) = theme::theme().fg_wrap(token);
        self.inner.borrow_mut().border = Wrap(Some((before, after)));
    }

    pub fn get_text(&self) -> String {
        String::from_utf16_lossy(&self.inner.borrow().text())
    }

    /// `getExpandedText()`: the text with paste markers replaced by what was pasted.
    pub fn get_expanded_text(&self) -> String {
        String::from_utf16_lossy(&self.inner.borrow().expanded_text())
    }

    /// `setText(text)`.
    pub fn set_text(&self, text: &str) {
        let units: Vec<u16> = text.encode_utf16().collect();
        self.inner.borrow_mut().set_text(&units);
        self.dispatch_events();
    }

    /// `addToHistory(text)`.
    pub fn add_to_history(&self, text: &str) {
        let units: Vec<u16> = text.encode_utf16().collect();
        self.inner.borrow_mut().add_to_history(&units);
    }

    fn showing_autocomplete(&self) -> bool {
        self.inner.borrow().showing_autocomplete()
    }

    fn fail(&self, error: String) {
        let on_error = self.on_error.borrow().clone();
        if let Some(f) = on_error {
            f(error);
        }
    }

    /// The editor's callbacks, run once it is no longer borrowed.
    fn dispatch_events(&self) {
        let events = std::mem::take(&mut self.inner.borrow_mut().events);
        for event in events {
            let text = || {
                event
                    .get(1)
                    .and_then(tui_rs::js::string_units)
                    .map(|u| String::from_utf16_lossy(&u))
                    .unwrap_or_default()
            };
            match event.first().and_then(|e| e.as_str()) {
                Some("change") => {
                    let f = self.on_change.borrow().clone();
                    if let Some(f) = f {
                        f(text());
                    }
                }
                Some("submit") => {
                    let f = self.on_submit.borrow().clone();
                    if let Some(f) = f {
                        f(text());
                    }
                }
                Some("requestRender") => self.ui.get().request_render(false),
                _ => {}
            }
        }
    }

    /// `super.handleInput(data)`.
    fn editor_input(&self, data: &[u16]) {
        let result = self.inner.borrow_mut().handle_input(data);
        self.after_autocomplete(result);
    }
}

impl Component for CustomEditor {
    fn render(&self, width: f64) -> Vec<String> {
        let rows = self.ui.get().terminal.rows();
        let (result, hidden) = {
            let mut inner = self.inner.borrow_mut();
            inner.rows = rows;
            inner.set_select_theme(select_list_theme());
            let result = inner.render(width);
            (result, inner.scroll_offset())
        };
        self.dispatch_events();
        let result = result.map(|mut lines| {
            if let (Some(top), Some(first)) =
                (self.render_top_border(width, hidden), lines.first_mut())
            {
                *first = top;
            }
            lines
        });
        result.unwrap_or_else(|e| {
            self.fail(e);
            Vec::new()
        })
    }

    fn accepts_input(&self) -> bool {
        true
    }

    fn set_focused(&self, focused: bool) {
        self.inner.borrow_mut().focused = focused;
    }

    fn handle_input(&self, data: &[u16]) {
        let text = String::from_utf16_lossy(data);
        // Selection page keys move an open autocomplete menu before app actions run.
        if self.showing_autocomplete()
            && (app_matches(&text, "tui.select.pageUp")
                || app_matches(&text, "tui.select.pageDown"))
        {
            self.editor_input(data);
            return;
        }
        if app_matches(&text, "app.clipboard.pasteImage") {
            let f = self.on_paste_image.borrow().clone();
            if let Some(f) = f {
                f();
            }
            return;
        }
        // Escape/interrupt - only if autocomplete is NOT active
        if app_matches(&text, "app.interrupt") {
            if !self.showing_autocomplete() {
                let handler = self
                    .on_escape
                    .borrow()
                    .clone()
                    .or_else(|| self.handler("app.interrupt"));
                if let Some(h) = handler {
                    h();
                    return;
                }
            }
            self.editor_input(data);
            return;
        }
        // Exit (Ctrl+D) - only when editor is empty
        if app_matches(&text, "app.exit") && self.inner.borrow().text().is_empty() {
            let handler = self
                .on_ctrl_d
                .borrow()
                .clone()
                .or_else(|| self.handler("app.exit"));
            if let Some(h) = handler {
                h();
            }
            return;
        }
        // `tui.editor.historyPrevious`/`historyNext` have no default keys.
        if let Some(follow_up) = self.handler("app.message.followUp")
            && app_matches(&text, "app.message.followUp")
        {
            let applied = self.inner.borrow_mut().confirm_autocomplete_applied();
            self.dispatch_events();
            match applied {
                Ok(true) => return,
                Ok(false) => {}
                Err(e) => return self.fail(e),
            }
            follow_up();
            return;
        }
        let handlers = self.action_handlers.borrow().clone();
        for (action, handler) in handlers {
            if !matches!(
                action,
                "app.interrupt" | "app.exit" | "app.message.followUp"
            ) && app_matches(&text, action)
            {
                handler();
                return;
            }
        }
        self.editor_input(data);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_in_the_top_border() {
        let full = |w: f64| "⠋ Working".chars().take(w as usize).collect::<String>();
        let spinner = |_: f64| "⠋".to_string();
        let plain = |t: &str| t.to_string();
        assert_eq!(
            status_top_border(20.0, 0.0, full, spinner, plain).as_deref(),
            Some("── ⠋ Working ───────")
        );
        // Room for the overflow label: the label is centred after the status.
        assert_eq!(
            status_top_border(40.0, 3.0, full, spinner, plain).as_deref(),
            Some("── ⠋ Working ── ↑ 3 more ───────────────")
        );
        // Too narrow for the label even with the spinner alone: the spinner and a plain border.
        assert_eq!(
            status_top_border(20.0, 12.0, full, spinner, plain).as_deref(),
            Some("── ⠋ ───────────────")
        );
        assert_eq!(status_top_border(0.0, 0.0, full, spinner, plain), None);
        assert_eq!(
            status_top_border(20.0, 0.0, |_| String::new(), spinner, plain),
            None
        );
    }

    #[test]
    fn footer_shows_usage_and_context() {
        theme::init_state(ColorMode::Color256, None);
        let footer = Footer {
            data: FooterData {
                cwd: "/h/proj".into(),
                home: Some("/h".into()),
                model_id: RefCell::new("fake-1".into()),
                provider: RefCell::new("fake".into()),
                reasoning: Cell::new(false),
                thinking_level: RefCell::new("off".into()),
                context_window: Cell::new(128000.0),
                auto_compact: Cell::new(true),
                available_provider_count: Cell::new(1),
                branch: RefCell::new(Some("main".into())),
                session_name: RefCell::new(Some("demo".into())),
            },
            stats: RefCell::new(FooterStats {
                input: 100.0,
                output: 5.0,
                cache_read: 20.0,
                cache_write: 10.0,
                cost: 0.0125,
                latest_cache_hit_rate: Some(15.38),
                // 0.25% exactly: toFixed rounds the tie up.
                context_tokens: 320.0,
            }),
        };
        let strip = |l: &str| l.replace("\x1b[39m", "");
        let lines = footer.render(60.0);
        assert_eq!(strip(&lines[0]), "~/proj (main) • demo");
        assert_eq!(
            strip(&lines[1]),
            "↑100 ↓5 R20 W10 CH15.4% $0.013 0.3%/128k (auto)       fake-1"
        );
        footer.stats.borrow_mut().context_tokens = 120000.0;
        assert!(footer.render(60.0)[1].contains("93.8%/128k"));
    }

    #[test]
    fn key_display_text_capitalizes_app_and_editor_keys() {
        assert_eq!(key_display_text("tui.select.cancel"), "Escape/Ctrl+C");
        assert_eq!(key_display_text("app.model.cycleBackward"), "Shift+Ctrl+P");
        let alt = if cfg!(target_os = "macos") {
            "Option"
        } else {
            "Alt"
        };
        assert_eq!(key_display_text("tui.editor.yankPop"), format!("{alt}+Y"));
        assert_eq!(
            key_text("app.message.followUp"),
            format!("{}+enter", alt.to_lowercase())
        );
    }

    #[test]
    fn footer_helpers() {
        assert_eq!(format_tokens(128000.0), "128k");
        assert_eq!(format_tokens(1500.0), "1.5k");
        assert_eq!(format_tokens(999.0), "999");
        assert_eq!(format_tokens(2_500_000.0), "2.5M");
        assert_eq!(format_cwd_for_footer("/h/u/proj", Some("/h/u")), "~/proj");
        assert_eq!(format_cwd_for_footer("/h/u", Some("/h/u/")), "~");
        assert_eq!(format_cwd_for_footer("/h/uu", Some("/h/u")), "/h/uu");
        assert_eq!(key_text("app.clear"), "ctrl+c");
        assert_eq!(format_key_text("ctrl+c/ctrl+d"), "ctrl+c/ctrl+d");
    }
}
