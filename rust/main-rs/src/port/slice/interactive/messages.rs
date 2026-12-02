//! The chat components of slice 2: `UserMessageComponent` (`components/user-message.ts`),
//! `AssistantMessageComponent` (`components/assistant-message.ts`), the status indicators
//! (`components/status-indicator.ts`, `components/countdown-timer.ts`) and the Markdown theme
//! (`theme/theme.ts` `getMarkdownTheme`, `highlightCode`).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use serde_json::Value;
use tui_rs::components::{BgBox, Loader, Spacer, Text};
use tui_rs::markdown::{self as md, Markdown};
use tui_rs::runtime::{self, Interval};
use tui_rs::tui::{Component, ComponentRef, Container, TuiRef};
use tui_rs::utils;

use super::super::highlight;
use super::components::key_text;
use super::theme;

const OSC133_ZONE_START: &str = "\x1b]133;A\x07";
const OSC133_ZONE_END: &str = "\x1b]133;B\x07";
const OSC133_ZONE_FINAL: &str = "\x1b]133;C\x07";

/// `outputPad` (setting default 1; `interactive::prepare` declines the setting).
pub const OUTPUT_PAD: f64 = 1.0;

fn fg(token: &'static str) -> md::Style {
    Some(Rc::new(move |t: &str| theme::theme().fg(token, t)))
}

/// `buildCliHighlightTheme(theme)`: each scope's formatter as the text it puts around a line.
fn cli_highlight_theme(t: &theme::Theme) -> highlight::Theme {
    let units = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
    let fg = |token: &str| {
        let (before, after) = t.fg_wrap(token);
        (units(&before), units(&after))
    };
    // chalk's modifiers wrap a line plainly: a highlighted line holds no escape or line break of its own.
    let modifier = |open: &str, close: &str| (units(open), units(close));
    [
        ("default", fg("text")),
        ("keyword", fg("syntaxKeyword")),
        ("built_in", fg("syntaxType")),
        ("literal", fg("syntaxNumber")),
        ("number", fg("syntaxNumber")),
        ("regexp", fg("syntaxString")),
        ("string", fg("syntaxString")),
        ("subst", fg("text")),
        ("comment", fg("syntaxComment")),
        ("doctag", fg("syntaxComment")),
        ("meta", fg("muted")),
        ("function", fg("syntaxFunction")),
        ("title", fg("syntaxFunction")),
        ("class", fg("syntaxType")),
        ("type", fg("syntaxType")),
        ("tag", fg("syntaxPunctuation")),
        ("name", fg("syntaxKeyword")),
        ("attr", fg("syntaxVariable")),
        ("variable", fg("syntaxVariable")),
        ("params", fg("syntaxVariable")),
        ("operator", fg("syntaxOperator")),
        ("punctuation", fg("syntaxPunctuation")),
        ("emphasis", modifier("\x1b[3m", "\x1b[23m")),
        ("strong", modifier("\x1b[1m", "\x1b[22m")),
        ("link", modifier("\x1b[4m", "\x1b[24m")),
        ("addition", fg("toolDiffAdded")),
        ("deletion", fg("toolDiffRemoved")),
    ]
    .into_iter()
    .map(|(scope, pair)| (scope.to_string(), pair))
    .collect()
}

/// `highlightCode(code, lang)`: a language highlight.js knows, else the plain code block colour.
pub fn highlight_code(code: &str, lang: Option<&str>) -> Vec<String> {
    let t = theme::theme();
    let plain = || {
        code.split('\n')
            .map(|line| t.fg("mdCodeBlock", line))
            .collect()
    };
    let Some(lang) = lang.filter(|l| !l.is_empty() && highlight::supports_language(l)) else {
        return plain();
    };
    match highlight::highlight(code, lang, &cli_highlight_theme(&t)) {
        Ok(html) => html.split('\n').map(str::to_string).collect(),
        Err(_) => plain(),
    }
}

