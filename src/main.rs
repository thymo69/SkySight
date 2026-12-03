//! SkySight: live preview + click-to-comment review for a local agent (images, video, PDFs, HTML pages, running apps).
//! One binary: `skysight [open|plugin|todo|comments|resolve|reopen|reply|undo|send|taste|note|status|stop|serve|proxy]`.
//! Data lives in `<project>/.skysight/`; the taste profile in `~/.skysight/taste.json`. Binds 127.0.0.1 only.

mod gitops;
mod hermes;
mod http;
mod plugin;
mod proxy;
mod server;
mod source;
mod store;

use serde_json::Value;
use std::fs;
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;
use store::*;

// ------------------------------------------------------------------------------------------------ CLI helpers
struct Info {
    port: u16,
    url: String,
    proxy: Option<String>,
}

fn server_info(root: &Path) -> Option<Info> {
    let v: Value = serde_json::from_str(&fs::read_to_string(cdir(root).join("server.json")).ok()?).ok()?;
    let port = v["port"].as_u64()? as u16;
    TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], port)), Duration::from_millis(400)).ok()?;
    Some(Info { port, url: v["url"].as_str()?.to_string(), proxy: v["proxy"].as_str().map(|s| s.to_string()) })
}

fn find_root(explicit: Option<String>) -> PathBuf {
    if let Some(d) = explicit.or_else(|| std::env::var("SKYSIGHT_DIR").ok()) {
        return clean_path(fs::canonicalize(&d).unwrap_or(PathBuf::from(d)));
    }
    let cwd = clean_path(std::env::current_dir().unwrap_or_default());
    let mut p = cwd.clone();
    loop {
        if p.join(".skysight").is_dir() {
            return p;
        }
        if !p.pop() {
            return cwd;
        }
    }
}

fn flag(args: &mut Vec<String>, name: &str) -> Option<String> {
    let i = args.iter().position(|a| a == name)?;
    args.remove(i);
    if i < args.len() { Some(args.remove(i)) } else { None }
}

fn switch(args: &mut Vec<String>, name: &str) -> bool {
    if let Some(i) = args.iter().position(|a| a == name) {
        args.remove(i);
        true
    } else {
        false
    }
}

