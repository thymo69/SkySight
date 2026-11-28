//! Review any running web app: a local reverse proxy that injects the comment overlay into HTML pages.
//! Plain http targets only (localhost dev servers). WebSocket upgrades are tunnelled so hot reload keeps working.
use crate::http::{find, read_request, respond};
use std::io::{Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream, ToSocketAddrs};
use std::thread;
use std::time::Duration;

#[derive(Clone)]
pub struct Target {
    pub host: String,
    pub port: u16,
}

impl Target {
    pub fn authority(&self) -> String {
        format!("{}:{}", self.host, self.port)
    }
}

pub fn parse_target(url: &str) -> Option<Target> {
    let rest = url.strip_prefix("http://")?;
    let auth = rest.split('/').next()?;
    if auth.is_empty() {
        return None;
    }
    let (host, port) = match auth.rsplit_once(':') {
        Some((h, p)) => (h.to_string(), p.parse().ok()?),
        None => (auth.to_string(), 80),
    };
    Some(Target { host, port })
}

fn dechunk(b: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let Some(e) = find(&b[i..], b"\r\n") else { break };
        let line = std::str::from_utf8(&b[i..i + e]).unwrap_or("0");
        let size = usize::from_str_radix(line.split(';').next().unwrap_or("0").trim(), 16).unwrap_or(0);
        i += e + 2;
        if size == 0 {
            break;
        }
        if i + size > b.len() {
            out.extend_from_slice(&b[i..]);
            break;
        }
        out.extend_from_slice(&b[i..i + size]);
        i += size + 2;
    }
    out
}

fn inject(body: &[u8]) -> Vec<u8> {
    let tag = b"<script src=\"/__sky/inject.js\"></script>";
    let lower: Vec<u8> = body.iter().map(|c| c.to_ascii_lowercase()).collect();
    let pos = lower.windows(7).rposition(|w| w == b"</body>");
    let mut out = Vec::with_capacity(body.len() + tag.len());
    match pos {
        Some(p) => {
            out.extend_from_slice(&body[..p]);
            out.extend_from_slice(tag);
            out.extend_from_slice(&body[p..]);
        }
        None => {
            out.extend_from_slice(body);
            out.extend_from_slice(tag);
        }
    }
    out
}

fn bad_gateway(c: &mut TcpStream, t: &Target) {
    let msg = format!("<html><body style=\"font-family:sans-serif;padding:32px;background:#121214;color:#ecebe6\"><h2>SkySight proxy</h2><p>Cannot reach <b>http://{}</b>. Is the app running?</p></body></html>", t.authority());
    respond(c, 502, "text/html; charset=utf-8", msg.as_bytes());
}

