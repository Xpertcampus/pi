//! Port of `core/tools/path-utils.ts` and the parts of `utils/paths.ts` it uses, plus Node's
//! `fs` error messages (`ENOENT: no such file or directory, access '/x'`).

use std::io;
use std::path::Path;
use unicode_normalization::UnicodeNormalization;

/// Node's `path.resolve` (POSIX) of already-joined segments.
pub fn resolve(base: &str, path: &str) -> String {
    let joined = if path.starts_with('/') {
        path.to_string()
    } else {
        format!("{base}/{path}")
    };
    normalize(&joined)
}

/// Node's `path.normalize` of an absolute path, without the trailing slash.
fn normalize(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            _ => parts.push(part),
        }
    }
    format!("/{}", parts.join("/"))
}

/// `path.join(home, rest)`.
pub fn join(home: &str, rest: &str) -> String {
    let joined = format!("{home}/{rest}");
    let absolute = joined.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for part in joined.split('/') {
        match part {
            "" | "." => {}
            ".." if parts.last().is_some_and(|p| *p != "..") => {
                parts.pop();
            }
            ".." if absolute => {}
            _ => parts.push(part),
        }
    }
    let body = parts.join("/");
    let trailing = if joined.ends_with('/') && !body.is_empty() {
        "/"
    } else {
        ""
    };
    match (absolute, body.is_empty()) {
        (true, _) => format!("/{body}{trailing}"),
        (false, true) => ".".into(),
        (false, false) => format!("{body}{trailing}"),
    }
}

pub fn expand_tilde(path: &str, home: &str) -> String {
    if path == "~" {
        return home.to_string();
    }
    match path.strip_prefix("~/") {
        Some(rest) => join(home, rest),
        None => path.to_string(),
    }
}

fn is_unicode_space(c: char) -> bool {
    matches!(
        c,
        '\u{a0}' | '\u{2000}'..='\u{200a}' | '\u{202f}' | '\u{205f}' | '\u{3000}'
    )
}

/// `normalizePath(input, {normalizeUnicodeSpaces, stripAtPrefix})`.
fn normalize_input(input: &str, home: &str) -> Result<String, String> {
    let spaced: String = input
        .chars()
        .map(|c| if is_unicode_space(c) { ' ' } else { c })
        .collect();
    let stripped = spaced.strip_prefix('@').unwrap_or(&spaced);
    let expanded = expand_tilde(stripped, home);
    if expanded != stripped {
        return Ok(expanded);
    }
    if stripped.starts_with("file://") {
        return file_url_to_path(stripped);
    }
    Ok(stripped.to_string())
}

