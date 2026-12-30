//! Read-only static file server on 127.0.0.1 for a directory or a ZIP archive.

use std::fs::File;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{IpAddr, Ipv4Addr, TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Simultaneous connections; more are closed at once.
const MAX_CONNECTIONS: usize = 64;

/// How to serve.
#[derive(Default)]
pub struct Options {
    pub share: bool,
    /// 0 for the usual ones: 8000, then 8080, then any free one.
    pub port: u16,
    /// What other devices must know when `share` is on.
    pub key: String,
    /// Pages reload themselves when files change; can be switched while running.
    pub live: Arc<AtomicBool>,
}

/// Fingerprint of the served files, recomputed at most twice a second however many pages ask.
#[derive(Default)]
struct Watch(Mutex<Option<(Instant, u64)>>);

impl Watch {
    fn version(&self, root: &Path) -> u64 {
        let mut cached = self.0.lock().unwrap_or_else(|e| e.into_inner());
        match *cached {
            Some((at, version)) if at.elapsed() < Duration::from_millis(500) => version,
            _ => {
                let version = fingerprint(root);
                *cached = Some((Instant::now(), version));
                version
            }
        }
    }
}

/// Names, sizes and modification times; symlinked folders are not entered.
fn fingerprint(root: &Path) -> u64 {
    let mut sum = 0u64;
    let mut left = 20_000;
    let mut dirs = vec![root.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            if left == 0 {
                return sum;
            }
            left -= 1;
            let Ok(meta) = entry.metadata() else { continue };
            if meta.is_dir() {
                dirs.push(entry.path());
            }
            let mut hash = DefaultHasher::new();
            (entry.path(), meta.len(), meta.modified().ok()).hash(&mut hash);
            // Addition: the order of directory entries does not matter.
            sum = sum.wrapping_add(hash.finish());
        }
    }
    sum
}

const VERSION_PATH: &str = "__servercraft/version";

const RELOAD: &str = "\n<script>(()=>{let v;setInterval(async()=>{try{const r=await fetch('/__servercraft/version',{cache:'no-store'});if(!r.ok)return;const n=await r.text();if(v!==undefined&&n!==v)location.reload();v=n}catch{}},1000)})()</script>\n";

/// What every connection needs.
struct Shared {
    root: PathBuf,
    port: u16,
    lan: Option<Lan>,
    live: Arc<AtomicBool>,
    watch: Watch,
}

/// What other devices on the local network need to get in.
struct Lan {
    host: String,
    key: String,
}

pub struct Server {
    pub url: String,
    pub port: u16,
    /// Address for other devices, with the secret key; only when shared on the network.
    pub lan_url: Option<String>,
    stop: Arc<AtomicBool>,
    accept: Option<JoinHandle<()>>,
}

impl Server {
    /// Serves a directory or an HTML file (its directory, opened at that file).
    pub fn start(path: &Path, options: &Options) -> Result<Server, String> {
        let share = options.share;
        let path = path.canonicalize().map_err(|e| format!("{}: {e}", path.display()))?;
        let mut start = String::new();
        let root = if path.is_dir() {
            path
        } else if matches!(extension(&path).as_str(), "html" | "htm") {
            start = encode(&path.file_name().unwrap_or_default().to_string_lossy());
            path.parent().ok_or("soubor nemá složku")?.to_path_buf()
        } else {
            return Err("Podporuji jen složku, .zip nebo .html soubor.".into());
        };

        let address = if share { Ipv4Addr::UNSPECIFIED } else { Ipv4Addr::LOCALHOST };
        // A wanted port that is taken is replaced by a free one.
        let wanted: &[u16] = if options.port == 0 { &[8000, 8080] } else { &[options.port] };
        let listener = wanted
            .iter()
            .find_map(|&p| TcpListener::bind((address, p)).ok())
            .map_or_else(|| TcpListener::bind((address, 0)), Ok)
            .map_err(|e| format!("nelze otevřít port: {e}"))?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let stop = Arc::new(AtomicBool::new(false));
        let lan = if share {
            let ip = lan_ip().ok_or("Nenašel jsem adresu v místní síti.")?;
            Some(Lan { host: format!("{ip}:{port}"), key: options.key.clone() })
        } else {
            None
        };
        let lan_url = lan.as_ref().map(|l| format!("http://{}/{start}?k={}", l.host, l.key));
        let shared = Arc::new(Shared { root, port, lan, live: options.live.clone(), watch: Watch::default() });
        let open = Arc::new(AtomicUsize::new(0));
        let flag = stop.clone();
        let accept = std::thread::spawn(move || {
            for stream in listener.incoming() {
                if flag.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(stream) = stream else { continue };
                if open.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS {
                    open.fetch_sub(1, Ordering::SeqCst);
                    continue;
                }
                let (shared, open) = (shared.clone(), open.clone());
                // A client that went away is not an error worth reporting.
                std::thread::spawn(move || {
                    drop(handle(stream, &shared));
                    open.fetch_sub(1, Ordering::SeqCst);
                });
            }
        });
        Ok(Server { url: format!("http://127.0.0.1:{port}/{start}"), lan_url, port, stop, accept: Some(accept) })
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // Wakes the blocking accept so the listener closes.
        let _ = TcpStream::connect((Ipv4Addr::LOCALHOST, self.port));
        // The port is free again once this returns.
        if let Some(accept) = self.accept.take() {
            let _ = accept.join();
        }
    }
}

