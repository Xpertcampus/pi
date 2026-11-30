//! The pickers shown in place of the editor (`showSelector`): `ThinkingSelectorComponent`
//! (`components/thinking-selector.ts`).

use std::cell::RefCell;
use std::rc::Rc;

use serde_json::{Value, json};
use tui_rs::autocomplete::fuzzy_filter;
use tui_rs::components::{Spacer, Text};
use tui_rs::editor::{Field, List};
use tui_rs::tui::{Component, ComponentRef};

use super::components::{DynamicBorder, key_display_text, key_matches, select_list_theme};
use super::theme;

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
}
