//! The pickers shown in place of the editor (`showSelector`): `ThinkingSelectorComponent`
//! (`components/thinking-selector.ts`), `UserMessageSelectorComponent` (`components/user-message-selector.ts`) and
//! `TrustSelectorComponent` (`components/trust-selector.ts`), `OAuthSelectorComponent` in logout mode
//! (`components/oauth-selector.ts`), `ExtensionSelectorComponent` (`components/extension-selector.ts`) and
//! `ModelSelectorComponent` (`components/model-selector.ts`, with `model-search.ts`) and the list of
//! `SettingsSelectorComponent` (`components/settings-selector.ts`, pi-tui's `SettingsList` with search).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use serde_json::{Value, json};
use tui_rs::autocomplete::fuzzy_filter;
use tui_rs::components::{Loader, Spacer, Text, TruncatedText};
use tui_rs::editor::{Field, List};
use tui_rs::tui::{Component, ComponentRef, TuiRef};

use super::super::config::models::Model;
use super::components::{
    CustomEditor, DynamicBorder, key_display_text, key_hint, key_matches, raw_key_hint,
    select_list_theme,
};
use super::theme;
use super::trust::{TrustEntry, TrustOption};

type Pick = Rc<dyn Fn(String)>;
/// A model, and whether to save it as the default.
type PickModel = Rc<dyn Fn(&Model, bool)>;
/// A setting's id and new value; false keeps the old value.
type ChangeSetting = Rc<dyn Fn(&str, &str) -> bool>;

/// `LEVEL_DESCRIPTIONS`.
fn level_description(level: &str) -> &'static str {
    match level {
        "off" => "No reasoning",
        "minimal" => "Very brief reasoning (~1k tokens)",
        "low" => "Light reasoning (~2k tokens)",
        "medium" => "Moderate reasoning (~8k tokens)",
        "high" => "Deep reasoning (~16k tokens)",
        "xhigh" => "Extra-high reasoning (~32k tokens)",
        "max" => "Maximum reasoning",
        _ => "",
    }
}

/// `ThinkingSelectorComponent`: a search field over the model's thinking levels.
pub struct ThinkingSelector {
    this: std::rc::Weak<ThinkingSelector>,
    children: RefCell<Vec<ComponentRef>>,
    search: Rc<Field>,
    list: RefCell<Rc<List>>,
    list_index: usize,
    all_items: Vec<Value>,
    on_select: Pick,
    on_cancel: Rc<dyn Fn()>,
    on_select_as_default: Pick,
}

impl ThinkingSelector {
    pub fn new(
        current: &str,
        available: &[String],
        on_select: Pick,
        on_cancel: Rc<dyn Fn()>,
        on_select_as_default: Pick,
        default_level: &str,
    ) -> Rc<ThinkingSelector> {
        let all_items: Vec<Value> = available
            .iter()
            .map(|level| {
                let mark = if level == current { "✓ " } else { "  " };
                let description = level_description(level);
                let description = if level == default_level {
                    format!("{description} · default")
                } else {
                    description.to_string()
                };
                json!({"value": level, "label": format!("{mark}{level}"), "description": description})
            })
            .collect();
        let search = Field::new();
        let t = theme::theme();
        let hint = format!(
            "  {} to select · {} to set as default · {} to cancel",
            key_display_text("tui.select.confirm"),
            key_display_text("app.thinking.save"),
            key_display_text("tui.select.cancel")
        );
        let cycles = format!(
            "{} cycles thinking levels in-session",
            key_display_text("app.thinking.cycle")
        );
        let mut children: Vec<ComponentRef> = vec![
            Rc::new(DynamicBorder("border")),
            Rc::new(Spacer::new(1.0)),
            Rc::new(Text::new("Thinking Level", 0.0, 0.0)),
            Rc::new(Spacer::new(1.0)),
            Rc::new(Text::new(&cycles, 0.0, 0.0)),
            Rc::new(Spacer::new(1.0)),
            search.clone(),
            Rc::new(Spacer::new(1.0)),
        ];
        let list_index = children.len();
        let selector = Rc::new_cyclic(|this: &std::rc::Weak<ThinkingSelector>| {
            let list = build_list(this, &all_items, Some(current));
            children.push(list.clone());
            children.push(Rc::new(Spacer::new(1.0)));
            children.push(Rc::new(Text::new(&t.fg("dim", &hint), 0.0, 0.0)));
            children.push(Rc::new(DynamicBorder("border")));
            ThinkingSelector {
                this: this.clone(),
                children: RefCell::new(children),
                search,
                list: RefCell::new(list),
                list_index,
                all_items,
                on_select,
                on_cancel,
                on_select_as_default,
            }
        });
        // searchInput.onSubmit = () => selectList.handleInput("\r")
        let weak = Rc::downgrade(&selector);
        *selector.search.on_submit.borrow_mut() = Some(Rc::new(move |_| {
            if let Some(s) = weak.upgrade() {
                let list = s.list.borrow().clone();
                list.handle_input(&[0x0d]);
            }
        }));
        selector
    }

    /// `applyFilter(query)`: matches on the level and its description, keeping the selected level.
    fn apply_filter(&self, query: &str) {
        let filtered: Vec<Value> = if query.is_empty() {
            self.all_items.clone()
        } else {
            let texts: Vec<String> = self
                .all_items
                .iter()
                .map(|i| format!("{} {}", str_of(&i["value"]), str_of(&i["description"])))
                .collect();
            let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
            fuzzy_filter(&texts, query)
                .into_iter()
                .map(|i| self.all_items[i].clone())
                .collect()
        };
        let selected = self.list.borrow().get_selected_item();
        let selected = selected.as_ref().map(|i| str_of(&i["value"]));
        let list = build_list(&self.this, &filtered, selected);
        self.children.borrow_mut()[self.list_index] = list.clone();
        *self.list.borrow_mut() = list;
    }
}

fn str_of(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}

/// `buildSelectList(items, preselect)`.
fn build_list(
    this: &std::rc::Weak<ThinkingSelector>,
    items: &[Value],
    preselect: Option<&str>,
) -> Rc<List> {
    let max_visible = items.len().max(1) as f64;
    let list = List::new(
        items.to_vec(),
        max_visible,
        select_list_theme(),
        (Some(12.0), Some(32.0)),
    );
    if let Some(index) = items
        .iter()
        .position(|i| Some(str_of(&i["value"])) == preselect)
    {
        list.set_selected_index(index as f64);
    }
    let weak = this.clone();
    *list.on_select.borrow_mut() = Some(Rc::new(move |item: Value| {
        if let Some(s) = weak.upgrade() {
            (s.on_select)(str_of(&item["value"]).to_string());
        }
    }));
    let weak = this.clone();
    *list.on_cancel.borrow_mut() = Some(Rc::new(move |()| {
        if let Some(s) = weak.upgrade() {
            (s.on_cancel)();
        }
    }));
    list
}

impl Component for ThinkingSelector {
    fn render(&self, width: f64) -> Vec<String> {
        let children = self.children.borrow().clone();
        children.iter().flat_map(|c| c.render(width)).collect()
    }

    fn accepts_input(&self) -> bool {
        true
    }

    fn handle_input(&self, data: &[u16]) {
        let s = self;
        let key = String::from_utf16_lossy(data);
        if key_matches(&key, "app.thinking.save") {
            let item = s.list.borrow().get_selected_item();
            if let Some(item) = item {
                (s.on_select_as_default)(str_of(&item["value"]).to_string());
            }
            return;
        }
        let nav = [
            "tui.select.up",
            "tui.select.down",
            "tui.select.confirm",
            "tui.select.cancel",
        ];
        if nav.iter().any(|id| key_matches(&key, id)) {
            let list = s.list.borrow().clone();
            list.handle_input(data);
            return;
        }
        // Cursor keys leave the query as it is and must not rebuild the list.
        let previous = s.search.get_value();
        s.search.handle_input(data);
        let query = s.search.get_value();
        if query != previous {
            s.apply_filter(&query);
        }
    }

    fn invalidate(&self) {
        for child in self.children.borrow().iter() {
            child.invalidate();
        }
    }

    fn set_focused(&self, focused: bool) {
        self.search.set_focused(focused);
    }

    fn children(&self) -> Vec<ComponentRef> {
        self.children.borrow().clone()
    }
}

/// `UserMessageList`: the user messages, oldest first, two lines each; `(entry id, text)`.
pub struct UserMessageList {
    messages: Vec<(String, String)>,
    selected: Cell<usize>,
    on_select: Pick,
    on_cancel: Rc<dyn Fn()>,
}

/// Max messages visible.
const MAX_VISIBLE: usize = 10;

impl Component for UserMessageList {
    fn render(&self, width: f64) -> Vec<String> {
        let t = theme::theme();
        let count = self.messages.len();
        if count == 0 {
            return vec![t.fg("muted", "  No user messages found")];
        }
        let selected = self.selected.get();
        // Scroll so the selection sits mid-window.
        let start = (selected as i64 - (MAX_VISIBLE / 2) as i64)
            .min(count as i64 - MAX_VISIBLE as i64)
            .max(0) as usize;
        let end = (start + MAX_VISIBLE).min(count);
        let mut lines = Vec::new();
        for (i, (_, text)) in self.messages.iter().enumerate().take(end).skip(start) {
            let is_selected = i == selected;
            let normalized = text.replace('\n', " ");
            let normalized = normalized.trim_matches(tui_rs::utils::is_js_space);
            let cursor = if is_selected {
                t.fg("accent", "› ")
            } else {
                "  ".into()
            };
            let truncated =
                tui_rs::utils::truncate_to_width(normalized.into(), width - 2.0, None, None)
                    .unwrap_or_default();
            let message = if is_selected {
                t.bold(&truncated)
            } else {
                truncated
            };
            lines.push(cursor + &message);
            lines.push(t.fg("muted", &format!("  Message {} of {count}", i + 1)));
            lines.push(String::new());
        }
        if start > 0 || end < count {
            lines.push(t.fg("muted", &format!("  ({}/{count})", selected + 1)));
        }
        lines
    }

