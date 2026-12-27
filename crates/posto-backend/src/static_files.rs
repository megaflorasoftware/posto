//! Serves a plain HTML site to its preview: files as they are, to this
//! machine only, and never from outside the site's folder.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::net::TcpStream;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use crate::media::probe;
use crate::paths::PathExt as _;
use crate::proxy::{header, percent_decode, read_head, Listener};

/// Runs until it's dropped.
pub(crate) struct StaticServer {
    listener: Listener,
}

impl StaticServer {
    pub(crate) fn start(root: &Path) -> Result<Self, String> {
        let root = root
            .canonical()
            .map_err(|error| format!("Failed to open the site: {error}"))?;
        let listener = Listener::start("posto-static-server", move |client| {
            let _ = answer(client, &root);
        })?;
        Ok(Self { listener })
    }

    pub(crate) fn port(&self) -> u16 {
        self.listener.port
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Found {
    File(PathBuf),
    /// A folder with a page, asked for without the slash that makes the
    /// page's relative links work.
    Folder,
}

/// Whether the browser may have a file or folder of this name. Not `..`, nor
/// `.git`, `.env` and such, which no host would serve, nor what Windows takes
/// for more than a name.
fn is_servable(name: &str) -> bool {
    (!name.starts_with('.') || name == ".well-known") && !name.contains(['\\', ':', '\0'])
}

/// `path` with its links resolved, if that's still something to serve from
/// the site at `root`.
fn inside(root: &Path, path: &Path) -> Option<PathBuf> {
    let real = path.canonical().ok()?;
    let servable = real.strip_prefix(root).ok()?.components().all(
        |part| matches!(part, Component::Normal(name) if name.to_str().is_some_and(is_servable)),
    );
    servable.then_some(real)
}

/// What a request's path stands for, the way static hosts have it: a folder is
/// its `index.html`, and `/about` can be `about.html`.
fn find(root: &Path, path: &str) -> Option<Found> {
    let decoded = percent_decode(path);
    let mut wanted = root.to_path_buf();
    for name in decoded.split('/').filter(|name| !name.is_empty()) {
        if !is_servable(name) {
            return None;
        }
        wanted.push(name);
    }
    let file = |path: &Path| inside(root, path).filter(|path| path.is_file());
    if decoded.ends_with('/') {
        return file(&wanted.join("index.html")).map(Found::File);
    }
    if let Some(found) = file(&wanted) {
        return Some(Found::File(found));
    }
    if file(&wanted.join("index.html")).is_some() {
        return Some(Found::Folder);
    }
    let mut page = wanted.into_os_string();
    page.push(".html");
    file(Path::new(&page)).map(Found::File)
}

fn content_type(path: &Path) -> &'static str {
    let extension = path.extension().and_then(|extension| extension.to_str());
    match extension.unwrap_or_default().to_ascii_lowercase().as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "json" | "map" => "application/json",
        "webmanifest" => "application/manifest+json",
        "xml" => "application/xml",
        "txt" | "md" => "text/plain; charset=utf-8",
        "vtt" => "text/vtt; charset=utf-8",
        "pdf" => "application/pdf",
        "wasm" => "application/wasm",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "ogg" => "audio/ogg",
        "wav" => "audio/wav",
        _ => probe::content_type(path),
    }
}

/// Whether the browser asked for this machine by name. A site on the web can
/// point its own name here, to read what's served as if it were its own.
fn is_local(head: &str) -> bool {
    let host = header(head, "host").unwrap_or_default();
    let name = host.rsplit_once(':').map_or(host, |(name, _)| name);
    ["localhost", "127.0.0.1"].contains(&name)
}

/// The first and last byte asked for, of a file of `size`. WebKit only plays
/// videos from servers that take this. `None` is the whole file.
fn byte_range(head: &str, size: u64) -> Option<(u64, u64)> {
    let (first, last) = header(head, "range")?
        .strip_prefix("bytes=")?
        .split_once('-')?;
    let end = size.checked_sub(1)?;
    let (first, last) = match (first, last) {
        ("", count) => (size.saturating_sub(count.parse().ok()?), end),
        (first, "") => (first.parse().ok()?, end),
        (first, last) => (first.parse().ok()?, last.parse::<u64>().ok()?.min(end)),
    };
    (first <= last).then_some((first, last))
}

