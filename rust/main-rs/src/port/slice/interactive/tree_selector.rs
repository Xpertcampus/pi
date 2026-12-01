//! `TreeSelectorComponent` (`components/tree-selector.ts`): the session's entries as a tree (`getTree()`), with the
//! path to the current leaf marked, filters, folding, a search, labels and a horizontally panned viewport.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use serde_json::Value;
use tui_rs::components::Text;
use tui_rs::editor::Field;
use tui_rs::tui::{CURSOR_MARKER, Component};
use tui_rs::utils::{slice_by_column, truncate_to_width, width_of, wrap_text_with_ansi};

use super::components::{DynamicBorder, first_key, format_key_text, key_hint, key_matches};
use super::theme;

fn truncate(text: &str, width: f64, ellipsis: &str) -> String {
    truncate_to_width(text.into(), width, Some(ellipsis.into()), None).unwrap_or_default()
}

/// `SessionTreeNode`: an entry, its children (oldest first) and its label.
pub struct TreeNode {
    pub entry: Value,
    children: Vec<usize>,
    label: Option<String>,
    label_time: Option<String>,
}

/// `getTree()` over the session's entries: the roots and every node, labels resolved from the label entries.
pub fn build_tree(entries: Vec<Value>) -> (Vec<TreeNode>, Vec<usize>) {
    let mut labels: HashMap<String, (String, String)> = HashMap::new();
    for e in entries.iter().filter(|e| e["type"] == "label") {
        let target = e["targetId"].as_str().unwrap_or("").to_string();
        match e["label"].as_str().filter(|l| !l.is_empty()) {
            Some(label) => {
                let time = e["timestamp"].as_str().unwrap_or("").to_string();
                labels.insert(target, (label.to_string(), time));
            }
            None => {
                labels.remove(&target);
            }
        }
    }
    let index: HashMap<String, usize> = (entries.iter().enumerate())
        .map(|(i, e)| (e["id"].as_str().unwrap_or("").to_string(), i))
        .collect();
    let mut nodes: Vec<TreeNode> = (entries.into_iter())
        .map(|entry| {
            let label = labels.get(entry["id"].as_str().unwrap_or(""));
            TreeNode {
                label: label.map(|l| l.0.clone()),
                label_time: label.map(|l| l.1.clone()),
                entry,
                children: Vec::new(),
            }
        })
        .collect();
    let mut roots = Vec::new();
    for i in 0..nodes.len() {
        let parent = nodes[i].entry["parentId"]
            .as_str()
            .filter(|p| *p != nodes[i].entry["id"]);
        match parent.and_then(|p| index.get(p)) {
            Some(&p) => nodes[p].children.push(i),
            None => roots.push(i),
        }
    }
    let time = |n: &TreeNode| {
        let ts = n.entry["timestamp"].as_str();
        ts.and_then(super::super::session::parse_iso_ms)
            .unwrap_or(f64::NAN)
    };
    let times: Vec<f64> = nodes.iter().map(time).collect();
    for node in &mut nodes {
        // A NaN time compares equal, as `sort` treats NaN differences.
        node.children.sort_by(|&a, &b| {
            times[a]
                .partial_cmp(&times[b])
                .unwrap_or(std::cmp::Ordering::Equal)
        });
    }
    (nodes, roots)
}

/// `FilterMode`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FilterMode {
    Default,
    NoTools,
    UserOnly,
    LabeledOnly,
    All,
}

const MODES: [FilterMode; 5] = [
    FilterMode::Default,
    FilterMode::NoTools,
    FilterMode::UserOnly,
    FilterMode::LabeledOnly,
    FilterMode::All,
];

impl FilterMode {
    /// `settings.treeFilterMode`.
    pub fn parse(value: Option<&str>) -> FilterMode {
        match value {
            Some("no-tools") => FilterMode::NoTools,
            Some("user-only") => FilterMode::UserOnly,
            Some("labeled-only") => FilterMode::LabeledOnly,
            Some("all") => FilterMode::All,
            _ => FilterMode::Default,
        }
    }
}

/// `FlatNode`: a row, with its indent, connector and the gutters of the branch points above it.
#[derive(Clone)]
struct Flat {
    node: usize,
    indent: usize,
    show_connector: bool,
    is_last: bool,
    gutters: Vec<(usize, bool)>,
    virtual_root_child: bool,
}

type Item = (usize, usize, bool, bool, bool, Vec<(usize, bool)>, bool);

/// Child indent and gutters after a node, as `flattenTree` and `recalculateVisualStructure` place them.
fn child_layout(
    item: &Item,
    multiple_children: bool,
    multiple_roots: bool,
) -> (usize, Vec<(usize, bool)>) {
    let (_, indent, just_branched, show_connector, is_last, gutters, virtual_root) = item;
    let child_indent = if multiple_children || (*just_branched && *indent > 0) {
        indent + 1
    } else {
        *indent
    };
    let display = if multiple_roots {
        indent.saturating_sub(1)
    } else {
        *indent
    };
    let mut child_gutters = gutters.clone();
    if *show_connector && !virtual_root {
        child_gutters.push((display.saturating_sub(1), !is_last));
    }
    (child_indent, child_gutters)
}

/// Lays out `roots` and their `children` depth first, each list in order.
fn layout(
    roots: &[usize],
    children: &dyn Fn(usize) -> Vec<usize>,
    multiple_roots: bool,
) -> Vec<Flat> {
    let mut stack: Vec<Item> = (roots.iter().enumerate().rev())
        .map(|(i, &r)| {
            (
                r,
                usize::from(multiple_roots),
                multiple_roots,
                multiple_roots,
                i == roots.len() - 1,
                Vec::new(),
                multiple_roots,
            )
        })
        .collect();
    let mut out = Vec::new();
    while let Some(item) = stack.pop() {
        let kids = children(item.0);
        let (indent, gutters) = child_layout(&item, kids.len() > 1, multiple_roots);
        let multiple = kids.len() > 1;
        for (i, &c) in kids.iter().enumerate().rev() {
            stack.push((
                c,
                indent,
                multiple,
                multiple,
                i == kids.len() - 1,
                gutters.clone(),
                false,
            ));
        }
        let (node, indent, _, show_connector, is_last, gutters, virtual_root_child) = item;
        out.push(Flat {
            node,
            indent,
            show_connector,
            is_last,
            gutters,
            virtual_root_child,
        });
    }
    out
}