pub fn extension(path: &Path) -> String {
    path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase()
}

/// The address of the interface with the default route. Connecting a UDP socket sends nothing.
fn lan_ip() -> Option<Ipv4Addr> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(ip) if ip.is_private() || ip.is_link_local() => Some(ip),
        _ => None,
    }
}

/// Loopback and local network addresses only, even if the machine also has a public one.
fn is_local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => ip.is_loopback() || ip.is_private() || ip.is_link_local(),
        IpAddr::V6(ip) => ip.is_loopback(),
    }
}

#[derive(Debug, PartialEq)]
enum Admit {
    Enter,
    /// The link carried the key: set this cookie.
    Remember(String),
    Deny,
}

fn admit(target: &str, cookies: &str, port: u16, key: &str) -> Admit {
    let cookie = format!("servercraft{port}={key}");
    if target.split_once('?').is_some_and(|(_, query)| query.split('&').any(|p| p.strip_prefix("k=") == Some(key))) {
        Admit::Remember(cookie)
    } else if cookies.split(';').any(|c| c.trim() == cookie) {
        Admit::Enter
    } else {
        Admit::Deny
    }
}

fn handle(mut stream: TcpStream, shared: &Shared) -> io::Result<()> {
    let (root, port, lan) = (shared.root.as_path(), shared.port, shared.lan.as_ref());
    let peer = stream.peer_addr()?.ip();
    if !is_local(peer) {
        return Ok(());
    }
    let remote = !peer.is_loopback();
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    stream.set_write_timeout(Some(Duration::from_secs(60)))?;
    let mut reader = BufReader::new((&stream).take(16 * 1024));
    let mut request = String::new();
    reader.read_line(&mut request)?;
    let mut host = String::new();
    let mut range = String::new();
    let mut cookie = String::new();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 || line == "\r\n" {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            if k.eq_ignore_ascii_case("host") {
                host = v.trim().to_owned();
            } else if k.eq_ignore_ascii_case("range") {
                range = v.trim().to_owned();
            } else if k.eq_ignore_ascii_case("cookie") {
                cookie = v.trim().to_owned();
            }
        }
    }
    // Other Host names are refused: a web page must not reach the files by DNS rebinding.
    if host != format!("127.0.0.1:{port}") && host != format!("localhost:{port}") && lan.is_none_or(|l| host != l.host) {
        return reply(&mut stream, "403 Forbidden", "", 0, &mut io::empty());
    }
    let mut parts = request.split_whitespace();
    let (method, target) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    if method != "GET" && method != "HEAD" {
        return reply(&mut stream, "405 Method Not Allowed", "", 0, &mut io::empty());
    }
    let head = method == "HEAD";
    let raw = target.split(['?', '#']).next().unwrap_or("");
    let Some(rel) = clean(raw) else { return reply(&mut stream, "400 Bad Request", "", 0, &mut io::empty()) };
    let dir_url = rel.is_empty() || raw.ends_with('/');

    // Dot files (keys, settings, .git) stay on this computer.
    if remote && rel.split('/').any(|part| part.starts_with('.')) {
        return not_found(&mut stream);
    }

    // Other devices need the key from the shared link; it is then kept in a cookie.
    if remote {
        let Some(lan) = lan else { return Ok(()) };
        match admit(target, &cookie, port, &lan.key) {
            Admit::Enter => {}
            Admit::Remember(set) => {
                let to = raw.trim_start_matches('/');
                return write_head(
                    &mut stream,
                    "303 See Other",
                    "",
                    0,
                    &format!("Location: /{to}\r\nSet-Cookie: {set}; HttpOnly; SameSite=Lax; Path=/\r\n"),
                );
            }
            Admit::Deny => return reply(&mut stream, "403 Forbidden", "", 0, &mut io::empty()),
        }
    }

    let live = shared.live.load(Ordering::SeqCst);
    if rel == VERSION_PATH {
        let version = if live { shared.watch.version(root).to_string() } else { String::new() };
        let body = if head { "" } else { version.as_str() };
        return reply(&mut stream, "200 OK", "", version.len() as u64, &mut body.as_bytes());
    }
    let Ok(mut full) = root.join(&rel).canonicalize() else { return not_found(&mut stream) };
    // Symlinks and Windows drive paths leading outside the served directory are not followed.
    if !full.starts_with(root) {
        return not_found(&mut stream);
    }
    if full.is_dir() {
        if !dir_url {
            return redirect(&mut stream, &rel);
        }
        match full.join("index.html").canonicalize() {
            Ok(index) if index.starts_with(root) => full = index,
            // Folder contents are listed only on this computer.
            _ if remote => return not_found(&mut stream),
            _ => return listing(&mut stream, dir_entries(&full), head),
        }
    }
    if !full.is_file() {
        return not_found(&mut stream);
    }
    // Streamed from disk, so file size does not cost memory.
    let mut file = File::open(&full)?;
    let len = file.metadata()?.len();
    let mime = mime(&full.to_string_lossy());
    if live && mime.starts_with("text/html") {
        let mut page = Vec::new();
        file.read_to_end(&mut page)?;
        page.extend_from_slice(RELOAD.as_bytes());
        let len = page.len() as u64;
        if head {
            page.clear();
        }
        return reply(&mut stream, "200 OK", mime, len, &mut page.as_slice());
    }
    // Range applies to GET only (RFC 9110).
    let range = if head { Span::Whole } else { span(&range, len) };
    match range {
        Span::Whole => {
            write_head(&mut stream, "200 OK", mime, len, "Accept-Ranges: bytes\r\n")?;
            if !head {
                io::copy(&mut file, &mut stream)?;
            }
        }
        Span::Part(first, last) => {
            let count = last - first + 1;
            file.seek(SeekFrom::Start(first))?;
            write_head(
                &mut stream,
                "206 Partial Content",
                mime,
                count,
                &format!("Accept-Ranges: bytes\r\nContent-Range: bytes {first}-{last}/{len}\r\n"),
            )?;
            io::copy(&mut file.take(count), &mut stream)?;
        }
        Span::Unsatisfiable => write_head(&mut stream, "416 Range Not Satisfiable", "", 0, &format!("Content-Range: bytes */{len}\r\n"))?,
    }
    Ok(())
}

