//! The pickers shown in place of the editor (`showSelector`): `ThinkingSelectorComponent`
//! (`components/thinking-selector.ts`), `UserMessageSelectorComponent` (`components/user-message-selector.ts`) and
//! `TrustSelectorComponent` (`components/trust-selector.ts`).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use serde_json::{Value, json};
use tui_rs::autocomplete::fuzzy_filter;
use tui_rs::components::{Spacer, Text};
use tui_rs::editor::{Field, List};
use tui_rs::tui::{Component, ComponentRef};

use super::components::{
    DynamicBorder, key_display_text, key_hint, key_matches, raw_key_hint, select_list_theme,
};
use super::theme;
use super::trust::{TrustEntry, TrustOption};

type Pick = Rc<dyn Fn(String)>;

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
