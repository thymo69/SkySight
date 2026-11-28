//! The SkySight server: workbench UI, file preview (with Range + overlay injection), viewers, comment API, live events.
use crate::http::*;
use crate::proxy;
use crate::store::*;
use crate::{gitops, hermes};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, UNIX_EPOCH};

pub const APP_HTML: &str = include_str!("../web/app.html");
pub const INJECT_JS: &str = include_str!("../web/inject.js");
const VIEWER_HTML: &str = include_str!("../web/viewer.html");
const ICON_SVG: &str = include_str!("../web/icon.svg");
const PDF_JS: &[u8] = include_bytes!("../web/vendor/pdf.min.mjs");
const PDF_WORKER: &[u8] = include_bytes!("../web/vendor/pdf.worker.min.mjs");

pub struct State {
    pub root: PathBuf,
    pub port: u16,
    pub start: String,
    pub fs_ver: AtomicU64,
    pub cm_ver: AtomicU64,
    pub nav_ver: AtomicU64,
    pub nav_page: Mutex<String>,
    pub clients: AtomicUsize,
    pub changes: Mutex<Vec<Value>>,
    pub files: Mutex<HashMap<String, (u64, u64)>>,
    pub lock: Mutex<()>,
    pub proxy: Option<(String, u16)>, // (target url, proxy port)
}

// ---------------------------------------------------------------------------------------------- file watcher
fn scan(root: &Path, dir: &Path, depth: u32, out: &mut HashMap<String, (u64, u64)>) {
    if depth > 8 || out.len() > 4000 {
        return;
    }
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let Ok(md) = e.metadata() else { continue };
        let p = e.path();
        if md.is_dir() {
            if matches!(name.as_str(), ".git" | "target" | "node_modules" | ".skysight" | "__pycache__" | ".venv") {
                continue;
            }
            scan(root, &p, depth + 1, out);
        } else if let Ok(rel) = p.strip_prefix(root) {
            let m = md.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_millis() as u64).unwrap_or(0);
            out.insert(rel.to_string_lossy().replace('\\', "/"), (m, md.len()));
        }
    }
}

fn watcher(st: Arc<State>) {
    let mut first = true;
    let mut last_cm: (u64, u64) = (0, 0);
    loop {
        let mut now = HashMap::new();
        scan(&st.root, &st.root, 0, &mut now);
        {
            let mut prev = st.files.lock().unwrap();
            if !first {
                let mut ch = st.changes.lock().unwrap();
                let mut any = false;
                for (k, v) in now.iter() {
                    match prev.get(k) {
                        None => { ch.push(json!({"t": now_secs(), "kind": "added", "path": k})); any = true; }
                        Some(o) if o != v => { ch.push(json!({"t": now_secs(), "kind": "changed", "path": k})); any = true; }
                        _ => {}
                    }
                }
                for k in prev.keys() {
                    if !now.contains_key(k) {
                        ch.push(json!({"t": now_secs(), "kind": "deleted", "path": k}));
                        any = true;
                    }
                }
                let excess = ch.len().saturating_sub(80);
                ch.drain(0..excess);
                if any {
                    st.fs_ver.fetch_add(1, Ordering::SeqCst);
                }
            }
            *prev = now;
        }
        let stat = |n: &str| fs::metadata(cdir(&st.root).join(n)).ok().map(|m| (m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_millis() as u64).unwrap_or(0), m.len())).unwrap_or((0, 0));
        let (a, b, c) = (stat("comments.json"), stat("activity.jsonl"), stat("run.json"));
        let cur = (a.0 ^ b.0.rotate_left(7) ^ c.0.rotate_left(13), a.1 + b.1 + c.1);
        if !first && cur != last_cm {
            st.cm_ver.fetch_add(1, Ordering::SeqCst);
        }
        last_cm = cur;
        first = false;
        thread::sleep(Duration::from_millis(500));
    }
}

// ---------------------------------------------------------------------------------------------- helpers
fn safe_join(root: &Path, rel: &str) -> Option<PathBuf> {
    let mut p = root.to_path_buf();
    for c in Path::new(rel.trim_start_matches('/')).components() {
        match c {
            Component::Normal(x) => {
                let n = x.to_string_lossy();
                if n == ".skysight" || n == ".git" {
                    return None;
                }
                p.push(x);
            }
            Component::CurDir => {}
            _ => return None,
        }
    }
    Some(p)
}