fn extract_full(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(blocks) => (blocks.iter())
            .filter(|b| b["type"] == "text")
            .map(|b| b["text"].as_str().unwrap_or(""))
            .collect(),
        _ => String::new(),
    }
}

/// `extractContent(content)`: the first 200 UTF-16 units of its text.
fn extract(content: &Value) -> String {
    let units: Vec<u16> = extract_full(content).encode_utf16().take(200).collect();
    String::from_utf16_lossy(&units)
}

fn has_text(content: &Value) -> bool {
    match content {
        Value::String(s) => !s.trim().is_empty(),
        Value::Array(blocks) => blocks.iter().any(|b| {
            b["type"] == "text" && b["text"].as_str().is_some_and(|t| !t.trim().is_empty())
        }),
        _ => false,
    }
}

/// `normalize(s)`: tabs and line breaks as spaces, trimmed.
fn normalize(s: &str) -> String {
    s.replace(['\n', '\t'], " ")
        .trim_matches(tui_rs::utils::is_js_space)
        .to_string()
}

/// `formatHelpKeys(keybindings)`: the first key of each, shared modifiers written once, arrows as symbols.
fn help_keys(ids: &[&str]) -> String {
    let keys: Vec<&str> = ids.iter().filter_map(|id| first_key(id)).collect();
    if keys.is_empty() {
        return String::new();
    }
    fn split(k: &str) -> (&str, &str) {
        k.rfind('+').map_or(("", k), |i| (&k[..=i], &k[i + 1..]))
    }
    let raw = if keys.len() == 1 {
        keys[0].to_string()
    } else {
        let prefix = split(keys[0]).0.to_string();
        if !prefix.is_empty() && keys.iter().all(|k| split(k).0 == prefix) {
            prefix
                + &keys
                    .iter()
                    .map(|k| split(k).1)
                    .collect::<Vec<_>>()
                    .join("/")
        } else {
            keys.join("/")
        }
    };
    let mut text = format_key_text(&raw);
    for (word, symbol) in [
        ("pageUp", "pgup"),
        ("pageDown", "pgdn"),
        ("up", "↑"),
        ("down", "↓"),
        ("left", "←"),
        ("right", "→"),
    ] {
        let re =
            regex::Regex::new(&format!(r"\b{word}\b")).expect("INFALLIBLE: a literal word pattern");
        text = re.replace_all(&text, symbol).into_owned();
    }
    text
}

/// `TreeHelp.render(width)`: the key hints, wrapped between items.
fn help_lines(width: f64) -> Vec<String> {
    let items: [(&[&str], &str, bool); 8] = [
        (&["tui.select.up", "tui.select.down"], "move", false),
        (
            &["tui.editor.cursorLeft", "tui.editor.cursorRight"],
            "page",
            false,
        ),
        (
            &["app.tree.foldOrUp", "app.tree.unfoldOrDown"],
            "branch",
            false,
        ),
        (&["app.message.copy"], "copy", false),
        (&["app.tree.editLabel"], "label", false),
        (&["app.tree.toggleLabelTimestamp"], "label time", false),
        (
            &[
                "app.tree.filter.default",
                "app.tree.filter.noTools",
                "app.tree.filter.userOnly",
                "app.tree.filter.labeledOnly",
                "app.tree.filter.all",
            ],
            "filters",
            true,
        ),
        (
            &[
                "app.tree.filter.cycleForward",
                "app.tree.filter.cycleBackward",
            ],
            "cycle",
            true,
        ),
    ];
    let available = width.max(1.0);
    let wrap = |line: &str| {
        wrap_text_with_ansi(line.trim_end().to_string(), available).unwrap_or_default()
    };
    let (mut lines, mut current) = (Vec::new(), String::new());
    for (ids, label, label_first) in items {
        let keys = help_keys(ids);
        let item = if keys.is_empty() {
            label.to_string()
        } else if label_first {
            format!("{label} {keys}")
        } else {
            format!("{keys} {label}")
        };
        let indented = format!("  {item}");
        let start = if width_of(&indented) <= available {
            indented
        } else {
            item.clone()
        };
        if current.is_empty() {
            current = start;
            continue;
        }
        let candidate = format!("{current} · {item}");
        if width_of(&candidate) <= available {
            current = candidate;
        } else {
            lines.extend(wrap(&current));
            current = start;
        }
    }
    if !current.is_empty() {
        lines.extend(wrap(&current));
    }
    let t = theme::theme();
    lines.iter().map(|l| t.fg("muted", l)).collect()
}

const TREE_GUTTER_WIDTH: f64 = 2.0;

/// `renderHorizontalViewport(rows, width)`: the bodies shifted left when the selected row's text would start too
/// far right; the gutter stays.
fn horizontal_viewport(rows: Vec<(String, String, f64, bool)>, width: f64) -> Vec<String> {
    let viewport = (width - TREE_GUTTER_WIDTH).max(0.0);
    let max_body = rows.iter().map(|r| width_of(&r.1)).fold(0.0, f64::max);
    let max_scroll = (max_body - viewport).max(0.0);
    let mut scroll = 0.0;
    if let Some(selected) = rows.iter().find(|r| r.3)
        && max_scroll > 0.0
    {
        let min_visible = (viewport / 3.0).floor().clamp(4.0, 20.0);
        if selected.2 > viewport - min_visible {
            let context = (viewport / 4.0).floor().clamp(2.0, 12.0);
            scroll = max_scroll.min(selected.2 - context);
        }
    }
    (rows.into_iter())
        .map(|(gutter, body, _, _)| {
            let line = if scroll > 0.0 {
                let body = slice_by_column(body, scroll, viewport, Some(true)).unwrap_or_default();
                format!("{gutter}{body}\x1b[0m")
            } else {
                gutter + &body
            };
            truncate(&line, width, "")
        })
        .collect()
}