#[derive(Debug, PartialEq)]
enum Span {
    Whole,
    Part(u64, u64),
    Unsatisfiable,
}

/// One `bytes=` range. Anything else, including a list of ranges, gets the whole file.
fn span(header: &str, len: u64) -> Span {
    let number = |s: &str| if s.bytes().all(|b| b.is_ascii_digit()) { s.parse::<u64>().ok() } else { None };
    let Some((first, last)) = header.strip_prefix("bytes=").and_then(|r| r.split_once('-')) else { return Span::Whole };
    match (number(first), number(last)) {
        // `-n` is the last n bytes.
        (None, Some(n)) if first.is_empty() => {
            if n == 0 || len == 0 {
                Span::Unsatisfiable
            } else {
                Span::Part(len - n.min(len), len - 1)
            }
        }
        (Some(a), end) if end.is_some() || last.is_empty() => match end {
            Some(b) if b < a => Span::Whole,
            _ if a >= len => Span::Unsatisfiable,
            _ => Span::Part(a, end.unwrap_or(u64::MAX).min(len - 1)),
        },
        _ => Span::Whole,
    }
}

fn write_head(out: &mut TcpStream, status: &str, mime: &str, len: u64, extra: &str) -> io::Result<()> {
    let mime = if mime.is_empty() { "text/plain; charset=utf-8" } else { mime };
    write!(out, "HTTP/1.1 {status}\r\nContent-Type: {mime}\r\nContent-Length: {len}\r\n{extra}Cache-Control: no-store\r\nConnection: close\r\n\r\n")
}