    fn accepts_input(&self) -> bool {
        true
    }

    fn captures_viewport_input(&self) -> bool {
        true
    }

    fn handle_input(&self, data: &[u16]) {
        let key = String::from_utf16_lossy(data);
        let (selected, count) = (self.selected.get(), self.messages.len());
        let last = count.saturating_sub(1);
        let page = |direction: i64| {
            (selected as i64 + direction * MAX_VISIBLE as i64).clamp(0, last as i64) as usize
        };
        if key_matches(&key, "tui.select.up") {
            self.selected
                .set(if selected == 0 { last } else { selected - 1 });
        } else if key_matches(&key, "tui.select.down") {
            self.selected
                .set(if selected == last { 0 } else { selected + 1 });
        } else if key_matches(&key, "tui.select.pageUp") {
            self.selected.set(page(-1));
        } else if key_matches(&key, "tui.select.pageDown") {
            self.selected.set(page(1));
        } else if key_matches(&key, "tui.select.confirm") {
            if let Some((id, _)) = self.messages.get(selected) {
                (self.on_select)(id.clone());
            }
        } else if key_matches(&key, "tui.select.cancel") {
            (self.on_cancel)();
        }
    }
}

/// `UserMessageSelectorComponent`: the header, then the list between borders. The list takes the focus.
pub struct UserMessageSelector {
    children: Vec<ComponentRef>,
    pub list: Rc<UserMessageList>,
}

impl UserMessageSelector {
    /// The selection starts at `initial` (the latest message when it is absent).
    pub fn new(
        messages: Vec<(String, String)>,
        on_select: Pick,
        on_cancel: Rc<dyn Fn()>,
        initial: Option<&str>,
    ) -> Self {
        let t = theme::theme();
        let selected = initial
            .and_then(|id| messages.iter().position(|(m, _)| m == id))
            .unwrap_or(messages.len().saturating_sub(1));
        let list = Rc::new(UserMessageList {
            messages,
            selected: Cell::new(selected),
            on_select,
            on_cancel,
        });
        let note =
            "Select a user message to copy the active path up to that point into a new session";
        let children: Vec<ComponentRef> = vec![
            Rc::new(Spacer::new(1.0)),
            Rc::new(Text::new(&t.bold("Fork from Message"), 1.0, 0.0)),
            Rc::new(Text::new(&t.fg("muted", note), 1.0, 0.0)),
            Rc::new(Spacer::new(1.0)),
            Rc::new(DynamicBorder("border")),
            Rc::new(Spacer::new(1.0)),
            list.clone(),
            Rc::new(Spacer::new(1.0)),
            Rc::new(DynamicBorder("border")),
        ];
        UserMessageSelector { children, list }
    }
}

impl Component for UserMessageSelector {
    fn render(&self, width: f64) -> Vec<String> {
        self.children.iter().flat_map(|c| c.render(width)).collect()
    }

    fn invalidate(&self) {
        for child in &self.children {
            child.invalidate();
        }
    }

    fn children(&self) -> Vec<ComponentRef> {
        self.children.clone()
    }
}

/// `formatDecision(trustPath, decision)`.
fn format_decision(trust_path: Option<&str>, decision: Option<&TrustEntry>) -> String {
    let Some(decision) = decision else {
        return "none".into();
    };
    let label = if decision.decision {
        "trusted"
    } else {
        "untrusted"
    };
    if trust_path.is_some_and(|p| p != decision.path) {
        return format!("{label} (inherited from {})", decision.path);
    }
    format!("{label} ({})", decision.path)
}

/// `TrustSelectorComponent`: the saved and current decisions, then the options; Enter saves the selected one.
pub struct TrustSelector {
    header: Vec<ComponentRef>,
    footer: Vec<ComponentRef>,
    options: Vec<TrustOption>,
    saved: Option<TrustEntry>,
    selected: Cell<usize>,
    on_select: Rc<dyn Fn(&TrustOption)>,
    on_cancel: Rc<dyn Fn()>,
}

impl TrustSelector {
    pub fn new(
        cwd: &str,
        options: Vec<TrustOption>,
        saved: Option<TrustEntry>,
        project_trusted: bool,
        on_select: Rc<dyn Fn(&TrustOption)>,
        on_cancel: Rc<dyn Fn()>,
    ) -> Self {
        let t = theme::theme();
        let text = |s: &str| -> ComponentRef { Rc::new(Text::new(s, 1.0, 0.0)) };
        let saved_text = format_decision(options[0].saved_path.as_deref(), saved.as_ref());
        let current = if project_trusted {
            "trusted"
        } else {
            "untrusted"
        };
        let header = vec![
            Rc::new(DynamicBorder("border")) as ComponentRef,
            Rc::new(Spacer::new(1.0)),
            text(&t.fg("accent", &t.bold("Project trust"))),
            text(&t.fg("muted", cwd)),
            Rc::new(Spacer::new(1.0)),
            text(&t.fg("muted", &format!("Saved decision: {saved_text}"))),
            text(&t.fg("muted", &format!("Current session: {current}"))),
            Rc::new(Spacer::new(1.0)),
        ];
        let hints = raw_key_hint("↑↓", "navigate")
            + "  "
            + &key_hint("tui.select.confirm", "save")
            + "  "
            + &key_hint("tui.select.cancel", "cancel");
        let footer = vec![
            Rc::new(Spacer::new(1.0)) as ComponentRef,
            text(&hints),
            Rc::new(Spacer::new(1.0)),
            Rc::new(DynamicBorder("border")),
        ];
        let selector = TrustSelector {
            header,
            footer,
            options,
            saved,
            selected: Cell::new(0),
            on_select,
            on_cancel,
        };
        let saved_index = (0..selector.options.len()).find(|&i| selector.is_saved_option(i));
        selector.selected.set(saved_index.unwrap_or(0));
        selector
    }

    fn is_saved_option(&self, i: usize) -> bool {
        let option = &self.options[i];
        self.saved.as_ref().is_some_and(|saved| {
            saved.decision == option.trusted && Some(&saved.path) == option.saved_path.as_ref()
        })
    }

    /// `updateList()`: one row per option.
    fn list(&self) -> Vec<ComponentRef> {
        let t = theme::theme();
        (0..self.options.len())
            .map(|i| {
                let selected = i == self.selected.get();
                let current = if self.is_saved_option(i) {
                    t.fg("accent", "✓ ")
                } else {
                    "  ".into()
                };
                let prefix = if selected {
                    t.fg("accent", "→ ")
                } else {
                    "  ".into()
                };
                let label = t.fg(
                    if selected { "accent" } else { "text" },
                    &self.options[i].label,
                );
                Rc::new(Text::new(&format!("{prefix}{current}{label}"), 1.0, 0.0)) as ComponentRef
            })
            .collect()
    }
}

impl Component for TrustSelector {
    fn render(&self, width: f64) -> Vec<String> {
        self.children()
            .iter()
            .flat_map(|c| c.render(width))
            .collect()
    }

    fn accepts_input(&self) -> bool {
        true
    }

    fn handle_input(&self, data: &[u16]) {
        let key = String::from_utf16_lossy(data);
        let selected = self.selected.get();
        if key_matches(&key, "tui.select.up") || key == "k" {
            self.selected.set(selected.saturating_sub(1));
        } else if key_matches(&key, "tui.select.down") || key == "j" {
            self.selected
                .set((selected + 1).min(self.options.len() - 1));
        } else if key_matches(&key, "tui.select.confirm") || key == "\n" {
            if let Some(option) = self.options.get(selected) {
                (self.on_select)(option);
            }
        } else if key_matches(&key, "tui.select.cancel") {
            (self.on_cancel)();
        }
    }

    fn invalidate(&self) {
        for child in self.header.iter().chain(&self.footer) {
            child.invalidate();
        }
    }

    fn children(&self) -> Vec<ComponentRef> {
        (self.header.iter().cloned())
            .chain(self.list())
            .chain(self.footer.iter().cloned())
            .collect()
    }
}

/// `ExtensionSelectorComponent`: a title and a list of options (`showExtensionSelector`, `showExtensionConfirm`).
/// shortcut: no countdown (`timeout`) and no description; the dialogs shown so far use neither.
pub struct ExtensionSelector {
    header: Vec<ComponentRef>,
    footer: Vec<ComponentRef>,
    options: Vec<String>,
    selected: Cell<usize>,
    on_select: Pick,
    on_cancel: Rc<dyn Fn()>,
    on_toggle_tools_expanded: Rc<dyn Fn()>,
}

impl ExtensionSelector {
    pub fn new(
        title: &str,
        options: Vec<String>,
        on_select: Pick,
        on_cancel: Rc<dyn Fn()>,
        on_toggle_tools_expanded: Rc<dyn Fn()>,
    ) -> Self {
        let t = theme::theme();
        let hints = raw_key_hint("↑↓", "navigate")
            + "  "
            + &key_hint("tui.select.confirm", "select")
            + "  "
            + &key_hint("tui.select.cancel", "cancel");
        ExtensionSelector {
            header: vec![
                Rc::new(DynamicBorder("border")),
                Rc::new(Spacer::new(1.0)),
                Rc::new(Text::new(&t.fg("accent", &t.bold(title)), 1.0, 0.0)),
                Rc::new(Spacer::new(1.0)),
            ],
            footer: vec![
                Rc::new(Spacer::new(1.0)),
                Rc::new(Text::new(&hints, 1.0, 0.0)),
                Rc::new(Spacer::new(1.0)),
                Rc::new(DynamicBorder("border")),
            ],
            options,
            selected: Cell::new(0),
            on_select,
            on_cancel,
            on_toggle_tools_expanded,
        }
    }