pub struct TreeSelector {
    nodes: RefCell<Vec<TreeNode>>,
    flat: Vec<Flat>,
    by_id: HashMap<String, usize>,
    filtered: RefCell<Vec<Flat>>,
    selected: Cell<usize>,
    leaf: Option<String>,
    max_visible: usize,
    mode: Cell<FilterMode>,
    query: RefCell<String>,
    tool_calls: HashMap<String, (String, Value)>,
    multiple_roots: Cell<bool>,
    show_label_times: Cell<bool>,
    active_path: HashSet<String>,
    visible_parent: RefCell<HashMap<String, Option<String>>>,
    visible_children: RefCell<HashMap<Option<String>, Vec<String>>>,
    last_selected: RefCell<Option<String>>,
    folded: RefCell<HashSet<String>>,
    focused: Cell<bool>,
    /// The entry being labelled, while the label input shows.
    labelling: RefCell<Option<String>>,
    label_input: Rc<Field>,
    home: String,
    on_select: Rc<dyn Fn(String)>,
    on_cancel: Rc<dyn Fn()>,
    on_label: Rc<dyn Fn(String, Option<String>)>,
    on_copy: Rc<dyn Fn(Option<String>)>,
}

impl TreeSelector {
    #[expect(
        clippy::too_many_arguments,
        reason = "the original's constructor arguments"
    )]
    pub fn new(
        entries: Vec<Value>,
        leaf: Option<String>,
        terminal_rows: f64,
        initial_selected: Option<String>,
        mode: FilterMode,
        home: String,
        on_select: Rc<dyn Fn(String)>,
        on_cancel: Rc<dyn Fn()>,
        on_label: Rc<dyn Fn(String, Option<String>)>,
        on_copy: Rc<dyn Fn(Option<String>)>,
    ) -> Rc<TreeSelector> {
        let (nodes, roots) = build_tree(entries);
        let by_id: HashMap<String, usize> = (nodes.iter().enumerate())
            .map(|(i, n)| (n.entry["id"].as_str().unwrap_or("").to_string(), i))
            .collect();
        let mut tool_calls = HashMap::new();
        for n in nodes
            .iter()
            .filter(|n| n.entry["type"] == "message" && n.entry["message"]["role"] == "assistant")
        {
            for block in n.entry["message"]["content"]
                .as_array()
                .into_iter()
                .flatten()
            {
                if block["type"] == "toolCall" {
                    let id = block["id"].as_str().unwrap_or("").to_string();
                    tool_calls.insert(
                        id,
                        (
                            block["name"].as_str().unwrap_or("").to_string(),
                            block["arguments"].clone(),
                        ),
                    );
                }
            }
        }
        // The children leading to the leaf first (post-order over an explicit stack).
        let mut order = Vec::new();
        let mut stack: Vec<usize> = roots.iter().rev().copied().collect();
        while let Some(n) = stack.pop() {
            order.push(n);
            stack.extend(nodes[n].children.iter().rev());
        }
        let mut active = vec![false; nodes.len()];
        for &n in order.iter().rev() {
            let is_leaf = leaf.as_deref().is_some_and(|l| nodes[n].entry["id"] == l);
            active[n] = is_leaf || nodes[n].children.iter().any(|&c| active[c]);
        }
        let prioritized = |list: &[usize]| -> Vec<usize> {
            let mut out: Vec<usize> = list.iter().copied().filter(|&c| active[c]).collect();
            out.extend(list.iter().copied().filter(|&c| !active[c]));
            out
        };
        let multiple_roots = roots.len() > 1;
        let flat = layout(
            &prioritized(&roots),
            &|n| prioritized(&nodes[n].children),
            multiple_roots,
        );
        let mut active_path = HashSet::new();
        let mut current = leaf.clone();
        while let Some(id) = current {
            let Some(&i) = by_id.get(&id) else { break };
            active_path.insert(id);
            current = nodes[i].entry["parentId"].as_str().map(String::from);
        }
        let selector = Rc::new(TreeSelector {
            nodes: RefCell::new(nodes),
            flat,
            by_id,
            filtered: RefCell::new(Vec::new()),
            selected: Cell::new(0),
            leaf: leaf.clone(),
            max_visible: (terminal_rows / 2.0).floor().max(5.0) as usize,
            mode: Cell::new(mode),
            query: RefCell::new(String::new()),
            tool_calls,
            multiple_roots: Cell::new(multiple_roots),
            show_label_times: Cell::new(false),
            active_path,
            visible_parent: RefCell::new(HashMap::new()),
            visible_children: RefCell::new(HashMap::new()),
            last_selected: RefCell::new(None),
            folded: RefCell::new(HashSet::new()),
            focused: Cell::new(false),
            labelling: RefCell::new(None),
            label_input: Field::new(),
            home,
            on_select,
            on_cancel,
            on_label,
            on_copy,
        });
        selector.apply_filter();
        let index = selector.nearest_visible(initial_selected.or(leaf));
        selector.selected.set(index);
        *selector.last_selected.borrow_mut() = selector.selected_id();
        selector
    }

    fn entry_of(&self, id: &str) -> Option<Value> {
        self.by_id
            .get(id)
            .map(|&i| self.nodes.borrow()[i].entry.clone())
    }

    fn parent_of(&self, id: &str) -> Option<String> {
        self.entry_of(id)
            .and_then(|e| e["parentId"].as_str().map(String::from))
    }

    fn id_of(&self, flat: &Flat) -> String {
        self.nodes.borrow()[flat.node].entry["id"]
            .as_str()
            .unwrap_or("")
            .to_string()
    }

    fn selected_id(&self) -> Option<String> {
        self.filtered
            .borrow()
            .get(self.selected.get())
            .map(|f| self.id_of(f))
    }

    /// `findNearestVisibleIndex(entryId)`: the entry, or its nearest visible ancestor, else the last row.
    fn nearest_visible(&self, id: Option<String>) -> usize {
        let filtered = self.filtered.borrow();
        if filtered.is_empty() {
            return 0;
        }
        let index: HashMap<String, usize> = filtered
            .iter()
            .enumerate()
            .map(|(i, f)| (self.id_of(f), i))
            .collect();
        let mut current = id;
        while let Some(id) = current {
            if let Some(&i) = index.get(&id) {
                return i;
            }
            if !self.by_id.contains_key(&id) {
                break;
            }
            current = self.parent_of(&id);
        }
        filtered.len() - 1
    }

    /// `getSearchableText(node)`.
    fn searchable(&self, node: &TreeNode) -> String {
        let e = &node.entry;
        let mut parts: Vec<String> = node.label.iter().cloned().collect();
        let s = |v: &Value| v.as_str().unwrap_or("").to_string();
        match e["type"].as_str() {
            Some("message") => {
                let m = &e["message"];
                parts.push(s(&m["role"]));
                if m.get("content").is_some_and(|c| !c.is_null()) {
                    parts.push(extract(&m["content"]));
                }
                if m["role"] == "bashExecution"
                    && m["command"].as_str().is_some_and(|c| !c.is_empty())
                {
                    parts.push(s(&m["command"]));
                }
            }
            Some("compaction") => parts.push("compaction".into()),
            Some("branch_summary") => parts.extend(["branch summary".into(), s(&e["summary"])]),
            Some("session_info") => {
                parts.push("title".into());
                if e["name"].as_str().is_some_and(|n| !n.is_empty()) {
                    parts.push(s(&e["name"]));
                }
            }
            Some("model_change") => parts.extend(["model".into(), s(&e["modelId"])]),
            Some("thinking_level_change") => {
                parts.extend(["thinking".into(), s(&e["thinkingLevel"])])
            }
            Some("custom") => parts.extend(["custom".into(), s(&e["customType"])]),
            Some("context_edit") => parts.extend([
                "context edit".into(),
                if e["replacement"].is_null() {
                    "omit"
                } else {
                    "replace"
                }
                .into(),
                s(&e["targetId"]),
            ]),
            Some("label") => parts.extend(["label".into(), s(&e["label"])]),
            _ => {}
        }
        parts.join(" ")
    }

    /// `applyFilter()`: the rows the filter mode, the search and the folds leave, the selection kept.
    fn apply_filter(&self) {
        if !self.filtered.borrow().is_empty()
            && let Some(id) = self.selected_id()
        {
            *self.last_selected.borrow_mut() = Some(id);
        }
        let query = self.query.borrow().to_lowercase();
        let tokens: Vec<&str> = query
            .split(tui_rs::utils::is_js_space)
            .filter(|t| !t.is_empty())
            .collect();
        let nodes = self.nodes.borrow();
        let mut filtered: Vec<Flat> = (self.flat.iter())
            .filter(|f| {
                let node = &nodes[f.node];
                let e = &node.entry;
                let kind = e["type"].as_str().unwrap_or("");
                if kind == "usage" {
                    return false;
                }
                let role = e["message"]["role"].as_str();
                let is_leaf = self.leaf.as_deref().is_some_and(|l| e["id"] == l);
                if kind == "message" && role == Some("assistant") && !is_leaf {
                    let stop = e["message"]["stopReason"].as_str();
                    let failed =
                        stop.is_some_and(|s| !s.is_empty() && s != "stop" && s != "toolUse");
                    if !has_text(&e["message"]["content"]) && !failed {
                        return false;
                    }
                }
                let settings_entry = matches!(
                    kind,
                    "label"
                        | "context_edit"
                        | "custom"
                        | "model_change"
                        | "thinking_level_change"
                        | "session_info"
                );
                let passes = match self.mode.get() {
                    FilterMode::UserOnly => kind == "message" && role == Some("user"),
                    FilterMode::NoTools => {
                        !settings_entry && !(kind == "message" && role == Some("toolResult"))
                    }
                    FilterMode::LabeledOnly => node.label.is_some(),
                    FilterMode::All => true,
                    FilterMode::Default => !settings_entry,
                };
                if !passes {
                    return false;
                }
                let text = self.searchable(node).to_lowercase();
                tokens.iter().all(|t| text.contains(t))
            })
            .cloned()
            .collect();
        let folded = self.folded.borrow();
        if !folded.is_empty() {
            let mut skip: HashSet<String> = HashSet::new();
            for f in &self.flat {
                let e = &nodes[f.node].entry;
                if let Some(parent) = e["parentId"].as_str()
                    && (folded.contains(parent) || skip.contains(parent))
                {
                    skip.insert(e["id"].as_str().unwrap_or("").to_string());
                }
            }
            filtered.retain(|f| !skip.contains(nodes[f.node].entry["id"].as_str().unwrap_or("")));
        }
        drop((nodes, folded));
        *self.filtered.borrow_mut() = filtered;
        self.recalculate_visual_structure();
        let last = self.last_selected.borrow().clone();
        if last.is_some() {
            self.selected.set(self.nearest_visible(last));
        } else {
            let count = self.filtered.borrow().len();
            self.selected
                .set(self.selected.get().min(count.saturating_sub(1)));
        }
        if !self.filtered.borrow().is_empty()
            && let Some(id) = self.selected_id()
        {
            *self.last_selected.borrow_mut() = Some(id);
        }
    }

    /// `recalculateVisualStructure()`: indents, connectors and gutters over the visible entries.
    fn recalculate_visual_structure(&self) {
        let filtered = self.filtered.borrow().clone();
        if filtered.is_empty() {
            return;
        }
        let ids: Vec<String> = filtered.iter().map(|f| self.id_of(f)).collect();
        let visible: HashSet<&String> = ids.iter().collect();
        let mut parent: HashMap<String, Option<String>> = HashMap::new();
        let mut children: HashMap<Option<String>, Vec<String>> =
            HashMap::from([(None, Vec::new())]);
        for id in &ids {
            let mut ancestor = self.parent_of(id);
            while let Some(a) = &ancestor {
                if visible.contains(a) {
                    break;
                }
                ancestor = self.parent_of(a);
            }
            parent.insert(id.clone(), ancestor.clone());
            children.entry(ancestor).or_default().push(id.clone());
        }
        let multiple_roots = children[&None].len() > 1;
        self.multiple_roots.set(multiple_roots);
        let position: HashMap<&String, usize> =
            ids.iter().enumerate().map(|(i, id)| (id, i)).collect();
        let roots: Vec<usize> = children[&None].iter().map(|id| position[id]).collect();
        let kids = |i: usize| -> Vec<usize> {
            (children.get(&Some(ids[i].clone())).into_iter().flatten())
                .map(|id| position[id])
                .collect()
        };
        let laid = layout(&roots, &kids, multiple_roots);
        let mut updated = filtered;
        for l in laid {
            let row = &mut updated[l.node];
            (row.indent, row.show_connector, row.is_last) = (l.indent, l.show_connector, l.is_last);
            (row.gutters, row.virtual_root_child) = (l.gutters, l.virtual_root_child);
        }
        *self.filtered.borrow_mut() = updated;
        *self.visible_parent.borrow_mut() = parent;
        *self.visible_children.borrow_mut() = children;
    }

    /// `isFoldable(entryId)`: visible children, and a root or the start of a branch.
    fn is_foldable(&self, id: &str) -> bool {
        let children = self.visible_children.borrow();
        if children
            .get(&Some(id.to_string()))
            .is_none_or(|c| c.is_empty())
        {
            return false;
        }
        match self.visible_parent.borrow().get(id).cloned().flatten() {
            None => true,
            Some(p) => children.get(&Some(p)).is_some_and(|s| s.len() > 1),
        }
    }

    /// `findBranchSegmentStart(direction)`.
    fn branch_segment_start(&self, up: bool) -> usize {
        let Some(selected) = self.selected_id() else {
            return self.selected.get();
        };
        let index: HashMap<String, usize> = self
            .filtered
            .borrow()
            .iter()
            .enumerate()
            .map(|(i, f)| (self.id_of(f), i))
            .collect();
        let children = self.visible_children.borrow();
        let parents = self.visible_parent.borrow();
        let mut current = selected;
        loop {
            if !up {
                let kids = children
                    .get(&Some(current.clone()))
                    .cloned()
                    .unwrap_or_default();
                match kids.len() {
                    0 => return index[&current],
                    1 => current = kids[0].clone(),
                    _ => return index[&kids[0]],
                }
                continue;
            }
            let Some(parent) = parents.get(&current).cloned().flatten() else {
                return index[&current];
            };
            if children
                .get(&Some(parent.clone()))
                .is_some_and(|k| k.len() > 1)
                && index[&current] < self.selected.get()
            {
                return index[&current];
            }
            current = parent;
        }
    }

    fn status_labels(&self) -> String {
        let mut labels = match self.mode.get() {
            FilterMode::NoTools => " [no-tools]",
            FilterMode::UserOnly => " [user]",
            FilterMode::LabeledOnly => " [labeled]",
            FilterMode::All => " [all]",
            FilterMode::Default => "",
        }
        .to_string();
        if self.show_label_times.get() {
            labels += " [+label time]";
        }
        labels
    }

    /// `formatToolCall(name, args)`.
    fn format_tool_call(&self, name: &str, args: &Value) -> String {
        let shorten = |p: &str| super::tools::shorten_path(p, &self.home);
        let s = |v: &Value| match v {
            Value::String(s) => s.clone(),
            Value::Null => String::new(),
            other => other.to_string(),
        };
        let path = || {
            let p = if args["path"].as_str().is_some_and(|p| !p.is_empty()) {
                &args["path"]
            } else {
                &args["file_path"]
            };
            shorten(&s(p))
        };
        let path_or_dot = || {
            shorten(
                args["path"]
                    .as_str()
                    .filter(|p| !p.is_empty())
                    .unwrap_or("."),
            )
        };
        match name {
            "read" => {
                let range =
                    super::tools::format_read_line_range(args.get("offset"), args.get("limit"));
                format!("[read: {}{range}]", path())
            }
            "write" => format!("[write: {}]", path()),
            "edit" => format!("[edit: {}]", path()),
            "bash" => {
                let raw = s(&args["command"]);
                let cmd: String = normalize(&raw).chars().take(50).collect();
                let more = if raw.encode_utf16().count() > 50 {
                    "..."
                } else {
                    ""
                };
                format!("[bash: {cmd}{more}]")
            }
            "grep" => format!("[grep: /{}/ in {}]", s(&args["pattern"]), path_or_dot()),
            "find" => format!("[find: {} in {}]", s(&args["pattern"]), path_or_dot()),
            "ls" => format!("[ls: {}]", path_or_dot()),
            _ => {
                let json = super::super::ai::stringify(args);
                let short: String = json.chars().take(40).collect();
                format!(
                    "[{name}: {short}{}]",
                    if json.chars().count() > 40 { "..." } else { "" }
                )
            }
        }
    }

    /// `getEntryDisplayText(node, isSelected)`.
    fn display_text(&self, node: &TreeNode, selected: bool) -> String {
        let t = theme::theme();
        let e = &node.entry;
        let s = |v: &Value| v.as_str().unwrap_or("").to_string();
        let text = match e["type"].as_str() {
            Some("message") => {
                let m = &e["message"];
                match m["role"].as_str().unwrap_or("") {
                    "user" => t.fg("accent", "user: ") + &normalize(&extract(&m["content"])),
                    "assistant" => {
                        let text = normalize(&extract(&m["content"]));
                        let head = t.fg("success", "assistant: ");
                        if !text.is_empty() {
                            head + &text
                        } else if m["stopReason"] == "aborted" {
                            head + &t.fg("muted", "(aborted)")
                        } else if let Some(err) =
                            m["errorMessage"].as_str().filter(|e| !e.is_empty())
                        {
                            let err: String = normalize(err).chars().take(80).collect();
                            head + &t.fg("error", &err)
                        } else {
                            head + &t.fg("muted", "(no content)")
                        }
                    }
                    "toolResult" => {
                        let call = m["toolCallId"]
                            .as_str()
                            .and_then(|id| self.tool_calls.get(id));
                        match call {
                            Some((name, args)) => t.fg("muted", &self.format_tool_call(name, args)),
                            None => t.fg(
                                "muted",
                                &format!("[{}]", m["toolName"].as_str().unwrap_or("tool")),
                            ),
                        }
                    }
                    "bashExecution" => {
                        t.fg("dim", &format!("[bash]: {}", normalize(&s(&m["command"]))))
                    }
                    role => t.fg("dim", &format!("[{role}]")),
                }
            }
            Some("branch_summary") => {
                t.fg("warning", "[branch summary]: ") + &normalize(&s(&e["summary"]))
            }
            Some("model_change") => t.fg("dim", &format!("[model: {}]", s(&e["modelId"]))),
            Some("thinking_level_change") => {
                t.fg("dim", &format!("[thinking: {}]", s(&e["thinkingLevel"])))
            }
            Some("custom") => t.fg("dim", &format!("[custom: {}]", s(&e["customType"]))),
            Some("context_edit") => {
                let kind = if e["replacement"].is_null() {
                    "omit"
                } else {
                    "replace"
                };
                t.fg("dim", &format!("[context {kind}: {}]", s(&e["targetId"])))
            }
            Some("label") => {
                let label = e["label"].as_str().unwrap_or("(cleared)");
                t.fg("dim", &format!("[label: {label}]"))
            }
            Some("session_info") => match e["name"].as_str().filter(|n| !n.is_empty()) {
                Some(name) => t.fg("dim", "[title: ") + &t.fg("dim", name) + &t.fg("dim", "]"),
                None => {
                    t.fg("dim", "[title: ") + &t.italic(&t.fg("dim", "empty")) + &t.fg("dim", "]")
                }
            },
            _ => String::new(),
        };
        if selected { t.bold(&text) } else { text }
    }

    /// `formatLabelTimestamp(timestamp)`: the time today, else the date too.
    /// shortcut: in UTC (the original uses the local time zone); port a time zone lookup when labels are recorded.
    fn label_time(timestamp: &str) -> String {
        let Some(ms) = super::super::session::parse_iso_ms(timestamp) else {
            return String::new();
        };
        let now = super::super::ai::now_ms();
        let iso = super::super::session::iso_timestamp(ms as u64);
        let today = super::super::session::iso_timestamp(now);
        let time = &iso[11..16];
        let (year, month, day) = (
            &iso[..4],
            iso[5..7].trim_start_matches('0'),
            iso[8..10].trim_start_matches('0'),
        );
        if iso[..10] == today[..10] {
            time.to_string()
        } else if iso[..4] == today[..4] {
            format!("{month}/{day} {time}")
        } else {
            format!("{}/{month}/{day} {time}", &year[2..])
        }
    }

    /// `TreeList.render(width)`.
    fn list(&self, width: f64) -> Vec<String> {
        let t = theme::theme();
        let filtered = self.filtered.borrow();
        if filtered.is_empty() {
            return vec![
                truncate(&t.fg("muted", "  No entries found"), width, "..."),
                truncate(
                    &t.fg("muted", &format!("  (0/0){}", self.status_labels())),
                    width,
                    "...",
                ),
            ];
        }
        let (selected, count) = (self.selected.get(), filtered.len());
        let max = self.max_visible;
        let start = (selected as i64 - (max / 2) as i64)
            .min(count as i64 - max as i64)
            .max(0) as usize;
        let end = (start + max).min(count);
        let nodes = self.nodes.borrow();
        let folded = self.folded.borrow();
        let multiple_roots = self.multiple_roots.get();
        let rows: Vec<(String, String, f64, bool)> = (start..end)
            .map(|i| {
                let f = &filtered[i];
                let node = &nodes[f.node];
                let id = node.entry["id"].as_str().unwrap_or("");
                let is_selected = i == selected;
                let cursor = if is_selected {
                    t.fg("accent", "› ")
                } else {
                    "  ".into()
                };
                let display = if multiple_roots {
                    f.indent.saturating_sub(1)
                } else {
                    f.indent
                };
                let connector = f.show_connector && !f.virtual_root_child;
                let connector_at = if connector { display as i64 - 1 } else { -1 };
                let is_folded = folded.contains(id);
                let mut prefix = String::new();
                for c in 0..display * 3 {
                    let (level, pos) = (c / 3, c % 3);
                    if let Some(&(_, show)) = f.gutters.iter().find(|g| g.0 == level) {
                        prefix.push(if pos == 0 && show { '│' } else { ' ' });
                    } else if connector && level as i64 == connector_at {
                        prefix.push(match pos {
                            0 if f.is_last => '└',
                            0 => '├',
                            1 if is_folded => '⊞',
                            1 if self.is_foldable(id) => '⊟',
                            1 => '─',
                            _ => ' ',
                        });
                    } else {
                        prefix.push(' ');
                    }
                }
                let fold = if is_folded && !connector {
                    t.fg("accent", "⊞ ")
                } else {
                    String::new()
                };
                let path = if self.active_path.contains(id) {
                    t.fg("accent", "• ")
                } else {
                    String::new()
                };
                let label = node
                    .label
                    .as_ref()
                    .map_or(String::new(), |l| t.fg("warning", &format!("[{l}] ")));
                let label_time = match (&node.label, &node.label_time) {
                    (Some(_), Some(ts)) if self.show_label_times.get() => {
                        t.fg("muted", &format!("{} ", Self::label_time(ts)))
                    }
                    _ => String::new(),
                };
                let prefix_part = t.fg("dim", &prefix) + &fold + &path;
                let anchor = width_of(&prefix_part);
                let mut body =
                    prefix_part + &label + &label_time + &self.display_text(node, is_selected);
                let mut gutter = cursor;
                if is_selected {
                    gutter = t.bg("selectedBg", &gutter);
                    body = t.bg("selectedBg", &body);
                }
                (gutter, body, anchor, is_selected)
            })
            .collect();
        let mut lines = horizontal_viewport(rows, width);
        let status = format!("  ({}/{count}){}", selected + 1, self.status_labels());
        lines.push(truncate(&t.fg("muted", &status), width, "..."));
        lines
    }

    fn set_mode(&self, mode: FilterMode) {
        self.mode.set(mode);
        self.folded.borrow_mut().clear();
        self.apply_filter();
    }

    /// `TreeList.handleInput(keyData)`.
    fn handle_list_input(&self, data: &[u16]) {
        let key = String::from_utf16_lossy(data);
        let (selected, count) = (self.selected.get(), self.filtered.borrow().len());
        let last = count.saturating_sub(1);
        let mode_index = MODES
            .iter()
            .position(|m| *m == self.mode.get())
            .unwrap_or(0);
        if key_matches(&key, "tui.select.up") {
            self.selected
                .set(if selected == 0 { last } else { selected - 1 });
        } else if key_matches(&key, "tui.select.down") {
            self.selected
                .set(if selected == last { 0 } else { selected + 1 });
        } else if key_matches(&key, "app.tree.foldOrUp") {
            match self.selected_id() {
                Some(id) if self.is_foldable(&id) && !self.folded.borrow().contains(&id) => {
                    self.folded.borrow_mut().insert(id);
                    self.apply_filter();
                }
                _ => self.selected.set(self.branch_segment_start(true)),
            }
        } else if key_matches(&key, "app.tree.unfoldOrDown") {
            match self.selected_id() {
                Some(id) if self.folded.borrow().contains(&id) => {
                    self.folded.borrow_mut().remove(&id);
                    self.apply_filter();
                }
                _ => self.selected.set(self.branch_segment_start(false)),
            }
        } else if key_matches(&key, "tui.editor.cursorLeft")
            || key_matches(&key, "tui.select.pageUp")
        {
            self.selected.set(selected.saturating_sub(self.max_visible));
        } else if key_matches(&key, "tui.editor.cursorRight")
            || key_matches(&key, "tui.select.pageDown")
        {
            self.selected.set((selected + self.max_visible).min(last));
        } else if key_matches(&key, "tui.select.confirm") {
            if let Some(id) = self.selected_id() {
                (self.on_select)(id);
            }
        } else if key_matches(&key, "app.message.copy") {
            let text = self.selected_id().and_then(|id| self.copy_text(&id));
            (self.on_copy)(text);
        } else if key_matches(&key, "tui.select.cancel") {
            if self.query.borrow().is_empty() {
                (self.on_cancel)();
            } else {
                self.query.borrow_mut().clear();
                self.folded.borrow_mut().clear();
                self.apply_filter();
            }
        } else if key_matches(&key, "app.tree.filter.default") {
            self.set_mode(FilterMode::Default);
        } else if let Some(mode) = [
            ("app.tree.filter.noTools", FilterMode::NoTools),
            ("app.tree.filter.userOnly", FilterMode::UserOnly),
            ("app.tree.filter.labeledOnly", FilterMode::LabeledOnly),
            ("app.tree.filter.all", FilterMode::All),
        ]
        .into_iter()
        .find_map(|(id, mode)| key_matches(&key, id).then_some(mode))
        {
            self.set_mode(if self.mode.get() == mode {
                FilterMode::Default
            } else {
                mode
            });
        } else if key_matches(&key, "app.tree.filter.cycleBackward") {
            self.set_mode(MODES[(mode_index + MODES.len() - 1) % MODES.len()]);
        } else if key_matches(&key, "app.tree.filter.cycleForward") {
            self.set_mode(MODES[(mode_index + 1) % MODES.len()]);
        } else if key_matches(&key, "tui.editor.deleteCharBackward") {
            let mut query = self.query.borrow_mut();
            if query.pop().is_some() {
                drop(query);
                self.folded.borrow_mut().clear();
                self.apply_filter();
            }
        } else if key_matches(&key, "app.tree.editLabel") {
            if let Some(id) = self.selected_id() {
                let label = self
                    .by_id
                    .get(&id)
                    .and_then(|&i| self.nodes.borrow()[i].label.clone());
                self.label_input.set_value(label.as_deref().unwrap_or(""));
                *self.labelling.borrow_mut() = Some(id);
            }
        } else if key_matches(&key, "app.tree.toggleLabelTimestamp") {
            self.show_label_times.set(!self.show_label_times.get());
        } else {
            let control = key
                .chars()
                .any(|c| (c as u32) < 32 || c == '\x7f' || ('\u{80}'..='\u{9f}').contains(&c));
            if !control && !key.is_empty() {
                self.query.borrow_mut().push_str(&key);
                self.folded.borrow_mut().clear();
                self.apply_filter();
            }
        }
    }

    /// `getEntryCopyText(node)`.
    fn copy_text(&self, id: &str) -> Option<String> {
        let e = self.entry_of(id)?;
        let m = &e["message"];
        let text = match e["type"].as_str() {
            Some("message") if m["role"] == "bashExecution" => {
                m["command"].as_str().map(String::from)
            }
            Some("message") if m.get("content").is_some() => {
                let text = extract_full(&m["content"]);
                if text.is_empty() && m["role"] == "assistant" {
                    m["errorMessage"].as_str().map(String::from)
                } else {
                    Some(text)
                }
            }
            Some("compaction" | "branch_summary") => e["summary"].as_str().map(String::from),
            _ => None,
        };
        text.filter(|t| !t.trim().is_empty())
    }

    /// `LabelInput.handleInput(keyData)`.
    fn handle_label_input(&self, data: &[u16]) {
        let key = String::from_utf16_lossy(data);
        if key_matches(&key, "tui.select.confirm") {
            let value = self.label_input.get_value().trim().to_string();
            let label = (!value.is_empty()).then_some(value);
            let Some(id) = self.labelling.borrow_mut().take() else {
                return;
            };
            if let Some(&i) = self.by_id.get(&id) {
                let mut nodes = self.nodes.borrow_mut();
                nodes[i].label_time = label
                    .as_ref()
                    .map(|_| super::super::session::iso_timestamp(super::super::ai::now_ms()));
                nodes[i].label = label.clone();
            }
            (self.on_label)(id, label);
        } else if key_matches(&key, "tui.select.cancel") {
            *self.labelling.borrow_mut() = None;
        } else {
            self.label_input.handle_input(data);
        }
    }
}