/// Node's `fileURLToPath` on POSIX.
fn file_url_to_path(url: &str) -> Result<String, String> {
    let rest = &url["file://".len()..];
    let (host, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    let path = path.split(['?', '#']).next().unwrap_or("");
    if !host.is_empty() && host != "localhost" {
        return Err(format!(
            "File URL host must be \"localhost\" or empty on {}",
            // process.platform
            if cfg!(target_os = "macos") {
                "darwin"
            } else {
                std::env::consts::OS
            }
        ));
    }
    let bytes = path.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
            if let Ok(b) = u8::from_str_radix(hex, 16) {
                if b == b'/' {
                    return Err("File URL path must not include encoded / characters".into());
                }
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    Ok(String::from_utf8_lossy(&out).into_owned())
}

/// `resolveToCwd`: `~`, `@`, unicode spaces and `file://` handled, relative to `cwd`.
pub fn resolve_to_cwd(path: &str, cwd: &Path, home: &str) -> Result<String, String> {
    let normalized = normalize_input(path, home)?;
    let base = expand_tilde(&cwd.to_string_lossy(), home);
    Ok(resolve(&base, &normalized))
}

/// `pathExists`: `access(F_OK)`, which follows symlinks.
pub fn path_exists(path: &str) -> bool {
    std::fs::metadata(path).is_ok()
}

/// `resolveReadPathAsync`: the path, or the macOS screenshot-name variant that exists.
pub fn resolve_read_path(path: &str, cwd: &Path, home: &str) -> Result<String, String> {
    let resolved = resolve_to_cwd(path, cwd, home)?;
    if path_exists(&resolved) {
        return Ok(resolved);
    }
    let am_pm = am_pm_variant(&resolved);
    if am_pm != resolved && path_exists(&am_pm) {
        return Ok(am_pm);
    }
    let nfd: String = resolved.nfd().collect();
    if nfd != resolved && path_exists(&nfd) {
        return Ok(nfd);
    }
    let curly = resolved.replace('\'', "\u{2019}");
    if curly != resolved && path_exists(&curly) {
        return Ok(curly);
    }
    let nfd_curly = nfd.replace('\'', "\u{2019}");
    if nfd_curly != resolved && path_exists(&nfd_curly) {
        return Ok(nfd_curly);
    }
    Ok(resolved)
}

/// `/ (AM|PM)\./gi` replaced with a narrow no-break space before the AM/PM.
fn am_pm_variant(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    let mut rest = path;
    while let Some(i) = rest.find(' ') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        let word = after
            .get(..2)
            .filter(|w| w.eq_ignore_ascii_case("am") || w.eq_ignore_ascii_case("pm"));
        match word {
            Some(w) if after[2..].starts_with('.') => {
                out.push('\u{202f}');
                out.push_str(w);
                out.push('.');
                rest = &after[3..];
            }
            _ => {
                out.push(' ');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// libuv's code and message for an OS error.
pub fn error_code(err: &io::Error) -> (&'static str, &'static str) {
    use io::ErrorKind as K;
    match err.raw_os_error() {
        Some(1) => return ("EPERM", "operation not permitted"),
        Some(2) => return ("ENOENT", "no such file or directory"),
        Some(13) => return ("EACCES", "permission denied"),
        Some(17) => return ("EEXIST", "file already exists"),
        Some(20) => return ("ENOTDIR", "not a directory"),
        Some(21) => return ("EISDIR", "illegal operation on a directory"),
        Some(22) => return ("EINVAL", "invalid argument"),
        Some(28) => return ("ENOSPC", "no space left on device"),
        Some(30) => return ("EROFS", "read-only file system"),
        Some(62) if cfg!(target_os = "macos") => {
            return ("ELOOP", "too many symbolic links encountered");
        }
        Some(40) if cfg!(target_os = "linux") => {
            return ("ELOOP", "too many symbolic links encountered");
        }
        _ => {}
    }
    match err.kind() {
        K::InvalidFilename => ("ENAMETOOLONG", "name too long"),
        K::NotFound => ("ENOENT", "no such file or directory"),
        K::PermissionDenied => ("EACCES", "permission denied"),
        _ => ("UNKNOWN", "unknown error"),
    }
}

/// Node's message for a failed fs call: `CODE: message, syscall 'path'`.
pub fn fs_error(err: &io::Error, syscall: &str, path: Option<&str>) -> String {
    let (code, message) = error_code(err);
    match path {
        Some(path) => format!("{code}: {message}, {syscall} '{path}'"),
        None => format!("{code}: {message}, {syscall}"),
    }
}

/// `access(path, R_OK)` or `R_OK | W_OK`, by opening the file: a directory passes, as access does.
pub fn access(path: &str, write: bool) -> io::Result<()> {
    if std::fs::metadata(path)?.is_dir() {
        return Ok(());
    }
    std::fs::OpenOptions::new()
        .read(true)
        .write(write)
        .open(path)
        .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_like_node() {
        let cwd = Path::new("/w/p");
        assert_eq!(
            resolve_to_cwd("a/../b/./c/", cwd, "/h").unwrap(),
            "/w/p/b/c"
        );
        assert_eq!(resolve_to_cwd("@~/x", cwd, "/h").unwrap(), "/h/x");
        assert_eq!(resolve_to_cwd("/", cwd, "/h").unwrap(), "/");
        assert_eq!(resolve_to_cwd("file:///a%20b", cwd, "/h").unwrap(), "/a b");
        assert_eq!(am_pm_variant("Shot 1.2 pm.png"), "Shot 1.2\u{202f}pm.png");
    }
}