/// `getMarkdownThemeWithSettings()`: `getMarkdownTheme()` with the default `codeBlockIndent`.
pub fn markdown_theme() -> md::Theme {
    md::Theme {
        heading: fg("mdHeading"),
        link: fg("mdLink"),
        link_url: fg("mdLinkUrl"),
        code: fg("mdCode"),
        code_block: fg("mdCodeBlock"),
        code_block_border: fg("mdCodeBlockBorder"),
        quote: fg("mdQuote"),
        quote_border: fg("mdQuoteBorder"),
        hr: fg("mdHr"),
        list_bullet: fg("mdListBullet"),
        bold: Some(Rc::new(|t: &str| theme::theme().bold(t))),
        italic: Some(Rc::new(|t: &str| theme::theme().italic(t))),
        underline: Some(Rc::new(|t: &str| theme::theme().underline(t))),
        strikethrough: Some(Rc::new(|t: &str| theme::theme().strikethrough(t))),
        highlight_code: Some(Rc::new(highlight_code)),
        code_block_indent: Some("  ".into()),
    }
}

/// Markdown options; `transform` is `createMarkdownTransform` with no extension transformers, the identity.
pub fn markdown_options(user: bool, hyperlinks: bool) -> md::Options {
    md::Options {
        preserve_ordered_list_markers: user,
        preserve_backslash_escapes: user,
        render_latex: true,
        transform: None,
        hyperlinks,
    }
}

/// The OSC 133 prompt zone around a message's lines (`zoneLines`).
fn zoned(mut lines: Vec<String>) -> Vec<String> {
    if lines.is_empty() {
        return lines;
    }
    lines[0] = format!("{OSC133_ZONE_START}{}", lines[0]);
    let last = lines.len() - 1;
    lines[last] = format!("{OSC133_ZONE_END}{OSC133_ZONE_FINAL}{}", lines[last]);
    lines
}

// ---- UserMessageComponent ----

/// `UserMessageComponent`: the text as Markdown on the user message background.
pub struct UserMessage {
    container: Rc<Container>,
}

impl UserMessage {
    pub fn new(text: &str, hyperlinks: bool) -> UserMessage {
        let container = Container::new();
        let style = md::TextStyle {
            color: fg("userMessageText"),
            bg_color: Some(Rc::new(|t: &str| theme::theme().bg("userMessageBg", t))),
            ..md::TextStyle::default()
        };
        container.add_child(Rc::new(Markdown::new(
            text,
            OUTPUT_PAD,
            1.0,
            markdown_theme(),
            Some(style),
            markdown_options(true, hyperlinks),
        )));
        UserMessage { container }
    }
}

impl Component for UserMessage {
    fn render(&self, width: f64) -> Vec<String> {
        zoned(self.container.render(width))
    }

    fn invalidate(&self) {
        self.container.invalidate();
    }
}

// ---- CompactionSummaryMessageComponent ----

/// `CompactionSummaryMessageComponent`: on the custom message background, how many tokens the summary replaced,
/// and with Ctrl+O the summary itself.
/// shortcut: no markdown transformers, and no click that expands it (`MouseRegion`).
pub struct CompactionSummary {
    boxed: BgBox,
    summary: String,
    /// `tokensBefore.toLocaleString()`.
    tokens: String,
    hyperlinks: bool,
    expanded: Cell<bool>,
}

impl CompactionSummary {
    pub fn new(
        summary: &str,
        tokens: String,
        hyperlinks: bool,
        expanded: bool,
    ) -> Rc<CompactionSummary> {
        let bg: tui_rs::components::BgFn =
            Rc::new(|t: &str| theme::theme().bg("customMessageBg", t));
        let component = Rc::new(CompactionSummary {
            boxed: BgBox::new(OUTPUT_PAD, 1.0, Some(bg)),
            summary: summary.to_string(),
            tokens,
            hyperlinks,
            expanded: Cell::new(expanded),
        });
        component.update();
        component
    }

    pub fn set_expanded(&self, expanded: bool) {
        self.expanded.set(expanded);
        self.update();
    }

