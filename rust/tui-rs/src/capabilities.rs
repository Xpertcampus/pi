//! `detectCapabilities` (`packages/tui/src/terminal-image.ts:71-180`): what the terminal supports, from the env.
//!
//! shortcut: the tmux hyperlink probe (`tmux display-message`) is not run; under tmux `hyperlinks` comes from
//! `PI_HYPERLINKS` only. Callers that need the probe decline tmux.

/// `ImageProtocol`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Images {
    Kitty,
    Iterm2,
}

/// `TerminalCapabilities`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Capabilities {
    pub images: Option<Images>,
    pub true_color: bool,
    pub hyperlinks: bool,
}

fn caps(images: Option<Images>, true_color: bool, hyperlinks: bool) -> Capabilities {
    Capabilities {
        images,
        true_color,
        hyperlinks,
    }
}

/// `detectCapabilitiesFromEnvironment` on Unix.
fn from_environment(env: &dyn Fn(&str) -> Option<String>, tmux_hyperlinks: bool) -> Capabilities {
    let lower = |k| env(k).unwrap_or_default().to_lowercase();
    let set = |k| env(k).is_some_and(|v| !v.is_empty());
    let term_program = lower("TERM_PROGRAM");
    let terminal_emulator = lower("TERMINAL_EMULATOR");
    let term = lower("TERM");
    let color_term = lower("COLORTERM");
    let true_color_hint =
        color_term == "truecolor" || color_term == "24bit" || term.ends_with("-direct");
    let kitty = Some(Images::Kitty);
    if set("TMUX") || term.starts_with("tmux") {
        return caps(None, true_color_hint, tmux_hyperlinks);
    }
    if term.starts_with("screen") {
        return caps(None, true_color_hint, false);
    }
    if term_program == "herdr" {
        return caps(kitty, true_color_hint, true);
    }
    if term_program == "rex" {
        return caps(kitty, true, true);
    }
    if term_program == "orca" && env("ORCA_IMAGE_PROTOCOL").as_deref() == Some("kitty") {
        return caps(kitty, true, true);
    }
    if set("KITTY_WINDOW_ID") || term_program == "kitty" {
        return caps(kitty, true, true);
    }
    if term_program == "ghostty" || term.contains("ghostty") || set("GHOSTTY_RESOURCES_DIR") {
        return caps(kitty, true, true);
    }
    if set("WEZTERM_PANE") || term_program == "wezterm" {
        return caps(kitty, true, true);
    }
    if term_program == "warpterminal" || set("WARP_SESSION_ID") || set("WARP_TERMINAL_SESSION_UUID")
    {
        return caps(kitty, true, true);
    }
    if set("ITERM_SESSION_ID") || term_program == "iterm.app" {
        return caps(Some(Images::Iterm2), true, true);
    }
    if set("WT_SESSION") {
        return caps(None, true, true);
    }
    let alacritty =
        term_program == "alacritty" || term.starts_with("alacritty") || set("ALACRITTY_WINDOW_ID");
    if alacritty || term_program == "vscode" || term_program == "zed" {
        return caps(None, true, true);
    }
    if terminal_emulator == "jetbrains-jediterm" {
        return caps(None, true, false);
    }
    caps(None, true_color_hint, false)
}

/// `detectCapabilities()` with the `PI_HYPERLINKS`, `PI_IMAGE_PROTOCOL` and `PI_TRUE_COLOR` overrides.
pub fn detect(env: &dyn Fn(&str) -> Option<String>) -> Capabilities {
    let flag = |k| match env(k).as_deref() {
        Some("1") => Some(true),
        Some("0") => Some(false),
        _ => None,
    };
    let hyperlinks = flag("PI_HYPERLINKS");
    let mut detected = from_environment(env, hyperlinks.unwrap_or(false));
    match env("PI_IMAGE_PROTOCOL")
        .map(|p| p.to_lowercase())
        .as_deref()
    {
        Some("kitty") => detected.images = Some(Images::Kitty),
        Some("iterm2") => detected.images = Some(Images::Iterm2),
        Some("none" | "0") => detected.images = None,
        _ => {}
    }
    if let Some(t) = flag("PI_TRUE_COLOR") {
        detected.true_color = t;
    }
    if let Some(h) = hyperlinks {
        detected.hyperlinks = h;
    }
    detected
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> {
        move |k| {
            pairs
                .iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| v.to_string())
        }
    }

    #[test]
    fn unknown_terminals_are_256_colour_without_images() {
        assert_eq!(
            detect(&env(&[("TERM", "xterm-256color")])),
            caps(None, false, false)
        );
        assert_eq!(
            detect(&env(&[("COLORTERM", "truecolor")])),
            caps(None, true, false)
        );
        assert_eq!(
            detect(&env(&[("KITTY_WINDOW_ID", "1")])),
            caps(Some(Images::Kitty), true, true)
        );
        assert_eq!(
            detect(&env(&[
                ("TERM_PROGRAM", "iTerm.app"),
                ("PI_IMAGE_PROTOCOL", "none")
            ])),
            caps(None, true, true)
        );
    }
}
