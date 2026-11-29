//! `utils/changelog.ts`: the package's CHANGELOG.md, parsed into versions, with relative and floating links pinned
//! to the version's tag (`/changelog`).

use std::path::Path;
use std::sync::LazyLock;

use regex::{Captures, Regex};

use super::super::config::json::js_trim;

const GITHUB_REPO: &str = "earendil-works/pi";
const CHANGELOG_LINK_BASE_PATH: &str = "packages/coding-agent";
/// JS `\s`: the regex crate's `\s` adds U+0085 and lacks U+FEFF.
const JS_SPACE: &str = r"\t\n\x0B\x0C\r \x{A0}\x{1680}\x{2000}-\x{200A}\x{2028}\x{2029}\x{202F}\x{205F}\x{3000}\x{FEFF}";

static VERSION_RE: LazyLock<Regex> = LazyLock::new(|| {
    // INFALLIBLE: a fixed pattern.
    Regex::new(&format!(r"##[{JS_SPACE}]+\[?([0-9]+)\.([0-9]+)\.([0-9]+)"))
        .expect("version pattern")
});
static INLINE_MARKDOWN_LINK_RE: LazyLock<Regex> = LazyLock::new(|| {
    // INFALLIBLE: a fixed pattern.
    Regex::new(&format!(
        r"(!?\[[^\]\n]+\]\()([^{JS_SPACE})]+)((?:[{JS_SPACE}]+[^)]*)?\))"
    ))
    .expect("link pattern")
});
static LEGACY_REPO_RE: LazyLock<Regex> = LazyLock::new(|| {
    // INFALLIBLE: a fixed pattern.
    Regex::new(r"^https://github\.com/(?:badlogic|earendil-works)/pi-mono(/|$)")
        .expect("legacy pattern")
});
static URL_SCHEME_RE: LazyLock<Regex> = LazyLock::new(|| {
    // INFALLIBLE: a fixed pattern.
    Regex::new(r"^(?i)[a-z][a-z0-9+.-]*:").expect("scheme pattern")
});

/// `ChangelogEntry`, with `entryVersion(entry)` as `version`.
pub struct ChangelogEntry {
    pub version: String,
    pub content: String,
}

/// `Number.parseInt(digits, 10)` as text.
fn int_text(digits: &str) -> String {
    tui_rs::js::number_to_string(digits.parse::<f64>().unwrap_or(f64::NAN))
}

/// `parseChangelog(path)`: each `## [x.y.z]` heading and its lines; other `##` headings end an entry and are
/// skipped with their lines. A missing or unreadable file has no entries.
pub fn parse_changelog(path: &Path) -> Vec<ChangelogEntry> {
    let Ok(bytes) = std::fs::read(path) else {
        return Vec::new();
    };
    let content = String::from_utf8_lossy(&bytes);
    let mut entries = Vec::new();
    let mut current: Option<(String, Vec<&str>)> = None;
    let mut push = |entry: Option<(String, Vec<&str>)>| {
        if let Some((version, lines)) = entry
            && !lines.is_empty()
        {
            let content = js_trim(&lines.join("\n")).to_string();
            entries.push(ChangelogEntry { version, content });
        }
    };
    for line in content.split('\n') {
        if line.starts_with("## ") {
            push(current.take());
            current = VERSION_RE.captures(line).map(|c| {
                let version = format!(
                    "{}.{}.{}",
                    int_text(&c[1]),
                    int_text(&c[2]),
                    int_text(&c[3])
                );
                (version, vec![line])
            });
        } else if let Some((_, lines)) = current.as_mut() {
            lines.push(line);
        }
    }
    push(current);
    entries
}

/// `normalizeChangelogLinks(markdown, version)`.
pub fn normalize_changelog_links(markdown: &str, version: &str) -> String {
    let tag = if version.starts_with('v') {
        version.to_string()
    } else {
        format!("v{version}")
    };
    INLINE_MARKDOWN_LINK_RE
        .replace_all(markdown, |c: &Captures| {
            format!("{}{}{}", &c[1], normalize_link_target(&c[2], &tag), &c[3])
        })
        .into_owned()
}

/// `path.posix.normalize` of a relative path.
fn posix_normalize(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." if parts.last().is_some_and(|p| *p != "..") => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    let mut out = parts.join("/");
    if out.is_empty() {
        return ".".into();
    }
    if path.ends_with('/') {
        out.push('/');
    }
    out
}

/// `encodeURI(value)`.
fn encode_uri(value: &str) -> String {
    let mut out = String::new();
    for c in value.chars() {
        if c.is_ascii_alphanumeric() || ";,/?:@&=+$-_.!~*'()#".contains(c) {
            out.push(c);
        } else {
            let mut buf = [0u8; 4];
            for b in c.encode_utf8(&mut buf).bytes() {
                out.push_str(&format!("%{b:02X}"));
            }
        }
    }
    out
}

