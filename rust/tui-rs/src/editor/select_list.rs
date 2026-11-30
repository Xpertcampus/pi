// shared with list-input-rs: copied from rust/list-input-rs/src/port.rs (`SelectList`, select-list.ts), without the
// `truncatePrimary` template the editor never sets.

use std::cell::RefCell;
use std::rc::Rc;

use serde_json::Value;

use super::utils;
use super::utils::{js_max, js_min};
use super::{
    Wrap, field, handled, js, kb, mouse_is, mouse_num, pad, text, truncate, truthy, vws as vw,
};

/// `getVisibleRange`: the window of `max_visible` rows around `selected`.
fn visible_range(selected: f64, len: f64, max_visible: f64) -> (f64, f64) {
    let start = js_max(
        0.0,
        js_min(selected - (max_visible / 2.0).floor(), len - max_visible),
    );
    (start, js_min(start + max_visible, len))
}

/// `list[i]` for a JS number `i`.
pub(super) fn at<T>(list: &[T], i: f64) -> Option<&T> {
    (i >= 0.0 && i.fract() == 0.0)
        .then(|| list.get(i as usize))
        .flatten()
}

#[derive(Default, Clone)]
pub struct SelectTheme {
    selected_text: Wrap,
    description: Wrap,
    scroll_info: Wrap,
    no_match: Wrap,
}

impl SelectTheme {
    /// `SelectListTheme`'s `selectedText`, `description`, `scrollInfo` and `noMatch`.
    pub fn new(selected_text: Wrap, description: Wrap, scroll_info: Wrap, no_match: Wrap) -> Self {
        SelectTheme {
            selected_text,
            description,
            scroll_info,
            no_match,
        }
    }
}

/// What a `SelectList` callback was called with: `onSelect`, `onCancel`, `onSelectionChange`.
pub(super) enum Signal {
    Select(Value),
    Cancel,
    Change,
}

pub(super) struct SelectList {
    pub(super) filtered: Vec<Value>,
    pub(super) selected: f64,
    pub(super) pressed: Option<f64>,
    pub(super) max_visible: f64,
    pub(super) theme: SelectTheme,
    pub(super) min_primary: Option<f64>,
    pub(super) max_primary: Option<f64>,
}

fn str_field(item: &Value, key: &str) -> Result<String, String> {
    text(field(item, key)).ok_or_else(|| format!("TypeError: {key} is not a string"))
}

/// `text.replace(/[\r\n]+/g, " ").trim()`.
fn single_line(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if c == '\r' || c == '\n' {
            if !out.ends_with('\u{0}') {
                out.push('\u{0}');
            }
        } else {
            out.push(c);
        }
    }
    out.replace('\u{0}', " ")
        .trim_matches(utils::is_js_space)
        .to_string()
}

impl SelectList {
    pub(super) fn new(items: Vec<Value>, max_visible: f64, theme: SelectTheme) -> SelectList {
        SelectList {
            filtered: items,
            selected: 0.0,
            pressed: None,
            max_visible,
            theme,
            min_primary: None,
            max_primary: None,
        }
    }

    fn len(&self) -> f64 {
        self.filtered.len() as f64
    }

    pub(super) fn set_selected_index(&mut self, index: f64) {
        self.selected = js_max(0.0, js_min(index, self.len() - 1.0));
    }

    fn range(&self) -> (f64, f64) {
        visible_range(self.selected, self.len(), self.max_visible)
    }

    pub(super) fn render(&self, width: f64) -> Result<Vec<String>, String> {
        if self.filtered.is_empty() {
            return Ok(vec![self.theme.no_match.apply("  No matching commands")]);
        }
        let primary_width = self.primary_column_width()?;
        let (start, end) = self.range();
        let mut lines = Vec::new();
        let mut i = start;
        while i < end {
            if let Some(item) = at(&self.filtered, i) {
                let description = match field(item, "description") {
                    Some(d) if truthy(Some(d)) => {
                        Some(single_line(&str_field(item, "description")?))
                    }
                    _ => None,
                };
                lines.push(self.render_item(
                    item,
                    i == self.selected,
                    width,
                    description,
                    primary_width,
                )?);
            }
            i += 1.0;
        }
        if start > 0.0 || end < self.len() {
            let scroll = format!(
                "  ({}/{})",
                js::number_to_string(self.selected + 1.0),
                self.filtered.len()
            );
            lines.push(
                self.theme
                    .scroll_info
                    .apply(&truncate(&scroll, width - 2.0, "")?),
            );
        }
        Ok(lines)
    }

