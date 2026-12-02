//! `SessionSelectorComponent` (`components/session-selector.ts`): the `/resume` picker over the sessions of the
//! current folder or of all folders, threaded, by recency or by relevance, with search, a named filter, delete
//! (confirmed) and rename.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::{Rc, Weak};

use tui_rs::components::Text;
use tui_rs::editor::Field;
use tui_rs::runtime::{self, Timer};
use tui_rs::tui::Component;
use tui_rs::utils::{truncate_to_width, width_of};

use super::components::{DynamicBorder, key_hint, key_matches, key_text};
use super::session_list::{self, FlatSession, SessionInfo, SortMode};
use super::theme;

/// Max sessions visible.
const MAX_VISIBLE: usize = 10;

fn truncate(text: &str, width: f64, ellipsis: &str) -> String {
    truncate_to_width(text.into(), width, Some(ellipsis.into()), None).unwrap_or_default()
}

/// Where the sessions are listed from: the current folder's session dir, and the agent dir's `sessions` (none in
/// memory: the original lists an empty path there).
pub struct SessionDirs {
    pub current: PathBuf,
    pub all: Option<PathBuf>,
}

/// `deleteSessionFile(path)`: the `trash` command first, then a permanent delete. `Ok(true)` when trashed.
fn delete_session_file(path: &str) -> Result<bool, String> {
    let args: Vec<&str> = if path.starts_with('-') {
        vec!["--", path]
    } else {
        vec![path]
    };
    let trash = std::process::Command::new("trash").args(&args).output();
    if trash.as_ref().is_ok_and(|o| o.status.success()) || !std::path::Path::new(path).exists() {
        return Ok(true);
    }
    std::fs::remove_file(path).map(|()| false).map_err(|e| {
        let mut parts = Vec::new();
        match &trash {
            Err(e) => parts.push(e.to_string()),
            Ok(o) => {
                let stderr = String::from_utf8_lossy(&o.stderr);
                if let Some(line) = stderr.trim().lines().next() {
                    parts.push(line.to_string());
                }
            }
        }
        let hint: String = parts.join(" · ").chars().take(200).collect();
        if hint.is_empty() {
            e.to_string()
        } else {
            format!("{e} (trash: {hint})")
        }
    })
}

pub struct SessionSelector {
    this: Weak<SessionSelector>,
    dirs: SessionDirs,
    home: String,
    current_path: Option<String>,
    all_scope: Cell<bool>,
    sort: Cell<SortMode>,
    named_only: Cell<bool>,
    show_path: Cell<bool>,
    current_sessions: RefCell<Option<Vec<SessionInfo>>>,
    all_sessions: RefCell<Option<Vec<SessionInfo>>>,
    rows: RefCell<Vec<FlatSession>>,
    selected: Cell<usize>,
    selection_touched: Cell<bool>,
    search: Rc<Field>,
    confirming_delete: RefCell<Option<String>>,
    /// The header's message (an error or not) and the timer that hides it.
    status: RefCell<Option<(bool, String)>>,
    status_timer: Cell<Option<Timer>>,
    /// The session being renamed, while the rename panel shows.
    renaming: RefCell<Option<String>>,
    rename_input: Rc<Field>,
    on_select: Rc<dyn Fn(String)>,
    on_cancel: Rc<dyn Fn()>,
    request_render: Rc<dyn Fn()>,
}

impl SessionSelector {
    pub fn new(
        dirs: SessionDirs,
        home: String,
        current_path: Option<String>,
        on_select: Rc<dyn Fn(String)>,
        on_cancel: Rc<dyn Fn()>,
        request_render: Rc<dyn Fn()>,
    ) -> Rc<SessionSelector> {
        let selector = Rc::new_cyclic(|this| SessionSelector {
            this: this.clone(),
            dirs,
            home,
            current_path: current_path.map(|p| path_key(&p)),
            all_scope: Cell::new(false),
            sort: Cell::new(SortMode::Threaded),
            named_only: Cell::new(false),
            show_path: Cell::new(false),
            current_sessions: RefCell::new(None),
            all_sessions: RefCell::new(None),
            rows: RefCell::new(Vec::new()),
            selected: Cell::new(0),
            selection_touched: Cell::new(false),
            search: Field::new(),
            confirming_delete: RefCell::new(None),
            status: RefCell::new(None),
            status_timer: Cell::new(None),
            renaming: RefCell::new(None),
            rename_input: Field::new(),
            on_select,
            on_cancel,
            request_render,
        });
        let weak = selector.this.clone();
        *selector.rename_input.on_submit.borrow_mut() = Some(Rc::new(move |value: String| {
            if let Some(s) = weak.upgrade() {
                s.confirm_rename(&value);
            }
        }));
        selector.load_scope();
        selector
    }