/// `normalizeChangelogLinkTarget(target, tag)`.
fn normalize_link_target(target: &str, tag: &str) -> String {
    let repo_url = format!("https://github.com/{GITHUB_REPO}");
    let mut canonical = LEGACY_REPO_RE
        .replace(target, format!("{repo_url}$1").as_str())
        .into_owned();
    for route in ["blob", "tree"] {
        for branch in ["main", "master"] {
            let floating = format!("{repo_url}/{route}/{branch}/");
            if let Some(rest) = canonical.strip_prefix(&floating) {
                canonical = format!("{repo_url}/{route}/{tag}/{rest}");
            }
        }
    }
    if canonical.starts_with('#')
        || canonical.starts_with("//")
        || URL_SCHEME_RE.is_match(&canonical)
    {
        return canonical;
    }
    // splitLocalTarget
    let (before_hash, fragment) =
        canonical.split_at(canonical.find('#').unwrap_or(canonical.len()));
    let (path_part, query) =
        before_hash.split_at(before_hash.find('?').unwrap_or(before_hash.len()));
    if path_part.is_empty() {
        return canonical;
    }
    // resolveRepositoryPath
    let normalized = path_part.replace('\\', "/");
    let joined = match normalized.strip_prefix('/') {
        Some(_) => posix_normalize(normalized.trim_start_matches('/')),
        None => posix_normalize(&format!("{CHANGELOG_LINK_BASE_PATH}/{normalized}")),
    };
    if joined == "." || joined == ".." || joined.starts_with("../") {
        return canonical;
    }
    // isDirectoryTarget
    let basename = joined
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or("");
    let route = if path_part.ends_with('/') || !basename.contains('.') {
        "tree"
    } else {
        "blob"
    };
    format!(
        "{repo_url}/{route}/{tag}/{}{query}{fragment}",
        encode_uri(&joined)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_match_the_original() {
        // Expected values from the original's normalizeChangelogLinks(input, "1.7.0").
        let cases = [
            (
                "[a](docs/x.md) [b](./src/) [c](../../README.md#top) [d](/packages/tui/README.md?x=1#y)",
                "[a](https://github.com/earendil-works/pi/blob/v1.7.0/packages/coding-agent/docs/x.md) [b](https://github.com/earendil-works/pi/tree/v1.7.0/packages/coding-agent/src/) [c](https://github.com/earendil-works/pi/blob/v1.7.0/README.md#top) [d](https://github.com/earendil-works/pi/blob/v1.7.0/packages/tui/README.md?x=1#y)",
            ),
            (
                "[e](https://github.com/badlogic/pi-mono/blob/main/packages/ai/x.ts) [f](https://github.com/earendil-works/pi/tree/master/docs)",
                "[e](https://github.com/earendil-works/pi/blob/v1.7.0/packages/ai/x.ts) [f](https://github.com/earendil-works/pi/tree/v1.7.0/docs)",
            ),
            (
                "![img](assets/a b.png \"title\") [g](#anchor) [h](//cdn.x/y) [i](mailto:a@b) [j](../../../escape.md)",
                "![img](https://github.com/earendil-works/pi/tree/v1.7.0/packages/coding-agent/assets/a b.png \"title\") [g](#anchor) [h](//cdn.x/y) [i](mailto:a@b) [j](../../../escape.md)",
            ),
            (
                "[k](docs) [l](docs/ü file.md) [m](https://github.com/earendil-works/pi-mono) [n](a\\b.md) [o](docs/./a/../b.md)",
                "[k](https://github.com/earendil-works/pi/tree/v1.7.0/packages/coding-agent/docs) [l](https://github.com/earendil-works/pi/tree/v1.7.0/packages/coding-agent/docs/%C3%BC file.md) [m](https://github.com/earendil-works/pi) [n](https://github.com/earendil-works/pi/blob/v1.7.0/packages/coding-agent/a/b.md) [o](https://github.com/earendil-works/pi/blob/v1.7.0/packages/coding-agent/docs/b.md)",
            ),
            (
                "[p](x.md 'single') [q]( spaced) [r](x)y [s](docs/%41.md) [t](https://github.com/earendil-works/pi-monox/y)",
                "[p](https://github.com/earendil-works/pi/blob/v1.7.0/packages/coding-agent/x.md 'single') [q]( spaced) [r](https://github.com/earendil-works/pi/tree/v1.7.0/packages/coding-agent/x)y [s](https://github.com/earendil-works/pi/blob/v1.7.0/packages/coding-agent/docs/%2541.md) [t](https://github.com/earendil-works/pi-monox/y)",
            ),
        ];
        for (input, expected) in cases {
            assert_eq!(normalize_changelog_links(input, "1.7.0"), expected);
        }
    }

    #[test]
    fn versions_split_at_version_headings() {
        let dir = std::env::temp_dir().join(format!("pi-changelog-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("CHANGELOG.md");
        let text = "# Changelog\n\n## [Unreleased]\n\n- skipped\n\n## [1.07.0] - 2026-11-29\n\n- new\n\n## 1.6.2\n- old\n";
        let _ = std::fs::write(&path, text);
        let entries = parse_changelog(&path);
        let got: Vec<(&str, &str)> = entries
            .iter()
            .map(|e| (e.version.as_str(), e.content.as_str()))
            .collect();
        assert_eq!(
            got,
            [
                ("1.7.0", "## [1.07.0] - 2026-11-29\n\n- new"),
                ("1.6.2", "## 1.6.2\n- old")
            ]
        );
        assert!(parse_changelog(&dir.join("missing.md")).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
