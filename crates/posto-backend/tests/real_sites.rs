//! The dev server session and its proxy in front of real frameworks. Needs a
//! folder of sites, with their packages installed, and their tools on PATH:
//!
//! ```sh
//! POSTO_REAL_SITES=/tmp/sites cargo test -p posto-backend --features desktop \
//!     --test real_sites -- --ignored --nocapture
//! ```

#![cfg(all(unix, feature = "desktop"))]

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::time::{Duration, Instant};

use posto_backend::devserver::DevServerSession;
use posto_backend::env::check_environment;
use posto_backend::{AppDirs, Backend};

#[derive(Clone, Copy)]
enum LiveReload {
    /// Always at the top, also under a base path.
    Vite,
    Eleventy,
    Hugo(&'static str),
}

struct RealSite {
    folder: &'static str,
    /// A page as an adapter may guess it, and where it is.
    page: (&'static str, &'static str),
    feed: &'static str,
    /// Unless it has a port of its own.
    live_reload: Option<LiveReload>,
    edited: &'static str,
}

const SITES: &[RealSite] = &[
    RealSite {
        folder: "astro-blog",
        page: ("/blog/first-post", "/blog/first-post"),
        feed: "/rss.xml",
        live_reload: Some(LiveReload::Vite),
        edited: "src/pages/index.astro",
    },
    RealSite {
        folder: "astro-base",
        page: ("/blog", "/blog"),
        feed: "/rss.xml",
        live_reload: Some(LiveReload::Vite),
        edited: "src/pages/index.astro",
    },
    RealSite {
        folder: "astro-always",
        page: ("/blog", "/blog/"),
        feed: "/rss.xml",
        live_reload: Some(LiveReload::Vite),
        edited: "src/pages/index.astro",
    },
    RealSite {
        folder: "eleventy-blog",
        page: ("/about", "/about/"),
        feed: "/feed/feed.xml",
        live_reload: Some(LiveReload::Eleventy),
        edited: "content/about.md",
    },
    RealSite {
        folder: "11ty-min",
        page: ("/notes/a", "/notes/a/"),
        feed: "/none.xml",
        live_reload: Some(LiveReload::Eleventy),
        edited: "index.md",
    },
    RealSite {
        folder: "hugo-site",
        page: ("/posts/first", "/posts/first/"),
        feed: "/index.xml",
        live_reload: Some(LiveReload::Hugo("/livereload")),
        edited: "content/posts/first.md",
    },
    RealSite {
        folder: "hugo-base",
        page: ("/posts/draft", "/posts/draft/"),
        feed: "/index.xml",
        live_reload: Some(LiveReload::Hugo("/repo/livereload")),
        edited: "content/posts/first.md",
    },
    RealSite {
        folder: "jekyll-blog",
        page: ("/about", "/about/"),
        feed: "/feed.xml",
        live_reload: None,
        edited: "about.markdown",
    },
];

/// What the browser gets when it goes to `url`, with redirects.
fn navigate(url: &str) -> (String, String) {
    fetch(url, "navigate", "document")
}

fn fetch(url: &str, mode: &str, destination: &str) -> (String, String) {
    let accept = match destination {
        "document" => "text/html",
        _ => "*/*",
    };
    let mut url = url.to_string();
    for _ in 0..5 {
        let (address, path) = url[7..].split_at(url[7..].find('/').unwrap());
        let mut stream = TcpStream::connect(address).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(15)))
            .unwrap();
        let request = format!(
            "GET {path} HTTP/1.1\r\nHost: {address}\r\nSec-Fetch-Mode: {mode}\r\n\
             Sec-Fetch-Dest: {destination}\r\nAccept: {accept}\r\nAccept-Encoding: gzip\r\n\
             Upgrade-Insecure-Requests: 1\r\n\r\n"
        );
        stream.write_all(request.as_bytes()).unwrap();
        let mut response = Vec::new();
        stream.read_to_end(&mut response).unwrap();
        let response = String::from_utf8_lossy(&response).into_owned();
        let location = response
            .lines()
            .take_while(|line| !line.is_empty())
            .find_map(|line| {
                line.split_once(": ")
                    .filter(|(name, _)| name.eq_ignore_ascii_case("location"))
            })
            .map(|(_, to)| to.to_string());
        let Some(to) = location else {
            return (url, response);
        };
        url = if to.starts_with("http") {
            to
        } else if to.starts_with('/') {
            format!("http://{address}{to}")
        } else {
            format!("http://{address}{}/{to}", &path[..path.rfind('/').unwrap()])
        };
    }
    panic!("{url} keeps redirecting");
}

/// Ports of the localhost addresses in a page.
fn local_ports(html: &str) -> Vec<u16> {
    html.split("//localhost:")
        .skip(1)
        .filter_map(|rest| {
            let end = rest.find(|char: char| !char.is_ascii_digit())?;
            rest[..end].parse().ok()
        })
        .collect()
}

/// A WebSocket text message from a browser, masked with zeros.
fn message(text: &str) -> Vec<u8> {
    let length = u8::try_from(text.len()).unwrap();
    assert!(length < 126);
    let mut frame = vec![0x81, 0x80 | length, 0, 0, 0, 0];
    frame.extend_from_slice(text.as_bytes());
    frame
}

