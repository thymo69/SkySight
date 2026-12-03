//! `skysight plugin`: open an audio plugin's real GUI in a host, screenshot it, hand the PNG to the review window.
//! The host is a small Python helper (pedalboard + pillow, run by `uv`) embedded in this binary, so nothing else to install.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

const HELPER: &str = include_str!("../tools/vstshot.py");

fn home() -> PathBuf {
    PathBuf::from(std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")).unwrap_or_default())
}

fn find_uv() -> Option<PathBuf> {
    let candidates = [home().join(".local").join("bin").join("uv.exe"), home().join(".cargo").join("bin").join("uv.exe")];
    if Command::new("uv").arg("--version").output().is_ok() {
        return Some(PathBuf::from("uv"));
    }
    candidates.into_iter().find(|p| p.is_file())
}

/// The project a plugin belongs to: the nearest parent with a Cargo.toml, else the current folder.
fn project_of(vst: &Path) -> PathBuf {
    let mut p = vst.parent();
    while let Some(d) = p {
        if d.join("Cargo.toml").is_file() {
            return d.to_path_buf();
        }
        p = d.parent();
    }
    std::env::current_dir().unwrap_or_default()
}

fn helper_path() -> Result<PathBuf, String> {
    let dir = home().join(".skysight");
    fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let p = dir.join("vstshot.py");
    if fs::read_to_string(&p).map(|s| s != HELPER).unwrap_or(true) {
        fs::write(&p, HELPER).map_err(|e| format!("cannot write {}: {e}", p.display()))?;
    }
    Ok(p)
}

/// Opens the plugin GUI, saves a PNG into `<project>/plugin-shots/` (or `out_dir`), returns its path.
pub fn shoot(vst: &str, out_dir: Option<String>, sets: &[String], wait: Option<String>) -> Result<PathBuf, String> {
    let vst_path = fs::canonicalize(vst).map_err(|_| format!("not found: {vst}"))?;
    let vst_str = vst_path.to_string_lossy().trim_start_matches(r"\\?\").to_string();
    let vst_path = PathBuf::from(&vst_str);
    let uv = find_uv().ok_or("uv not found. Install it (https://docs.astral.sh/uv/) and try again.")?;
    let helper = helper_path()?;
    let out_dir = out_dir.map(PathBuf::from).unwrap_or_else(|| project_of(&vst_path).join("plugin-shots"));
    fs::create_dir_all(&out_dir).map_err(|e| format!("cannot create {}: {e}", out_dir.display()))?;
    let stem = vst_path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "plugin".into());
    let ts = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let png = out_dir.join(format!("{stem}-{ts}.png"));
    let mut cmd = Command::new(uv);
    cmd.arg("run").arg("--script").arg(&helper).arg(&vst_str).arg("--out").arg(&png);
    if let Some(w) = wait {
        cmd.arg("--wait").arg(w);
    }
    for s in sets {
        cmd.arg("--set").arg(s);
    }
    eprintln!("opening the plugin GUI in a host (first run downloads pedalboard)...");
    let status = cmd.status().map_err(|e| format!("could not run uv: {e}"))?;
    if !status.success() || !png.is_file() {
        return Err("the plugin GUI could not be captured (see the message above; an instrument with no GUI has no window)".into());
    }
    let latest = out_dir.join(format!("{stem}-latest.png"));
    let _ = fs::copy(&png, &latest);
    Ok(png)
}
