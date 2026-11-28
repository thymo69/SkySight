//! Maps a comment to likely source lines with a plain text search, so a small model edits instead of hunting.
use crate::store::{ago, load_comments, load_taste};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};

const EXTS: &[&str] = &["html", "htm", "css", "js", "mjs", "ts", "tsx", "jsx", "vue", "svelte", "rs", "md", "py", "json", "toml"];

fn collect(root: &Path, dir: &Path, depth: u32, out: &mut Vec<PathBuf>) {
    if depth > 6 || out.len() > 700 {
        return;
    }
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let Ok(md) = e.metadata() else { continue };
        let p = e.path();
        if md.is_dir() {
            if matches!(name.as_str(), ".git" | "target" | "node_modules" | ".skysight" | ".venv" | "__pycache__" | "dist" | "build" | "vendor") {
                continue;
            }
            collect(root, &p, depth + 1, out);
        } else if md.len() < 400_000 && p.extension().and_then(|x| x.to_str()).map(|x| EXTS.contains(&x.to_ascii_lowercase().as_str())).unwrap_or(false) {
            out.push(p);
        }
    }
}

fn attr_values(html: &str, attr: &str) -> Vec<String> {
    let mut out = Vec::new();
    let pat = format!("{attr}=\"");
    let mut rest = html;
    while let Some(i) = rest.find(&pat) {
        let after = &rest[i + pat.len()..];
        if let Some(j) = after.find('"') {
            out.push(after[..j].to_string());
            rest = &after[j..];
        } else {
            break;
        }
    }
    out
}

/// Best matching source lines (up to 3) for a DOM comment.
pub fn find_sources(root: &Path, c: &Value) -> Vec<String> {
    let kind = c["kind"].as_str().unwrap_or("dom");
    if kind != "dom" {
        return vec![format!("{} (the {} file itself)", c["page"].as_str().unwrap_or(""), kind)];
    }
    let selector = c["selector"].as_str().unwrap_or("");
    let html = c["html"].as_str().unwrap_or("");
    let text: String = c["text"].as_str().unwrap_or("").trim().chars().take(40).collect();
    // a dragged region also searches for the elements it contains
    let extra: Vec<String> = c["contains"].as_array().into_iter().flatten().filter_map(|e| e["text"].as_str()).map(|t| t.trim().chars().take(40).collect::<String>()).filter(|t| t.len() > 2).take(6).collect();
    let tag = c["tag"].as_str().unwrap_or("");
    let id = selector.rsplit('#').next().filter(|_| selector.contains('#')).map(|s| s.split(|ch: char| !(ch.is_alphanumeric() || ch == '-' || ch == '_')).next().unwrap_or("").to_string()).filter(|s| !s.is_empty());
    let classes: Vec<String> = attr_values(html, "class").iter().flat_map(|s| s.split_whitespace().map(|x| x.to_string()).collect::<Vec<_>>()).collect();
    let mut files = Vec::new();
    collect(root, root, 0, &mut files);
    let mut scored: Vec<(u32, String)> = Vec::new();
    for f in files {
        let Ok(src) = fs::read_to_string(&f) else { continue };
        let rel = f.strip_prefix(root).unwrap_or(&f).to_string_lossy().replace('\\', "/");
        for (i, line) in src.lines().enumerate() {
            let mut s = 0;
            if let Some(id) = &id {
                if line.contains(&format!("id=\"{id}\"")) || line.contains(&format!("id='{id}'")) || line.contains(&format!("#{id}")) {
                    s += 4;
                }
            }
            if !text.is_empty() && text.len() > 2 && line.contains(&text) {
                s += 3;
            } else if extra.iter().any(|t| line.contains(t.as_str())) {
                s += 3;
            }
            if classes.iter().any(|k| line.contains(k.as_str())) {
                s += 2;
            }
            if !tag.is_empty() && line.contains(&format!("<{tag}")) {
                s += 1;
            }
            if s >= 3 {
                let prev: String = line.trim_start_matches('\u{feff}').trim().chars().take(260).collect();
                scored.push((s, format!("{rel}:{}: {prev}", i + 1)));
            }
        }
    }
    scored.sort_by(|a, b| b.0.cmp(&a.0));
    scored.into_iter().take(3).map(|(_, s)| s).collect()
}

