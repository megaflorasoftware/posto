//! The preview proxy. The preview loads the site through it, so the app can
//! observe which page the user navigates to; the page itself is
//! cross-origin and unreadable. One proxy belongs to one dev server session.

use std::net::{TcpListener, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// Locks a mutex whose data stays valid even if a holder panicked.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A local HTTP proxy in front of one dev server. It starts on first use
/// and stops when dropped.
#[derive(Default)]
pub(crate) struct PreviewProxy {
    listener: Mutex<Option<ProxyListener>>,
    pub(crate) upstream_port: Arc<Mutex<u16>>,
    pub(crate) routes: Arc<Routes>,
}

/// Where the preview is, and where it's going.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PreviewRoutes {
    /// The page it shows, once it has shown one.
    pub shown: Option<String>,
    /// The page it's loading.
    pub coming: Option<String>,
}

#[derive(Default)]
struct RouteState {
    routes: PreviewRoutes,
    /// Tells one load from the next, so an old one doesn't end a newer one.
    load: u64,
    /// When the page last said where it is, by its own clock. Its messages can
    /// overtake each other.
    reported: f64,
}

/// Follows the preview from page to page, and says so as it happens.
#[derive(Default)]
pub(crate) struct Routes {
    state: Mutex<RouteState>,
    changed: Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
}

impl Routes {
    pub(crate) fn get(&self) -> PreviewRoutes {
        lock(&self.state).routes.clone()
    }

    pub(crate) fn on_change(&self, changed: impl Fn() + Send + Sync + 'static) {
        *lock(&self.changed) = Some(Box::new(changed));
    }

    pub(crate) fn reset(&self) {
        self.update(|state| state.routes = PreviewRoutes::default());
    }

    fn update<T>(&self, change: impl FnOnce(&mut RouteState) -> T) -> T {
        let mut state = lock(&self.state);
        let before = state.routes.clone();
        let result = change(&mut state);
        let changed = state.routes != before;
        drop(state);
        if changed {
            if let Some(notify) = &*lock(&self.changed) {
                notify();
            }
        }
        result
    }

    /// The browser asked for a page to show. Pass what this returns to
    /// [`Self::finish`].
    fn start(&self, path: String) -> u64 {
        self.update(|state| {
            state.load += 1;
            state.routes.coming = Some(path);
            state.load
        })
    }

    /// The page that was asked for was sent, or couldn't be. Without an answer
    /// to show, the preview stays where it was.
    fn finish(&self, load: u64, outcome: Relayed) {
        self.update(|state| {
            if state.load != load {
                return;
            }
            match outcome {
                // The browser asks for the other page next.
                Relayed::Redirect => {}
                Relayed::Answer => {
                    let coming = state.routes.coming.take();
                    state.routes.shown = coming.or(state.routes.shown.take());
                }
                Relayed::Nothing => state.routes.coming = None,
            }
        })
    }

    /// The page says it's going somewhere, at `time`.
    fn page_leaves(&self, path: String, time: f64) {
        self.update(|state| {
            if time >= state.reported {
                state.load += 1;
                state.routes.coming = Some(path);
            }
        })
    }

    /// The page says where it is, at `time`.
    fn page_shows(&self, path: String, time: f64) {
        self.update(|state| {
            let routes = &state.routes;
            let left = routes.coming.is_some() && routes.shown.as_ref() == Some(&path);
            if left && routes.coming.as_ref() != Some(&path) {
                // The page being left, which speaks up when it's scrolled too.
                return;
            }
            state.load += 1;
            state.reported = state.reported.max(time);
            state.routes = PreviewRoutes {
                shown: Some(path),
                coming: None,
            };
        })
    }
}

/// What came of a request for a page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Relayed {
    Answer,
    Redirect,
    Nothing,
}

/// The accepting thread, and how to stop it.
struct ProxyListener {
    port: u16,
    stopped: Arc<AtomicBool>,
}

impl Drop for ProxyListener {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::SeqCst);
        // `incoming()` blocks until a connection arrives; make one so the
        // thread sees the flag and lets the port go.
        let _ = TcpStream::connect_timeout(
            &([127, 0, 0, 1], self.port).into(),
            Duration::from_millis(200),
        );
    }
}

fn is_page_route(path: &str) -> bool {
    if !path.starts_with('/') || path.starts_with("/_") || path.starts_with("/@") {
        return false;
    }
    !path.rsplit('/').next().unwrap_or("").contains('.')
}