    fn update(&self) {
        let t = theme::theme();
        self.boxed.clear();
        let label = t.fg("customMessageLabel", "\x1b[1m[compaction]\x1b[22m");
        self.boxed.add_child(Rc::new(Text::new(&label, 0.0, 0.0)));
        self.boxed.add_child(Rc::new(Spacer::new(1.0)));
        let tokens = &self.tokens;
        if self.expanded.get() {
            let style = md::TextStyle {
                color: fg("customMessageText"),
                ..md::TextStyle::default()
            };
            self.boxed.add_child(Rc::new(Markdown::new(
                &format!("**Compacted from {tokens} tokens**\n\n{}", self.summary),
                0.0,
                0.0,
                markdown_theme(),
                Some(style),
                markdown_options(false, self.hyperlinks),
            )));
        } else {
            let text = t.fg(
                "customMessageText",
                &format!("Compacted from {tokens} tokens ("),
            ) + &t.fg("dim", &key_text("app.tools.expand"))
                + &t.fg("customMessageText", " to expand)");
            self.boxed.add_child(Rc::new(Text::new(&text, 0.0, 0.0)));
        }
    }
}

impl Component for CompactionSummary {
    fn render(&self, width: f64) -> Vec<String> {
        self.boxed.render(width)
    }

    fn invalidate(&self) {
        self.update();
    }
}

// ---- AssistantMessageComponent ----

#[derive(Clone, Copy, PartialEq, Eq)]
enum SlotKind {
    Text,
    Thinking,
}

struct AssistantState {
    last_message: Option<Value>,
    has_tool_calls: bool,
    is_streaming: bool,
    markdown_slots: Vec<(SlotKind, Rc<Markdown>)>,
}

/// `AssistantMessageComponent`: text and thinking blocks as Markdown, then the stop notice.
/// shortcut: hideThinkingBlock is off (`interactive::prepare` declines the setting) and the click on a thinking
/// block that toggles it (`MouseRegion`) is not ported.
pub struct AssistantMessage {
    content: Rc<Container>,
    hyperlinks: bool,
    state: RefCell<AssistantState>,
}

impl AssistantMessage {
    pub fn new(hyperlinks: bool) -> AssistantMessage {
        AssistantMessage {
            content: Container::new(),
            hyperlinks,
            state: RefCell::new(AssistantState {
                last_message: None,
                has_tool_calls: false,
                is_streaming: false,
                markdown_slots: Vec::new(),
            }),
        }
    }

    /// `updateContent(message, isStreaming)`.
    pub fn update_content(&self, message: &Value, is_streaming: Option<bool>) {
        let mut st = self.state.borrow_mut();
        st.last_message = Some(message.clone());
        if let Some(streaming) = is_streaming {
            st.is_streaming = streaming;
        }
        self.content.clear();
        let previous = std::mem::take(&mut st.markdown_slots);
        let mut slots: Vec<(SlotKind, Rc<Markdown>)> = Vec::new();
        let hyperlinks = self.hyperlinks;
        let mut markdown_block = |kind: SlotKind, text: &str| -> Rc<Markdown> {
            let markdown = match previous.get(slots.len()) {
                Some((k, m)) if *k == kind => m.clone(),
                _ => {
                    let style = (kind == SlotKind::Thinking).then(|| md::TextStyle {
                        color: fg("thinkingText"),
                        italic: true,
                        ..md::TextStyle::default()
                    });
                    Rc::new(Markdown::new(
                        text,
                        OUTPUT_PAD,
                        0.0,
                        markdown_theme(),
                        style,
                        markdown_options(false, hyperlinks),
                    ))
                }
            };
            markdown.set_text(text);
            slots.push((kind, markdown.clone()));
            markdown
        };
        let needs_spacer = std::cell::Cell::new(true);
        let content = self.content.clone();
        let add_visible_child = |child: ComponentRef| {
            if needs_spacer.replace(false) {
                content.add_child(Rc::new(Spacer::new(1.0)));
            }
            content.add_child(child);
        };
        let blocks: &[Value] = message["content"].as_array().map_or(&[], Vec::as_slice);
        let trim = |s: &str| s.trim_matches(utils::is_js_space).to_string();
        let mut i = 0;
        while i < blocks.len() {
            let block = &blocks[i];
            let text = block["text"].as_str().unwrap_or("");
            if block["type"] == "text" && !trim(text).is_empty() {
                add_visible_child(markdown_block(SlotKind::Text, &trim(text)));
            } else if block["type"] == "thinking" {
                let mut thinking_blocks = Vec::new();
                while i < blocks.len() && blocks[i]["type"] == "thinking" {
                    let thinking = trim(blocks[i]["thinking"].as_str().unwrap_or(""));
                    if !thinking.is_empty() {
                        thinking_blocks.push(thinking);
                    }
                    i += 1;
                }
                if !thinking_blocks.is_empty() {
                    let thinking = thinking_blocks.join("\n\n");
                    add_visible_child(markdown_block(SlotKind::Thinking, &thinking));
                    needs_spacer.set(true);
                }
                continue;
            }
            i += 1;
        }
        st.markdown_slots = slots;
        let has_tool_calls = blocks.iter().any(|b| b["type"] == "toolCall");
        st.has_tool_calls = has_tool_calls;
        let stop = message["stopReason"].as_str();
        let notice = |text: String| {
            self.content.add_child(Rc::new(Spacer::new(1.0)));
            self.content.add_child(Rc::new(Text::new(
                &theme::theme().fg("error", &text),
                OUTPUT_PAD,
                0.0,
            )));
        };
        let error_message = message["errorMessage"].as_str().filter(|m| !m.is_empty());
        if stop == Some("length") {
            notice("Response was truncated before completion.".into());
        } else if !has_tool_calls {
            if stop == Some("aborted") {
                let abort = error_message
                    .filter(|m| *m != "Request was aborted")
                    .unwrap_or("Operation aborted");
                notice(abort.to_string());
            } else if stop == Some("error") {
                notice(format!(
                    "Error: {}",
                    error_message.unwrap_or("Unknown error")
                ));
            }
        }
    }
}