    /// `opts.description`: a text under the title.
    pub fn with_description(mut self, description: &str) -> Self {
        let t = theme::theme();
        let at = self.header.len() - 1;
        self.header.splice(
            at..at,
            [
                Rc::new(Spacer::new(1.0)) as ComponentRef,
                Rc::new(Text::new(&t.fg("text", description), 1.0, 0.0)),
            ],
        );
        self
    }

    /// `updateList()`: at most 10 rows, centered on the selection.
    fn list(&self) -> Vec<ComponentRef> {
        let t = theme::theme();
        let (selected, count) = (self.selected.get(), self.options.len());
        let start = (selected as i64 - 5).min(count as i64 - 10).max(0) as usize;
        let end = (start + 10).min(count);
        let mut rows: Vec<ComponentRef> = (start..end)
            .map(|i| {
                let text = if i == selected {
                    t.fg("accent", "→ ") + &t.fg("accent", &self.options[i])
                } else {
                    format!("  {}", t.fg("text", &self.options[i]))
                };
                Rc::new(Text::new(&text, 1.0, 0.0)) as ComponentRef
            })
            .collect();
        if start > 0 || end < count {
            let info = t.fg("muted", &format!("  ({}/{count})", selected + 1));
            rows.push(Rc::new(Text::new(&info, 0.0, 0.0)));
        }
        rows
    }
}

impl Component for ExtensionSelector {
    fn render(&self, width: f64) -> Vec<String> {
        self.children()
            .iter()
            .flat_map(|c| c.render(width))
            .collect()
    }

    fn accepts_input(&self) -> bool {
        true
    }

    fn handle_input(&self, data: &[u16]) {
        let key = String::from_utf16_lossy(data);
        let selected = self.selected.get();
        if key_matches(&key, "app.tools.expand") {
            (self.on_toggle_tools_expanded)();
        } else if key_matches(&key, "tui.select.up") || key == "k" {
            self.selected.set(selected.saturating_sub(1));
        } else if key_matches(&key, "tui.select.down") || key == "j" {
            self.selected
                .set((selected + 1).min(self.options.len().saturating_sub(1)));
        } else if key_matches(&key, "tui.select.confirm") || key == "\n" {
            if let Some(option) = self.options.get(selected) {
                (self.on_select)(option.clone());
            }
        } else if key_matches(&key, "tui.select.cancel") {
            (self.on_cancel)();
        }
    }

    fn invalidate(&self) {
        for child in self.header.iter().chain(&self.footer) {
            child.invalidate();
        }
    }

    fn children(&self) -> Vec<ComponentRef> {
        (self.header.iter().cloned())
            .chain(self.list())
            .chain(self.footer.iter().cloned())
            .collect()
    }
}

/// `ExtensionEditorComponent` (`components/extension-editor.ts`): a multi-line editor under a title and an optional
/// description; Enter submits, Escape cancels.
/// shortcut: the external editor key does nothing, as in the main editor, so its status line never shows.
pub struct ExtensionEditor {
    children: Vec<ComponentRef>,
    editor: Rc<CustomEditor>,
    on_cancel: Rc<dyn Fn()>,
}

impl ExtensionEditor {
    pub fn new(
        ui: TuiRef,
        title: &str,
        prefill: Option<&str>,
        description: Option<&str>,
        on_submit: Pick,
        on_cancel: Rc<dyn Fn()>,
    ) -> Self {
        let t = theme::theme();
        let editor = CustomEditor::new(ui, 0.0, 5.0);
        if let Some(prefill) = prefill.filter(|p| !p.is_empty()) {
            editor.set_text(prefill);
        }
        *editor.on_submit.borrow_mut() = Some(on_submit);
        let mut children: Vec<ComponentRef> = vec![
            Rc::new(DynamicBorder("border")),
            Rc::new(Spacer::new(1.0)),
            Rc::new(Text::new(&t.fg("accent", title), 1.0, 0.0)),
        ];
        if let Some(description) = description {
            children.push(Rc::new(Spacer::new(1.0)));
            children.push(Rc::new(Text::new(&t.fg("text", description), 1.0, 0.0)));
        }
        let hint = key_hint("tui.input.submit", "submit")
            + "  "
            + &key_hint("tui.input.newLine", "newline")
            + "  "
            + &key_hint("tui.select.cancel", "cancel")
            + "  "
            + &key_hint("app.editor.external", "external editor");
        children.extend([
            Rc::new(Spacer::new(1.0)) as ComponentRef,
            editor.clone(),
            Rc::new(Spacer::new(1.0)),
            Rc::new(Text::new(&hint, 1.0, 0.0)),
            Rc::new(Spacer::new(1.0)),
            Rc::new(DynamicBorder("border")),
        ]);
        ExtensionEditor {
            children,
            editor,
            on_cancel,
        }
    }
}

impl Component for ExtensionEditor {
    fn render(&self, width: f64) -> Vec<String> {
        self.children.iter().flat_map(|c| c.render(width)).collect()
    }

    fn accepts_input(&self) -> bool {
        true
    }

    fn set_focused(&self, focused: bool) {
        self.editor.set_focused(focused);
    }

    fn handle_input(&self, data: &[u16]) {
        let key = String::from_utf16_lossy(data);
        if key_matches(&key, "tui.select.cancel") {
            (self.on_cancel)();
        } else if !key_matches(&key, "app.editor.external") {
            self.editor.handle_input(data);
        }
    }

    fn invalidate(&self) {
        for child in &self.children {
            child.invalidate();
        }
    }

    fn children(&self) -> Vec<ComponentRef> {
        self.children.clone()
    }
}

/// `BorderedLoader(tui, theme, message)`, cancellable: a spinner between borders; Escape (`tui.select.cancel`) calls
/// `on_abort` (`CancellableLoader`'s signal).
pub struct BorderedLoader {
    children: Vec<ComponentRef>,
    loader: Rc<Loader>,
    on_abort: Rc<dyn Fn()>,
}

impl BorderedLoader {
    pub fn new(ui: TuiRef, message: &str, on_abort: Rc<dyn Fn()>) -> Self {
        let loader = Rc::new(Loader::new(
            Some(ui),
            |s| theme::theme().fg("accent", s),
            |s| theme::theme().fg("muted", s),
            message,
        ));
        let children: Vec<ComponentRef> = vec![
            Rc::new(DynamicBorder("border")),
            loader.clone(),
            Rc::new(Spacer::new(1.0)),
            Rc::new(Text::new(
                &key_hint("tui.select.cancel", "cancel"),
                1.0,
                0.0,
            )),
            Rc::new(Spacer::new(1.0)),
            Rc::new(DynamicBorder("border")),
        ];
        BorderedLoader {
            children,
            loader,
            on_abort,
        }
    }

    /// `dispose()`: the spinner stops.
    pub fn dispose(&self) {
        self.loader.stop();
    }
}

impl Component for BorderedLoader {
    fn render(&self, width: f64) -> Vec<String> {
        self.children.iter().flat_map(|c| c.render(width)).collect()
    }

    fn accepts_input(&self) -> bool {
        true
    }

    fn handle_input(&self, data: &[u16]) {
        if key_matches(&String::from_utf16_lossy(data), "tui.select.cancel") {
            (self.on_abort)();
        }
    }

    fn invalidate(&self) {
        for child in &self.children {
            child.invalidate();
        }
    }
    fn children(&self) -> Vec<ComponentRef> {
        self.children.clone()
    }
}

/// `getModelSearchText(item)`: the `/model` argument completions' search text.
pub fn model_search_text(model: &Model) -> String {
    let (id, provider) = (&model.id, &model.provider);
    let name = model
        .name
        .as_ref()
        .map_or(String::new(), |n| format!(" {n}"));
    format!("{id} {provider} {provider}/{id} {provider} {id}{name}")
}

/// `getModelSelectorSearchText(item)`: the provider leads, so `provider/id` queries rank first.
fn model_selector_search_text(model: &Model) -> String {
    let (id, provider) = (&model.id, &model.provider);
    let name = model
        .name
        .as_ref()
        .map_or(String::new(), |n| format!(" {n}"));
    format!("{provider} {provider}/{id} {provider} {id}{name}")
}

/// `getDistinctModelName(item)`: the name, unless its words only restate the id.
fn distinct_model_name(model: &Model) -> Option<&str> {
    let name = model
        .name
        .as_deref()?
        .trim_matches(tui_rs::utils::is_js_space);
    // splitModelLabel: lowercase words of letters and numbers (`/[^\p{L}\p{N}]+/u`).
    let words = |s: &str| -> Vec<String> {
        s.to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .map(String::from)
            .collect()
    };
    let id_words = words(&model.id);
    let compact_id = id_words.concat();
    // A single-character word must match a whole id token.
    let covered = |w: &String| {
        id_words.contains(w) || (w.chars().count() > 1 && compact_id.contains(w.as_str()))
    };
    (!name.is_empty() && !words(name).iter().all(covered)).then_some(name)
}

fn same_model(a: &Model, b: &(String, String)) -> bool {
    a.provider == b.0 && a.id == b.1
}

/// Max models visible.
const MAX_VISIBLE_MODELS: usize = 10;

/// `ModelSelectorComponent` over the available models: the current model first, then the default, then by provider.
/// With scoped models (`/scoped-models`) it opens on them, in their order, and Tab switches to all.
/// shortcut: no catalog refresh: this port runs only with an empty catalog store, so the list is what an offline
/// refresh finds and the status says the catalogs were refreshed.
pub struct ModelSelector {
    this: std::rc::Weak<ModelSelector>,
    header: Vec<ComponentRef>,
    footer: Vec<ComponentRef>,
    search: Rc<Field>,
    /// All models (sorted), then the scoped ones; `scope` indexes the shown list.
    lists: [Vec<Model>; 2],
    scope: Cell<usize>,
    scope_text: Rc<Text>,
    filtered: RefCell<Vec<usize>>,
    selected: Cell<usize>,
    current: (String, String),
    default: Option<(String, String)>,
    /// The model, and whether to save it as the default (Ctrl+S).
    on_select: PickModel,
    on_cancel: Rc<dyn Fn()>,
}