fn progress(root: &Path) -> Value {
    let t = fs::read_to_string(root.join("TASKS.md")).unwrap_or_default();
    let done = t.lines().filter(|l| l.trim_start().starts_with("- [x]")).count();
    let todo: Vec<&str> = t.lines().filter(|l| l.trim_start().starts_with("- [ ]")).collect();
    let log = fs::read_to_string(root.join("LOG.md")).unwrap_or_default();
    let tail: Vec<&str> = log.lines().filter(|l| !l.trim().is_empty()).collect();
    let tail: Vec<&str> = tail.iter().rev().take(10).rev().cloned().collect();
    json!({"done": done, "total": done + todo.len(), "next": todo.first().map(|s| s.trim().chars().take(160).collect::<String>()), "log": tail})
}

fn strip_ansi(s: &str) -> String {
    let mut out = String::new();
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\x1b' {
            while let Some(&n) = it.peek() {
                it.next();
                if n.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn last_run_tail(root: &Path) -> String {
    let t = fs::read(cdir(root).join("last_run.txt")).map(|b| String::from_utf8_lossy(&b).to_string()).unwrap_or_default();
    let t = strip_ansi(&t).replace('\u{0}', "");
    let lines: Vec<&str> = t.lines().filter(|l| !l.trim().is_empty() && !l.contains('│')).collect();
    lines.iter().rev().take(8).rev().cloned().collect::<Vec<_>>().join("\n")
}

fn api_state(st: &State) -> Value {
    let files = st.files.lock().unwrap();
    let mut pages: Vec<(String, &'static str)> = files.keys().map(|k| (k.clone(), kind_of(k))).filter(|(_, k)| !k.is_empty()).collect();
    pages.sort_by_key(|(p, k)| (*k != "html", p != "index.html", p.matches('/').count(), p.clone()));
    pages.truncate(400);
    let pages: Vec<Value> = pages.into_iter().map(|(p, k)| json!({"p": p, "k": k})).collect();
    let changes: Vec<Value> = st.changes.lock().unwrap().iter().rev().take(40).cloned().collect();
    let proxy = st.proxy.as_ref().map(|(t, p)| json!({"target": t, "origin": format!("http://127.0.0.1:{p}")}));
    json!({
        "root": st.root.to_string_lossy(), "name": st.root.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
        "start": st.start, "pages": pages, "fs": st.fs_ver.load(Ordering::SeqCst), "cm": st.cm_ver.load(Ordering::SeqCst),
        "nav": st.nav_ver.load(Ordering::SeqCst), "comments": load_comments(&st.root), "changes": changes, "activity": load_activity(&st.root, 40),
        "progress": progress(&st.root), "proxy": proxy, "run": load_run(&st.root), "run_tail": last_run_tail(&st.root), "clients": st.clients.load(Ordering::SeqCst),
        "git": gitops::enabled(&st.root), "now": now_secs()
    })
}

/// Serve a file with Range support; HTML gets the overlay script injected.
fn serve_file(s: &mut TcpStream, f: &Path, range: Option<&str>) {
    let ctype = mime(f);
    if ctype.starts_with("text/html") {
        let Ok(mut b) = fs::read(f) else { return respond(s, 404, "text/plain", b"unreadable") };
        let tag = b"<script src=\"/__sky/inject.js\"></script>";
        let lower: Vec<u8> = b.iter().map(|c| c.to_ascii_lowercase()).collect();
        let pos = lower.windows(7).rposition(|w| w == b"</body>");
        match pos {
            Some(p) => { b.splice(p..p, tag.iter().cloned()); }
            None => b.extend_from_slice(tag),
        }
        return respond(s, 200, ctype, &b);
    }
    let Ok(mut file) = fs::File::open(f) else { return respond(s, 404, "text/plain", b"unreadable") };
    let len = file.metadata().map(|m| m.len()).unwrap_or(0);
    let (mut start, mut end, mut partial) = (0u64, len.saturating_sub(1), false);
    if let Some(r) = range.and_then(|r| r.strip_prefix("bytes=")) {
        let (a, b) = r.split_once('-').unwrap_or((r, ""));
        if a.is_empty() {
            let n: u64 = b.parse().unwrap_or(0);
            start = len.saturating_sub(n);
        } else {
            start = a.parse().unwrap_or(0);
            if let Ok(e) = b.parse::<u64>() {
                end = e.min(len.saturating_sub(1));
            }
        }
        partial = true;
        if start >= len {
            return respond_h(s, 416, &[("Content-Range".into(), format!("bytes */{len}"))], b"");
        }
    }
    if end < start {
        return respond_h(s, 416, &[("Content-Range".into(), format!("bytes */{len}"))], b"");
    }
    let n = end + 1 - start;
    let mut head = format!("HTTP/1.1 {} {}\r\nContent-Type: {ctype}\r\nAccept-Ranges: bytes\r\nContent-Length: {n}\r\nCache-Control: no-store\r\nConnection: close\r\n",
        if partial { 206 } else { 200 }, if partial { "Partial Content" } else { "OK" });
    if partial {
        head.push_str(&format!("Content-Range: bytes {start}-{end}/{len}\r\n"));
    }
    head.push_str("\r\n");
    if s.write_all(head.as_bytes()).is_err() || file.seek(SeekFrom::Start(start)).is_err() {
        return;
    }
    let mut left = n;
    let mut buf = vec![0u8; 65536];
    while left > 0 {
        let want = (buf.len() as u64).min(left) as usize;
        match file.read(&mut buf[..want]) {
            Ok(0) | Err(_) => break,
            Ok(k) => {
                if s.write_all(&buf[..k]).is_err() {
                    break;
                }
                left -= k as u64;
            }
        }
    }
}

fn resolve_with_snapshot(root: &Path, id: u64, by: &str, text: &str) -> Result<Value, String> {
    let c = mutate(root, id, "resolve", by, text)?;
    if let Some((base, commit)) = gitops::snapshot(root, id, text) {
        set_fields(root, id, &[("base", json!(base)), ("commit", json!(commit))]);
        return Ok(get_comment(root, id).unwrap_or(c));
    }
    Ok(c)
}

pub fn resolve_cmd(root: &Path, id: u64, by: &str, text: &str) -> Result<Value, String> {
    resolve_with_snapshot(root, id, by, text)
}

pub fn undo_cmd(root: &Path, id: u64) -> Result<String, String> {
    let c = get_comment(root, id).ok_or_else(|| format!("no comment #{id}"))?;
    let commit = c["commit"].as_str().filter(|s| !s.is_empty()).ok_or("this comment has no snapshot to undo")?.to_string();
    let out = gitops::revert(root, &commit)?;
    let _ = mutate(root, id, "reopen", "skysight", "");
    let _ = mutate(root, id, "reply", "skysight", &format!("reverted the change made for this comment ({})", &commit[..commit.len().min(8)]));
    set_fields(root, id, &[("commit", Value::Null)]);
    Ok(out)
}

// ---------------------------------------------------------------------------------------------- request handling
fn handle(mut s: TcpStream, st: Arc<State>) {
    let _ = s.set_read_timeout(Some(Duration::from_secs(20)));
    let Some(req) = read_request(&mut s) else { return };
    let host = req.header("host").unwrap_or("").to_string();
    if ![format!("127.0.0.1:{}", st.port), format!("localhost:{}", st.port)].contains(&host) {
        return respond(&mut s, 403, "text/plain", b"bad host");
    }
    if req.method == "POST" && req.header("x-skysight") != Some("1") {
        return respond(&mut s, 403, "text/plain", b"missing X-SkySight header");
    }
    let path = req.path.as_str();
    if req.method == "GET" || req.method == "HEAD" {
        match path {
            "/" => return respond(&mut s, 200, "text/html; charset=utf-8", APP_HTML.as_bytes()),
            "/view" => return respond(&mut s, 200, "text/html; charset=utf-8", VIEWER_HTML.as_bytes()),
            "/favicon.svg" | "/icon.svg" | "/favicon.ico" => return respond(&mut s, 200, "image/svg+xml", ICON_SVG.as_bytes()),
            "/__sky/inject.js" => return respond(&mut s, 200, "text/javascript; charset=utf-8", INJECT_JS.as_bytes()),
            "/__sky/pdf.min.mjs" => return respond(&mut s, 200, "text/javascript; charset=utf-8", PDF_JS),
            "/__sky/pdf.worker.min.mjs" => return respond(&mut s, 200, "text/javascript; charset=utf-8", PDF_WORKER),
            "/api/state" => return json_resp(&mut s, 200, &api_state(&st)),
            "/api/taste" => return json_resp(&mut s, 200, &json!({"rules": load_taste(), "suggestions": taste_suggest(&st.root)})),
            "/events" => {
                let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\nConnection: keep-alive\r\n\r\n";
                if s.write_all(head.as_bytes()).is_err() {
                    return;
                }
                let _ = s.set_write_timeout(Some(Duration::from_secs(5)));
                st.clients.fetch_add(1, Ordering::SeqCst);
                let (mut lf, mut lc, mut ln, mut idle) = (u64::MAX, u64::MAX, u64::MAX, 0u32);
                loop {
                    let (f, c, n) = (st.fs_ver.load(Ordering::SeqCst), st.cm_ver.load(Ordering::SeqCst), st.nav_ver.load(Ordering::SeqCst));
                    let msg = if f != lf || c != lc || n != ln {
                        idle = 0;
                        let page = st.nav_page.lock().unwrap().clone();
                        Some(format!("data: {}\n\n", json!({"fs": f, "cm": c, "nav": n, "page": page})))
                    } else if idle >= 50 {
                        idle = 0;
                        Some(": ping\n\n".to_string())
                    } else {
                        None
                    };
                    if let Some(m) = msg {
                        if s.write_all(m.as_bytes()).is_err() || s.flush().is_err() {
                            break;
                        }
                    }
                    lf = f;
                    lc = c;
                    ln = n;
                    idle += 1;
                    thread::sleep(Duration::from_millis(300));
                }
                st.clients.fetch_sub(1, Ordering::SeqCst);
                return;
            }
            _ => {}
        }
        if let Some(id) = path.strip_prefix("/api/crop/").and_then(|x| x.parse::<u64>().ok()) {
            let rel = get_comment(&st.root, id).and_then(|c| c["crop"].as_str().map(|s| s.to_string()));
            if let Some(r) = rel {
                let p = st.root.join(r.replace('/', "\\"));
                if let Ok(b) = fs::read(&p) {
                    return respond(&mut s, 200, mime(&p), &b);
                }
            }
            return respond(&mut s, 404, "text/plain", b"no crop");
        }
        if let Some(id) = path.strip_prefix("/api/diff/").and_then(|x| x.parse::<u64>().ok()) {
            let c = get_comment(&st.root, id);
            let (base, commit) = c.map(|c| (c["base"].as_str().unwrap_or("").to_string(), c["commit"].as_str().unwrap_or("").to_string())).unwrap_or_default();
            if commit.is_empty() {
                return respond(&mut s, 404, "text/plain", b"no snapshot for this comment");
            }
            return respond(&mut s, 200, "text/plain; charset=utf-8", gitops::diff(&st.root, &base, &commit).as_bytes());
        }
        if let Some(rel) = path.strip_prefix("/preview/") {
            let rel = percent_decode(rel);
            let Some(mut p) = safe_join(&st.root, &rel) else { return respond(&mut s, 403, "text/plain", b"blocked") };
            if p.is_dir() {
                p.push("index.html");
            }
            return match (fs::canonicalize(&st.root).ok(), fs::canonicalize(&p).ok()) {
                (Some(r), Some(f)) if f.starts_with(&r) && f.is_file() => serve_file(&mut s, &f, req.header("range")),
                _ => respond(&mut s, 404, "text/plain", b"not found"),
            };
        }
        return respond(&mut s, 404, "text/plain", b"not found");
    }
    if req.method == "POST" {
        let body: Value = serde_json::from_slice(&req.body).unwrap_or(Value::Null);
        let _g = st.lock.lock().unwrap();
        match path {
            "/api/comments" => {
                return match add_comment(&st.root, &body) {
                    Ok(c) => json_resp(&mut s, 200, &c),
                    Err(e) => json_resp(&mut s, 400, &json!({"error": e})),
                };
            }
            "/api/activity" => {
                add_activity(&st.root, &trunc(&body["by"], 20), &trunc(&body["text"], 500));
                return json_resp(&mut s, 200, &json!({"ok": true}));
            }
            "/api/navigate" => {
                *st.nav_page.lock().unwrap() = trunc(&body["page"], 400);
                st.nav_ver.fetch_add(1, Ordering::SeqCst);
                return json_resp(&mut s, 200, &json!({"ok": true}));
            }
            "/api/send" => {
                return match hermes::send(&st.root) {
                    Ok(pid) => json_resp(&mut s, 200, &json!({"ok": true, "pid": pid})),
                    Err(e) => json_resp(&mut s, 409, &json!({"error": e})),
                };
            }
            "/api/taste/add" => {
                return match taste_add(&trunc(&body["text"], 300), &trunc(&body["key"], 20)) {
                    Ok(id) => json_resp(&mut s, 200, &json!({"id": id})),
                    Err(e) => json_resp(&mut s, 400, &json!({"error": e})),
                };
            }
            "/api/taste/rm" => {
                let ok = body["id"].as_u64().map(taste_rm).unwrap_or(false);
                return json_resp(&mut s, 200, &json!({"ok": ok}));
            }
            "/api/shutdown" => {
                json_resp(&mut s, 200, &json!({"ok": true}));
                let _ = fs::remove_file(cdir(&st.root).join("server.json"));
                std::process::exit(0);
            }
            _ => {}
        }
        if let Some(rest) = path.strip_prefix("/api/comments/") {
            if let Some((id, act)) = rest.split_once('/') {
                if let Ok(id) = id.parse::<u64>() {
                    let by = if trunc(&body["by"], 20).is_empty() { "user".to_string() } else { trunc(&body["by"], 20) };
                    let text = trunc(&body["text"], 2000);
                    let r = match act {
                        "resolve" => resolve_with_snapshot(&st.root, id, &by, &text),
                        "revert" => undo_cmd(&st.root, id).map(|o| json!({"ok": true, "out": o})),
                        _ => mutate(&st.root, id, act, &by, &text),
                    };
                    return match r {
                        Ok(c) => json_resp(&mut s, 200, &c),
                        Err(e) => json_resp(&mut s, 400, &json!({"error": e})),
                    };
                }
            }
        }
    }
    respond(&mut s, 404, "text/plain", b"not found");
}

pub fn port_for(root: &Path) -> u16 {
    let mut h: u32 = 2166136261;
    for b in root.to_string_lossy().to_lowercase().bytes() {
        h = (h ^ b as u32).wrapping_mul(16777619);
    }
    7700 + (h % 100) as u16
}

fn bind_near(port: u16, avoid: u16) -> Option<(TcpListener, u16)> {
    for p in port..port.saturating_add(60) {
        if p == avoid {
            continue;
        }
        if let Ok(l) = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], p))) {
            return Some((l, p));
        }
    }
    None
}