    pub(super) fn handle_mouse(
        &mut self,
        event: &Value,
        signals: &mut Vec<Signal>,
    ) -> Option<Value> {
        if self.filtered.is_empty() {
            return None;
        }
        let wheel = event.get("wheelDelta");
        if mouse_is(event, "type", "wheel") && truthy(wheel) {
            let delta = if wheel.and_then(js::as_number).is_some_and(|d| d < 0.0) {
                -1.0
            } else {
                1.0
            };
            let previous = self.selected;
            self.selected = js_max(0.0, js_min(self.len() - 1.0, self.selected + delta));
            #[expect(clippy::float_cmp, reason = "JS `!==` on numbers")]
            let changed = self.selected != previous;
            if changed {
                self.notify(signals);
            }
            return handled(&[("render", changed)]);
        }
        let press = mouse_is(event, "type", "press");
        if !mouse_is(event, "button", "left") || !(press || mouse_is(event, "type", "click")) {
            return None;
        }
        let (start, end) = self.range();
        let index = start + mouse_num(event, "y");
        if index < start || index >= end {
            return None;
        }
        if press {
            self.pressed = Some(index);
            #[expect(clippy::float_cmp, reason = "JS `!==` on numbers")]
            if self.selected != index {
                self.selected = index;
                self.notify(signals);
            }
            return handled(&[("focus", true)]);
        }
        let clicked = self.pressed.take().unwrap_or(index);
        #[expect(clippy::float_cmp, reason = "JS `!==` on numbers")]
        let changed = self.selected != clicked;
        self.selected = clicked;
        if changed {
            self.notify(signals);
        }
        if let Some(item) = at(&self.filtered, self.selected) {
            signals.push(Signal::Select(item.clone()));
        }
        handled(&[])
    }

    pub(super) fn handle_input(
        &mut self,
        data: &str,
        signals: &mut Vec<Signal>,
    ) -> Result<(), String> {
        let page = select_page_index(data, self.selected, self.len(), self.max_visible)?;
        if kb(data, "tui.select.up")? {
            self.selected = if self.selected == 0.0 {
                self.len() - 1.0
            } else {
                self.selected - 1.0
            };
            self.notify(signals);
        } else if kb(data, "tui.select.down")? {
            #[expect(clippy::float_cmp, reason = "JS `===` on numbers")]
            let last = self.selected == self.len() - 1.0;
            self.selected = if last { 0.0 } else { self.selected + 1.0 };
            self.notify(signals);
        } else if let Some(page) = page {
            #[expect(clippy::float_cmp, reason = "JS `===` on numbers")]
            if self.filtered.is_empty() || page == self.selected {
                return Ok(());
            }
            self.selected = page;
            self.notify(signals);
        } else if kb(data, "tui.select.confirm")? {
            if let Some(item) = at(&self.filtered, self.selected) {
                signals.push(Signal::Select(item.clone()));
            }
        } else if kb(data, "tui.select.cancel")? {
            signals.push(Signal::Cancel);
        }
        Ok(())
    }

    fn render_item(
        &self,
        item: &Value,
        selected: bool,
        width: f64,
        description: Option<String>,
        primary_width: f64,
    ) -> Result<String, String> {
        let prefix = if selected { "→ " } else { "  " };
        let prefix_width = 2.0;
        if let Some(description) = description.filter(|d| !d.is_empty() && width > 40.0) {
            let column = js_max(1.0, js_min(primary_width, width - prefix_width - 4.0));
            let max_primary = js_max(1.0, column - 2.0);
            let value = self.truncate_primary(item, selected, max_primary, column)?;
            let value_width = vw(&value)?;
            let spacing = pad(1.0, column - value_width)?;
            let remaining = width - (prefix_width + value_width + spacing.len() as f64) - 2.0;
            if remaining > 10.0 {
                let description = truncate(&description, remaining, "")?;
                if selected {
                    return Ok(self
                        .theme
                        .selected_text
                        .apply(&format!("{prefix}{value}{spacing}{description}")));
                }
                return Ok(prefix.to_string()
                    + &value
                    + &self.theme.description.apply(&(spacing + &description)));
            }
        }
        let max_width = width - prefix_width - 2.0;
        let value = self.truncate_primary(item, selected, max_width, max_width)?;
        if selected {
            return Ok(self.theme.selected_text.apply(&format!("{prefix}{value}")));
        }
        Ok(prefix.to_string() + &value)
    }