fn reply(out: &mut TcpStream, status: &str, mime: &str, len: u64, body: &mut dyn Read) -> io::Result<()> {
    write_head(out, status, mime, len, "")?;
    io::copy(body, out)?;
    Ok(())
}

fn not_found(out: &mut TcpStream) -> io::Result<()> {
    reply(out, "404 Not Found", "", 9, &mut "Not Found".as_bytes())
}

fn redirect(out: &mut TcpStream, rel: &str) -> io::Result<()> {
    let to: Vec<String> = rel.split('/').map(encode).collect();
    write!(out, "HTTP/1.1 301 Moved Permanently\r\nLocation: /{}/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n", to.join("/"))
}

fn dir_entries(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| {
            let slash = if e.path().is_dir() { "/" } else { "" };
            format!("{}{slash}", e.file_name().to_string_lossy())
        })
        .collect();
    names.sort();
    names
}

fn listing(out: &mut TcpStream, entries: Vec<String>, head: bool) -> io::Result<()> {
    let mut html = String::from("<!doctype html><meta charset=utf-8><title>Obsah</title><ul>");
    for name in entries {
        let (plain, slash) = name.strip_suffix('/').map_or((name.as_str(), ""), |n| (n, "/"));
        let text = plain.replace('&', "&amp;").replace('<', "&lt;");
        html.push_str(&format!("<li><a href=\"{}{slash}\">{text}{slash}</a>", encode(plain)));
    }
    let len = html.len() as u64;
    if head {
        html.clear();
    }
    reply(out, "200 OK", "text/html; charset=utf-8", len, &mut html.as_bytes())
}

/// Percent-decodes a URL path into a relative path; `None` for anything that could leave the root.
fn clean(raw: &str) -> Option<String> {
    let bytes = raw.strip_prefix('/')?.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    let path = String::from_utf8(out).ok()?;
    if path.contains(['\0', '\\']) || path.split('/').any(|p| p == "..") {
        return None;
    }
    Some(path.split('/').filter(|p| !p.is_empty() && *p != ".").collect::<Vec<_>>().join("/"))
}

fn encode(name: &str) -> String {
    name.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { char::from(b).to_string() } else { format!("%{b:02X}") }).collect()
}