impl Component for TreeSelector {
    fn render(&self, width: f64) -> Vec<String> {
        let t = theme::theme();
        let border = DynamicBorder("border").render(width);
        let mut lines = vec![String::new()];
        lines.extend(border.iter().cloned());
        lines.extend(Text::new(&t.bold("  Session Tree"), 1.0, 0.0).render(width));
        lines.extend(help_lines(width));
        let query = self.query.borrow();
        let search = if query.is_empty() {
            format!("  {} ", t.fg("muted", "Type to search:"))
        } else {
            format!(
                "  {} {}",
                t.fg("muted", "Type to search:"),
                t.fg("accent", &query)
            )
        };
        let labelling = self.labelling.borrow().is_some();
        lines.push(if self.focused.get() && !labelling {
            format!(
                "{}{CURSOR_MARKER}\x1b[7m \x1b[27m",
                truncate(&search, (width - 1.0).max(0.0), "...")
            )
        } else {
            truncate(&search, width, "...")
        });
        lines.extend(border.iter().cloned());
        lines.push(String::new());
        if labelling {
            let indent = "  ";
            lines.push(truncate(
                &format!("{indent}{}", t.fg("muted", "Label (empty to remove):")),
                width,
                "...",
            ));
            for line in self.label_input.render(width - 2.0) {
                lines.push(truncate(&format!("{indent}{line}"), width, "..."));
            }
            let hints = format!(
                "{}  {}",
                key_hint("tui.select.confirm", "save"),
                key_hint("tui.select.cancel", "cancel")
            );
            lines.push(truncate(&format!("{indent}{hints}"), width, "..."));
        } else {
            lines.extend(self.list(width));
        }
        lines.push(String::new());
        lines.extend(border);
        lines
    }