struct RequestInfo {
    path: String,
    is_get: bool,
    /// Browser-marked navigation: `Sec-Fetch-Mode: navigate` (or, on engines
    /// without Sec-Fetch headers, an `Accept: text/html` heuristic).
    navigate: bool,
    /// Prefetch/preload: `(Sec-)Purpose: prefetch`.
    prefetch: bool,
}

fn parse_request_head(head: &str) -> Option<RequestInfo> {
    let mut first = head.lines().next()?.split_whitespace();
    let method = first.next()?;
    let path = first.next()?.split('?').next()?.to_string();
    let lower = head.to_lowercase();
    let prefetch = lower.contains("purpose: prefetch");
    let navigate = if lower.contains("sec-fetch-mode:") {
        lower.contains("sec-fetch-mode: navigate")
    } else {
        lower.contains("accept: text/html") || lower.contains("accept:text/html")
    };
    Some(RequestInfo {
        path,
        is_get: method == "GET",
        navigate,
        prefetch,
    })
}

/// Proxy-local endpoint the reporter script calls; never forwarded upstream.
const REPORT_PATH: &str = "/__posto_route";

/// Spliced into every served HTML page. Does two jobs:
///
/// 1. Reports the document's real location to the proxy on load, on history
///    changes (client-side routers), and on Astro's post-swap event, and where
///    Astro's router is going as it sets out. Prefetched documents are
///    downloaded but never executed, so prefetches can't produce reports.
/// 2. Persists scroll position across dev-server full reloads. Astro (and
///    other SSGs) can't hot-swap page HTML, so editing content triggers a
///    full `location.reload()`. A normal browser restores scroll for that via
///    `history.scrollRestoration`, but WKWebView drops it for the preview
///    iframe — so we save the position in sessionStorage (same origin as the
///    page) and restore it after reload when the path is unchanged.
const REPORTER: &str = concat!(
    "<script>(()=>{",
    "const s=(k,p)=>{fetch('/__posto_route?'+k+'='+encodeURIComponent(p)+'&t='+Date.now())",
    ".catch(()=>{})};",
    "const r=()=>s('p',location.pathname);",
    // Astro sends its events to the document, and they don't bubble.
    "document.addEventListener('astro:before-preparation',e=>{if(e.to)s('n',e.to.pathname)});",
    "for(const f of['pushState','replaceState']){",
    "const o=history[f].bind(history);",
    "history[f]=(...a)=>{const v=o(...a);setTimeout(r,0);return v};}",
    "addEventListener('popstate',r);",
    "document.addEventListener('astro:page-load',r);",
    // Scroll persistence. Keyed on pathname so only a same-page reload
    // restores; a real navigation (new path) falls through to scroll-to-top.
    "const K='__posto_scroll';",
    "let q=0;const save=()=>{if(q)return;q=1;requestAnimationFrame(()=>{q=0;",
    "try{sessionStorage.setItem(K,JSON.stringify({p:location.pathname,x:scrollX,y:scrollY}))}catch(e){}})};",
    "addEventListener('scroll',save,{passive:true});",
    "addEventListener('pagehide',()=>{q=1;",
    "try{sessionStorage.setItem(K,JSON.stringify({p:location.pathname,x:scrollX,y:scrollY}))}catch(e){}});",
    "try{const s=JSON.parse(sessionStorage.getItem(K)||'null');",
    "if(s&&s.p===location.pathname){const go=()=>scrollTo(s.x,s.y);",
    "addEventListener('DOMContentLoaded',go);addEventListener('load',go);}}catch(e){}",
    "r()})()</script>"
);

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
            if let Some(byte) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(byte);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Insert the reporter right after the opening <head> tag (start of document
/// when there is none, so it still runs before any other script).
fn inject_reporter(body: &[u8]) -> Vec<u8> {
    let lower = body.to_ascii_lowercase();
    let insert_at = lower
        .windows(5)
        .position(|w| w == b"<head")
        .filter(|&p| {
            matches!(
                lower.get(p + 5),
                Some(b'>') | Some(b' ') | Some(b'\t') | Some(b'\n') | Some(b'\r')
            )
        })
        .and_then(|p| {
            lower[p..]
                .iter()
                .position(|&b| b == b'>')
                .map(|q| p + q + 1)
        })
        .unwrap_or(0);
    let mut out = Vec::with_capacity(body.len() + REPORTER.len());
    out.extend_from_slice(&body[..insert_at]);
    out.extend_from_slice(REPORTER.as_bytes());
    out.extend_from_slice(&body[insert_at..]);
    out
}

/// Relay the upstream response; when it is an uncompressed 200 text/html
/// page, buffer the body (the upstream was told Connection: close), splice in
/// the reporter script, and fix Content-Length. Anything else streams through
/// untouched.
fn inject_and_relay(upstream: &mut TcpStream, client: &mut TcpStream) -> std::io::Result<Relayed> {
    use std::io::{Read, Write};
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 8192];
    let header_end = loop {
        let n = upstream.read(&mut chunk)?;
        if n == 0 {
            client.write_all(&buf)?;
            return Ok(Relayed::Nothing);
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
        if buf.len() > 64 * 1024 {
            client.write_all(&buf)?;
            std::io::copy(upstream, client)?;
            return Ok(Relayed::Answer);
        }
    };
    let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
    let lower = head.to_lowercase();
    let is_html_page = lower.lines().next().is_some_and(|l| l.contains(" 200"))
        && lower.contains("text/html")
        && !lower.contains("content-encoding:");
    if !is_html_page {
        client.write_all(&buf)?;
        std::io::copy(upstream, client)?;
        let redirect =
            lower.contains("\nlocation:") && lower.lines().next().is_some_and(|l| l.contains(" 3"));
        return Ok(match redirect {
            true => Relayed::Redirect,
            false => Relayed::Answer,
        });
    }
    let mut body = buf[header_end..].to_vec();
    let content_length = lower
        .lines()
        .find_map(|l| l.strip_prefix("content-length:"))
        .and_then(|v| v.trim().parse::<usize>().ok());
    if let Some(len) = content_length {
        while body.len() < len {
            let n = upstream.read(&mut chunk)?;
            if n == 0 {
                break;
            }
            body.extend_from_slice(&chunk[..n]);
        }
    } else {
        loop {
            let n = upstream.read(&mut chunk)?;
            if n == 0 {
                break;
            }
            body.extend_from_slice(&chunk[..n]);
        }
    }
    if lower.contains("transfer-encoding: chunked") {
        body = dechunk(&body);
    }
    let body = inject_reporter(&body);
    let mut new_head = head
        .lines()
        .filter(|l| {
            let ll = l.to_lowercase();
            !l.is_empty()
                && !ll.starts_with("content-length:")
                && !ll.starts_with("transfer-encoding:")
        })
        .collect::<Vec<_>>()
        .join("\r\n");
    new_head.push_str(&format!("\r\nContent-Length: {}\r\n\r\n", body.len()));
    client.write_all(new_head.as_bytes())?;
    client.write_all(&body)?;
    Ok(Relayed::Answer)
}

pub(crate) fn connect_localhost(port: u16) -> std::io::Result<TcpStream> {
    let addrs = ("localhost", port).to_socket_addrs()?;
    let mut last_err = std::io::Error::other("localhost did not resolve");
    for addr in addrs {
        match TcpStream::connect_timeout(&addr, Duration::from_millis(1000)) {
            Ok(stream) => return Ok(stream),
            Err(e) => last_err = e,
        }
    }
    Err(last_err)
}

fn handle_proxy_conn(
    mut client: TcpStream,
    upstream_port: std::sync::Arc<Mutex<u16>>,
    routes: Arc<Routes>,
) -> std::io::Result<()> {
    use std::io::{Read, Write};
    // Read the first request head.
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 8192];
    let header_end = loop {
        let n = client.read(&mut chunk)?;
        if n == 0 {
            return Ok(());
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
        if buf.len() > 64 * 1024 {
            return Ok(());
        }
    };
    let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
    // The reporter script injected into every page (see REPORTER) phones home
    // with the location the iframe actually shows. Answer locally — the dev
    // server never sees these.
    if let Some(query) = head.strip_prefix(&format!("GET {REPORT_PATH}?")) {
        let query = query.split_whitespace().next().unwrap_or("");
        let value = |name: &str| {
            query
                .split('&')
                .find_map(|pair| pair.strip_prefix(name)?.strip_prefix('='))
                .map(percent_decode)
        };
        let time = value("t").and_then(|time| time.parse().ok()).unwrap_or(0.);
        let route = |name| value(name).filter(|path| path.starts_with('/'));
        if let Some(path) = route("p") {
            routes.page_shows(path, time);
        } else if let Some(path) = route("n") {
            routes.page_leaves(path, time);
        }
        client.write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n")?;
        return Ok(());
    }
    // Page-shaped GETs are candidates for script injection; real navigations
    // (marked by the browser) also record the route directly. Client-router
    // page loads and prefetches look identical on the wire — only the
    // reporter script, which prefetched documents never execute, can tell
    // where the iframe actually went.
    let mut inject = false;
    let mut load = None;
    if let Some(req) = parse_request_head(&head) {
        if req.is_get && is_page_route(&req.path) {
            if req.navigate && !req.prefetch {
                load = Some(routes.start(req.path));
            }
            inject = true;
        }
    }
    // Only the first request per connection is parsed, so ask the server to
    // close after responding — unless this is a WebSocket upgrade (HMR),
    // which must be tunneled untouched.
    let is_upgrade = head.to_lowercase().contains("upgrade:");
    if is_upgrade {
        inject = false;
    }
    let forwarded = if is_upgrade {
        buf
    } else {
        // Injection candidates also drop Accept-Encoding so the HTML comes
        // back uncompressed and can be spliced.
        let mut rewritten = head
            .lines()
            .filter(|l| {
                if l.is_empty() {
                    return false;
                }
                let lower = l.to_lowercase();
                if lower.starts_with("connection:") {
                    return false;
                }
                !(inject && lower.starts_with("accept-encoding:"))
            })
            .collect::<Vec<_>>()
            .join("\r\n");
        rewritten.push_str("\r\nConnection: close\r\n\r\n");
        let mut bytes = rewritten.into_bytes();
        bytes.extend_from_slice(&buf[header_end..]);
        bytes
    };
    let port = *lock(&upstream_port);
    // Also when it doesn't get that far.
    let mut done = load.map(|load| move |relayed| routes.finish(load, relayed));
    let result = relay(client, port, &forwarded, inject, |relayed| {
        if let Some(done) = done.take() {
            done(relayed);
        }
    });
    if let Some(done) = done {
        done(Relayed::Nothing);
    }
    result
}

/// Sends a request on, and the answer back. Calls `sent` once the browser has it
/// all, which is before it closes the connection.
fn relay(
    mut client: TcpStream,
    port: u16,
    request: &[u8],
    inject: bool,
    sent: impl FnOnce(Relayed),
) -> std::io::Result<()> {
    use std::io::Write;
    let mut upstream = connect_localhost(port)?;
    upstream.write_all(request)?;
    let mut client_reader = client.try_clone()?;
    let mut upstream_writer = upstream.try_clone()?;
    let uploader = std::thread::spawn(move || {
        let _ = std::io::copy(&mut client_reader, &mut upstream_writer);
        let _ = upstream_writer.shutdown(std::net::Shutdown::Write);
    });
    let relayed = if inject {
        inject_and_relay(&mut upstream, &mut client).unwrap_or(Relayed::Nothing)
    } else {
        let _ = std::io::copy(&mut upstream, &mut client);
        Relayed::Answer
    };
    sent(relayed);
    let _ = client.shutdown(std::net::Shutdown::Write);
    let _ = uploader.join();
    Ok(())
}

impl PreviewProxy {
    /// Starts the proxy once per session; the upstream dev-server port is
    /// read per connection, so restarting the dev server just retargets it.
    pub(crate) fn ensure(&self) -> Result<u16, String> {
        let mut guard = lock(&self.listener);
        if let Some(listener) = guard.as_ref() {
            return Ok(listener.port);
        }
        let listener = TcpListener::bind("127.0.0.1:0")
            .map_err(|e| format!("Failed to start preview proxy: {e}"))?;
        let port = listener
            .local_addr()
            .map_err(|e| format!("Failed to start preview proxy: {e}"))?
            .port();
        let upstream = self.upstream_port.clone();
        let routes = self.routes.clone();
        let stopped = Arc::new(AtomicBool::new(false));
        let stop = stopped.clone();
        std::thread::Builder::new()
            .name("posto-preview-proxy".to_string())
            .spawn(move || {
                for conn in listener.incoming().flatten() {
                    if stop.load(Ordering::SeqCst) {
                        break;
                    }
                    let upstream = upstream.clone();
                    let routes = routes.clone();
                    std::thread::spawn(move || {
                        let _ = handle_proxy_conn(conn, upstream, routes);
                    });
                }
            })
            .map_err(|e| format!("Failed to start preview proxy: {e}"))?;
        *guard = Some(ProxyListener { port, stopped });
        Ok(port)
    }
}

pub(crate) fn dechunk(mut data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    while let Some(pos) = data.windows(2).position(|w| w == b"\r\n") {
        let size_line = String::from_utf8_lossy(&data[..pos]);
        let size = usize::from_str_radix(size_line.trim().split(';').next().unwrap_or(""), 16)
            .unwrap_or(0);
        if size == 0 {
            break;
        }
        let start = pos + 2;
        if data.len() < start + size {
            out.extend_from_slice(&data[start..]);
            break;
        }
        out.extend_from_slice(&data[start..start + size]);
        let next = start + size + 2; // skip trailing \r\n
        if next >= data.len() {
            break;
        }
        data = &data[next..];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_head_parsing_distinguishes_navigation_from_prefetch() {
        let parse = |head: &str| {
            let req = parse_request_head(head).unwrap();
            (
                req.path.clone(),
                req.is_get && req.navigate && !req.prefetch,
            )
        };
        let nav = "GET /blog/my-post HTTP/1.1\r\nHost: x\r\nSec-Fetch-Mode: navigate\r\nSec-Fetch-Dest: iframe\r\n\r\n";
        assert_eq!(parse(nav), ("/blog/my-post".to_string(), true));
        let fetch = "GET /about HTTP/1.1\r\nHost: x\r\nSec-Fetch-Mode: cors\r\n\r\n";
        assert_eq!(parse(fetch), ("/about".to_string(), false));
        let prefetch_link = "GET /about HTTP/1.1\r\nHost: x\r\nSec-Fetch-Mode: navigate\r\nSec-Purpose: prefetch\r\n\r\n";
        assert_eq!(parse(prefetch_link), ("/about".to_string(), false));
        let legacy_nav =
            "GET /now HTTP/1.1\r\nHost: x\r\nAccept: text/html,application/xhtml+xml\r\n\r\n";
        assert_eq!(parse(legacy_nav), ("/now".to_string(), true));
        let query = "GET /about?x=1 HTTP/1.1\r\nSec-Fetch-Mode: navigate\r\n\r\n";
        assert_eq!(parse(query), ("/about".to_string(), true));

        assert!(is_page_route("/blog/my-post"));
        assert!(is_page_route("/"));
        assert!(!is_page_route("/_astro/x.css"));
        assert!(!is_page_route("/@vite/client"));
        assert!(!is_page_route("/favicon.ico"));
    }

    #[test]
    fn proxy_forwards_traffic_and_records_only_navigations() {
        use std::io::{Read, Write};
        let upstream = TcpListener::bind("127.0.0.1:0").unwrap();
        let up_port = upstream.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for mut conn in upstream.incoming().flatten() {
                let mut buf = [0u8; 4096];
                let n = conn.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                // The forwarded request must be well-formed: exactly one
                // header terminator, with Connection: close inside the
                // headers (not after them).
                let ok = req.matches("\r\n\r\n").count() == 1
                    && req.ends_with("\r\n\r\n")
                    && req.contains("Connection: close\r\n");
                // Paths containing "page" answer as HTML pages; others don't.
                if ok && req.contains("page") {
                    let body = "<html><head></head><body>hi</body></html>";
                    let _ = conn.write_all(
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: text/html; charset=utf-8\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        )
                        .as_bytes(),
                    );
                } else {
                    let body: &[u8] = if ok { b"ok" } else { b"NO" };
                    let _ = conn.write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n",
                    );
                    let _ = conn.write_all(body);
                }
            }
        });

        let state = PreviewProxy::default();
        *state.upstream_port.lock().unwrap() = up_port;
        let proxy_port = state.ensure().unwrap();

        let send = |req: &[u8]| {
            let mut c = TcpStream::connect(("127.0.0.1", proxy_port)).unwrap();
            c.write_all(req).unwrap();
            let mut resp = String::new();
            c.read_to_string(&mut resp).unwrap();
            resp
        };

        let resp = send(b"GET /about HTTP/1.1\r\nHost: x\r\nSec-Fetch-Mode: navigate\r\n\r\n");
        assert!(resp.ends_with("ok"), "proxy should forward the response");
        assert_eq!(state.routes.get().shown, Some("/about".to_string()));

        let resp = send(
            b"GET /now HTTP/1.1\r\nHost: x\r\nSec-Fetch-Mode: navigate\r\nSec-Purpose: prefetch\r\n\r\n",
        );
        assert!(resp.ends_with("ok"));
        assert_eq!(
            state.routes.get().shown,
            Some("/about".to_string()),
            "prefetch must not update the route"
        );

        // Client-router page loads and hover prefetches are indistinguishable
        // on the wire, so a plain fetch() of a page gets the reporter script
        // injected but must NOT move the route by itself.
        let resp = send(
            b"GET /blog/some-page HTTP/1.1\r\nHost: x\r\nSec-Fetch-Mode: cors\r\nAccept-Encoding: gzip\r\n\r\n",
        );
        assert!(
            resp.contains(REPORTER),
            "HTML pages must get the reporter script injected"
        );
        let body = resp.split("\r\n\r\n").nth(1).unwrap_or("");
        assert!(
            resp.contains(&format!("Content-Length: {}", body.len())),
            "Content-Length must cover the injected script"
        );
        assert!(body.ends_with("</html>"));
        assert_eq!(
            state.routes.get().shown,
            Some("/about".to_string()),
            "a page fetch alone (possibly a prefetch) must not move the route"
        );

        // The injected reporter is what records the real location.
        let resp = send(b"GET /__posto_route?p=%2Fblog%2Fsome-page HTTP/1.1\r\nHost: x\r\n\r\n");
        assert!(resp.starts_with("HTTP/1.1 204"));
        assert_eq!(
            state.routes.get().shown,
            Some("/blog/some-page".to_string()),
            "the reporter endpoint must record the served route"
        );
    }
}