impl ModelSelector {
    pub fn new(
        mut models: Vec<Model>,
        scoped: Vec<Model>,
        current: (String, String),
        default: Option<(String, String)>,
        initial_search: Option<&str>,
        on_select: PickModel,
        on_cancel: Rc<dyn Fn()>,
    ) -> Rc<ModelSelector> {
        let t = theme::theme();
        let is_default = |m: &Model| default.as_ref().is_some_and(|d| same_model(m, d));
        // sortModels: current first, default second, then by provider (a stable sort).
        models.sort_by(|a, b| {
            let rank = |m: &Model| (!same_model(m, &current), !is_default(m));
            let by_provider =
                super::super::config::collate::locale_compare(&a.provider, &b.provider)
                    .unwrap_or(a.provider.cmp(&b.provider));
            rank(a).cmp(&rank(b)).then(by_provider)
        });
        let search = Field::new();
        let hint = "Only showing models from configured providers. Use /login to add providers.";
        let scope = usize::from(!scoped.is_empty());
        let scope_text = Rc::new(Text::new(&scope_line(scope), 0.0, 0.0));
        let mut header: Vec<ComponentRef> =
            vec![Rc::new(DynamicBorder("border")), Rc::new(Spacer::new(1.0))];
        if scoped.is_empty() {
            header.push(Rc::new(Text::new(&t.fg("warning", hint), 0.0, 0.0)));
        } else {
            let tab = key_hint("tui.input.tab", "scope") + &t.fg("muted", " (all/scoped)");
            header.push(scope_text.clone());
            header.push(Rc::new(Text::new(&tab, 0.0, 0.0)));
        }
        header.extend([
            Rc::new(Spacer::new(1.0)) as ComponentRef,
            search.clone(),
            Rc::new(Spacer::new(1.0)),
        ]);
        let keys = format!(
            "  {} to select · {} to set as default · {} to cancel",
            key_display_text("tui.select.confirm"),
            key_display_text("app.models.save"),
            key_display_text("tui.select.cancel")
        );
        let footer: Vec<ComponentRef> = vec![
            Rc::new(Spacer::new(1.0)),
            Rc::new(Text::new(&t.fg("dim", &keys), 0.0, 0.0)),
            Rc::new(DynamicBorder("border")),
        ];
        let lists = [models, scoped];
        let selected = lists[scope]
            .iter()
            .position(|m| same_model(m, &current))
            .unwrap_or(0);
        let selector = Rc::new_cyclic(|this| ModelSelector {
            this: this.clone(),
            header,
            footer,
            search,
            filtered: RefCell::new((0..lists[scope].len()).collect()),
            lists,
            scope: Cell::new(scope),
            scope_text,
            selected: Cell::new(selected),
            current,
            default,
            on_select,
            on_cancel,
        });
        if let Some(query) = initial_search.filter(|q| !q.is_empty()) {
            selector.search.set_value(query);
            selector.filter(query);
        }
        let weak = selector.this.clone();
        *selector.search.on_submit.borrow_mut() = Some(Rc::new(move |_| {
            if let Some(s) = weak.upgrade() {
                s.select(false);
            }
        }));
        selector
    }

    fn models(&self) -> &[Model] {
        &self.lists[self.scope.get()]
    }

    /// `setScope(scope)`: the current model selected in the other list, and the search applied to it.
    fn toggle_scope(&self) {
        let scope = 1 - self.scope.get();
        self.scope.set(scope);
        let current = self
            .models()
            .iter()
            .position(|m| same_model(m, &self.current));
        self.selected.set(current.unwrap_or(0));
        self.filter(&self.search.get_value());
        self.scope_text.set_text(&scope_line(scope));
    }

    fn is_default(&self, model: &Model) -> bool {
        self.default.as_ref().is_some_and(|d| same_model(model, d))
    }

    fn select(&self, persist: bool) {
        let index = self.filtered.borrow().get(self.selected.get()).copied();
        if let Some(i) = index {
            (self.on_select)(&self.models()[i], persist);
        }
    }

    /// `filterModels(query)`: a "default" prefix lists the default model first.
    fn filter(&self, query: &str) {
        let filtered: Vec<usize> = if query.is_empty() {
            (0..self.models().len()).collect()
        } else {
            let texts: Vec<String> = (self.models().iter())
                .map(|m| {
                    let default = if self.is_default(m) { " default" } else { "" };
                    model_selector_search_text(m) + default
                })
                .collect();
            let matched =
                fuzzy_filter(&texts.iter().map(String::as_str).collect::<Vec<_>>(), query);
            let normalized = query
                .trim_matches(tui_rs::utils::is_js_space)
                .to_lowercase();
            if !normalized.is_empty() && "default".starts_with(&normalized) {
                let defaults =
                    (0..self.models().len()).filter(|&i| self.is_default(&self.models()[i]));
                let rest = matched
                    .into_iter()
                    .filter(|&i| !self.is_default(&self.models()[i]));
                defaults.chain(rest).collect()
            } else {
                matched
            }
        };
        let last = filtered.len().saturating_sub(1);
        self.selected.set(if query.is_empty() {
            self.selected.get().min(last)
        } else {
            0
        });
        *self.filtered.borrow_mut() = filtered;
    }

    /// `updateList()`.
    fn list(&self) -> Vec<ComponentRef> {
        let t = theme::theme();
        let filtered = self.filtered.borrow();
        let (selected, count) = (self.selected.get(), filtered.len());
        let start = (selected as i64 - (MAX_VISIBLE_MODELS / 2) as i64)
            .min(count as i64 - MAX_VISIBLE_MODELS as i64)
            .max(0) as usize;
        let end = (start + MAX_VISIBLE_MODELS).min(count);
        let text = |line: String| Rc::new(Text::new(&line, 0.0, 0.0)) as ComponentRef;
        let mut rows: Vec<ComponentRef> = (start..end)
            .map(|i| {
                let model = &self.models()[filtered[i]];
                let is_selected = i == selected;
                let cursor = if is_selected {
                    t.fg("accent", "→ ")
                } else {
                    "  ".into()
                };
                let current = if same_model(model, &self.current) {
                    t.fg("accent", "✓ ")
                } else {
                    "  ".into()
                };
                let id = if is_selected {
                    t.fg("accent", &model.id)
                } else {
                    model.id.clone()
                };
                let name = distinct_model_name(model)
                    .map_or(String::new(), |n| t.fg("muted", &format!(" ({n})")));
                let provider = t.fg("muted", &format!("[{}]", model.provider));
                let default = if self.is_default(model) {
                    t.fg("muted", " · default")
                } else {
                    String::new()
                };
                text(format!("{cursor}{current}{id}{name} {provider}{default}"))
            })
            .collect();
        if start > 0 || end < count {
            rows.push(text(
                t.fg("muted", &format!("  ({}/{count})", selected + 1)),
            ));
        }
        match filtered.get(selected) {
            None => rows.push(text(t.fg("muted", "  No matching models"))),
            Some(&i) => {
                let name = self.models()[i].name.as_deref().unwrap_or("");
                rows.push(Rc::new(Spacer::new(1.0)));
                rows.push(text(t.fg("muted", &format!("  Model Name: {name}"))));
            }
        }
        rows.push(Rc::new(Spacer::new(1.0)));
        rows.push(text(t.fg("success", "  Model catalogs refreshed.")));
        rows
    }
}

impl Component for ModelSelector {
    fn render(&self, width: f64) -> Vec<String> {
        self.children()
            .iter()
            .flat_map(|c| c.render(width))
            .collect()
    }

    fn accepts_input(&self) -> bool {
        true
    }

    fn captures_viewport_input(&self) -> bool {
        true
    }

    fn handle_input(&self, data: &[u16]) {
        let key = String::from_utf16_lossy(data);
        let (selected, count) = (self.selected.get(), self.filtered.borrow().len());
        let last = count.saturating_sub(1);
        let page = |direction: i64| {
            (selected as i64 + direction * MAX_VISIBLE_MODELS as i64).clamp(0, last as i64) as usize
        };
        let moved = if key_matches(&key, "tui.input.tab") {
            if !self.lists[1].is_empty() {
                self.toggle_scope();
            }
            return;
        } else if key_matches(&key, "tui.select.up") {
            Some(if selected == 0 { last } else { selected - 1 })
        } else if key_matches(&key, "tui.select.down") {
            Some(if selected == last { 0 } else { selected + 1 })
        } else if key_matches(&key, "tui.select.pageUp") {
            Some(page(-1))
        } else if key_matches(&key, "tui.select.pageDown") {
            Some(page(1))
        } else {
            None
        };
        if let Some(index) = moved {
            if count > 0 {
                self.selected.set(index);
            }
        } else if key_matches(&key, "tui.select.confirm") {
            self.select(false);
        } else if key_matches(&key, "tui.select.cancel") {
            (self.on_cancel)();
        } else if key_matches(&key, "app.models.save") {
            self.select(true);
        } else {
            // Cursor keys leave the query as it is and must not move the selection.
            let previous = self.search.get_value();
            self.search.handle_input(data);
            let query = self.search.get_value();
            if query != previous {
                self.filter(&query);
            }
        }
    }

    fn invalidate(&self) {
        self.scope_text.set_text(&scope_line(self.scope.get()));
        for child in self.header.iter().chain(&self.footer) {
            child.invalidate();
        }
    }

    fn set_focused(&self, focused: bool) {
        self.search.set_focused(focused);
    }

    fn children(&self) -> Vec<ComponentRef> {
        (self.header.iter().cloned())
            .chain(self.list())
            .chain(self.footer.iter().cloned())
            .collect()
    }
}

/// `getScopeText()`: the shown list of the model picker (0 all, 1 scoped) in the accent colour.
fn scope_line(scope: usize) -> String {
    let t = theme::theme();
    let (all, scoped) = if scope == 0 {
        ("accent", "muted")
    } else {
        ("muted", "accent")
    };
    t.fg("muted", "Scope: ") + &t.fg(all, "all") + &t.fg("muted", " | ") + &t.fg(scoped, "scoped")
}