/// Connects to live reload through the proxy, edits `file`, and expects to
/// hear of it.
fn expect_reload(proxy: u16, live_reload: LiveReload, file: &Path) {
    let (path, protocol, hello) = match live_reload {
        LiveReload::Vite => {
            let (_, client) = fetch(
                &format!("http://localhost:{proxy}/@vite/client"),
                "no-cors",
                "script",
            );
            let token = client.split("wsToken = \"").nth(1).unwrap();
            let token = token.split('"').next().unwrap();
            let protocol = "Sec-WebSocket-Protocol: vite-hmr\r\n";
            (format!("/?token={token}"), protocol, None)
        }
        LiveReload::Eleventy => ("/".to_string(), "", None),
        LiveReload::Hugo(path) => {
            let hello =
                r#"{"command":"hello","protocols":["http://livereload.com/protocols/official-7"]}"#;
            (path.to_string(), "", Some(message(hello)))
        }
    };
    let mut socket = TcpStream::connect(("127.0.0.1", proxy)).unwrap();
    let request = format!(
        "GET {path} HTTP/1.1\r\nHost: localhost:{proxy}\r\nOrigin: http://localhost:{proxy}\r\n\
         Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\n\
         Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n{protocol}\r\n"
    );
    socket.write_all(request.as_bytes()).unwrap();
    let mut buffer = [0; 4096];
    let wait = |socket: &TcpStream, time| {
        let time = Some(Duration::from_millis(time));
        socket.set_read_timeout(time).unwrap();
    };
    wait(&socket, 5000);
    let read = socket.read(&mut buffer).unwrap_or(0);
    let answer = String::from_utf8_lossy(&buffer[..read]).into_owned();
    assert!(answer.starts_with("HTTP/1.1 101"), "{path}: {answer}");
    if let Some(hello) = hello {
        socket.write_all(&hello).unwrap();
    }
    // Its own greeting.
    wait(&socket, 700);
    while socket.read(&mut buffer).is_ok_and(|read| read > 0) {}

    let source = std::fs::read_to_string(file).unwrap();
    std::fs::write(file, format!("{source}\nEdited\n")).unwrap();
    wait(&socket, 10_000);
    let told = socket.read(&mut buffer).unwrap_or(0);
    std::fs::write(file, source).unwrap();
    assert!(told > 0, "{path} says nothing of {}", file.display());
    let told = String::from_utf8_lossy(&buffer[..told.min(90)]).into_owned();
    println!("  {}: {told:?}", file.display());
}

/// Starts the site's server and waits for it. Returns the proxy's port.
fn start(session: &DevServerSession, root: &str) -> u16 {
    let proxy = session.start_dev_server(root.to_string()).unwrap();
    let started = Instant::now();
    while !session.ping_dev_server().unwrap_or_else(|error| {
        panic!(
            "{root}: {error}\n{}",
            session.get_dev_server_logs().join("\n")
        )
    }) {
        assert!(
            started.elapsed() < Duration::from_secs(40),
            "{root} is not up"
        );
        std::thread::sleep(Duration::from_millis(200));
    }
    proxy
}

fn check(sites: &Path, site: &RealSite, backend: &Backend) {
    let folder = sites.join(site.folder);
    let root = folder.to_string_lossy().into_owned();
    posto_backend::trust::trust(backend, &root, &root).unwrap();
    let environment = check_environment(backend, root.clone()).unwrap();
    let session = DevServerSession::new(backend);
    let proxy = start(&session, &root);

    // The preview opens the site's first page, and its links stay here.
    let (url, home) = navigate(&session.page_url(proxy, "/"));
    assert!(home.starts_with("HTTP/1.1 200"), "{url}: {home}");
    assert!(home.contains("/__posto_route"), "{url} says where it is");
    assert!(
        local_ports(&home).iter().all(|port| *port == proxy),
        "{url}: {:?}",
        local_ports(&home)
    );
    assert_eq!(session.routes().shown.as_deref(), Some("/"), "{url}");

    let (guess, actual) = site.page;
    let page = session.fetch_page(guess.to_string()).unwrap();
    assert_eq!(page.route, actual, "{}", site.folder);
    assert!(session.fetch_page("/no-such-page".to_string()).is_err());
    let (url, _) = navigate(&session.page_url(proxy, &page.route));
    assert_eq!(session.routes().shown.as_deref(), Some(actual), "{url}");

    // A feed isn't one of the pages.
    navigate(&session.page_url(proxy, site.feed));
    if site.feed != "/none.xml" {
        assert_eq!(
            session.routes().shown.as_deref(),
            Some(actual),
            "{}",
            site.feed
        );
    }
    println!("{}: {environment:?}", site.folder);
    if let Some(live_reload) = site.live_reload {
        expect_reload(proxy, live_reload, &folder.join(site.edited));
    }

    // Astro runs one server for a site, so the last one has to be gone.
    session.stop_dev_server();
    let proxy = start(&session, &root);
    let (url, home) = navigate(&session.page_url(proxy, "/"));
    assert!(home.starts_with("HTTP/1.1 200"), "{url}: {home}");
}

#[test]
#[ignore = "needs POSTO_REAL_SITES and the frameworks' tools"]
fn real_dev_servers_work_behind_the_proxy() {
    let sites = std::env::var("POSTO_REAL_SITES").expect("POSTO_REAL_SITES");
    let dirs = tempfile::tempdir().unwrap();
    let backend = Backend::new(AppDirs::in_root(dirs.path()));
    let failed = std::thread::scope(|scope| {
        let running: Vec<_> = SITES
            .iter()
            .map(|site| {
                let (sites, backend) = (Path::new(&sites), &backend);
                (
                    site.folder,
                    scope.spawn(move || check(sites, site, backend)),
                )
            })
            .collect();
        running
            .into_iter()
            .filter_map(|(folder, check)| check.join().is_err().then_some(folder))
            .collect::<Vec<_>>()
    });
    assert!(failed.is_empty(), "{failed:?}");
}