#[cfg(test)]
mod route_tests {
    use super::*;

    fn routes(shown: Option<&str>, coming: Option<&str>) -> PreviewRoutes {
        PreviewRoutes {
            shown: shown.map(str::to_string),
            coming: coming.map(str::to_string),
        }
    }

    #[test]
    fn a_page_is_coming_until_it_was_sent() {
        let state = Routes::default();
        let load = state.start("/a".into());
        assert_eq!(state.get(), routes(None, Some("/a")));
        state.finish(load, Relayed::Answer);
        assert_eq!(state.get(), routes(Some("/a"), None));

        // A server that doesn't answer leaves the page that's there.
        let load = state.start("/b".into());
        state.finish(load, Relayed::Nothing);
        assert_eq!(state.get(), routes(Some("/a"), None));

        // A redirect is still on its way.
        let load = state.start("/old".into());
        state.finish(load, Relayed::Redirect);
        assert_eq!(state.get(), routes(Some("/a"), Some("/old")));
        let load = state.start("/new".into());
        state.finish(load, Relayed::Answer);
        assert_eq!(state.get(), routes(Some("/new"), None));
    }

    #[test]
    fn an_older_load_does_not_end_a_newer_one() {
        let state = Routes::default();
        let slow = state.start("/slow".into());
        let next = state.start("/next".into());
        state.finish(slow, Relayed::Answer);
        assert_eq!(state.get(), routes(None, Some("/next")));
        state.finish(next, Relayed::Answer);
        assert_eq!(state.get(), routes(Some("/next"), None));
    }