pub fn handle(mut c: TcpStream, t: &Target, proxy_port: u16, inject_js: &'static str) {
    let _ = c.set_read_timeout(Some(Duration::from_secs(30)));
    let Some(req) = read_request(&mut c) else { return };
    // Same DNS-rebinding guard as the main server: only requests addressed to this loopback port are served.
    let host = req.header("host").unwrap_or("");
    if host != format!("127.0.0.1:{proxy_port}") && host != format!("localhost:{proxy_port}") {
        return respond(&mut c, 403, "text/plain", b"bad host");
    }
    if req.path == "/__sky/inject.js" {
        return respond(&mut c, 200, "text/javascript; charset=utf-8", inject_js.as_bytes());
    }
    // "localhost" resolves to ::1 first on Windows and a closed IPv6 port takes ~2 s to fail, so try IPv4 first.
    let mut addrs: Vec<SocketAddr> = (t.host.as_str(), t.port).to_socket_addrs().map(|a| a.collect()).unwrap_or_default();
    addrs.sort_by_key(|a| !a.is_ipv4());
    let Some(mut up) = addrs.iter().find_map(|a| TcpStream::connect_timeout(a, Duration::from_millis(1200)).ok()) else { return bad_gateway(&mut c, t) };
    let _ = up.set_read_timeout(Some(Duration::from_secs(30)));
    let upgrade = req.header("upgrade").map(|v| v.eq_ignore_ascii_case("websocket")).unwrap_or(false);
    let mine = format!("127.0.0.1:{proxy_port}");
    let mine2 = format!("localhost:{proxy_port}");
    let full = if req.query.is_empty() { req.path.clone() } else { format!("{}?{}", req.path, req.query) };
    let mut head = format!("{} {} HTTP/1.1\r\nHost: {}\r\n", req.method, full, t.authority());
    for (k, v) in &req.headers {
        let kl = k.to_ascii_lowercase();
        if matches!(kl.as_str(), "host" | "accept-encoding" | "content-length" | "keep-alive" | "proxy-connection") || (!upgrade && kl == "connection") {
            continue;
        }
        let v = v.replace(&mine, &t.authority()).replace(&mine2, &t.authority());
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    if !upgrade {
        head.push_str("Accept-Encoding: identity\r\nConnection: close\r\n");
    }
    if !req.body.is_empty() {
        head.push_str(&format!("Content-Length: {}\r\n", req.body.len()));
    }
    head.push_str("\r\n");
    if up.write_all(head.as_bytes()).is_err() || up.write_all(&req.body).is_err() {
        return bad_gateway(&mut c, t);
    }
    if upgrade {
        let (mut c2, mut up2) = match (c.try_clone(), up.try_clone()) {
            (Ok(a), Ok(b)) => (a, b),
            _ => return,
        };
        let _ = c.set_read_timeout(None);
        let _ = up.set_read_timeout(None);
        let h = thread::spawn(move || {
            let mut buf = [0u8; 16384];
            loop {
                match up2.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if c2.write_all(&buf[..n]).is_err() {
                            break;
                        }
                    }
                }
            }
            let _ = c2.shutdown(Shutdown::Both);
        });
        let mut buf = [0u8; 16384];
        loop {
            match c.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if up.write_all(&buf[..n]).is_err() {
                        break;
                    }
                }
            }
        }
        let _ = up.shutdown(Shutdown::Both);
        let _ = h.join();
        return;
    }
    // read the response head first
    let mut buf = Vec::new();
    let mut tmp = [0u8; 32768];
    let head_end = loop {
        match up.read(&mut tmp) {
            Ok(0) | Err(_) => break None,
            Ok(n) => {
                buf.extend_from_slice(&tmp[..n]);
                if let Some(p) = find(&buf, b"\r\n\r\n") {
                    break Some(p);
                }
                if buf.len() > 262144 {
                    break None;
                }
            }
        }
    };
    let Some(he) = head_end else { return bad_gateway(&mut c, t) };
    let head_txt = String::from_utf8_lossy(&buf[..he]).to_string();
    let mut lines = head_txt.lines();
    let status_line = lines.next().unwrap_or("HTTP/1.1 502 Bad Gateway").to_string();
    let mut hdrs: Vec<(String, String)> = Vec::new();
    for l in lines {
        if let Some((k, v)) = l.split_once(':') {
            hdrs.push((k.trim().to_string(), v.trim().to_string()));
        }
    }
    let get = |n: &str| hdrs.iter().find(|(k, _)| k.eq_ignore_ascii_case(n)).map(|(_, v)| v.clone());
    let ctype = get("content-type").unwrap_or_default().to_ascii_lowercase();
    let chunked = get("transfer-encoding").map(|v| v.to_ascii_lowercase().contains("chunked")).unwrap_or(false);
    let mut out_head = format!("{status_line}\r\n");
    for (k, v) in &hdrs {
        let kl = k.to_ascii_lowercase();
        if matches!(kl.as_str(), "transfer-encoding" | "content-length" | "connection" | "x-frame-options" | "content-security-policy" | "content-security-policy-report-only" | "keep-alive") {
            continue;
        }
        let v = if kl == "location" { v.replace(&format!("http://{}", t.authority()), &format!("http://{mine}")).replace(&format!("http://localhost:{}", t.port), &format!("http://{mine}")) } else { v.clone() };
        out_head.push_str(&format!("{k}: {v}\r\n"));
    }
    let mut body = buf[he + 4..].to_vec();
    if ctype.contains("text/event-stream") {
        out_head.push_str("Connection: close\r\n\r\n");
        let _ = c.write_all(out_head.as_bytes());
        let _ = c.write_all(&body);
        let _ = up.set_read_timeout(None);
        loop {
            match up.read(&mut tmp) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if c.write_all(&tmp[..n]).is_err() || c.flush().is_err() {
                        break;
                    }
                }
            }
        }
        return;
    }
    loop {
        match up.read(&mut tmp) {
            Ok(0) | Err(_) => break,
            Ok(n) => body.extend_from_slice(&tmp[..n]),
        }
    }
    if chunked {
        body = dechunk(&body);
    }
    if ctype.contains("text/html") {
        body = inject(&body);
    }
    out_head.push_str(&format!("Cache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()));
    let _ = c.write_all(out_head.as_bytes());
    let _ = c.write_all(&body);
}