    fn sessions(&self) -> Vec<SessionInfo> {
        let list = if self.all_scope.get() {
            &self.all_sessions
        } else {
            &self.current_sessions
        };
        list.borrow().clone().unwrap_or_default()
    }

    /// `loadScope(scope)`: the listing, read now.
    fn load_scope(&self) {
        if self.all_scope.get() {
            let all = self
                .dirs
                .all
                .as_deref()
                .map_or(Vec::new(), session_list::list_all);
            *self.all_sessions.borrow_mut() = Some(all);
        } else {
            *self.current_sessions.borrow_mut() = Some(session_list::list(&self.dirs.current));
        }
        self.set_sessions();
    }

    /// `setSessions(sessions)`: listed again, the touched selection kept on its session.
    fn set_sessions(&self) {
        let selected = self
            .selection_touched
            .get()
            .then(|| self.selected_path())
            .flatten();
        self.filter();
        if !self.selection_touched.get() {
            self.selected.set(0);
        } else if let Some(path) = selected {
            let index = self
                .rows
                .borrow()
                .iter()
                .position(|r| r.session.path == path);
            if let Some(i) = index {
                self.selected.set(i);
            }
        }
    }

    fn selected_path(&self) -> Option<String> {
        self.rows
            .borrow()
            .get(self.selected.get())
            .map(|r| r.session.path.clone())
    }

    /// `filterSessions(query)`: threads without a search, else a flat list.
    fn filter(&self) {
        let query = self.search.get_value();
        let sessions: Vec<SessionInfo> = (self.sessions().into_iter())
            .filter(|s| {
                !self.named_only.get() || s.name.as_deref().is_some_and(|n| !n.trim().is_empty())
            })
            .collect();
        let rows = if self.sort.get() == SortMode::Threaded && query.trim().is_empty() {
            session_list::threaded(&sessions)
        } else {
            (session_list::filter_and_sort(&sessions, &query, self.sort.get()).into_iter())
                .map(|session| FlatSession {
                    session,
                    depth: 0,
                    is_last: true,
                    ancestor_continues: Vec::new(),
                })
                .collect()
        };
        self.selected
            .set(self.selected.get().min(rows.len().saturating_sub(1)));
        *self.rows.borrow_mut() = rows;
    }

    fn is_current(&self, path: &str) -> bool {
        self.current_path.as_deref() == Some(path_key(path).as_str())
    }

    /// `setStatusMessage(message, autoHideMs)`.
    fn set_status(&self, error: bool, message: &str, hide_ms: f64) {
        if let Some(timer) = self.status_timer.take() {
            runtime::clear_timeout(timer);
        }
        *self.status.borrow_mut() = Some((error, message.to_string()));
        let weak = self.this.clone();
        self.status_timer
            .set(Some(runtime::set_timeout(hide_ms, move || {
                if let Some(s) = weak.upgrade() {
                    *s.status.borrow_mut() = None;
                    s.status_timer.set(None);
                    (s.request_render)();
                }
            })));
    }

    fn clear_status(&self) {
        if let Some(timer) = self.status_timer.take() {
            runtime::clear_timeout(timer);
        }
        *self.status.borrow_mut() = None;
    }

    fn start_delete(&self) {
        let Some(path) = self.selected_path() else {
            return;
        };
        if self.is_current(&path) {
            self.set_status(true, "Cannot delete the currently active session", 3000.0);
        } else {
            *self.confirming_delete.borrow_mut() = Some(path);
        }
    }