/// The enabled models of `/scoped-models` as `provider/id`, in order; `None` enables all.
pub type EnabledIds = Option<Vec<String>>;

/// `normalizeEnabled(result, allIds)`: an explicit list that covers every model is all of them.
fn normalize_enabled(result: Vec<String>, all: &[String]) -> EnabledIds {
    (result.len() != all.len() || !result.iter().all(|id| all.contains(id))).then_some(result)
}

/// `toggle(enabledIds, allIds, id)`.
fn toggle_enabled(enabled: &EnabledIds, all: &[String], id: &str) -> EnabledIds {
    let Some(list) = enabled else {
        return Some(all.iter().filter(|m| *m != id).cloned().collect());
    };
    if list.iter().any(|m| m == id) {
        return Some(list.iter().filter(|m| *m != id).cloned().collect());
    }
    normalize_enabled([&list[..], &[id.to_string()]].concat(), all)
}

/// `enableAll(enabledIds, allIds, targetIds)`.
fn enable_all(enabled: &EnabledIds, all: &[String], targets: Option<&[String]>) -> EnabledIds {
    let mut result = enabled.clone()?;
    for id in targets.unwrap_or(all) {
        if !result.contains(id) {
            result.push(id.clone());
        }
    }
    normalize_enabled(result, all)
}

/// `clearAll(enabledIds, allIds, targetIds)`.
fn clear_all(enabled: &EnabledIds, all: &[String], targets: Option<&[String]>) -> EnabledIds {
    Some(match (enabled, targets) {
        (None, Some(targets)) => all
            .iter()
            .filter(|id| !targets.contains(id))
            .cloned()
            .collect(),
        (None, None) => Vec::new(),
        (Some(list), Some(targets)) => list
            .iter()
            .filter(|id| !targets.contains(id))
            .cloned()
            .collect(),
        (Some(_), None) => Vec::new(),
    })
}

/// `getSortedIds(enabledIds, allIds)`: the enabled models in order, then the rest.
fn sorted_ids(enabled: &EnabledIds, all: &[String]) -> Vec<String> {
    match enabled {
        None => all.to_vec(),
        Some(list) => (list.iter().cloned())
            .chain(all.iter().filter(|id| !list.contains(id)).cloned())
            .collect(),
    }
}

/// Max models visible in `/scoped-models`.
const MAX_VISIBLE_SCOPED: usize = 8;

/// `ScopedModelsSelectorComponent`: which models Ctrl+P cycles through, for the session until Ctrl+S saves them.
/// shortcut: every listed model is available (no `[unavailable]` rows: startup declines `enabledModels` patterns),
/// and no catalog refresh, as in [`ModelSelector`].
pub struct ScopedModelsSelector {
    header: Vec<ComponentRef>,
    footer_text: Rc<Text>,
    search: Rc<Field>,
    models: Vec<Model>,
    all: Vec<String>,
    enabled: RefCell<EnabledIds>,
    /// The listed `provider/id`s.
    items: RefCell<Vec<String>>,
    selected: Cell<usize>,
    dirty: Cell<bool>,
    on_change: Rc<dyn Fn(EnabledIds)>,
    on_persist: Rc<dyn Fn(EnabledIds)>,
    on_cancel: Rc<dyn Fn()>,
}

impl ScopedModelsSelector {
    pub fn new(
        models: Vec<Model>,
        enabled: EnabledIds,
        on_change: Rc<dyn Fn(EnabledIds)>,
        on_persist: Rc<dyn Fn(EnabledIds)>,
        on_cancel: Rc<dyn Fn()>,
    ) -> Rc<ScopedModelsSelector> {
        let t = theme::theme();
        let search = Field::new();
        let save = key_display_text("app.models.save");
        let header: Vec<ComponentRef> = vec![
            Rc::new(DynamicBorder("border")),
            Rc::new(Spacer::new(1.0)),
            Rc::new(Text::new(
                &t.fg("accent", &t.bold("Model Configuration")),
                0.0,
                0.0,
            )),
            Rc::new(Text::new(
                &t.fg(
                    "muted",
                    &format!("Session-only. {save} to save to settings."),
                ),
                0.0,
                0.0,
            )),
            Rc::new(Spacer::new(1.0)),
            search.clone(),
            Rc::new(Spacer::new(1.0)),
        ];
        let all: Vec<String> = (models.iter())
            .map(|m| format!("{}/{}", m.provider, m.id))
            .collect();
        let selector = Rc::new(ScopedModelsSelector {
            header,
            footer_text: Rc::new(Text::new("", 0.0, 0.0)),
            search,
            items: RefCell::new(sorted_ids(&enabled, &all)),
            models,
            all,
            enabled: RefCell::new(enabled),
            selected: Cell::new(0),
            dirty: Cell::new(false),
            on_change,
            on_persist,
            on_cancel,
        });
        selector.footer_text.set_text(&selector.footer());
        selector
    }

    fn model(&self, id: &str) -> Option<&Model> {
        (self.all.iter().position(|m| m == id)).map(|i| &self.models[i])
    }

    /// `getFooterText()`.
    fn footer(&self) -> String {
        let t = theme::theme();
        let count = match &*self.enabled.borrow() {
            None => "all enabled".to_string(),
            Some(list) => format!("{}/{} enabled", list.len(), self.all.len()),
        };
        let parts = [
            format!("{} toggle", key_display_text("tui.select.confirm")),
            format!("{} all", key_display_text("app.models.enableAll")),
            format!("{} clear", key_display_text("app.models.clearAll")),
            format!("{} provider", key_display_text("app.models.toggleProvider")),
            format!(
                "{}/{} reorder",
                key_display_text("app.models.reorderUp"),
                key_display_text("app.models.reorderDown")
            ),
            format!("{} save", key_display_text("app.models.save")),
            count,
        ];
        if self.dirty.get() {
            t.fg("dim", &format!("  {} ", parts.join(" · "))) + &t.fg("warning", "(unsaved)")
        } else {
            t.fg("dim", &format!("  {}", parts.join(" · ")))
        }
    }

    /// `refresh()`: the list sorted and filtered again, the selection kept in range.
    fn refresh(&self) {
        let query = self.search.get_value();
        let items = sorted_ids(&self.enabled.borrow(), &self.all);
        let items = if query.is_empty() {
            items
        } else {
            let texts: Vec<String> = (items.iter())
                .map(|id| self.model(id).map_or(id.clone(), model_search_text))
                .collect();
            let matched = fuzzy_filter(
                &texts.iter().map(String::as_str).collect::<Vec<_>>(),
                &query,
            );
            matched.into_iter().map(|i| items[i].clone()).collect()
        };
        self.selected
            .set(self.selected.get().min(items.len().saturating_sub(1)));
        *self.items.borrow_mut() = items;
        self.footer_text.set_text(&self.footer());
    }

    /// A change to the enabled models: marked unsaved, listed again, and given to the session.
    fn change(&self, enabled: EnabledIds) {
        *self.enabled.borrow_mut() = enabled.clone();
        self.dirty.set(true);
        self.refresh();
        (self.on_change)(enabled);
    }

    /// The listed ids when a search is active (`enableAll`/`clearAll` then act on them only).
    fn targets(&self) -> Option<Vec<String>> {
        (!self.search.get_value().is_empty()).then(|| self.items.borrow().clone())
    }

    /// `updateList()`.
    fn list(&self) -> Vec<ComponentRef> {
        let t = theme::theme();
        let items = self.items.borrow();
        let enabled = self.enabled.borrow();
        let (selected, count) = (self.selected.get(), items.len());
        let text = |line: String| Rc::new(Text::new(&line, 0.0, 0.0)) as ComponentRef;
        if count == 0 {
            return vec![text(t.fg("muted", "  No matching models"))];
        }
        let start = (selected as i64 - (MAX_VISIBLE_SCOPED / 2) as i64)
            .min(count as i64 - MAX_VISIBLE_SCOPED as i64)
            .max(0) as usize;
        let end = (start + MAX_VISIBLE_SCOPED).min(count);
        let mut rows: Vec<ComponentRef> = (start..end)
            .map(|i| {
                let id = &items[i];
                let model = self.model(id);
                let is_selected = i == selected;
                let prefix = if is_selected {
                    t.fg("accent", "→ ")
                } else {
                    "  ".into()
                };
                let shown = model.map_or(id.as_str(), |m| m.id.as_str());
                let shown = if is_selected {
                    t.fg("accent", shown)
                } else {
                    shown.to_string()
                };
                let name = (model.and_then(distinct_model_name))
                    .map_or(String::new(), |n| t.fg("muted", &format!(" ({n})")));
                let provider = model.map_or(String::new(), |m| m.provider.clone());
                let badge = t.fg("muted", &format!(" [{provider}]"));
                let on = enabled.as_ref().is_none_or(|list| list.contains(id));
                let status = if on {
                    t.fg("accent", "✓ ")
                } else {
                    "  ".into()
                };
                text(format!("{prefix}{status}{shown}{name}{badge}"))
            })
            .collect();
        if start > 0 || end < count {
            rows.push(text(
                t.fg("muted", &format!("  ({}/{count})", selected + 1)),
            ));
        }
        let name = self
            .model(&items[selected])
            .and_then(|m| m.name.clone())
            .unwrap_or_default();
        rows.push(Rc::new(Spacer::new(1.0)));
        rows.push(text(t.fg("muted", &format!("  Model Name: {name}"))));
        rows
    }
}

impl Component for ScopedModelsSelector {
    fn render(&self, width: f64) -> Vec<String> {
        self.children()
            .iter()
            .flat_map(|c| c.render(width))
            .collect()
    }

    fn accepts_input(&self) -> bool {
        true
    }

    fn captures_viewport_input(&self) -> bool {
        true
    }