fn where_line(c: &Value) -> String {
    let m = &c["media"];
    match c["kind"].as_str().unwrap_or("dom") {
        "image" => format!("image {} at ({:.0}%, {:.0}%)", c["page"].as_str().unwrap_or(""), m["x"].as_f64().unwrap_or(0.0), m["y"].as_f64().unwrap_or(0.0)),
        "video" => format!("video {} at {:.1}s, ({:.0}%, {:.0}%)", c["page"].as_str().unwrap_or(""), m["t"].as_f64().unwrap_or(0.0), m["x"].as_f64().unwrap_or(0.0), m["y"].as_f64().unwrap_or(0.0)),
        "pdf" => format!("pdf {} page {} at ({:.0}%, {:.0}%){}", c["page"].as_str().unwrap_or(""), m["page"].as_u64().unwrap_or(1), m["x"].as_f64().unwrap_or(0.0), m["y"].as_f64().unwrap_or(0.0),
            m["near"].as_str().filter(|s| !s.is_empty()).map(|s| format!(" near \"{s}\"")).unwrap_or_default()),
        _ if c["region"].is_object() => format!("{} REGION {}x{} px inside <{}> ({} elements: {})", c["page"].as_str().unwrap_or(""), c["region"]["w"], c["region"]["h"], c["tag"].as_str().unwrap_or(""),
            c["contains"].as_array().map(|a| a.len()).unwrap_or(0),
            c["contains"].as_array().into_iter().flatten().take(4).map(|e| format!("<{}> \"{}\"", e["tag"].as_str().unwrap_or(""), e["text"].as_str().unwrap_or(""))).collect::<Vec<_>>().join(", ")),
        _ => format!("{} <{}> \"{}\"", c["page"].as_str().unwrap_or(""), c["tag"].as_str().unwrap_or(""), c["text"].as_str().unwrap_or("")),
    }
}

/// " REGION w% x h% from (x%, y%)" when the user dragged a box over an image, video frame or PDF page.
fn box_suffix(c: &Value) -> String {
    let b = &c["media"]["box"];
    if b.is_object() {
        format!("  [REGION {}% x {}% of the frame, from ({}%, {}%)]", b["w"], b["h"], b["x"], b["y"])
    } else {
        String::new()
    }
}

/// Compact work order for the agent: open comments with where they point and the likely source lines.
pub fn todo(root: &Path, all: bool) {
    let list: Vec<Value> = load_comments(root).into_iter().filter(|c| all || c["status"] == "open").collect();
    if list.is_empty() {
        println!("No open comments on {}.", root.display());
        return;
    }
    println!("{} open comment(s) on {}:", list.len(), root.display());
    for c in &list {
        println!("\n#{} ({}) {}{}", c["id"].as_u64().unwrap_or(0), ago(c["created"].as_u64().unwrap_or(0)), where_line(c), box_suffix(c));
        println!("  asks: {}", c["comment"].as_str().unwrap_or(""));
        for r in c["replies"].as_array().into_iter().flatten() {
            println!("  reply by {}: {}", r["by"].as_str().unwrap_or("?"), r["text"].as_str().unwrap_or(""));
        }
        if let Some(cr) = c["crop"].as_str() {
            println!("  crop image: {cr}");
        }
        let src = find_sources(root, c);
        if src.is_empty() {
            println!("  source: no confident match (search the project for the element's text or class)");
        }
        for s in src {
            println!("  source: {s}");
        }
    }
    let rules = load_taste();
    if !rules.is_empty() {
        println!("\nTaste rules to respect (skysight taste):");
        for r in rules.iter().take(12) {
            println!("  - {}", r["text"].as_str().unwrap_or(""));
        }
    }
}