    fn accepts_input(&self) -> bool {
        true
    }

    fn captures_viewport_input(&self) -> bool {
        self.labelling.borrow().is_none()
    }

    fn handle_input(&self, data: &[u16]) {
        if self.labelling.borrow().is_some() {
            self.handle_label_input(data);
        } else {
            self.handle_list_input(data);
        }
    }

    fn set_focused(&self, focused: bool) {
        self.focused.set(focused);
        self.label_input.set_focused(focused);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn entry(
        id: &str,
        parent: Option<&str>,
        ts: &str,
        kind: &str,
        role: &str,
        text: &str,
    ) -> Value {
        let mut e = json!({"type": kind, "id": id, "parentId": parent, "timestamp": format!("2026-01-01T00:00:{ts}.000Z")});
        if kind == "message" {
            e["message"] = json!({"role": role, "content": text});
        }
        e
    }

    fn rows(selector: &TreeSelector) -> Vec<String> {
        let lines = selector.list(80.0);
        let lines = &lines[..lines.len() - 1];
        lines
            .iter()
            .map(|l| {
                super::super::super::ansi::strip_ansi(l)
                    .trim_end()
                    .to_string()
            })
            .collect()
    }

    #[test]
    fn branches_put_the_active_path_first_and_filters_hide_bookkeeping() {
        let entries = vec![
            entry("u1", None, "01", "message", "user", "first"),
            entry("a1", Some("u1"), "02", "message", "assistant", "reply one"),
            entry("u2", Some("a1"), "03", "message", "user", "old branch"),
            entry("m1", Some("a1"), "04", "model_change", "", ""),
            entry("u3", Some("m1"), "05", "message", "user", "new branch"),
        ];
        let selector = TreeSelector::new(
            entries,
            Some("u3".into()),
            20.0,
            None,
            FilterMode::Default,
            String::new(),
            Rc::new(|_| {}),
            Rc::new(|| {}),
            Rc::new(|_, _| {}),
            Rc::new(|_| {}),
        );
        assert_eq!(
            rows(&selector),
            [
                "  • user: first",
                "  • assistant: reply one",
                "› ├─ • user: new branch",
                "  └─ user: old branch",
            ]
        );
        assert_eq!(selector.selected_id().as_deref(), Some("u3"));
        // Ctrl+A shows everything, the model change too; Ctrl+U only user messages.
        selector.handle_input(&[0x01]);
        assert!(rows(&selector).iter().any(|r| r.contains("[model: ]")));
        selector.handle_input(&[0x15]);
        assert_eq!(rows(&selector).len(), 3);
        // Typing searches.
        selector.handle_input(&[0x15]);
        for c in "old".encode_utf16() {
            selector.handle_input(&[c]);
        }
        assert_eq!(rows(&selector), ["› user: old branch"]);
    }

    #[test]
    fn help_keys_share_modifiers_and_use_arrows() {
        assert_eq!(help_keys(&["tui.select.up", "tui.select.down"]), "↑/↓");
        assert_eq!(
            help_keys(&["app.tree.filter.default", "app.tree.filter.all"]),
            "ctrl+d/a"
        );
        assert_eq!(
            help_keys(&[
                "app.tree.filter.cycleForward",
                "app.tree.filter.cycleBackward"
            ]),
            "ctrl+o/shift+ctrl+o"
        );
    }
}