fn mime(name: &str) -> &'static str {
    match name.rsplit('.').next().unwrap_or("").to_ascii_lowercase().as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "json" | "map" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "wasm" => "application/wasm",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "txt" | "md" => "text/plain; charset=utf-8",
        "pdf" => "application/pdf",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn get(server: &Server, path: &str, host: Option<&str>) -> String {
        let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, server.port)).unwrap();
        let own = format!("127.0.0.1:{}", server.port);
        write!(s, "GET {path} HTTP/1.1\r\nHost: {}\r\n\r\n", host.unwrap_or(&own)).unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        out
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("dropserve-{name}-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("site/sub dir")).unwrap();
        std::fs::write(dir.join("secret.txt"), "SECRET").unwrap();
        std::fs::write(dir.join("site/index.html"), "HOME").unwrap();
        std::fs::write(dir.join("site/sub dir/a.txt"), "AAA").unwrap();
        dir
    }

    #[test]
    fn directory_and_html_file() {
        let dir = scratch("dir");
        let server = Server::start(&dir.join("site"), &Options::default()).unwrap();
        assert!(get(&server, "/", None).ends_with("HOME"));
        assert!(get(&server, "/sub%20dir/a.txt?x=1", None).ends_with("AAA"));
        assert!(get(&server, "/sub%20dir", None).contains("Location: /sub%20dir/"));
        assert!(get(&server, "/sub%20dir/", None).contains("a.txt"));
        assert!(get(&server, "/../secret.txt", None).starts_with("HTTP/1.1 400"));
        assert!(get(&server, "/%2e%2e/secret.txt", None).starts_with("HTTP/1.1 400"));
        assert!(get(&server, "/", Some("evil.example")).starts_with("HTTP/1.1 403"));
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.join("secret.txt"), dir.join("site/link")).unwrap();
            assert!(get(&server, "/link", None).starts_with("HTTP/1.1 404"));
        }
        let file = Server::start(&dir.join("site/index.html"), &Options::default()).unwrap();
        assert!(file.url.ends_with("/index.html"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn ranges() {
        assert_eq!(span("bytes=0-1", 4), Span::Part(0, 1));
        assert_eq!(span("bytes=2-", 4), Span::Part(2, 3));
        assert_eq!(span("bytes=-9", 4), Span::Part(0, 3));
        assert_eq!(span("bytes=1-99", 4), Span::Part(1, 3));
        assert_eq!(span("bytes=4-", 4), Span::Unsatisfiable);
        assert_eq!(span("bytes=0-", 0), Span::Unsatisfiable);
        for ignored in ["", "bytes=3-1", "bytes=0-1,2-3", "bytes=a-", "bytes=+1-2", "items=0-1", "bytes=-"] {
            assert_eq!(span(ignored, 4), Span::Whole, "{ignored}");
        }
        let dir = scratch("range");
        let server = Server::start(&dir.join("site"), &Options::default()).unwrap();
        let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, server.port)).unwrap();
        write!(s, "GET / HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nRange: bytes=1-2\r\n\r\n", server.port).unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        assert!(out.starts_with("HTTP/1.1 206"));
        assert!(out.contains("Content-Range: bytes 1-2/4\r\n"));
        assert!(out.ends_with("\r\n\r\nOM"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_local_peers() {
        for ip in ["127.0.0.1", "192.168.1.5", "10.0.0.2", "172.16.0.9", "169.254.1.1"] {
            assert!(is_local(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["8.8.8.8", "100.64.0.1", "2001:db8::1"] {
            assert!(!is_local(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn other_devices_need_the_key() {
        assert_eq!(admit("/?k=abc", "", 80, "abc"), Admit::Remember("servercraft80=abc".into()));
        assert_eq!(admit("/a.png", "x=1; servercraft80=abc", 80, "abc"), Admit::Enter);
        for (target, cookie) in [("/", ""), ("/?k=ab", ""), ("/?kk=abc", ""), ("/", "servercraft81=abc"), ("/", "servercraft80=abcd")] {
            assert_eq!(admit(target, cookie, 80, "abc"), Admit::Deny, "{target} {cookie}");
        }
    }

    #[test]
    fn live_reload_and_wanted_port() {
        let dir = scratch("live");
        let options = Options::default();
        let server = Server::start(&dir.join("site"), &options).unwrap();
        assert!(!get(&server, "/", None).contains("<script>"));
        options.live.store(true, Ordering::SeqCst);
        assert!(get(&server, "/", None).contains("<script>"));
        assert!(!get(&server, "/sub%20dir/a.txt", None).contains("<script>"));
        let before = fingerprint(&dir.join("site"));
        std::fs::write(dir.join("site/sub dir/a.txt"), "CHANGED").unwrap();
        assert_ne!(before, fingerprint(&dir.join("site")));
        let port = server.port;
        drop(server);
        let again = Server::start(&dir.join("site"), &Options { port, ..Options::default() }).unwrap();
        assert_eq!(again.port, port);
        let other = Server::start(&dir.join("site"), &Options { port, ..Options::default() }).unwrap();
        assert_ne!(other.port, port);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