    fn primary_column_width(&self) -> Result<f64, String> {
        let raw_min = self.min_primary.or(self.max_primary).unwrap_or(32.0);
        let raw_max = self.max_primary.or(self.min_primary).unwrap_or(32.0);
        let min = js_max(1.0, js_min(raw_min, raw_max));
        let max = js_max(1.0, js_max(raw_min, raw_max));
        let mut widest = 0.0;
        for item in &self.filtered {
            widest = js_max(widest, vw(&display_value(item)?)? + 2.0);
        }
        Ok(js_max(min, js_min(widest, max)))
    }

    fn truncate_primary(
        &self,
        item: &Value,
        selected: bool,
        max_width: f64,
        column: f64,
    ) -> Result<String, String> {
        let _ = (selected, column);
        truncate(
            &truncate(&display_value(item)?, max_width, "")?,
            max_width,
            "",
        )
    }

    fn notify(&self, signals: &mut Vec<Signal>) {
        if at(&self.filtered, self.selected).is_some() {
            signals.push(Signal::Change);
        }
    }
}

type Callback<T> = RefCell<Option<Rc<dyn Fn(T)>>>;

/// `new SelectList(items, maxVisible, theme, layout)` with `onSelect` and `onCancel`, as a component the app focuses.
/// shortcut: no mouse and no `onSelectionChange`; the app's pickers use neither yet.
pub struct List {
    inner: RefCell<SelectList>,
    pub on_select: Callback<Value>,
    pub on_cancel: Callback<()>,
}

impl List {
    /// `layout`: `minPrimaryColumnWidth` and `maxPrimaryColumnWidth`.
    pub fn new(
        items: Vec<Value>,
        max_visible: f64,
        theme: SelectTheme,
        layout: (Option<f64>, Option<f64>),
    ) -> Rc<List> {
        let mut inner = SelectList::new(items, max_visible, theme);
        (inner.min_primary, inner.max_primary) = layout;
        Rc::new(List {
            inner: RefCell::new(inner),
            on_select: RefCell::new(None),
            on_cancel: RefCell::new(None),
        })
    }

    pub fn set_selected_index(&self, index: f64) {
        self.inner.borrow_mut().set_selected_index(index);
    }

    pub fn get_selected_item(&self) -> Option<Value> {
        let inner = self.inner.borrow();
        at(&inner.filtered, inner.selected).cloned()
    }
}

impl crate::tui::Component for List {
    fn render(&self, width: f64) -> Vec<String> {
        // INFALLIBLE: the app's items have string values, labels and descriptions.
        self.inner.borrow().render(width).unwrap_or_default()
    }

    fn accepts_input(&self) -> bool {
        true
    }

    fn handle_input(&self, data: &[u16]) {
        let mut signals = Vec::new();
        let _ = self
            .inner
            .borrow_mut()
            .handle_input(&super::decode(data), &mut signals);
        for signal in signals {
            match signal {
                Signal::Select(item) => {
                    let callback = self.on_select.borrow().clone();
                    if let Some(f) = callback {
                        f(item);
                    }
                }
                Signal::Cancel => {
                    let callback = self.on_cancel.borrow().clone();
                    if let Some(f) = callback {
                        f(());
                    }
                }
                Signal::Change => {}
            }
        }
    }
}

/// `item.label || item.value`.
fn display_value(item: &Value) -> Result<String, String> {
    match field(item, "label") {
        Some(l) if truthy(Some(l)) => str_field(item, "label"),
        _ => str_field(item, "value"),
    }
}

/// `getSelectPageIndex(kb, data, selectedIndex, itemCount, pageSize)`.
fn select_page_index(
    data: &str,
    selected: f64,
    count: f64,
    page: f64,
) -> Result<Option<f64>, String> {
    let direction = if kb(data, "tui.select.pageUp")? {
        -1.0
    } else if kb(data, "tui.select.pageDown")? {
        1.0
    } else {
        return Ok(None);
    };
    Ok(Some(js_max(
        0.0,
        js_min(count - 1.0, selected + direction * page),
    )))
}