    #[test]
    fn a_router_says_where_it_goes_and_where_it_got() {
        let state = Routes::default();
        state.page_leaves("/a".into(), 1.);
        assert_eq!(state.get(), routes(None, Some("/a")));
        state.page_shows("/a".into(), 2.);
        assert_eq!(state.get(), routes(Some("/a"), None));

        // The page being left says it's still there, as when it's scrolled.
        state.page_leaves("/b".into(), 3.);
        state.page_shows("/a".into(), 3.5);
        assert_eq!(state.get(), routes(Some("/a"), Some("/b")));

        // Setting out, heard of only after having arrived.
        state.page_shows("/b".into(), 5.);
        state.page_leaves("/b".into(), 4.);
        assert_eq!(state.get(), routes(Some("/b"), None));
    }

    #[test]
    fn says_so_when_something_changed() {
        use std::sync::atomic::AtomicUsize;
        let (state, count) = (Routes::default(), Arc::new(AtomicUsize::new(0)));
        let counted = count.clone();
        state.on_change(move || {
            counted.fetch_add(1, Ordering::SeqCst);
        });
        state.page_shows("/a".into(), 1.);
        state.page_shows("/a".into(), 2.);
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }
}

#[cfg(test)]
mod lifecycle_tests {
    use super::*;

    #[test]
    fn dropping_the_proxy_frees_its_port() {
        let proxy = PreviewProxy::default();
        let port = proxy.ensure().unwrap();
        assert_eq!(proxy.ensure().unwrap(), port, "one listener per session");
        drop(proxy);
        // The accept loop exits on its next connection, which drop makes.
        let mut freed = false;
        for _ in 0..50 {
            if TcpListener::bind(("127.0.0.1", port)).is_ok() {
                freed = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(freed, "the port is released after drop");
    }
}