    fn handle_input(&self, data: &[u16]) {
        let key = String::from_utf16_lossy(data);
        let (selected, count) = (self.selected.get(), self.items.borrow().len());
        let last = count.saturating_sub(1);
        let page = |direction: i64| {
            (selected as i64 + direction * MAX_VISIBLE_SCOPED as i64).clamp(0, last as i64) as usize
        };
        let moved = if key_matches(&key, "tui.select.up") {
            Some(if selected == 0 { last } else { selected - 1 })
        } else if key_matches(&key, "tui.select.down") {
            Some(if selected == last { 0 } else { selected + 1 })
        } else if key_matches(&key, "tui.select.pageUp") {
            Some(page(-1))
        } else if key_matches(&key, "tui.select.pageDown") {
            Some(page(1))
        } else {
            None
        };
        if let Some(index) = moved {
            if count > 0 {
                self.selected.set(index);
            }
            return;
        }
        let item = self.items.borrow().get(selected).cloned();
        let enabled = self.enabled.borrow().clone();
        let up = key_matches(&key, "app.models.reorderUp");
        if up || key_matches(&key, "app.models.reorderDown") {
            // Only an enabled model of an explicit list moves, and only within it.
            let (Some(item), Some(mut list)) = (item, enabled) else {
                return;
            };
            let Some(index) = list.iter().position(|m| *m == item) else {
                return;
            };
            let Some(next) = (if up {
                index.checked_sub(1)
            } else {
                Some(index + 1)
            }) else {
                return;
            };
            if next < list.len() {
                list.swap(index, next);
                self.selected
                    .set(if up { selected - 1 } else { selected + 1 });
                self.change(Some(list));
            }
        } else if key_matches(&key, "tui.select.confirm") {
            if let Some(item) = item {
                self.change(toggle_enabled(&enabled, &self.all, &item));
            }
        } else if key_matches(&key, "app.models.enableAll") {
            self.change(enable_all(&enabled, &self.all, self.targets().as_deref()));
        } else if key_matches(&key, "app.models.clearAll") {
            self.change(clear_all(&enabled, &self.all, self.targets().as_deref()));
        } else if key_matches(&key, "app.models.toggleProvider") {
            let Some(provider) = item.and_then(|i| self.model(&i).map(|m| m.provider.clone()))
            else {
                return;
            };
            let ids: Vec<String> = (self.all.iter())
                .filter(|id| self.model(id).is_some_and(|m| m.provider == provider))
                .cloned()
                .collect();
            let all_on = ids
                .iter()
                .all(|id| enabled.as_ref().is_none_or(|l| l.contains(id)));
            self.change(if all_on {
                clear_all(&enabled, &self.all, Some(&ids))
            } else {
                enable_all(&enabled, &self.all, Some(&ids))
            });
        } else if key_matches(&key, "app.models.save") {
            (self.on_persist)(enabled);
            self.dirty.set(false);
            self.footer_text.set_text(&self.footer());
        } else if tui_rs::keys::matches_key(&key, "ctrl+c") {
            if self.search.get_value().is_empty() {
                (self.on_cancel)();
            } else {
                self.search.set_value("");
                self.refresh();
            }
        } else if tui_rs::keys::matches_key(&key, "escape") {
            (self.on_cancel)();
        } else {
            // A new query moves the selection to the top row; cursor keys leave the query and the selection.
            let previous = self.search.get_value();
            self.search.handle_input(data);
            let query = self.search.get_value();
            if query != previous {
                if !query.is_empty() {
                    self.selected.set(0);
                }
                self.refresh();
            }
        }
    }

    fn invalidate(&self) {
        for child in &self.header {
            child.invalidate();
        }
        self.footer_text.invalidate();
    }

    fn set_focused(&self, focused: bool) {
        self.search.set_focused(focused);
    }

    fn children(&self) -> Vec<ComponentRef> {
        let t = theme::theme();
        let status = t.fg("success", "  Model catalogs refreshed.");
        (self.header.iter().cloned())
            .chain(self.list())
            .chain([
                Rc::new(Spacer::new(1.0)) as ComponentRef,
                Rc::new(Text::new(&status, 0.0, 0.0)),
                self.footer_text.clone(),
                Rc::new(DynamicBorder("border")),
            ])
            .collect()
    }
}

/// A `SettingItem`: `values` cycle on Enter or Space; an item without them opens a submenu in the original.
pub struct SettingItem {
    pub id: &'static str,
    pub label: &'static str,
    pub description: String,
    pub current: String,
    pub values: Vec<String>,
}

/// Rows of the settings list at once.
const SETTINGS_MAX_VISIBLE: usize = 10;

/// `SettingsSelectorComponent`: pi-tui's `SettingsList` (search on, 10 rows) between borders. `on_change(id, value)`
/// returns false to keep the old value (a change this port does not apply).
/// shortcut: no submenus (warnings, notices, per-model thinking levels, theme): activating one calls `on_change`
/// with an empty value, which says so.
pub struct SettingsView {
    items: RefCell<Vec<SettingItem>>,
    search: Rc<Field>,
    filtered: RefCell<Vec<usize>>,
    selected: Cell<usize>,
    on_change: ChangeSetting,
    on_cancel: Rc<dyn Fn()>,
}

impl SettingsView {
    pub fn new(items: Vec<SettingItem>, on_change: ChangeSetting, on_cancel: Rc<dyn Fn()>) -> Self {
        SettingsView {
            filtered: RefCell::new((0..items.len()).collect()),
            items: RefCell::new(items),
            search: Field::new(),
            selected: Cell::new(0),
            on_change,
            on_cancel,
        }
    }

    /// `updateValue(id, value)`.
    pub fn update_value(&self, id: &str, value: &str) {
        if let Some(item) = self.items.borrow_mut().iter_mut().find(|i| i.id == id) {
            item.current = value.to_string();
        }
    }

    /// `activateItem()`: the next value, kept when `on_change` takes it.
    fn activate(&self) {
        let Some(&index) = self.filtered.borrow().get(self.selected.get()) else {
            return;
        };
        let (id, next) = {
            let items = self.items.borrow();
            let item = &items[index];
            let next = (item.values.iter().position(|v| *v == item.current))
                .map_or(0, |i| (i + 1) % item.values.len().max(1));
            (item.id, item.values.get(next).cloned().unwrap_or_default())
        };
        if (self.on_change)(id, &next) && !next.is_empty() {
            self.update_value(id, &next);
        }
    }

    /// `renderMainList(width)`.
    fn list(&self, width: f64) -> Vec<String> {
        let t = theme::theme();
        let width_of = tui_rs::utils::width_of;
        let truncate = |text: &str, max: f64, ellipsis: &str| {
            tui_rs::utils::truncate_to_width(text.into(), max, Some(ellipsis.into()), None)
                .unwrap_or_default()
        };
        let mut lines = self.search.render(width);
        lines.push(String::new());
        let items = self.items.borrow();
        let filtered = self.filtered.borrow();
        if filtered.is_empty() {
            lines.push(truncate(
                &t.fg("dim", "  No matching settings"),
                width,
                "...",
            ));
        } else {
            let (selected, count) = (self.selected.get(), filtered.len());
            let start = (selected as i64 - (SETTINGS_MAX_VISIBLE / 2) as i64)
                .min(count as i64 - SETTINGS_MAX_VISIBLE as i64)
                .max(0) as usize;
            let end = (start + SETTINGS_MAX_VISIBLE).min(count);
            let max_label = items
                .iter()
                .map(|i| width_of(i.label))
                .fold(0.0, f64::max)
                .min(36.0);
            for (i, &index) in filtered.iter().enumerate().take(end).skip(start) {
                let item = &items[index];
                let is_selected = i == selected;
                let prefix = if is_selected {
                    t.fg("accent", "→ ")
                } else {
                    "  ".into()
                };
                let padded = format!(
                    "{}{}",
                    item.label,
                    " ".repeat((max_label - width_of(item.label)).max(0.0) as usize)
                );
                let label = if is_selected {
                    t.fg("accent", &padded)
                } else {
                    padded
                };
                let value_max = width - (width_of(&prefix) + max_label + 2.0) - 2.0;
                let value = truncate(&item.current, value_max, "");
                let value = t.fg(if is_selected { "accent" } else { "muted" }, &value);
                lines.push(truncate(&format!("{prefix}{label}  {value}"), width, "..."));
            }
            if start > 0 || end < count {
                let scroll = format!("  ({}/{count})", selected + 1);
                lines.push(t.fg("dim", &truncate(&scroll, width - 2.0, "")));
            }
            let description = &items[filtered[selected]].description;
            if !description.is_empty() {
                lines.push(String::new());
                let wrapped = tui_rs::utils::wrap_text_with_ansi(description.clone(), width - 4.0);
                for line in wrapped.unwrap_or_default() {
                    lines.push(t.fg("dim", &format!("  {line}")));
                }
            }
        }
        // addHintLine: the confirm keys and Space, then the cancel keys.
        let keys = |id: &str| tui_rs::editor::default_keys(id).join("/");
        let hint = format!(
            "  Type to search · {}/space to change · {} to cancel",
            keys("tui.select.confirm"),
            keys("tui.select.cancel")
        );
        lines.push(String::new());
        lines.push(truncate(&t.fg("dim", &hint), width, "..."));
        lines
    }
}

// Not `Focusable` (a plain `Container`): its search field never shows the cursor.
impl Component for SettingsView {
    fn render(&self, width: f64) -> Vec<String> {
        let border = DynamicBorder("border");
        let mut lines = border.render(width);
        lines.extend(self.list(width));
        lines.extend(border.render(width));
        lines
    }

    fn accepts_input(&self) -> bool {
        true
    }

    fn captures_viewport_input(&self) -> bool {
        true
    }