    /// `onDeleteSession(path)`: the file trashed or deleted, then the listing read again.
    fn delete(&self, path: &str) {
        match delete_session_file(path) {
            Ok(trashed) => {
                for list in [&self.current_sessions, &self.all_sessions] {
                    if let Some(sessions) = list.borrow_mut().as_mut() {
                        sessions.retain(|s| s.path != path);
                    }
                }
                self.set_sessions();
                let message = if trashed {
                    "Session moved to trash"
                } else {
                    "Session deleted"
                };
                self.set_status(false, message, 2000.0);
                self.refresh_after_mutation();
            }
            Err(e) => self.set_status(true, &format!("Failed to delete: {e}"), 3000.0),
        }
    }

    fn refresh_after_mutation(&self) {
        *self.current_sessions.borrow_mut() = None;
        *self.all_sessions.borrow_mut() = None;
        self.load_scope();
    }

    /// `confirmRename(value)`: a `session_info` entry appended to that file.
    /// shortcut: a session file this port does not open (`SessionLog::open`) is left unnamed.
    fn confirm_rename(&self, value: &str) {
        let next = value.trim_matches(tui_rs::utils::is_js_space);
        if next.is_empty() {
            return;
        }
        let target = self.renaming.borrow_mut().take();
        if let Some(target) = target {
            if let Ok(mut log) =
                super::super::session::SessionLog::open(std::path::Path::new(&target))
            {
                let _ = log.append_session_info(next);
            }
            self.refresh_after_mutation();
        }
        (self.request_render)();
    }

    fn toggle_scope(&self) {
        self.all_scope.set(!self.all_scope.get());
        let loaded = if self.all_scope.get() {
            &self.all_sessions
        } else {
            &self.current_sessions
        };
        if loaded.borrow().is_none() {
            self.load_scope();
        } else {
            self.set_sessions();
        }
    }

    /// `SessionSelectorHeader.render(width)`.
    fn header(&self, width: f64) -> Vec<String> {
        let t = theme::theme();
        let title = if self.all_scope.get() {
            "Resume Session (All)"
        } else {
            "Resume Session (Current Folder)"
        };
        let sort = match self.sort.get() {
            SortMode::Threaded => "Threaded",
            SortMode::Recent => "Recent",
            SortMode::Relevance => "Fuzzy",
        };
        let sort = t.fg("muted", "Sort: ") + &t.fg("accent", sort);
        let name = t.fg("muted", "Name: ")
            + &t.fg(
                "accent",
                if self.named_only.get() {
                    "Named"
                } else {
                    "All"
                },
            );
        let scope = if self.all_scope.get() {
            t.fg("muted", "○ Current Folder | ") + &t.fg("accent", "◉ All")
        } else {
            t.fg("accent", "◉ Current Folder") + &t.fg("muted", " | ○ All")
        };
        let right = truncate(&format!("{scope}  {name}  {sort}"), width, "");
        let left = truncate(
            &t.bold(title),
            (width - width_of(&right) - 1.0).max(0.0),
            "",
        );
        let spacing = (width - width_of(&left) - width_of(&right)).max(0.0) as usize;
        let first = format!("{left}{}{right}", " ".repeat(spacing));
        if self.confirming_delete.borrow().is_some() {
            let hint = format!(
                "Delete session? {} · {}",
                key_hint("tui.select.confirm", "confirm"),
                key_hint("tui.select.cancel", "cancel")
            );
            return vec![
                first,
                t.fg("error", &truncate(&hint, width, "…")),
                String::new(),
            ];
        }
        if let Some((error, message)) = &*self.status.borrow() {
            let color = if *error { "error" } else { "accent" };
            return vec![
                first,
                t.fg(color, &truncate(message, width, "…")),
                String::new(),
            ];
        }
        let sep = t.fg("muted", " · ");
        let hint1 = key_hint("tui.input.tab", "scope")
            + &sep
            + &t.fg("muted", "re:<pattern> regex · \"phrase\" exact");
        let path = if self.show_path.get() {
            "(on)"
        } else {
            "(off)"
        };
        let hint2 = [
            key_hint("app.session.toggleSort", "sort"),
            key_hint("app.session.toggleNamedFilter", "named"),
            key_hint("app.session.delete", "delete"),
            key_hint("app.session.togglePath", &format!("path {path}")),
            key_hint("app.session.rename", "rename"),
        ]
        .join(&sep);
        vec![
            first,
            truncate(&hint1, width, "…"),
            truncate(&hint2, width, "…"),
        ]
    }

