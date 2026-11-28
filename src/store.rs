//! Data stored under `<project>/.skysight/` (comments, activity, crops, run state) and the global taste profile.
use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

pub fn ago(t: u64) -> String {
    let d = now_secs().saturating_sub(t);
    if d < 90 { format!("{d}s ago") } else if d < 5400 { format!("{}m ago", d / 60) } else if d < 172800 { format!("{}h ago", d / 3600) } else { format!("{}d ago", d / 86400) }
}

pub fn clean_path(p: PathBuf) -> PathBuf {
    let s = p.to_string_lossy().to_string();
    PathBuf::from(s.strip_prefix(r"\\?\").unwrap_or(&s).to_string())
}

pub fn cdir(root: &Path) -> PathBuf {
    root.join(".skysight")
}

pub fn trunc(v: &Value, n: usize) -> String {
    v.as_str().unwrap_or("").chars().take(n).collect()
}

pub fn ensure_dir(root: &Path) {
    let d = cdir(root);
    let _ = fs::create_dir_all(&d);
    let g = d.join(".gitignore");
    if !g.exists() {
        let _ = fs::write(g, "*\n");
    }
}

// ---------------------------------------------------------------------------------------------- comments
pub fn load_comments(root: &Path) -> Vec<Value> {
    fs::read_to_string(cdir(root).join("comments.json")).ok().and_then(|s| serde_json::from_str::<Vec<Value>>(&s).ok()).unwrap_or_default()
}

pub fn save_comments(root: &Path, v: &[Value]) {
    ensure_dir(root);
    let p = cdir(root).join("comments.json");
    let tmp = cdir(root).join("comments.json.tmp");
    if fs::write(&tmp, serde_json::to_string_pretty(v).unwrap_or_default()).is_ok() {
        let _ = fs::rename(&tmp, &p);
    }
}

pub fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut buf, mut bits) = (0u32, 0u32);
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' | b'\r' | b'\n' | b' ' => continue,
            _ => return None,
        };
        buf = (buf << 6) | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
            buf &= (1 << bits) - 1;
        }
    }
    Some(out)
}

pub fn add_comment(root: &Path, body: &Value) -> Result<Value, String> {
    let comment = trunc(&body["comment"], 4000);
    if comment.trim().is_empty() {
        return Err("empty comment".into());
    }
    let mut all = load_comments(root);
    let id = all.iter().filter_map(|c| c["id"].as_u64()).max().unwrap_or(0) + 1;
    let kind = match trunc(&body["kind"], 10).as_str() { "image" => "image", "video" => "video", "pdf" => "pdf", _ => "dom" };
    let mut crop = Value::Null;
    if let Some(d) = body["crop"].as_str() {
        if let Some((_, b64)) = d.split_once("base64,") {
            if b64.len() < 2_500_000 {
                if let Some(bytes) = base64_decode(b64) {
                    let dir = cdir(root).join("crops");
                    let _ = fs::create_dir_all(&dir);
                    let ext = if d.starts_with("data:image/jpeg") { "jpg" } else { "png" };
                    let name = format!("{id}.{ext}");
                    if fs::write(dir.join(&name), bytes).is_ok() {
                        crop = json!(format!(".skysight/crops/{name}"));
                    }
                }
            }
        }
    }
    let c = json!({
        "id": id, "kind": kind, "page": trunc(&body["page"], 400), "selector": trunc(&body["selector"], 600), "tag": trunc(&body["tag"], 40),
        "text": trunc(&body["text"], 200), "html": trunc(&body["html"], 600), "rect": body["rect"].clone(), "media": body["media"].clone(), "crop": crop,
        "region": body["region"].clone(), "contains": body["contains"].as_array().map(|a| Value::Array(a.iter().take(8).cloned().collect())).unwrap_or(Value::Null),
        "comment": comment.trim(), "status": "open", "created": now_secs(), "by": "user", "replies": []
    });
    all.push(c.clone());
    save_comments(root, &all);
    Ok(c)
}

pub fn set_fields(root: &Path, id: u64, kv: &[(&str, Value)]) {
    let mut all = load_comments(root);
    if let Some(c) = all.iter_mut().find(|c| c["id"].as_u64() == Some(id)) {
        for (k, v) in kv {
            c[*k] = v.clone();
        }
        save_comments(root, &all);
    }
}

pub fn get_comment(root: &Path, id: u64) -> Option<Value> {
    load_comments(root).into_iter().find(|c| c["id"].as_u64() == Some(id))
}

/// Apply an action (resolve/reopen/reply/delete) to one comment.
pub fn mutate(root: &Path, id: u64, action: &str, by: &str, text: &str) -> Result<Value, String> {
    let mut all = load_comments(root);
    let pos = all.iter().position(|c| c["id"].as_u64() == Some(id)).ok_or_else(|| format!("no comment #{id}"))?;
    match action {
        "resolve" => {
            all[pos]["status"] = json!("resolved");
            all[pos]["resolved_note"] = json!(text.chars().take(1000).collect::<String>());
            all[pos]["resolved_at"] = json!(now_secs());
        }
        "reopen" => {
            all[pos]["status"] = json!("open");
        }
        "reply" => {
            let r = json!({"by": by, "text": text.chars().take(2000).collect::<String>(), "t": now_secs()});
            if let Some(a) = all[pos]["replies"].as_array_mut() {
                a.push(r);
            } else {
                all[pos]["replies"] = json!([r]);
            }
        }
        "delete" => {
            let c = all.remove(pos);
            save_comments(root, &all);
            return Ok(c);
        }
        _ => return Err("unknown action".into()),
    }
    let out = all[pos].clone();
    save_comments(root, &all);
    Ok(out)
}