    fn handle_input(&self, data: &[u16]) {
        let key = String::from_utf16_lossy(data);
        let (selected, count) = (self.selected.get(), self.filtered.borrow().len());
        let last = count.saturating_sub(1);
        let page = |direction: i64| {
            (selected as i64 + direction * SETTINGS_MAX_VISIBLE as i64).clamp(0, last as i64)
                as usize
        };
        let moved = if key_matches(&key, "tui.select.up") {
            Some(if selected == 0 { last } else { selected - 1 })
        } else if key_matches(&key, "tui.select.down") {
            Some(if selected == last { 0 } else { selected + 1 })
        } else if key_matches(&key, "tui.select.pageUp") {
            Some(page(-1))
        } else if key_matches(&key, "tui.select.pageDown") {
            Some(page(1))
        } else {
            None
        };
        if let Some(index) = moved {
            if count > 0 {
                self.selected.set(index);
            }
        } else if key_matches(&key, "tui.select.confirm")
            || (key == " " && self.search.get_value().is_empty())
        {
            self.activate();
        } else if key_matches(&key, "tui.select.cancel") {
            (self.on_cancel)();
        } else {
            // Cursor keys leave the query as it is and must not move the selection.
            let previous = self.search.get_value();
            self.search.handle_input(data);
            let query = self.search.get_value();
            if query != previous {
                let items = self.items.borrow();
                let labels: Vec<&str> = items.iter().map(|i| i.label).collect();
                *self.filtered.borrow_mut() = fuzzy_filter(&labels, &query);
                self.selected.set(0);
            }
        }
    }
}

/// `AuthSelectorProvider` of a stored credential: its status is always "configured" from a stored credential.
pub struct AuthProvider {
    pub id: String,
    pub name: String,
    /// `"oauth"` or `"api_key"`.
    pub auth_type: String,
}

/// `formatAuthSelectorProviderType(authType, subscription)`: a stored credential's `subscription` is only true for a
/// provider whose OAuth is a subscription, which this port has none of.
fn auth_type_label(auth_type: &str) -> &'static str {
    if auth_type == "api_key" {
        "API key"
    } else {
        "account"
    }
}

/// Max providers visible.
const MAX_VISIBLE_PROVIDERS: usize = 8;

/// `OAuthSelectorComponent` in logout mode: the stored credentials, filtered by the search field as you type.
/// shortcut: no partner marker (" ✦") or brand animation; a partner provider's stored credential makes startup fall
/// back, so neither shows here.
pub struct AuthSelector {
    this: std::rc::Weak<AuthSelector>,
    header: Vec<ComponentRef>,
    footer: Vec<ComponentRef>,
    search: Rc<Field>,
    all: Vec<AuthProvider>,
    filtered: RefCell<Vec<usize>>,
    selected: Cell<usize>,
    show_auth_type_labels: bool,
    on_select: Rc<dyn Fn(&AuthProvider)>,
    on_cancel: Rc<dyn Fn()>,
}

impl AuthSelector {
    pub fn new(
        providers: Vec<AuthProvider>,
        on_select: Rc<dyn Fn(&AuthProvider)>,
        on_cancel: Rc<dyn Fn()>,
    ) -> Rc<AuthSelector> {
        let t = theme::theme();
        let search = Field::new();
        let title = t.fg("accent", &t.bold("Select provider to logout:"));
        let header: Vec<ComponentRef> = vec![
            Rc::new(DynamicBorder("border")),
            Rc::new(Spacer::new(1.0)),
            Rc::new(TruncatedText::new(&title, 1.0, 0.0)),
            Rc::new(Spacer::new(1.0)),
            search.clone(),
            Rc::new(Spacer::new(1.0)),
        ];
        let footer: Vec<ComponentRef> =
            vec![Rc::new(Spacer::new(1.0)), Rc::new(DynamicBorder("border"))];
        let show_auth_type_labels = providers
            .iter()
            .any(|p| p.auth_type != providers[0].auth_type);
        let selector = Rc::new_cyclic(|this| AuthSelector {
            this: this.clone(),
            header,
            footer,
            search,
            filtered: RefCell::new((0..providers.len()).collect()),
            all: providers,
            selected: Cell::new(0),
            show_auth_type_labels,
            on_select,
            on_cancel,
        });
        let weak = selector.this.clone();
        *selector.search.on_submit.borrow_mut() = Some(Rc::new(move |_| {
            if let Some(s) = weak.upgrade() {
                s.select();
            }
        }));
        selector
    }

    fn select(&self) {
        let index = self.filtered.borrow().get(self.selected.get()).copied();
        if let Some(i) = index {
            (self.on_select)(&self.all[i]);
        }
    }

    /// `filterProviders(query)`: a query moves the selection to the top row, so the best match is highlighted.
    fn filter(&self, query: &str) {
        let filtered = if query.is_empty() {
            (0..self.all.len()).collect()
        } else {
            let texts: Vec<String> = (self.all.iter())
                .map(|p| format!("{} {} {} ", p.name, p.id, p.auth_type))
                .collect();
            fuzzy_filter(&texts.iter().map(String::as_str).collect::<Vec<_>>(), query)
        };
        let last = filtered.len().saturating_sub(1);
        self.selected.set(if query.is_empty() {
            self.selected.get().min(last)
        } else {
            0
        });
        *self.filtered.borrow_mut() = filtered;
    }

    /// `updateList()`: a window of rows around the selection.
    fn list(&self) -> Vec<ComponentRef> {
        let t = theme::theme();
        let filtered = self.filtered.borrow();
        let (selected, count) = (self.selected.get(), filtered.len());
        let start = (selected as i64 - (MAX_VISIBLE_PROVIDERS / 2) as i64)
            .min(count as i64 - MAX_VISIBLE_PROVIDERS as i64)
            .max(0) as usize;
        let end = (start + MAX_VISIBLE_PROVIDERS).min(count);
        let row = |line: String| Rc::new(TruncatedText::new(&line, 1.0, 0.0)) as ComponentRef;
        let mut rows: Vec<ComponentRef> = (start..end)
            .map(|i| {
                let provider = &self.all[filtered[i]];
                let status = t.fg("success", " ✓ configured");
                let label = if self.show_auth_type_labels {
                    t.fg(
                        "muted",
                        &format!(" [{}]", auth_type_label(&provider.auth_type)),
                    )
                } else {
                    String::new()
                };
                row(if i == selected {
                    t.fg("accent", "→ ") + &t.fg("accent", &provider.name) + &label + &status
                } else {
                    format!("  {}{label}{status}", t.fg("text", &provider.name))
                })
            })
            .collect();
        if start > 0 || end < count {
            rows.push(row(t.fg("muted", &format!("  ({}/{count})", selected + 1))));
        }
        if count == 0 {
            let message = if self.all.is_empty() {
                "No providers logged in. Use /login first."
            } else {
                "No matching providers"
            };
            rows.push(row(t.fg("muted", &format!("  {message}"))));
        }
        rows
    }
}

impl Component for AuthSelector {
    fn render(&self, width: f64) -> Vec<String> {
        self.children()
            .iter()
            .flat_map(|c| c.render(width))
            .collect()
    }

    fn accepts_input(&self) -> bool {
        true
    }

    fn captures_viewport_input(&self) -> bool {
        true
    }

    fn handle_input(&self, data: &[u16]) {
        let key = String::from_utf16_lossy(data);
        let (selected, count) = (self.selected.get(), self.filtered.borrow().len());
        let last = count.saturating_sub(1) as i64;
        let page = |direction: i64| {
            (selected as i64 + direction * MAX_VISIBLE_PROVIDERS as i64).clamp(0, last) as usize
        };
        let moved = if key_matches(&key, "tui.select.up") {
            Some(selected.saturating_sub(1))
        } else if key_matches(&key, "tui.select.down") {
            Some((selected + 1).min(last as usize))
        } else if key_matches(&key, "tui.select.pageUp") {
            Some(page(-1))
        } else if key_matches(&key, "tui.select.pageDown") {
            Some(page(1))
        } else {
            None
        };
        if let Some(index) = moved {
            if count > 0 {
                self.selected.set(index);
            }
        } else if key_matches(&key, "tui.select.confirm") {
            self.select();
        } else if key_matches(&key, "tui.select.cancel") {
            (self.on_cancel)();
        } else {
            // Cursor keys leave the query as it is and must not move the selection.
            let previous = self.search.get_value();
            self.search.handle_input(data);
            let query = self.search.get_value();
            if query != previous {
                self.filter(&query);
            }
        }
    }

    fn invalidate(&self) {
        for child in self.header.iter().chain(&self.footer) {
            child.invalidate();
        }
    }

    fn set_focused(&self, focused: bool) {
        self.search.set_focused(focused);
    }

