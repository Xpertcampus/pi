//! `footer-data-provider.ts`: the git branch the footer shows after the cwd.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::SystemTime;

/// `GitPaths`.
pub struct GitPaths {
    pub repo_dir: PathBuf,
    pub common_git_dir: PathBuf,
    pub head_path: PathBuf,
}

/// `findGitPaths(cwd)`: walks up from cwd; `.git` is a directory, or a worktree's `gitdir:` file.
pub fn find_git_paths(cwd: &Path) -> Option<GitPaths> {
    for dir in cwd.ancestors() {
        let git_path = dir.join(".git");
        let Ok(stat) = std::fs::metadata(&git_path) else {
            continue;
        };
        if stat.is_file() {
            let content = std::fs::read_to_string(&git_path).ok()?;
            // A `.git` file that is not a worktree link is passed over, as there.
            if let Some(target) = content.trim().strip_prefix("gitdir: ") {
                let git_dir = super::super::config::resolve_path(dir, Path::new(target.trim()));
                let head_path = git_dir.join("HEAD");
                if !head_path.exists() {
                    return None;
                }
                let common_dir_path = git_dir.join("commondir");
                let common_git_dir = if common_dir_path.exists() {
                    let common = std::fs::read_to_string(&common_dir_path).ok()?;
                    super::super::config::resolve_path(&git_dir, Path::new(common.trim()))
                } else {
                    git_dir
                };
                return Some(GitPaths {
                    repo_dir: dir.to_path_buf(),
                    common_git_dir,
                    head_path,
                });
            }
        } else if stat.is_dir() {
            let head_path = git_path.join("HEAD");
            if !head_path.exists() {
                return None;
            }
            return Some(GitPaths {
                repo_dir: dir.to_path_buf(),
                common_git_dir: git_path,
                head_path,
            });
        }
    }
    None
}

/// `resolveBranchWithGitSync(repoDir)`.
fn branch_from_git(repo_dir: &Path) -> Option<String> {
    let out = Command::new("git")
        .args([
            "--no-optional-locks",
            "symbolic-ref",
            "--quiet",
            "--short",
            "HEAD",
        ])
        .current_dir(repo_dir)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let branch = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !branch.is_empty()).then_some(branch)
}

/// `resolveGitBranchSync()`: None outside a repo, `detached` for a detached HEAD.
pub fn resolve_branch(paths: Option<&GitPaths>) -> Option<String> {
    let paths = paths?;
    let content = std::fs::read_to_string(&paths.head_path).ok()?;
    match content.trim().strip_prefix("ref: refs/heads/") {
        // A reftable repo's HEAD names `.invalid`: git knows the branch.
        Some(".invalid") => {
            Some(branch_from_git(&paths.repo_dir).unwrap_or_else(|| "detached".into()))
        }
        Some(branch) => Some(branch.to_string()),
        None => Some("detached".into()),
    }
}

/// What the branch watcher compares between polls: HEAD's and reftable's `tables.list`'s change times.
/// shortcut: polls these every 500 ms instead of `fs.watch` on their dirs plus the 500 ms debounce; a change shows
/// up to 500 ms later or sooner than there. Upgrade to a watcher crate if that timing becomes part of a case.
pub fn head_stamp(paths: &GitPaths) -> [Option<SystemTime>; 2] {
    let changed = |p: PathBuf| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    [
        changed(paths.head_path.clone()),
        changed(paths.common_git_dir.join("reftable/tables.list")),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn branch_detached_and_worktree() {
        let root = std::env::temp_dir().join(format!("pi-git-{}", std::process::id()));
        let repo = root.join("repo");
        let _ = std::fs::create_dir_all(repo.join(".git/worktrees/w"));
        let _ = std::fs::create_dir_all(repo.join("sub/dir"));
        let _ = std::fs::write(repo.join(".git/HEAD"), "ref: refs/heads/feature/tui\n");
        let paths = find_git_paths(&repo.join("sub/dir"));
        assert_eq!(
            paths.as_ref().map(|p| p.repo_dir.clone()),
            Some(repo.clone())
        );
        assert_eq!(
            resolve_branch(paths.as_ref()).as_deref(),
            Some("feature/tui")
        );
        let _ = std::fs::write(
            repo.join(".git/HEAD"),
            "3b18e512dba79e4c8300dd08aeb37f8e728b8dad\n",
        );
        assert_eq!(resolve_branch(paths.as_ref()).as_deref(), Some("detached"));

        // A linked worktree: `.git` is a file naming its git dir, whose `commondir` leads back to the main one.
        let wt = root.join("wt");
        let _ = std::fs::create_dir_all(&wt);
        let _ = std::fs::write(wt.join(".git"), "gitdir: ../repo/.git/worktrees/w\n");
        let _ = std::fs::write(repo.join(".git/worktrees/w/HEAD"), "ref: refs/heads/side\n");
        let _ = std::fs::write(repo.join(".git/worktrees/w/commondir"), "../..\n");
        let paths = find_git_paths(&wt);
        assert_eq!(
            paths.as_ref().map(|p| p.common_git_dir.clone()),
            Some(repo.join(".git"))
        );
        assert_eq!(resolve_branch(paths.as_ref()).as_deref(), Some("side"));

        // A `.git` dir without HEAD ends the walk.
        let _ = std::fs::remove_file(repo.join(".git/HEAD"));
        assert!(find_git_paths(&repo).is_none());
        let _ = std::fs::remove_dir_all(&root);
    }
}