    /// `SessionList.render(width)`.
    fn list(&self, width: f64) -> Vec<String> {
        let t = theme::theme();
        let mut lines = self.search.render(width);
        lines.push(String::new());
        let rows = self.rows.borrow();
        if rows.is_empty() {
            let toggle = key_text("app.session.toggleNamedFilter");
            let tab = key_text("tui.input.tab");
            let message = match (self.named_only.get(), self.all_scope.get()) {
                (true, true) => format!("  No named sessions found. Press {toggle} to show all."),
                (true, false) => format!(
                    "  No named sessions in current folder. Press {toggle} to show all, or {tab} to view all."
                ),
                (false, true) => "  No sessions found".into(),
                (false, false) => {
                    format!("  No sessions in current folder. Press {tab} to view all.")
                }
            };
            lines.push(t.fg("muted", &truncate(&message, width, "…")));
            return lines;
        }
        let (selected, count) = (self.selected.get(), rows.len());
        let start = (selected as i64 - (MAX_VISIBLE / 2) as i64)
            .min(count as i64 - MAX_VISIBLE as i64)
            .max(0) as usize;
        let end = (start + MAX_VISIBLE).min(count);
        let now = super::super::ai::now_ms() as f64;
        let confirming = self.confirming_delete.borrow().clone();
        for (i, row) in rows.iter().enumerate().take(end).skip(start) {
            let s = &row.session;
            let is_selected = i == selected;
            let deleting = confirming.as_deref() == Some(s.path.as_str());
            let prefix = if row.depth == 0 {
                String::new()
            } else {
                let parts: String = row
                    .ancestor_continues
                    .iter()
                    .map(|c| if *c { "│  " } else { "   " })
                    .collect();
                parts + if row.is_last { "└─ " } else { "├─ " }
            };
            let shown = s.name.as_deref().unwrap_or(&s.first_message);
            let cleaned: String = shown
                .chars()
                .map(|c| {
                    if (c as u32) < 0x20 || c == '\x7f' {
                        ' '
                    } else {
                        c
                    }
                })
                .collect();
            let message = cleaned.trim_matches(tui_rs::utils::is_js_space);
            let mut right = format!(
                "{} {}",
                s.message_count,
                session_list::format_session_date(s.modified, now)
            );
            if self.all_scope.get() && !s.cwd.is_empty() {
                right = format!("{} {right}", super::tools::shorten_path(&s.cwd, &self.home));
            }
            if self.show_path.get() {
                right = format!(
                    "{} {right}",
                    super::tools::shorten_path(&s.path, &self.home)
                );
            }
            let cursor = if is_selected {
                t.fg("accent", "› ")
            } else {
                "  ".into()
            };
            let available = width - 2.0 - width_of(&prefix) - (width_of(&right) + 2.0);
            let message = truncate(message, available.max(10.0), "…");
            let color = if deleting {
                Some("error")
            } else if self.is_current(&s.path) {
                Some("accent")
            } else if s.name.is_some() {
                Some("warning")
            } else {
                None
            };
            let mut styled = color.map_or(message.clone(), |c| t.fg(c, &message));
            if is_selected {
                styled = t.bold(&styled);
            }
            let left = cursor + &t.fg("dim", &prefix) + &styled;
            let spacing = (width - width_of(&left) - width_of(&right)).max(1.0) as usize;
            let right = t.fg(if deleting { "error" } else { "dim" }, &right);
            let mut line = format!("{left}{}{right}", " ".repeat(spacing));
            if is_selected {
                line = t.bg("selectedBg", &line);
            }
            lines.push(truncate(&line, width, "..."));
        }
        if start > 0 || end < count {
            let text = format!("  ({}/{count})", selected + 1);
            lines.push(t.fg("muted", &truncate(&text, width, "")));
        }
        lines
    }