/// Which browser draws the SkySight window: (path, is_chromium). `SKYSIGHT_BROWSER` (a full path) wins. Order: Chrome, Brave, Vivaldi,
/// Chromium, then LibreWolf/Firefox as a normal window, and Edge only as a last resort (it signs the Windows account into every new profile).
fn browser() -> Option<(PathBuf, bool)> {
    if let Ok(p) = std::env::var("SKYSIGHT_BROWSER") {
        let path = PathBuf::from(p);
        if path.is_file() {
            let n = path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
            return Some((path, !(n.contains("firefox") || n.contains("librewolf"))));
        }
    }
    let local = std::env::var("LOCALAPPDATA").unwrap_or_default();
    let chromium = [
        r"C:\Program Files\Google\Chrome\Application\chrome.exe".to_string(), r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe".to_string(),
        format!(r"{local}\Google\Chrome\Application\chrome.exe"),
        r"C:\Program Files\BraveSoftware\Brave-Browser\Application\brave.exe".to_string(), format!(r"{local}\BraveSoftware\Brave-Browser\Application\brave.exe"),
        format!(r"{local}\Vivaldi\Application\vivaldi.exe"), r"C:\Program Files\Vivaldi\Application\vivaldi.exe".to_string(),
        r"C:\Program Files\Chromium\Application\chrome.exe".to_string(), format!(r"{local}\Chromium\Application\chrome.exe"),
    ];
    if let Some(p) = chromium.iter().map(PathBuf::from).find(|p| p.is_file()) {
        return Some((p, true));
    }
    let gecko = [r"C:\Program Files\LibreWolf\librewolf.exe", r"C:\Program Files\Mozilla Firefox\firefox.exe", r"C:\Program Files (x86)\Mozilla Firefox\firefox.exe"];
    if let Some(p) = gecko.iter().map(PathBuf::from).find(|p| p.is_file()) {
        return Some((p, false));
    }
    [r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe", r"C:\Program Files\Microsoft\Edge\Application\msedge.exe"].iter().map(PathBuf::from).find(|p| p.is_file()).map(|p| (p, true))
}

/// The detached server must not inherit this process's stdout/stderr pipe: a caller that captures our output
/// (PowerShell `| Out-Null`, an agent's terminal tool) would otherwise wait for the server to exit.
#[cfg(windows)]
fn uninherit_std() {
    unsafe extern "system" {
        fn GetStdHandle(n: u32) -> isize;
        fn SetHandleInformation(h: isize, mask: u32, flags: u32) -> i32;
    }
    for n in [0xFFFF_FFF6u32, 0xFFFF_FFF5, 0xFFFF_FFF4] {
        unsafe {
            let h = GetStdHandle(n);
            if h != 0 && h != -1 {
                SetHandleInformation(h, 1, 0);
            }
        }
    }
}
#[cfg(not(windows))]
fn uninherit_std() {}

#[cfg(windows)]
fn detach(c: &mut Command) {
    use std::os::windows::process::CommandExt;
    c.creation_flags(0x0800_0000 | 0x0000_0200);
}
#[cfg(not(windows))]
fn detach(_c: &mut Command) {}

fn open_cmd(mut args: Vec<String>) {
    uninherit_std();
    let no_window = switch(&mut args, "--no-window");
    let port_flag: Option<u16> = flag(&mut args, "--port").and_then(|p| p.parse().ok());
    let mut proxy_url = flag(&mut args, "--proxy");
    let dir = flag(&mut args, "--dir");
    let target = args.first().cloned().unwrap_or_else(|| ".".into());
    let (root, mut page);
    if target.starts_with("http://") {
        proxy_url = Some(target.clone());
        root = find_root(dir);
        page = target.splitn(4, '/').nth(3).map(|p| format!("/{p}")).unwrap_or_default();
    } else {
        let tp = clean_path(fs::canonicalize(&target).unwrap_or_else(|_| PathBuf::from(&target)));
        let (r, p) = if tp.is_file() { (tp.parent().unwrap().to_path_buf(), tp.file_name().unwrap().to_string_lossy().to_string()) } else { (tp.clone(), String::new()) };
        root = r;
        page = p;
        if !root.is_dir() {
            eprintln!("not found: {target}");
            std::process::exit(1);
        }
        if page.is_empty() && proxy_url.is_none() && root.join("index.html").is_file() {
            page = "index.html".into();
        }
    }
    ensure_dir(&root);
    let mut info = server_info(&root);
    if let Some(i) = &info {
        if i.proxy != proxy_url {
            let _ = http::http_req(i.port, "POST", "/api/shutdown", Some("{}"));
            thread::sleep(Duration::from_millis(400));
            info = None;
        }
    }
    let mut fresh = false;
    if info.is_none() {
        let _ = fs::remove_file(cdir(&root).join("server.json"));
        let port = port_flag.unwrap_or_else(|| server::port_for(&root));
        let mut c = Command::new(std::env::current_exe().unwrap());
        c.args(["serve", "--dir", &root.to_string_lossy(), "--port", &port.to_string(), "--page", &page]);
        if let Some(p) = &proxy_url {
            c.args(["--proxy", p]);
        }
        c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        detach(&mut c);
        if c.spawn().is_err() {
            eprintln!("could not start the server");
            std::process::exit(1);
        }
        for _ in 0..40 {
            thread::sleep(Duration::from_millis(150));
            info = server_info(&root);
            if info.is_some() {
                break;
            }
        }
        fresh = true;
    }
    let Some(info) = info else {
        eprintln!("server did not start");
        std::process::exit(1);
    };
    let full = if page.is_empty() { info.url.clone() } else { format!("{}?page={}", info.url, page) };
    let mut reused = false;
    if !no_window {
        let clients = http::http_req(info.port, "GET", "/api/state", None).and_then(|(_, b)| serde_json::from_str::<Value>(&b).ok()).and_then(|v| v["clients"].as_u64()).unwrap_or(0);
        if clients > 0 && !fresh {
            reused = true;
            if !page.is_empty() {
                let body = serde_json::json!({"page": page}).to_string();
                let _ = http::http_req(info.port, "POST", "/api/navigate", Some(&body));
            }
        } else if let Some((b, chromium)) = browser() {
            let mut c = Command::new(b);
            if chromium {
                c.arg(format!("--app={full}")).arg("--window-size=1360,860").arg(format!("--user-data-dir={}", cdir(&root).join("profile").display())).arg("--no-first-run").arg("--no-default-browser-check").arg("--disable-sync").arg("--disable-features=msEdgeSignIn,ImplicitSignin");
            } else {
                c.arg("-new-window").arg(&full);
            }
            c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
            detach(&mut c);
            let _ = c.spawn();
        } else {
            let _ = Command::new("cmd").args(["/c", "start", "", &full]).spawn();
        }
    }
    let how = if proxy_url.is_some() { format!(" (reviewing the running app {})", proxy_url.clone().unwrap()) } else { String::new() };
    println!("SkySight for {} is live at {full}{how}{}", root.display(), if reused { " (window already open, reused)" } else { "" });
    println!("The reviewer can switch on Comment mode (key C) and click anything to leave a comment. Read them with: skysight todo");
}

fn print_comment(c: &Value) {
    let id = c["id"].as_u64().unwrap_or(0);
    let m = &c["media"];
    let what = match c["kind"].as_str().unwrap_or("dom") {
        "image" => format!("image at ({:.0}%, {:.0}%)", m["x"].as_f64().unwrap_or(0.0), m["y"].as_f64().unwrap_or(0.0)),
        "video" => format!("video at {:.1}s ({:.0}%, {:.0}%)", m["t"].as_f64().unwrap_or(0.0), m["x"].as_f64().unwrap_or(0.0), m["y"].as_f64().unwrap_or(0.0)),
        "pdf" => format!("pdf page {} ({:.0}%, {:.0}%)", m["page"].as_u64().unwrap_or(1), m["x"].as_f64().unwrap_or(0.0), m["y"].as_f64().unwrap_or(0.0)),
        _ => format!("<{}> \"{}\"", c["tag"].as_str().unwrap_or(""), c["text"].as_str().unwrap_or("")),
    };
    println!("[#{id}] {} ({}) page: {}   {what}", c["status"].as_str().unwrap_or("open").to_uppercase(), ago(c["created"].as_u64().unwrap_or(0)), c["page"].as_str().unwrap_or(""));
    if let Some(s) = c["selector"].as_str().filter(|s| !s.is_empty()) {
        println!("     selector: {s}");
    }
    if c["region"].is_object() {
        let r = &c["region"];
        println!("     REGION (the user dragged a box over a larger section): {}x{} px at ({}, {}) inside the element above", r["w"], r["h"], r["x"], r["y"]);
        for e in c["contains"].as_array().into_iter().flatten() {
            println!("       contains <{}> \"{}\"  {}", e["tag"].as_str().unwrap_or(""), e["text"].as_str().unwrap_or(""), e["selector"].as_str().unwrap_or(""));
        }
    }
    if m["box"].is_object() {
        let b = &m["box"];
        println!("     REGION (the user dragged a box): {}% x {}% of the frame, from ({}%, {}%)", b["w"], b["h"], b["x"], b["y"]);
    }
    if let Some(h) = c["html"].as_str().filter(|h| !h.is_empty()) {
        println!("     html: {}", h.replace('\n', " "));
    }
    if let Some(n) = m["near"].as_str().filter(|n| !n.is_empty()) {
        println!("     near text: {n}");
    }
    if let Some(cr) = c["crop"].as_str() {
        println!("     crop image: {cr}");
    }
    println!("     {}: {}", c["by"].as_str().unwrap_or("user"), c["comment"].as_str().unwrap_or(""));
    for r in c["replies"].as_array().into_iter().flatten() {
        println!("     reply by {}: {}", r["by"].as_str().unwrap_or("?"), r["text"].as_str().unwrap_or(""));
    }
    if let Some(n) = c["resolved_note"].as_str().filter(|n| !n.is_empty()) {
        println!("     resolved: {n}");
    }
    if let Some(cm) = c["commit"].as_str().filter(|n| !n.is_empty()) {
        println!("     snapshot: {} (undo with: skysight undo {id})", &cm[..cm.len().min(8)]);
    }
}

fn help() {
    println!("SkySight: live preview + click-to-comment review (data in <project>/.skysight)\n");
    println!("  skysight                                           open the live view of the current folder");
    println!("  skysight DIR|FILE|URL                              same, for that folder, page, image, video, PDF, or http://localhost:3000 app");
    println!("  skysight open [DIR|FILE|URL] [--port N] [--no-window]");
    println!("  skysight plugin PLUGIN.vst3 [--set name=value]... [--wait S] [--out DIR] [--no-open]   open a VST3's real GUI in a host, screenshot it, review the PNG");
    println!("  skysight todo [--all]                              work order: open comments with where they point + likely source lines");
    println!("  skysight comments [--all] [--json] [--with-source] list comments");
    println!("  skysight resolve ID [note...]                      mark done (snapshots a git commit in repo projects)");
    println!("  skysight undo ID                                   revert the change made for that comment");
    println!("  skysight reopen ID | reply ID text...              reopen / answer a comment");
    println!("  skysight send                                      hand all open comments to Hermes in one turn (server must be open)");
    println!("  skysight taste [add \"rule\" | rm ID | suggest [--add]]  the design taste profile");
    println!("  skysight note text...                              post a status line to the live Activity feed");
    println!("  skysight status | stop                             server state / stop it");
    println!("  skysight serve [--dir D] [--port N] [--page F] [--proxy URL]   run the server in the foreground");
}

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        return open_cmd(vec![]);
    }
    if matches!(args[0].as_str(), "help" | "-h" | "--help") {
        return help();
    }
    if matches!(args[0].as_str(), "--no-window" | "--port" | "--proxy") {
        return open_cmd(args);
    }
    let known = ["serve", "open", "proxy", "todo", "comments", "resolve", "reopen", "reply", "undo", "send", "taste", "note", "status", "stop", "plugin"];
    if !known.contains(&args[0].as_str()) && !args[0].starts_with('-') && (Path::new(&args[0]).exists() || args[0].starts_with("http://")) {
        return open_cmd(args);
    }
    let cmd = args.remove(0);
    let dir = flag(&mut args, "--dir");
    match cmd.as_str() {
        "serve" => {
            let port = flag(&mut args, "--port").and_then(|p| p.parse().ok()).unwrap_or(7717);
            let page = flag(&mut args, "--page").unwrap_or_default();
            let proxy = flag(&mut args, "--proxy");
            server::serve(find_root(dir), port, page, proxy);
        }
        "open" => {
            if let Some(d) = dir {
                args.push("--dir".into());
                args.push(d);
            }
            open_cmd(args)
        }
        "proxy" => {
            if let Some(d) = dir {
                args.push("--dir".into());
                args.push(d);
            }
            if args.first().map(|a| a.starts_with("http://")).unwrap_or(false) {
                open_cmd(args)
            } else {
                eprintln!("usage: skysight proxy http://localhost:3000");
                std::process::exit(2);
            }
        }
        "plugin" => {
            let no_open = switch(&mut args, "--no-open");
            let out = flag(&mut args, "--out");
            let wait = flag(&mut args, "--wait");
            let mut sets = Vec::new();
            while let Some(v) = flag(&mut args, "--set") {
                sets.push(v);
            }
            let Some(vst) = args.first().cloned() else {
                eprintln!("usage: skysight plugin PLUGIN.vst3 [--set name=value]... [--wait SECONDS] [--out DIR] [--no-open]");
                std::process::exit(2);
            };
            match plugin::shoot(&vst, out, &sets, wait) {
                Ok(png) => {
                    println!("screenshot: {}", png.display());
                    if !no_open {
                        open_cmd(vec![png.to_string_lossy().to_string()]);
                    }
                }
                Err(e) => {
                    eprintln!("{e}");
                    std::process::exit(1);
                }
            }
        }
        "todo" => {
            let all = switch(&mut args, "--all");
            source::todo(&find_root(dir), all);
        }
        "comments" => {
            let root = find_root(dir);
            let all = switch(&mut args, "--all");
            let as_json = switch(&mut args, "--json");
            if switch(&mut args, "--with-source") {
                return source::todo(&root, all);
            }
            let list: Vec<Value> = load_comments(&root).into_iter().filter(|c| all || c["status"] == "open").collect();
            if as_json {
                println!("{}", serde_json::to_string_pretty(&list).unwrap());
            } else if list.is_empty() {
                println!("No {}comments on {}.", if all { "" } else { "open " }, root.display());
            } else {
                println!("{} {}comment(s) on {}:", list.len(), if all { "" } else { "open " }, root.display());
                list.iter().for_each(print_comment);
            }
        }
        "resolve" | "reopen" | "reply" => {
            let root = find_root(dir);
            let Some(id) = args.first().and_then(|a| a.trim_start_matches('#').parse::<u64>().ok()) else {
                eprintln!("usage: skysight {cmd} ID [text]");
                std::process::exit(2);
            };
            let text = args[1..].join(" ");
            if cmd == "reply" && text.trim().is_empty() {
                eprintln!("reply needs text");
                std::process::exit(2);
            }
            let r = if cmd == "resolve" { server::resolve_cmd(&root, id, "hermes", &text) } else { mutate(&root, id, &cmd, "hermes", &text) };
            match r {
                Ok(c) => {
                    println!("comment #{id}: {cmd} ok");
                    if let Some(cm) = c["commit"].as_str().filter(|s| !s.is_empty()) {
                        println!("snapshot {} saved; undo with: skysight undo {id}", &cm[..cm.len().min(8)]);
                    }
                }
                Err(e) => {
                    eprintln!("{e}");
                    std::process::exit(1);
                }
            }
        }
        "undo" => {
            let root = find_root(dir);
            let Some(id) = args.first().and_then(|a| a.trim_start_matches('#').parse::<u64>().ok()) else {
                eprintln!("usage: skysight undo ID");
                std::process::exit(2);
            };
            match server::undo_cmd(&root, id) {
                Ok(_) => println!("comment #{id}: change reverted and the comment reopened"),
                Err(e) => {
                    eprintln!("{e}");
                    std::process::exit(1);
                }
            }
        }
        "send" => {
            let root = find_root(dir);
            match server_info(&root).and_then(|i| http::http_req(i.port, "POST", "/api/send", Some("{}"))) {
                Some((200, _)) => println!("sent: Hermes is working on the open comments (watch the Live activity tab)"),
                Some((_, b)) => {
                    eprintln!("{b}");
                    std::process::exit(1);
                }
                None => {
                    eprintln!("SkySight is not open for this folder. Run: skysight open <folder>");
                    std::process::exit(1);
                }
            }
        }
        "taste" => {
            let sub = if args.is_empty() { "list".to_string() } else { args.remove(0) };
            match sub.as_str() {
                "add" => match taste_add(&args.join(" "), "") {
                    Ok(id) => println!("taste rule #{id} saved"),
                    Err(e) => {
                        eprintln!("{e}");
                        std::process::exit(1);
                    }
                },
                "rm" => {
                    let id = args.first().and_then(|a| a.parse().ok()).unwrap_or(0);
                    println!("{}", if taste_rm(id) { "removed" } else { "no such rule" });
                }
                "suggest" => {
                    let root = find_root(dir);
                    let add = switch(&mut args, "--add");
                    let s = taste_suggest(&root);
                    if s.is_empty() {
                        println!("No repeated feedback yet (a theme needs 2+ comments).");
                    }
                    for x in &s {
                        println!("suggest: {}   ({} comments, e.g. {})", x["text"].as_str().unwrap_or(""), x["count"], x["examples"][0].as_str().unwrap_or(""));
                        if add {
                            let _ = taste_add(x["text"].as_str().unwrap_or(""), x["key"].as_str().unwrap_or(""));
                        }
                    }
                }
                _ => {
                    let rules = load_taste();
                    if rules.is_empty() {
                        println!("No taste rules yet. They come from the user's repeated feedback: skysight taste suggest");
                    } else {
                        println!("Taste profile (apply these when designing; they come from the user's own feedback):");
                        for r in rules {
                            println!("  #{} {}", r["id"], r["text"].as_str().unwrap_or(""));
                        }
                    }
                }
            }
        }
        "note" => {
            let root = find_root(dir);
            let text = args.join(" ");
            if text.trim().is_empty() {
                eprintln!("usage: skysight note text...");
                std::process::exit(2);
            }
            add_activity(&root, "hermes", &text);
            println!("posted");
        }
        "status" => {
            let root = find_root(dir);
            let cs = load_comments(&root);
            let open = cs.iter().filter(|c| c["status"] == "open").count();
            match server_info(&root) {
                Some(i) => println!("running at {}  root {}  open comments: {open} of {}{}", i.url, root.display(), cs.len(), i.proxy.map(|p| format!("  reviewing app {p}")).unwrap_or_default()),
                None => println!("not running  root {}  open comments: {open} of {}", root.display(), cs.len()),
            }
        }
        "stop" => {
            let root = find_root(dir);
            match server_info(&root) {
                Some(i) => {
                    let _ = http::http_req(i.port, "POST", "/api/shutdown", Some("{}"));
                    println!("stopped");
                }
                None => println!("not running"),
            }
        }
        _ => help(),
    }
}