// ---------------------------------------------------------------------------------------------- activity + run state
pub fn add_activity(root: &Path, by: &str, text: &str) {
    ensure_dir(root);
    let line = json!({"t": now_secs(), "by": by, "text": text.chars().take(500).collect::<String>()}).to_string();
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(cdir(root).join("activity.jsonl")) {
        let _ = writeln!(f, "{line}");
    }
}

pub fn load_activity(root: &Path, n: usize) -> Vec<Value> {
    let s = fs::read_to_string(cdir(root).join("activity.jsonl")).unwrap_or_default();
    let all: Vec<Value> = s.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
    let skip = all.len().saturating_sub(n);
    all.into_iter().skip(skip).collect()
}

pub fn load_run(root: &Path) -> Value {
    fs::read_to_string(cdir(root).join("run.json")).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(json!({"running": false}))
}

pub fn save_run(root: &Path, v: &Value) {
    ensure_dir(root);
    let _ = fs::write(cdir(root).join("run.json"), v.to_string());
}

// ---------------------------------------------------------------------------------------------- taste profile (global)
pub fn home_dir() -> PathBuf {
    if let Ok(p) = std::env::var("SKYSIGHT_HOME") {
        return PathBuf::from(p);
    }
    PathBuf::from(std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")).unwrap_or_else(|_| ".".into())).join(".skysight")
}

pub fn load_taste() -> Vec<Value> {
    fs::read_to_string(home_dir().join("taste.json")).ok().and_then(|s| serde_json::from_str::<Vec<Value>>(&s).ok()).unwrap_or_default()
}

fn save_taste(v: &[Value]) {
    let d = home_dir();
    let _ = fs::create_dir_all(&d);
    let _ = fs::write(d.join("taste.json"), serde_json::to_string_pretty(v).unwrap_or_default());
}

pub fn taste_add(text: &str, key: &str) -> Result<u64, String> {
    let text = text.trim();
    if text.len() < 6 {
        return Err("rule too short".into());
    }
    let mut all = load_taste();
    if all.iter().any(|r| r["text"].as_str() == Some(text)) {
        return Err("rule already exists".into());
    }
    let id = all.iter().filter_map(|r| r["id"].as_u64()).max().unwrap_or(0) + 1;
    all.push(json!({"id": id, "text": text.chars().take(300).collect::<String>(), "key": key, "created": now_secs()}));
    save_taste(&all);
    Ok(id)
}

pub fn taste_rm(id: u64) -> bool {
    let mut all = load_taste();
    let n = all.len();
    all.retain(|r| r["id"].as_u64() != Some(id));
    save_taste(&all);
    all.len() != n
}

/// Deterministic suggestions: repeated kinds of feedback in this project's comments become candidate rules.
pub fn taste_suggest(root: &Path) -> Vec<Value> {
    const BUCKETS: &[(&str, &[&str], &str)] = &[
        ("bigger", &["bigger", "larger", "increase", "more prominent", "enlarge", "too small", "make it big"], "Prefer larger, more prominent elements; when unsure, make interactive things bigger."),
        ("smaller", &["smaller", "too big", "too large", "shrink", "tone down", "too much"], "Prefer restrained sizes; avoid oversized elements."),
        ("color", &["colour", "color", "brand", "palette", " red", " green", " blue", "amber", "darker", "lighter"], "Stick to the brand colours; ask which colour when unsure."),
        ("contrast", &["contrast", "readable", "legible", "hard to read", "too light", "too dark"], "Keep strong text contrast and legibility."),
        ("spacing", &["spacing", "padding", "margin", "breathing", "cramped", "crowded", "tight", " gap"], "Give elements generous spacing and padding."),
        ("type", &["font", "typeface", "bold", "text size", "heading", "serif"], "Be deliberate about type: consistent fonts and a clear hierarchy."),
        ("align", &["align", "center", "centre", "off-center", "uneven"], "Keep elements aligned and centred consistently."),
        ("soft", &["rounded", "corner", "radius", "shadow"], "Prefer soft rounded corners and subtle shadows."),
        ("copy", &["wording", "rename", "text says", "change the title", "label", "copy"], "Keep copy short and plain; use the owner's wording."),
    ];
    let have: Vec<String> = load_taste().iter().filter_map(|r| r["key"].as_str().map(|s| s.to_string())).collect();
    let comments = load_comments(root);
    let mut out = Vec::new();
    for (key, words, rule) in BUCKETS {
        if have.iter().any(|k| k == key) {
            continue;
        }
        let hits: Vec<&Value> = comments.iter().filter(|c| {
            let t = format!(" {}", c["comment"].as_str().unwrap_or("").to_lowercase());
            words.iter().any(|w| t.contains(w))
        }).collect();
        if hits.len() >= 2 {
            let ex: Vec<String> = hits.iter().take(3).map(|c| trunc(&c["comment"], 80)).collect();
            out.push(json!({"key": key, "text": rule, "count": hits.len(), "examples": ex}));
        }
    }
    out
}