fn respond(client: &mut TcpStream, status: &str, headers: &str, body: &str) -> io::Result<()> {
    let length = body.len();
    write!(
        client,
        "HTTP/1.1 {status}\r\n{headers}Content-Length: {length}\r\nConnection: close\r\n\r\n{body}"
    )
}

fn answer(mut client: TcpStream, root: &Path) -> io::Result<()> {
    client.set_read_timeout(Some(Duration::from_secs(10)))?;
    let Some((request, head_end)) = read_head(&mut client)? else {
        return Ok(());
    };
    let head = String::from_utf8_lossy(&request[..head_end]);
    let mut words = head.split_whitespace();
    let (method, target) = (
        words.next().unwrap_or_default(),
        words.next().unwrap_or_default(),
    );
    if !is_local(&head) {
        return respond(&mut client, "403 Forbidden", "", "");
    }
    if !matches!(method, "GET" | "HEAD") {
        return respond(
            &mut client,
            "405 Method Not Allowed",
            "Allow: GET, HEAD\r\n",
            "",
        );
    }
    let path = target.split(['?', '#']).next().unwrap_or_default();
    let (file, status) = match find(root, path) {
        Some(Found::File(file)) => (file, "200 OK"),
        Some(Found::Folder) => {
            // One slash in front: two would lead to another site.
            let location = format!("Location: /{}/\r\n", path.trim_matches('/'));
            return respond(&mut client, "301 Moved Permanently", &location, "");
        }
        None => match find(root, "/404.html") {
            Some(Found::File(file)) => (file, "404 Not Found"),
            _ => {
                let kind = "Content-Type: text/plain; charset=utf-8\r\n";
                let text = "This page doesn't exist.";
                return respond(&mut client, "404 Not Found", kind, text);
            }
        },
    };
    let mut content = File::open(&file)?;
    let size = content.metadata()?.len();
    let range = byte_range(&head, size).filter(|_| status == "200 OK");
    let (status, length, extra) = match range {
        Some((first, last)) => {
            content.seek(SeekFrom::Start(first))?;
            let range = format!("Content-Range: bytes {first}-{last}/{size}\r\n");
            ("206 Partial Content", last - first + 1, range)
        }
        None => (status, size, String::new()),
    };
    // Always read again, since the file is being edited.
    write!(
        client,
        "HTTP/1.1 {status}\r\nContent-Type: {}\r\nContent-Length: {length}\r\n{extra}\
         Accept-Ranges: bytes\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        content_type(&file)
    )?;
    if method == "GET" {
        io::copy(&mut content.take(length), &mut client)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn site() -> (tempfile::TempDir, StaticServer) {
        let dir = tempfile::tempdir().unwrap();
        for (path, source) in [
            ("secret.txt", "secret"),
            ("site-old/index.html", "secret"),
            ("site/index.html", "home"),
            ("site/about.html", "about"),
            ("site/blog/index.html", "blog"),
            ("site/caf\u{e9} menu.html", "menu"),
            ("site/clip.mp4", "0123456789"),
            ("site/.env", "secret"),
            ("site/.git/config", "secret"),
            ("site/.well-known/a.txt", "known"),
        ] {
            let path = dir.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, source).unwrap();
        }
        let server = StaticServer::start(&dir.path().join("site")).unwrap();
        (dir, server)
    }

    fn send(server: &StaticServer, request: &str) -> String {
        let mut client = TcpStream::connect(("127.0.0.1", server.port())).unwrap();
        client.write_all(request.as_bytes()).unwrap();
        let mut response = String::new();
        client.read_to_string(&mut response).unwrap();
        response
    }

    /// The status, and the body.
    fn get(server: &StaticServer, path: &str) -> (String, String) {
        let request = format!("GET {path} HTTP/1.1\r\nHost: localhost:1\r\n\r\n");
        let response = send(server, &request);
        let (head, body) = response.split_once("\r\n\r\n").unwrap();
        (head[9..12].to_string(), body.to_string())
    }

    #[test]
    fn pages_are_where_a_static_host_has_them() {
        let (_dir, server) = site();
        for (path, body) in [
            ("/", "home"),
            ("/?a=/../b", "home"),
            ("/about.html", "about"),
            ("/about", "about"),
            ("/blog/", "blog"),
            ("/caf%C3%A9%20menu.html", "menu"),
            ("/.well-known/a.txt", "known"),
        ] {
            assert_eq!(get(&server, path), ("200".into(), body.into()), "{path}");
        }
        let folder = "GET //blog HTTP/1.1\r\nHost: localhost\r\n\r\n";
        assert!(send(&server, folder).contains("\r\nLocation: /blog/\r\n"));
        assert_eq!(get(&server, "/nothing").0, "404");
    }

    #[test]
    fn nothing_outside_the_site_is_served() {
        let (_dir, server) = site();
        for path in [
            "/../secret.txt",
            "/blog/../../secret.txt",
            "/%2e%2e/secret.txt",
            "/..%2fsecret.txt",
            "/%2e%2e%2f%2e%2e%2fetc/passwd",
            "/..%5csecret.txt",
            "//etc/passwd",
            "/%2fetc%2fpasswd",
            "/../site-old/",
            "/.env",
            "/.git/config",
            "/%2egit/config",
            "/blog/..",
            "/.",
            "/index.html%00",
            "secret.txt/../../secret.txt",
        ] {
            let (status, body) = get(&server, path);
            assert_eq!(status, "404", "{path}");
            assert!(!body.contains("secret"), "{path}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn links_are_followed_only_inside_the_site() {
        use std::os::unix::fs::symlink;
        let (dir, server) = site();
        let at = |path: &str| dir.path().join(path);
        for (target, link) in [
            ("secret.txt", "site/file.txt"),
            ("site-old", "site/old"),
            ("site/.git", "site/repo"),
            ("site/.env", "site/env.txt"),
            ("site/blog", "site/news"),
        ] {
            symlink(at(target), at(link)).unwrap();
        }
        symlink("/etc", at("site/etc")).unwrap();
        for path in [
            "/file.txt",
            "/old",
            "/old/",
            "/old/index.html",
            "/repo/config",
            "/env.txt",
            "/etc/passwd",
        ] {
            assert_eq!(get(&server, path).0, "404", "{path}");
        }
        assert_eq!(get(&server, "/news/"), ("200".into(), "blog".into()));
    }

    #[test]
    fn a_name_that_was_pointed_here_gets_nothing() {
        let (_dir, server) = site();
        for host in ["example.org", "localhost.example.org:80", ""] {
            let request = format!("GET / HTTP/1.1\r\nHost: {host}\r\n\r\n");
            assert!(
                send(&server, &request).starts_with("HTTP/1.1 403"),
                "{host}"
            );
        }
        let post = "POST / HTTP/1.1\r\nHost: localhost\r\n\r\n";
        assert!(send(&server, post).starts_with("HTTP/1.1 405"));
    }

    #[test]
    fn a_video_is_sent_in_parts() {
        let (_dir, server) = site();
        let part = |range: &str| {
            let head = "GET /clip.mp4 HTTP/1.1\r\nHost: localhost\r\nRange: bytes=";
            send(&server, &format!("{head}{range}\r\n\r\n"))
        };
        for (range, sent, body) in [
            ("0-1", "bytes 0-1/10", "01"),
            ("8-", "bytes 8-9/10", "89"),
            ("-3", "bytes 7-9/10", "789"),
            ("5-500", "bytes 5-9/10", "56789"),
        ] {
            let response = part(range);
            assert!(response.starts_with("HTTP/1.1 206"), "{range}");
            assert!(response.contains(sent) && response.ends_with(&format!("\r\n\r\n{body}")));
        }
        assert!(part("20-30").starts_with("HTTP/1.1 200"));
        let head = "HEAD /clip.mp4 HTTP/1.1\r\nHost: localhost\r\n\r\n";
        let response = send(&server, head);
        assert!(response.contains("Content-Length: 10") && response.ends_with("\r\n\r\n"));
    }
}
