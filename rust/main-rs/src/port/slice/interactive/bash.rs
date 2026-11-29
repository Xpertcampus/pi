//! `components/bash-execution.ts`: a `!` command's output between two borders, with a spinner while it runs.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use tui_rs::components::{Loader, Spacer, Text};
use tui_rs::tui::{Component, Container, TuiRef};

use super::super::ansi::strip_ansi;
use super::super::session::bash_truncation_note;
use super::super::tools::truncate::{DEFAULT_MAX_BYTES, DEFAULT_MAX_LINES, truncate_tail};
use super::components::{DynamicBorder, key_hint, key_text};
use super::theme;

/// Preview line limit when collapsed.
const PREVIEW_LINES: usize = 20;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Status {
    Running,
    Complete,
    Cancelled,
    Error,
}

/// `BashExecutionComponent`.
pub struct BashExecution {
    command: String,
    /// `dim` for `!!` commands (excluded from the context), else `bashMode`.
    color_key: &'static str,
    output_pad: f64,
    output_lines: RefCell<Vec<String>>,
    status: Cell<Status>,
    exit_code: Cell<Option<i64>>,
    truncated: Cell<bool>,
    full_output_path: RefCell<Option<String>>,
    full_output_error: RefCell<Option<String>>,
    expanded: Cell<bool>,
    container: Rc<Container>,
    content: Rc<Container>,
    loader: Rc<Loader>,
}

impl BashExecution {
    pub fn new(
        command: &str,
        ui: TuiRef,
        exclude_from_context: bool,
        output_pad: f64,
    ) -> Rc<BashExecution> {
        let color_key = if exclude_from_context {
            "dim"
        } else {
            "bashMode"
        };
        let loader = Loader::new(
            Some(ui),
            move |s| theme::theme().fg(color_key, s),
            |s| theme::theme().fg("muted", s),
            &format!("Running... ({} to cancel)", key_text("app.interrupt")),
        );
        let row = Rc::new(BashExecution {
            command: command.to_string(),
            color_key,
            output_pad,
            output_lines: RefCell::new(Vec::new()),
            status: Cell::new(Status::Running),
            exit_code: Cell::new(None),
            truncated: Cell::new(false),
            full_output_path: RefCell::new(None),
            full_output_error: RefCell::new(None),
            expanded: Cell::new(false),
            container: Container::new(),
            content: Container::new(),
            loader: Rc::new(loader),
        });
        row.container.add_child(Rc::new(Spacer::new(1.0)));
        row.container.add_child(Rc::new(DynamicBorder(color_key)));
        row.container.add_child(row.content.clone());
        row.container.add_child(Rc::new(DynamicBorder(color_key)));
        row.update_display();
        row
    }

    pub fn set_expanded(&self, expanded: bool) {
        self.expanded.set(expanded);
        self.update_display();
    }

    /// `appendOutput(chunk)`: a chunk's first line continues the last one.
    pub fn append_output(&self, chunk: &str) {
        let clean = strip_ansi(chunk).replace("\r\n", "\n").replace('\r', "\n");
        let new_lines: Vec<&str> = clean.split('\n').collect();
        {
            let mut lines = self.output_lines.borrow_mut();
            match lines.last_mut() {
                Some(last) => {
                    last.push_str(new_lines[0]);
                    lines.extend(new_lines[1..].iter().map(|l| l.to_string()));
                }
                None => lines.extend(new_lines.iter().map(|l| l.to_string())),
            }
        }
        self.update_display();
    }

    /// `setComplete(exitCode, cancelled, truncationResult, fullOutputPath, fullOutputError)`.
    pub fn set_complete(
        &self,
        exit_code: Option<i64>,
        cancelled: bool,
        truncated: bool,
        full_output_path: Option<String>,
        full_output_error: Option<String>,
    ) {
        self.exit_code.set(exit_code);
        self.status.set(match (cancelled, exit_code) {
            (true, _) => Status::Cancelled,
            (false, Some(code)) if code != 0 => Status::Error,
            _ => Status::Complete,
        });
        self.truncated.set(truncated);
        *self.full_output_path.borrow_mut() = full_output_path;
        *self.full_output_error.borrow_mut() = full_output_error;
        self.loader.stop();
        self.update_display();
    }

    fn update_display(&self) {
        let t = theme::theme();
        let full = self.output_lines.borrow().join("\n");
        let context = truncate_tail(&full, DEFAULT_MAX_LINES, DEFAULT_MAX_BYTES);
        let available: Vec<&str> = if context.content.is_empty() {
            Vec::new()
        } else {
            context.content.split('\n').collect()
        };
        let preview = &available[available.len().saturating_sub(PREVIEW_LINES)..];
        let hidden = available.len() - preview.len();
        self.content.clear();
        let header = t.fg(self.color_key, &t.bold(&format!("$ {}", self.command)));
        self.content
            .add_child(Rc::new(Text::new(&header, self.output_pad, 0.0)));
        if !available.is_empty() {
            let shown = if self.expanded.get() {
                &available[..]
            } else {
                preview
            };
            let styled: Vec<String> = shown.iter().map(|l| t.fg("muted", l)).collect();
            let text = format!("\n{}", styled.join("\n"));
            if self.expanded.get() {
                self.content
                    .add_child(Rc::new(Text::new(&text, self.output_pad, 0.0)));
            } else {
                self.content.add_child(Rc::new(LastVisualLines {
                    text: Text::new(&text, self.output_pad, 0.0),
                    max: PREVIEW_LINES,
                }));
            }
        }
        if self.status.get() == Status::Running {
            self.content.add_child(self.loader.clone());
            return;
        }
        let mut parts = Vec::new();
        if hidden > 0 {
            parts.push(if self.expanded.get() {
                format!(
                    "{}{}{}",
                    t.fg("muted", "("),
                    key_hint("app.tools.expand", "to collapse"),
                    t.fg("muted", ")")
                )
            } else {
                format!(
                    "{}{}{}",
                    t.fg("muted", &format!("... {hidden} more lines (")),
                    key_hint("app.tools.expand", "to expand"),
                    t.fg("muted", ")")
                )
            });
        }
        match self.status.get() {
            Status::Cancelled => parts.push(t.fg("warning", "(cancelled)")),
            Status::Error => {
                let code = self
                    .exit_code
                    .get()
                    .map_or("undefined".into(), |c| c.to_string());
                parts.push(t.fg("error", &format!("(exit {code})")));
            }
            _ => {}
        }
        if self.truncated.get() || context.truncated {
            let note = bash_truncation_note(&serde_json::json!({
                "fullOutputPath": *self.full_output_path.borrow(),
                "fullOutputError": *self.full_output_error.borrow(),
            }));
            parts.push(t.fg("warning", &note));
        }
        if !parts.is_empty() {
            let text = format!("\n{}", parts.join("\n"));
            self.content
                .add_child(Rc::new(Text::new(&text, self.output_pad, 0.0)));
        }
    }
}

impl Component for BashExecution {
    fn render(&self, width: f64) -> Vec<String> {
        self.container.render(width)
    }

    fn invalidate(&self) {
        self.container.invalidate();
        self.update_display();
    }
}

/// `truncateToVisualLines(text, max, width, outputPad)`: the last `max` wrapped lines.
struct LastVisualLines {
    text: Text,
    max: usize,
}

impl Component for LastVisualLines {
    fn render(&self, width: f64) -> Vec<String> {
        let lines = self.text.render(width);
        lines[lines.len().saturating_sub(self.max)..].to_vec()
    }

    fn invalidate(&self) {
        self.text.invalidate();
    }
}