impl Component for AssistantMessage {
    fn render(&self, width: f64) -> Vec<String> {
        let lines = self.content.render(width);
        if self.state.borrow().has_tool_calls {
            return lines;
        }
        zoned(lines)
    }

    fn invalidate(&self) {
        self.content.invalidate();
        let last = self.state.borrow().last_message.clone();
        if let Some(message) = last {
            self.update_content(&message, None);
        }
    }
}

// ---- StatusIndicator ----

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StatusKind {
    Working,
    Retry,
    Compaction,
}

/// `StatusIndicator`: a `Loader` of a kind, drawn in the editor's top border.
pub struct StatusIndicator {
    pub kind: StatusKind,
    loader: Loader,
    countdown: RefCell<Option<Interval>>,
}

impl StatusIndicator {
    /// `WorkingStatusIndicator(ui, message, undefined, colorFn)`.
    pub fn working(
        ui: TuiRef,
        message: &str,
        color: Rc<dyn Fn(&str) -> String>,
    ) -> Rc<StatusIndicator> {
        let spinner = color.clone();
        Rc::new(StatusIndicator {
            kind: StatusKind::Working,
            loader: Loader::new(Some(ui), move |t| spinner(t), move |t| color(t), message),
            countdown: RefCell::new(None),
        })
    }

    /// `CompactionStatusIndicator(ui, "manual", colorFn)`.
    pub fn compaction(ui: TuiRef, color: Rc<dyn Fn(&str) -> String>) -> Rc<StatusIndicator> {
        let spinner = color.clone();
        let message = format!(
            "Compacting context... ({} to cancel)",
            key_text("app.interrupt")
        );
        Rc::new(StatusIndicator {
            kind: StatusKind::Compaction,
            loader: Loader::new(Some(ui), move |t| spinner(t), move |t| color(t), &message),
            countdown: RefCell::new(None),
        })
    }