pub fn serve(root: PathBuf, port: u16, start: String, proxy_url: Option<String>) {
    ensure_dir(&root);
    let Some((listener, bound)) = bind_near(port, 0) else {
        eprintln!("no free port near {port}");
        std::process::exit(2);
    };
    let mut proxy_info = None;
    if let Some(url) = &proxy_url {
        let Some(target) = proxy::parse_target(url) else {
            eprintln!("proxy target must look like http://localhost:3000");
            std::process::exit(2);
        };
        let Some((pl, pp)) = bind_near(bound + 100, bound) else {
            eprintln!("no free port for the proxy");
            std::process::exit(2);
        };
        proxy_info = Some((url.clone(), pp));
        thread::spawn(move || {
            for conn in pl.incoming().flatten() {
                let t = target.clone();
                thread::spawn(move || proxy::handle(conn, &t, pp, INJECT_JS));
            }
        });
    }
    let st = Arc::new(State {
        root: root.clone(), port: bound, start, fs_ver: AtomicU64::new(0), cm_ver: AtomicU64::new(0), nav_ver: AtomicU64::new(0), nav_page: Mutex::new(String::new()),
        clients: AtomicUsize::new(0), changes: Mutex::new(vec![]), files: Mutex::new(HashMap::new()), lock: Mutex::new(()), proxy: proxy_info,
    });
    let info = json!({"pid": std::process::id(), "port": bound, "url": format!("http://127.0.0.1:{bound}/"), "proxy": proxy_url});
    let _ = fs::write(cdir(&root).join("server.json"), info.to_string());
    println!("SkySight serving {} at http://127.0.0.1:{bound}/", root.display());
    let w = st.clone();
    thread::spawn(move || watcher(w));
    for conn in listener.incoming().flatten() {
        let st2 = st.clone();
        thread::spawn(move || handle(conn, st2));
    }
}