    fn children(&self) -> Vec<ComponentRef> {
        (self.header.iter().cloned())
            .chain(self.list())
            .chain(self.footer.iter().cloned())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thinking_selector_marks_current_and_default_and_filters() {
        let levels: Vec<String> = ["off", "low", "high"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let picked = Rc::new(RefCell::new(Vec::new()));
        let p = picked.clone();
        let selector = ThinkingSelector::new(
            "low",
            &levels,
            Rc::new(move |l| p.borrow_mut().push(l)),
            Rc::new(|| {}),
            Rc::new(|_| {}),
            "high",
        );
        let items = &selector.all_items;
        assert_eq!(items[1]["label"], "✓ low");
        assert_eq!(items[0]["label"], "  off");
        assert_eq!(
            items[2]["description"],
            "Deep reasoning (~16k tokens) · default"
        );
        // Typing "deep" leaves only "high"; Enter in the search field selects it.
        for c in "deep".encode_utf16() {
            selector.handle_input(&[c]);
        }
        selector.handle_input(&[0x0d]);
        assert_eq!(*picked.borrow(), ["high"]);
    }

    #[test]
    fn auth_selector_filters_labels_mixed_types_and_selects() {
        let picked = Rc::new(RefCell::new(Vec::new()));
        let p = picked.clone();
        let provider = |id: &str, auth_type: &str| AuthProvider {
            id: id.into(),
            name: id.to_uppercase(),
            auth_type: auth_type.into(),
        };
        let selector = AuthSelector::new(
            vec![provider("anthropic", "api_key"), provider("fake", "oauth")],
            Rc::new(move |p: &AuthProvider| picked.borrow_mut().push(p.id.clone())),
            Rc::new(|| {}),
        );
        let text =
            |s: &AuthSelector| super::super::super::ansi::strip_ansi(&s.render(60.0).join("\n"));
        let lines = text(&selector);
        assert!(lines.contains("ANTHROPIC [API key] ✓ configured"));
        assert!(lines.contains("FAKE [account] ✓ configured"));
        for c in "fak".encode_utf16() {
            selector.handle_input(&[c]);
        }
        assert!(!text(&selector).contains("ANTHROPIC"));
        selector.handle_input(&[0x0d]);
        for c in "zz".encode_utf16() {
            selector.handle_input(&[c]);
        }
        assert!(text(&selector).contains("No matching providers"));
        selector.handle_input(&[0x0d]);
        assert_eq!(*p.borrow(), ["fake"]);
    }

    fn model(provider: &str, id: &str, name: &str) -> Model {
        Model {
            provider: provider.into(),
            id: id.into(),
            name: Some(name.into()),
            api: "openai-completions".into(),
            base_url: String::new(),
            reasoning: false,
            input: vec!["text".into()],
            context_window: 128000.0,
            max_tokens: 16384.0,
            raw: json!({}),
        }
    }

    #[test]
    fn model_names_show_only_when_they_add_words() {
        assert_eq!(
            distinct_model_name(&model("p", "fake-2", "Fake Two")),
            Some("Fake Two")
        );
        assert_eq!(distinct_model_name(&model("p", "fake-1", "Fake 1")), None);
        assert_eq!(
            distinct_model_name(&model("p", "gpt-5-mini", "GPT-5 Mini")),
            None
        );
        assert_eq!(
            distinct_model_name(&model("p", "m-2603", "M 2")),
            Some("M 2")
        );
    }

    #[test]
    fn model_selector_orders_current_and_default_first_and_saves() {
        let picked = Rc::new(RefCell::new(Vec::new()));
        let p = picked.clone();
        let selector = ModelSelector::new(
            vec![
                model("b", "one", "One"),
                model("a", "two", "Two"),
                model("c", "three", "Three"),
            ],
            Vec::new(),
            ("c".into(), "three".into()),
            Some(("b".into(), "one".into())),
            None,
            Rc::new(move |m: &Model, persist| p.borrow_mut().push((m.id.clone(), persist))),
            Rc::new(|| {}),
        );
        let ids: Vec<&str> = selector.models().iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["three", "one", "two"]);
        // "def" lists the default first; Ctrl+S picks it to save.
        for c in "def".encode_utf16() {
            selector.handle_input(&[c]);
        }
        selector.handle_input(&[0x13]);
        // Up from the top wraps to the last match.
        selector.handle_input(&[0x1b, 0x5b, 0x41]);
        selector.handle_input(&[0x0d]);
        let last = selector.filtered.borrow().len() - 1;
        let wrapped = selector.models()[selector.filtered.borrow()[last]]
            .id
            .clone();
        assert_eq!(
            *picked.borrow(),
            [("one".to_string(), true), (wrapped, false)]
        );
    }

    #[test]
    fn model_selector_opens_on_the_scope_and_tab_shows_all() {
        let (one, two) = (model("p", "one", "One"), model("p", "two", "Two"));
        let selector = ModelSelector::new(
            vec![one.clone(), two.clone()],
            vec![two],
            ("p".into(), "two".into()),
            None,
            None,
            Rc::new(|_: &Model, _| {}),
            Rc::new(|| {}),
        );
        let ids = |s: &ModelSelector| -> Vec<String> {
            let filtered = s.filtered.borrow();
            filtered.iter().map(|&i| s.models()[i].id.clone()).collect()
        };
        assert_eq!(ids(&selector), ["two"]);
        selector.handle_input(&[0x09]);
        assert_eq!(ids(&selector), ["two", "one"]);
        assert_eq!(selector.selected.get(), 0);
    }

    #[test]
    fn enabled_ids_toggle_clear_enable_and_collapse_to_all() {
        let all: Vec<String> = ["a", "b", "c"].map(String::from).to_vec();
        let ids = |v: &[&str]| Some(v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(toggle_enabled(&None, &all, "b"), ids(&["a", "c"]));
        assert_eq!(toggle_enabled(&ids(&["a", "c"]), &all, "b"), None);
        assert_eq!(toggle_enabled(&ids(&["c"]), &all, "a"), ids(&["c", "a"]));
        let targets = ["b".to_string()];
        assert_eq!(clear_all(&None, &all, Some(&targets)), ids(&["a", "c"]));
        assert_eq!(clear_all(&ids(&["c", "b"]), &all, None), ids(&[]));
        assert_eq!(
            enable_all(&ids(&["c"]), &all, Some(&targets)),
            ids(&["c", "b"])
        );
        assert_eq!(enable_all(&ids(&["c"]), &all, None), None);
        assert_eq!(sorted_ids(&ids(&["c", "a"]), &all), ["c", "a", "b"]);
    }

    #[test]
    fn scoped_models_selector_reorders_saves_and_cancels() {
        let changes = Rc::new(RefCell::new(Vec::new()));
        let (c, p) = (changes.clone(), changes.clone());
        let cancelled = Rc::new(Cell::new(false));
        let x = cancelled.clone();
        let selector = ScopedModelsSelector::new(
            vec![
                model("p", "one", "One"),
                model("p", "two", "Two"),
                model("q", "three", "Three"),
            ],
            Some(vec!["p/one".into(), "q/three".into()]),
            Rc::new(move |e: EnabledIds| c.borrow_mut().push(format!("change {e:?}"))),
            Rc::new(move |e: EnabledIds| p.borrow_mut().push(format!("save {e:?}"))),
            Rc::new(move || x.set(true)),
        );
        // Alt+Down moves the selected enabled model down, the selection with it.
        selector.handle_input(&"\x1b[1;3B".encode_utf16().collect::<Vec<_>>());
        assert_eq!(selector.selected.get(), 1);
        assert!(selector.footer().contains("(unsaved)"));
        // Ctrl+P on p/one: p/two is off, so the provider is enabled, which covers every model.
        selector.handle_input(&[0x10]);
        selector.handle_input(&[0x13]);
        assert!(!selector.footer().contains("(unsaved)"));
        assert_eq!(
            *changes.borrow(),
            [
                r#"change Some(["q/three", "p/one"])"#,
                "change None",
                "save None"
            ]
        );
        // Ctrl+C clears a search first, then cancels.
        selector.handle_input(&[u16::from(b'x')]);
        selector.handle_input(&[0x03]);
        assert!(!cancelled.get());
        selector.handle_input(&[0x03]);
        assert!(cancelled.get());
    }

    #[test]
    fn settings_view_cycles_searches_and_keeps_refused_values() {
        let changes = Rc::new(RefCell::new(Vec::new()));
        let c = changes.clone();
        let item = |id, label, current: &str, values: &[&str]| SettingItem {
            id,
            label,
            description: String::new(),
            current: current.into(),
            values: values.iter().map(|v| v.to_string()).collect(),
        };
        let view = SettingsView::new(
            vec![
                item(
                    "quiet",
                    "Quiet startup",
                    "false",
                    &["true", "header", "false"],
                ),
                item("theme", "Theme", "dark", &[]),
            ],
            Rc::new(move |id: &str, value: &str| {
                c.borrow_mut().push(format!("{id}={value}"));
                id != "theme"
            }),
            Rc::new(|| {}),
        );
        view.handle_input(&[0x20]); // Space changes while the search is empty
        view.handle_input(&[0x0d]);
        for c in "them".encode_utf16() {
            view.handle_input(&[c]);
        }
        view.handle_input(&[0x0d]);
        let text = super::super::super::ansi::strip_ansi(&view.render(60.0).join("\n"));
        assert!(text.contains("→ Theme          dark") && !text.contains("Quiet"));
        assert_eq!(*changes.borrow(), ["quiet=true", "quiet=header", "theme="]);
        assert_eq!(view.items.borrow()[0].current, "header");
    }

    #[test]
    fn extension_selector_moves_within_its_options() {
        let picked = Rc::new(RefCell::new(Vec::new()));
        let p = picked.clone();
        let selector = ExtensionSelector::new(
            "Import session\nReplace?",
            vec!["Yes".into(), "No".into()],
            Rc::new(move |o| p.borrow_mut().push(o)),
            Rc::new(|| {}),
            Rc::new(|| {}),
        );
        let lines = selector.render(40.0);
        let lines = lines
            .iter()
            .map(|l| super::super::super::ansi::strip_ansi(l));
        let text = lines
            .map(|l| l.trim_end().to_string())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(text.contains(" Import session\n Replace?") && text.contains(" → Yes"));
        for key in ["j", "j", "\r"] {
            selector.handle_input(&key.encode_utf16().collect::<Vec<_>>());
        }
        selector.handle_input(&[0x1b, 0x5b, 0x41]); // up
        selector.handle_input(&[0x0d]);
        assert_eq!(*picked.borrow(), ["No", "Yes"]);
    }

    #[test]
    fn user_message_list_starts_at_the_latest_and_wraps() {
        let picked = Rc::new(RefCell::new(Vec::new()));
        let p = picked.clone();
        let messages = vec![
            ("a".to_string(), "first\nline".to_string()),
            ("b".into(), "second".into()),
        ];
        let selector = UserMessageSelector::new(
            messages,
            Rc::new(move |id| p.borrow_mut().push(id)),
            Rc::new(|| {}),
            None,
        );
        let list = &selector.list;
        let lines = list.render(40.0);
        assert!(lines[0].starts_with("  first line"));
        assert!(lines[4].contains("Message 2 of 2"));
        list.handle_input(&[0x1b, 0x5b, 0x42]); // down wraps to the first
        list.handle_input(&[0x0d]);
        assert_eq!(*picked.borrow(), ["a"]);
    }
}