    /// `SessionList.handleInput(data)`.
    fn handle_list_input(&self, data: &[u16]) {
        let key = String::from_utf16_lossy(data);
        let confirming = self.confirming_delete.borrow().clone();
        if let Some(path) = confirming {
            if key_matches(&key, "tui.select.confirm") {
                *self.confirming_delete.borrow_mut() = None;
                self.delete(&path);
            } else if key_matches(&key, "tui.select.cancel") {
                *self.confirming_delete.borrow_mut() = None;
            }
            return;
        }
        if key_matches(&key, "tui.input.tab") {
            return self.toggle_scope();
        }
        if key_matches(&key, "app.session.toggleSort") {
            self.sort.set(match self.sort.get() {
                SortMode::Threaded => SortMode::Recent,
                SortMode::Recent => SortMode::Relevance,
                SortMode::Relevance => SortMode::Threaded,
            });
            return self.filter();
        }
        if key_matches(&key, "app.session.toggleNamedFilter") {
            self.named_only.set(!self.named_only.get());
            return self.filter();
        }
        if key_matches(&key, "app.session.togglePath") {
            return self.show_path.set(!self.show_path.get());
        }
        if key_matches(&key, "app.session.delete") {
            return self.start_delete();
        }
        if key_matches(&key, "app.session.rename") {
            if let Some(path) = self.selected_path() {
                let name = self
                    .sessions()
                    .into_iter()
                    .find(|s| s.path == path)
                    .and_then(|s| s.name);
                self.rename_input.set_value(name.as_deref().unwrap_or(""));
                self.rename_input.set_focused(true);
                *self.renaming.borrow_mut() = Some(path);
            }
            return;
        }
        if key_matches(&key, "app.session.deleteNoninvasive") {
            if self.search.get_value().is_empty() {
                self.start_delete();
            } else {
                self.handle_search_input(data);
            }
            return;
        }
        self.selection_touched.set(true);
        let (selected, count) = (self.selected.get(), self.rows.borrow().len());
        let last = count.saturating_sub(1);
        if key_matches(&key, "tui.select.up") {
            self.selected.set(selected.saturating_sub(1));
        } else if key_matches(&key, "tui.select.down") {
            self.selected.set((selected + 1).min(last));
        } else if key_matches(&key, "tui.select.pageUp") {
            self.selected.set(selected.saturating_sub(MAX_VISIBLE));
        } else if key_matches(&key, "tui.select.pageDown") {
            self.selected.set((selected + MAX_VISIBLE).min(last));
        } else if key_matches(&key, "tui.select.confirm") {
            if let Some(path) = self.selected_path() {
                self.clear_status();
                (self.on_select)(path);
            }
        } else if key_matches(&key, "tui.select.cancel") {
            self.clear_status();
            (self.on_cancel)();
        } else {
            self.handle_search_input(data);
        }
    }

    /// A changed, non-empty query selects the top row, the best match.
    fn handle_search_input(&self, data: &[u16]) {
        let previous = self.search.get_value();
        self.search.handle_input(data);
        let query = self.search.get_value();
        if query == previous {
            return;
        }
        self.filter();
        if !query.trim().is_empty() {
            self.selected.set(0);
            self.selection_touched.set(false);
        }
    }
}

/// `getSessionPathKey(path)`: the real path.
fn path_key(path: &str) -> String {
    std::fs::canonicalize(path).map_or(path.to_string(), |p| p.to_string_lossy().into_owned())
}

impl Component for SessionSelector {
    /// `buildBaseLayout(content)`: the header over the list, or the rename panel alone.
    fn render(&self, width: f64) -> Vec<String> {
        let t = theme::theme();
        let border = DynamicBorder("accent").render(width);
        let mut lines = vec![String::new()];
        lines.extend(border.iter().cloned());
        lines.push(String::new());
        if self.renaming.borrow().is_some() {
            let hint = format!(
                "{} to save · {} to cancel",
                key_text("tui.input.submit"),
                key_text("tui.select.cancel")
            );
            lines.extend(Text::new(&t.bold("Rename Session"), 1.0, 0.0).render(width));
            lines.push(String::new());
            lines.extend(self.rename_input.render(width));
            lines.push(String::new());
            lines.extend(Text::new(&t.fg("muted", &hint), 1.0, 0.0).render(width));
        } else {
            lines.extend(self.header(width));
            lines.push(String::new());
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
        self.renaming.borrow().is_none()
    }

    fn handle_input(&self, data: &[u16]) {
        if self.renaming.borrow().is_some() {
            if key_matches(&String::from_utf16_lossy(data), "tui.select.cancel") {
                *self.renaming.borrow_mut() = None;
            } else {
                self.rename_input.handle_input(data);
            }
            return;
        }
        self.handle_list_input(data);
    }

    fn set_focused(&self, focused: bool) {
        self.search.set_focused(focused);
        self.rename_input.set_focused(focused);
    }
}
