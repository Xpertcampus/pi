//! `--help`, `<command> --help` and `--version`.
//!
//! Ports `printHelp` (`cli/args.ts`, no extension flags), `printAuthCommandHelp`
//! (`cli/auth-command.ts`), `printPackageCommandHelp` and `printConfigCommandHelp`
//! (`package-manager-cli.ts`), the help of `extensions/mcp/cli.ts`, and `VERSION` (`config.ts`).
//! The texts in `help/` are those templates rendered with `APP_NAME` `pi`, `CONFIG_DIR_NAME`
//! `.pi` and colors off; [`package_info`] checks that the package still has those names.

use std::path::Path;

use super::Decline;

/// The help of `pi <command> --help` (or `-h`), for exactly that argument list. Each command
/// prints its help before reading any other argument, but other arguments are not ported.
pub fn subcommand(args: &[String]) -> Option<&'static str> {
    let [command, flag] = args else {
        return None;
    };
    if flag != "--help" && flag != "-h" {
        return None;
    }
    Some(match command.as_str() {
        "auth" => include_str!("help/auth.txt"),
        "config" => include_str!("help/config.txt"),
        "install" => include_str!("help/install.txt"),
        "list" => include_str!("help/list.txt"),
        "mcp" => include_str!("help/mcp.txt"),
        "remove" | "uninstall" => include_str!("help/remove.txt"),
        "update" => include_str!("help/update.txt"),
        _ => return None,
    })
}

/// `printHelp()` without extension flags.
pub const MAIN: &str = include_str!("help/pi.txt");

/// `VERSION` from the coding-agent `package.json`, declining when its `piConfig` renames the
/// app or its config dir (the help texts assume `pi` and `.pi`).
pub fn package_info(docs_dir: &Path) -> Result<String, Decline> {
    let path = docs_dir
        .parent()
        .ok_or(Decline("package dir"))?
        .join("package.json");
    let text = std::fs::read_to_string(path).map_err(|_| Decline("package.json"))?;
    let pkg: serde_json::Value =
        serde_json::from_str(&text).map_err(|_| Decline("package.json"))?;
    let config = &pkg["piConfig"];
    if config.get("name").is_some()
        || config
            .get("configDir")
            .is_some_and(|d| d.as_str() != Some(".pi"))
    {
        return Err(Decline("piConfig"));
    }
    Ok(pkg["version"]
        .as_str()
        .filter(|v| !v.is_empty())
        .unwrap_or("0.0.0")
        .to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subcommand_help_only_for_the_plain_form() {
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(
            subcommand(&args(&["auth", "--help"]))
                .unwrap()
                .starts_with("Usage:\n  pi auth login")
        );
        assert_eq!(
            subcommand(&args(&["uninstall", "-h"])),
            subcommand(&args(&["remove", "--help"]))
        );
        assert_eq!(subcommand(&args(&["auth", "--help", "x"])), None);
        assert_eq!(subcommand(&args(&["--help"])), None);
        assert!(
            MAIN.starts_with("pi - AI coding assistant") && MAIN.ends_with("off by default)\n\n")
        );
    }
}