    /// `RetryStatusIndicator(ui, attempt, maxAttempts, delayMs)` with its `CountdownTimer`.
    pub fn retry(
        ui: TuiRef,
        attempt: f64,
        max_attempts: f64,
        delay_ms: f64,
    ) -> Rc<StatusIndicator> {
        let n = tui_rs::js::number_to_string;
        let (attempt, max_attempts) = (n(attempt), n(max_attempts));
        let message = move |seconds: f64| {
            format!(
                "Retrying ({attempt}/{max_attempts}) in {}s... ({} to cancel)",
                n(seconds),
                key_text("app.interrupt")
            )
        };
        let remaining = std::cell::Cell::new((delay_ms / 1000.0).ceil());
        let indicator = Rc::new(StatusIndicator {
            kind: StatusKind::Retry,
            loader: Loader::new(
                Some(ui.clone()),
                |t| theme::theme().fg("warning", t),
                |t| theme::theme().fg("muted", t),
                &message(remaining.get()),
            ),
            countdown: RefCell::new(None),
        });
        // CountdownTimer: onTick(seconds) at once, then every second until 0.
        indicator.loader.set_message(&message(remaining.get()));
        let weak = Rc::downgrade(&indicator);
        let interval = runtime::set_interval(1000.0, move || {
            let Some(s) = weak.upgrade() else { return };
            remaining.set(remaining.get() - 1.0);
            s.loader.set_message(&message(remaining.get()));
            ui.get().request_render(false);
            if remaining.get() <= 0.0 {
                s.dispose_countdown();
            }
        });
        *indicator.countdown.borrow_mut() = Some(interval);
        indicator
    }

    fn dispose_countdown(&self) {
        if let Some(interval) = self.countdown.borrow_mut().take() {
            runtime::clear_interval(&interval);
        }
    }

    /// `renderInBorder(width)`.
    pub fn render_in_border(&self, width: f64) -> String {
        let lines = self.loader.render(width + 2.0);
        let line = lines.get(1).map_or("", String::as_str);
        let line = match line.strip_prefix(' ') {
            Some(rest) => rest.trim_end_matches(utils::is_js_space),
            None => line.trim_end_matches(utils::is_js_space),
        };
        utils::truncate_to_width(line.to_string(), width, Some(String::new()), None)
            .unwrap_or_default()
    }

    /// `renderSpinnerInBorder(width)`.
    pub fn render_spinner_in_border(&self, width: f64) -> String {
        utils::truncate_to_width(
            self.loader.rendered_indicator(),
            width,
            Some(String::new()),
            None,
        )
        .unwrap_or_default()
    }

    /// `dispose()`.
    pub fn dispose(&self) {
        self.dispose_countdown();
        self.loader.stop();
    }
}

impl Component for StatusIndicator {
    fn render(&self, width: f64) -> Vec<String> {
        self.loader.render(width)
    }

    fn invalidate(&self) {
        self.loader.invalidate();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_blocks_highlight_known_languages_only() {
        theme::init_state(theme::ColorMode::Color256, None);
        assert_eq!(theme::set_system_theme(), Ok(()));
        let t = theme::theme();
        let plain = vec![t.fg("mdCodeBlock", "let x = 1;"), t.fg("mdCodeBlock", "")];
        assert_eq!(highlight_code("let x = 1;\n", Some("nolang")), plain);
        assert_eq!(highlight_code("let x = 1;\n", None), plain);
        let rust = highlight_code("let x = 1;\n", Some("rust"));
        assert_eq!(rust.len(), 2);
        assert!(
            rust[0].starts_with(&t.fg("syntaxKeyword", "let")),
            "{:?}",
            rust[0]
        );
    }

    #[test]
    fn zones_wrap_the_first_and_last_line() {
        assert_eq!(
            zoned(vec!["a".into(), "b".into()]),
            ["\x1b]133;A\x07a", "\x1b]133;B\x07\x1b]133;C\x07b"]
        );
        assert!(zoned(Vec::new()).is_empty());
    }

    #[test]
    fn assistant_message_shows_text_and_stop_notices() {
        theme::init_state(theme::ColorMode::Color256, None);
        let m = AssistantMessage::new(false);
        let msg = serde_json::json!({"role": "assistant", "content": [{"type": "text", "text": " hi "}], "stopReason": "stop"});
        m.update_content(&msg, Some(true));
        let lines: Vec<String> = m
            .render(10.0)
            .iter()
            .map(|l| tui_rs::tui::strip_osc133(l).to_string())
            .collect();
        assert_eq!(lines, ["", " hi       "]);
        let err = serde_json::json!({"role": "assistant", "content": [], "stopReason": "error", "errorMessage": "boom"});
        m.update_content(&err, Some(false));
        let text = m.render(20.0).join("\n");
        assert!(text.contains("Error: boom"), "{text}");
    }
}
