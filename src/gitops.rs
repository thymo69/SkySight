//! Undo support: when a comment is resolved in a project that is its own git repo, snapshot the work so it can be diffed and reverted.
use crate::store::cdir;
use std::path::Path;
use std::process::Command;

fn git(root: &Path, args: &[&str]) -> Option<(bool, String)> {
    let out = Command::new("git")
        .args(["-C", &root.to_string_lossy(), "-c", "user.name=SkySight", "-c", "user.email=skysight@localhost", "-c", "commit.gpgsign=false", "-c", "core.safecrlf=false"])
        .args(args)
        .output()
        .ok()?;
    let mut s = String::from_utf8_lossy(&out.stdout).to_string();
    s.push_str(&String::from_utf8_lossy(&out.stderr));
    Some((out.status.success(), s.trim().to_string()))
}

/// Only projects that are their own repo (a .git folder at the root) get snapshots, unless `.skysight/no-git` exists.
pub fn enabled(root: &Path) -> bool {
    root.join(".git").exists() && !cdir(root).join("no-git").exists()
}

/// Commit everything now. Returns (base, commit) or None when git is off or nothing changed.
pub fn snapshot(root: &Path, id: u64, note: &str) -> Option<(String, String)> {
    if !enabled(root) {
        return None;
    }
    let base = git(root, &["rev-parse", "HEAD"]).filter(|(ok, _)| *ok).map(|(_, s)| s).unwrap_or_default();
    git(root, &["add", "-A"])?;
    let (_, status) = git(root, &["status", "--porcelain"])?;
    if status.trim().is_empty() {
        return None;
    }
    let msg = format!("skysight: resolve #{id}: {}", note.chars().take(70).collect::<String>());
    let (ok, _) = git(root, &["commit", "-m", &msg])?;
    if !ok {
        return None;
    }
    let (_, commit) = git(root, &["rev-parse", "HEAD"])?;
    Some((base, commit))
}

/// Snapshot ids come from comments.json; only accept plain hex so a tampered file cannot smuggle options into git.
fn valid_id(h: &str) -> bool {
    (7..=64).contains(&h.len()) && h.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn diff(root: &Path, base: &str, commit: &str) -> String {
    if !valid_id(commit) || !(base.is_empty() || valid_id(base)) {
        return "invalid snapshot id".into();
    }
    let r = if base.is_empty() { git(root, &["show", "--stat", "--patch", commit]) } else { git(root, &["diff", "--stat", "--patch", base, commit]) };
    let s = r.map(|(_, s)| s).unwrap_or_default();
    if s.len() > 40000 { format!("{}\n... (truncated)", &s[..40000]) } else { s }
}

pub fn revert(root: &Path, commit: &str) -> Result<String, String> {
    if !valid_id(commit) {
        return Err("invalid snapshot id".into());
    }
    match git(root, &["revert", "--no-edit", commit]) {
        Some((true, s)) => Ok(s),
        Some((false, s)) => {
            let _ = git(root, &["revert", "--abort"]);
            Err(s)
        }
        None => Err("git not available".into()),
    }
}
