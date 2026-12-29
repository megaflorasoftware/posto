//! A site's dev server and the preview proxy in front of it.
//!
//! Each window owns a [`DevServerSession`]. Stopping or dropping it kills the
//! server's whole process tree, so package-manager wrappers and the node
//! processes they spawn go too. Every running server also has a pid file in
//! `<config dir>/dev-servers`, which [`kill_stale_servers`] uses to reap
//! servers left behind by an app that crashed or was force quit.

use std::net::{TcpListener, TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::dev_toolbars;
use crate::env::{needs_install, package_folders, setup_path};
pub use crate::proxy::PreviewRoutes;
use crate::proxy::{connect_localhost, dechunk, header, lock, PreviewProxy};
use crate::static_files::StaticServer;
use crate::{Backend, NativeIo};
use posto_core::project::detect::detect_project;
use posto_core::project::dev_server::{
    dev_server, DevServer as Serving, ServerFailure, SingleServer, Tool,
};
use posto_core::project::routes::without_base;

/// The single pid file the previous app wrote, one server at a time.
const LEGACY_PID_FILE: &str = "dev-server.pid";
/// One file per running server, named after its process (group) id and
/// holding the id of the app process that started it.
const PID_DIR: &str = "dev-servers";
const SERVER_LOG_LINES: usize = 400;

/// A running server.
enum DevServer {
    Process(ServerProcess),
    /// Posto's own, for a site without one.
    Files(StaticServer),
}

impl DevServer {
    fn port(&self) -> u16 {
        match self {
            Self::Process(process) => process.port,
            Self::Files(files) => files.port(),
        }
    }
}

/// A server's process (the leader of its own process group on Unix), the port
/// it was told to use, and its pid file.
struct ServerProcess {
    child: Child,
    port: u16,
    pid_file: Option<PathBuf>,
    tool: Option<&'static Tool>,
    single: Option<&'static SingleServer>,
    /// Read its output, and end with it.
    readers: Vec<JoinHandle<()>>,
}

type ServerSlot = Arc<Mutex<Option<DevServer>>>;

/// Every session's server slot, so [`kill_all_servers`] can reach them at
/// quit even if no window gets to drop its session.
fn sessions() -> &'static Mutex<Vec<Weak<Mutex<Option<DevServer>>>>> {
    static SESSIONS: Mutex<Vec<Weak<Mutex<Option<DevServer>>>>> = Mutex::new(Vec::new());
    &SESSIONS
}

/// One window's dev server, its rolling log, and its preview proxy.
pub struct DevServerSession {
    backend: Backend,
    server: ServerSlot,
    // Rolling tail of the current dev server's stdout/stderr, kept so the
    // app can show diagnostics when the server fails to come up. Survives
    // the server being reaped after an early exit.
    logs: Arc<Mutex<Vec<String>>>,
    proxy: PreviewProxy,
    /// The path the site's pages are under: `/docs`, or nothing. Routes are
    /// without it everywhere else.
    base_path: Mutex<String>,
    /// The site being served, and why its server ended by itself.
    root: Mutex<String>,
    failure: Mutex<Option<ServerFailure>>,
}

/// A page as the dev server renders it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page {
    /// Where it turned out to be, which may differ by a trailing slash.
    pub route: String,
    pub html: String,
}

/// How to serve the site at `root`. Blocks.
pub(crate) fn serving(root: &str) -> Result<Serving, String> {
    let project = detect_project(root, &NativeIo)?;
    dev_server(root, &project.into(), &NativeIo)
}

impl DevServerSession {
    pub fn new(backend: &Backend) -> Self {
        let server: ServerSlot = Arc::default();
        let mut registered = lock(sessions());
        registered.retain(|slot| slot.strong_count() > 0);
        registered.push(Arc::downgrade(&server));
        drop(registered);
        Self {
            backend: backend.clone(),
            server,
            logs: Arc::default(),
            proxy: PreviewProxy::default(),
            base_path: Mutex::default(),
            root: Mutex::default(),
            failure: Mutex::default(),
        }
    }

    /// Starts the site's dev server in `root` (the command it configures, its
    /// `dev` or `start` script, or its framework's own) on a free port, or
    /// Posto's own for a plain HTML site, replacing this session's previous
    /// server. Returns the port of the preview proxy, which the preview loads;
    /// the server itself stays internal. Use [`Self::ping_dev_server`] to learn
    /// when it's up.
    pub fn start_dev_server(&self, root: String) -> Result<u16, String> {
        crate::trust::require(&self.backend, &root)?;
        *lock(&self.failure) = None;
        lock(&self.root).clone_from(&root);
        let root_path = Path::new(&root);
        let serving = serving(&root)?;
        if serving.needs_node && needs_install(&root) {
            return Err(
                "node_modules not found — run your package manager's install in the site directory first"
                    .to_string(),
            );
        }
        let port = free_port()?;
        let server = match serving.command(port, free_port()?) {
            Some(command) => {
                let command = site_command(&command, root_path, &setup_path(&self.backend));
                DevServer::Process(self.launch(command, port, &serving)?)
            }
            None => {
                lock(&self.logs).clear();
                DevServer::Files(StaticServer::start(root_path)?)
            }
        };

        self.proxy.routes.reset();
        *lock(&self.proxy.upstream_port) = server.port();
        *lock(&self.base_path) = serving.base_path;
        let proxy_port = match self.proxy.ensure() {
            Ok(port) => port,
            Err(error) => {
                kill_server(server);
                return Err(error);
            }
        };

        let previous = lock(&self.server).replace(server);
        if let Some(previous) = previous {
            kill_server(previous);
        }
        Ok(proxy_port)
    }

    fn launch(
        &self,
        mut cmd: Command,
        port: u16,
        serving: &Serving,
    ) -> Result<ServerProcess, String> {
        // For a script that takes its port from there rather than from --port.
        cmd.env("PORT", port.to_string())
            .envs(dev_toolbars::ENVIRONMENT.iter().copied())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        own_process_group(&mut cmd);
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("Failed to start dev server: {e}"))?;

        lock(&self.logs).clear();
        let mut readers = Vec::new();
        if let Some(stdout) = child.stdout.take() {
            readers.push(spool_server_output(stdout, self.logs.clone()));
        }
        if let Some(stderr) = child.stderr.take() {
            readers.push(spool_server_output(stderr, self.logs.clone()));
        }
        let pid_file = write_pid_file(&self.backend, child.id());
        Ok(ServerProcess {
            child,
            port,
            pid_file,
            tool: serving.tool,
            single: serving.single,
            readers,
        })
    }

    /// Whether the site is served as plain files. Nothing in its pages then
    /// reloads them when a file changes.
    pub fn serves_files(&self) -> bool {
        matches!(&*lock(&self.server), Some(DevServer::Files(_)))
    }

    /// Tail of the current dev server's stdout/stderr, for the "info for
    /// developers" panel shown when the server fails to start.
    pub fn get_dev_server_logs(&self) -> Vec<String> {
        lock(&self.logs).clone()
    }

    /// The file, relative to the site, that kept the server from starting.
    pub fn failed_file(&self) -> Option<String> {
        lock(&self.failure).as_ref()?.file.clone()
    }

    /// Stops this session's server, if one is running, with its process tree.
    pub fn stop_dev_server(&self) {
        let server = lock(&self.server).take();
        if let Some(server) = server {
            kill_server(server);
        }
    }

    /// Returns true once the dev server is accepting connections. Also reports an
    /// error if the process died before ever binding the port.
    pub fn ping_dev_server(&self) -> Result<bool, String> {
        let mut guard = lock(&self.server);
        let Some(server) = guard.as_mut() else {
            return Err("No dev server running".to_string());
        };
        // Try every address localhost resolves to — dev servers vary in whether
        // they bind IPv4 (127.0.0.1) or IPv6 (::1); Astro/vite bind ::1 only.
        let up = ("localhost", server.port())
            .to_socket_addrs()
            .map(|mut addrs| {
                addrs.any(|a| TcpStream::connect_timeout(&a, Duration::from_millis(300)).is_ok())
            })
            .unwrap_or(false);
        let DevServer::Process(process) = server else {
            return Ok(up);
        };
        if !up {
            if let Ok(Some(status)) = process.child.try_wait() {
                let (tool, single) = (process.tool, process.single);
                let readers = std::mem::take(&mut process.readers);
                if let Some(server) = guard.take() {
                    kill_server(server);
                }
                wait_for_output(&readers);
                let logs = lock(&self.logs);
                let known = single
                    .and_then(|single| single.refused(&logs))
                    .or_else(|| tool?.lacks_packages(&logs));
                if let Some(known) = known {
                    return Err(known);
                }
                let failure = ServerFailure::find(&lock(&self.root), &logs);
                let message = failure.as_ref().map(|failure| failure.message.clone());
                *lock(&self.failure) = failure;
                return Err(message.unwrap_or(format!("Dev server exited early ({status})")));
            }
        }
        Ok(up)
    }

    /// Fetches a page's HTML from the internal dev server, for SEO previews
    /// that parse the rendered <head>. Finds it with or without a trailing
    /// slash, whichever the server wants.
    pub fn fetch_page(&self, route: String) -> Result<Page, String> {
        if !route.starts_with('/') || route.contains('\r') || route.contains('\n') {
            return Err(format!("Invalid route: {route}"));
        }
        let port = lock(&self.server)
            .as_ref()
            .map(DevServer::port)
            .ok_or("No dev server running")?;
        let base = lock(&self.base_path).clone();
        let (path, html) = fetch_page_from(port, &format!("{base}{route}"))?;
        Ok(Page {
            route: without_base(&path, &base).to_string(),
            html,
        })
    }

    /// Where the preview finds a page, given the port that
    /// [`Self::start_dev_server`] returned.
    pub fn page_url(&self, proxy_port: u16, route: &str) -> String {
        format!(
            "http://localhost:{proxy_port}{}{route}",
            lock(&self.base_path)
        )
    }

    /// The page the preview shows and the one it's loading, as paths
    /// (`/blog/post`).
    pub fn routes(&self) -> PreviewRoutes {
        let routes = self.proxy.routes.get();
        let base = lock(&self.base_path).clone();
        let relative =
            |path: Option<String>| path.map(|path| without_base(&path, &base).to_string());
        PreviewRoutes {
            shown: relative(routes.shown),
            coming: relative(routes.coming),
        }
    }

    /// Calls `changed` whenever [`Self::routes`] does, from any thread, in place
    /// of what was given before.
    pub fn on_route_change(&self, changed: impl Fn() + Send + Sync + 'static) {
        self.proxy.routes.on_change(changed);
    }
}

impl Drop for DevServerSession {
    fn drop(&mut self) {
        self.stop_dev_server();
    }
}

/// Stops every session's dev server. For app quit, where windows may not
/// get to drop their sessions.
pub fn kill_all_servers() {
    crate::pages::kill_listings();
    let slots: Vec<ServerSlot> = lock(sessions()).iter().filter_map(Weak::upgrade).collect();
    for slot in slots {
        let server = lock(&slot).take();
        if let Some(server) = server {
            kill_server(server);
        }
    }
}

/// Kills dev servers left behind by app processes that are no longer
/// running (the app crashed or was force quit), including one recorded by
/// the previous app's single pid file. Call it once at startup.
pub fn kill_stale_servers(backend: &Backend) {
    let Ok(config) = backend.dirs().config_dir() else {
        return;
    };
    // The previous app removed this file on a clean exit, so one that exists
    // at startup belongs to a server nobody is running any more.
    let legacy = config.join(LEGACY_PID_FILE);
    if let Some(pid) = read_pid(&legacy) {
        kill_process_tree(pid);
    }
    let _ = std::fs::remove_file(legacy);

    let Ok(entries) = std::fs::read_dir(config.join(PID_DIR)) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(server) = path
            .file_stem()
            .and_then(|name| name.to_str())
            .and_then(|name| name.parse::<u32>().ok())
        else {
            continue;
        };
        let owner = read_pid(&path);
        let orphaned = match owner {
            Some(owner) => owner != std::process::id() && !process_alive(owner),
            // Unreadable or empty: written by a run that died mid-write.
            None => true,
        };
        if orphaned {
            kill_process_tree(server);
            let _ = std::fs::remove_file(path);
        }
    }
}

fn read_pid(path: &Path) -> Option<u32> {
    std::fs::read_to_string(path).ok()?.trim().parse().ok()
}

fn write_pid_file(backend: &Backend, server: u32) -> Option<PathBuf> {
    let dir = backend.dirs().config_dir().ok()?.join(PID_DIR);
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join(format!("{server}.pid"));
    std::fs::write(&path, std::process::id().to_string()).ok()?;
    Some(path)
}

fn kill_server(server: DevServer) {
    // The other kind stops when it's dropped.
    let DevServer::Process(mut server) = server else {
        return;
    };
    kill_process_tree(server.child.id());
    let _ = server.child.kill();
    let _ = server.child.wait();
    if let Some(path) = server.pid_file.take() {
        let _ = std::fs::remove_file(path);
    }
}

/// Starts the server in its own process group, so the whole tree can be
/// signalled at once.
pub(crate) fn own_process_group(cmd: &mut Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // No console window flashing up for the server.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
}

/// Terminates `pid` and everything it started: the process group it leads
/// on Unix, the process tree on Windows.
pub(crate) fn kill_process_tree(pid: u32) {
    // Not with the `kill` program: the one in Ubuntu 22.04 (procps 3.3.17)
    // misreads a negative pid, and signals the app's own group instead.
    #[cfg(unix)]
    if let Some(group) = unix_pid(pid) {
        let _ = rustix::process::kill_process_group(group, rustix::process::Signal::TERM);
    }
    #[cfg(windows)]
    let _ = Command::new("taskkill")
        .args(["/PID", &pid.to_string(), "/T", "/F"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

/// The same for one that doesn't end when it's told to.
pub(crate) fn force_kill_process_tree(pid: u32) {
    #[cfg(unix)]
    if let Some(group) = unix_pid(pid) {
        let _ = rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
    }
    #[cfg(windows)]
    kill_process_tree(pid);
}

/// A process that can be signalled. 0 and 1 stand for more than one process
/// (the app's group, and as a group every process there is), so a damaged pid
/// file can't name them.
#[cfg(unix)]
fn unix_pid(pid: u32) -> Option<rustix::process::Pid> {
    let pid = i32::try_from(pid).ok().filter(|pid| *pid > 1)?;
    rustix::process::Pid::from_raw(pid)
}

fn process_alive(pid: u32) -> bool {
    #[cfg(unix)]
    {
        unix_pid(pid).is_some_and(|pid| rustix::process::test_kill_process(pid).is_ok())
    }
    #[cfg(windows)]
    {
        Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH"])
            .output()
            .is_ok_and(|output| {
                String::from_utf8_lossy(&output.stdout)
                    .split_whitespace()
                    .any(|word| word == pid.to_string())
            })
    }
}

fn free_port() -> Result<u16, String> {
    TcpListener::bind("127.0.0.1:0")
        .and_then(|l| l.local_addr())
        .map(|a| a.port())
        .map_err(|e| format!("Failed to find a free port: {e}"))
}

/// Runs one of the site's commands directly, with its packages' programs on
/// PATH, instead of going through `npm/pnpm/yarn run`: package-manager wrappers
/// fail in odd ways without a TTY (pnpm deps checks, build-script approval
/// prompts) and disagree about arg passthrough ("--").
pub(crate) fn site_command(script: &str, root: &Path, base_path: &str) -> Command {
    let mut cmd = shell_command(script);
    let programs = package_folders(root)
        .into_iter()
        .map(|folder| folder.join(".bin").display().to_string());
    let path: Vec<String> = programs.chain([base_path.to_string()]).collect();
    cmd.env("PATH", path.join(path_separator()));
    cmd.current_dir(root);
    cmd
}

/// `script` run by the platform shell, which resolves `npx` and friends the
/// way a terminal would (on Windows they are `.cmd` files).
fn shell_command(script: &str) -> Command {
    if cfg!(windows) {
        let mut cmd = Command::new("cmd");
        cmd.arg("/C").arg(script);
        cmd
    } else {
        let mut cmd = Command::new("sh");
        cmd.arg("-c").arg(script);
        cmd
    }
}

fn path_separator() -> &'static str {
    if cfg!(windows) {
        ";"
    } else {
        ":"
    }
}

/// Drops ANSI escape sequences (colors, cursor moves) from dev server output
/// so the captured logs read as plain text.
fn strip_ansi(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '\u{1b}' {
            out.push(ch);
            continue;
        }
        if chars.peek() == Some(&'[') {
            chars.next();
            // CSI sequence: parameters end at the first alphabetic final byte.
            for terminator in chars.by_ref() {
                if terminator.is_ascii_alphabetic() {
                    break;
                }
            }
        }
    }
    out
}

/// Streams one of the dev server's output pipes into the rolling log buffer.
fn spool_server_output(
    reader: impl std::io::Read + Send + 'static,
    logs: Arc<Mutex<Vec<String>>>,
) -> JoinHandle<()> {
    std::thread::spawn(move || {
        use std::io::{BufRead, BufReader};
        for line in BufReader::new(reader).lines() {
            let Ok(line) = line else { break };
            let mut logs = lock(&logs);
            if logs.len() >= SERVER_LOG_LINES {
                logs.remove(0);
            }
            logs.push(strip_ansi(&line));
        }
    })
}

/// Waits for the last of an ended server's output, though not for long: a
/// process that outlived it may still hold the pipes.
fn wait_for_output(readers: &[JoinHandle<()>]) {
    let started = Instant::now();
    while readers.iter().any(|reader| !reader.is_finished())
        && started.elapsed() < Duration::from_millis(500)
    {
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Fetches a page's HTML straight from the dev server, and says at which path
/// it was. Done here so the preview needs no CORS cooperation from the dev
/// server.
fn fetch_page_from(port: u16, path: &str) -> Result<(String, String), String> {
    const REDIRECTS: usize = 5;
    let mut path = path.to_string();
    let mut other_slash = false;
    for _ in 0..REDIRECTS {
        let response = get(port, &path)?;
        match response.status.as_str() {
            status if status.starts_with('2') => return Ok((path, response.body)),
            status if status.starts_with('3') => {
                let target = response
                    .location
                    .and_then(|to| local_path(port, &path, &to));
                path = target.ok_or(format!("{path} leads to another site"))?;
            }
            // Astro redirects neither way when it's told to insist.
            "404" if !other_slash && path.len() > 1 => {
                other_slash = true;
                path = match path.strip_suffix('/') {
                    Some(path) => path.to_string(),
                    None => format!("{path}/"),
                };
            }
            status => return Err(format!("Dev server returned {status} for {path}")),
        }
    }
    Err(format!("{path} keeps redirecting"))
}

/// Where a redirect from `path` goes on the same server, if it does.
fn local_path(port: u16, path: &str, location: &str) -> Option<String> {
    let page = reqwest::Url::parse(&format!("http://localhost:{port}{path}")).ok()?;
    let target = page.join(location).ok()?;
    let is_local = matches!(target.host_str(), Some("localhost" | "127.0.0.1"));
    (is_local && target.port() == Some(port)).then(|| target.path().to_string())
}

struct Response {
    status: String,
    location: Option<String>,
    body: String,
}

fn get(port: u16, path: &str) -> Result<Response, String> {
    use std::io::{Read, Write};
    let mut stream = connect_localhost(port).map_err(|e| e.to_string())?;
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .map_err(|e| e.to_string())?;
    let request = format!(
        "GET {path} HTTP/1.1\r\nHost: localhost:{port}\r\nAccept: text/html\r\nConnection: close\r\n\r\n"
    );
    stream
        .write_all(request.as_bytes())
        .map_err(|e| e.to_string())?;
    let mut response = Vec::new();
    stream
        .read_to_end(&mut response)
        .map_err(|e| format!("Failed to read page: {e}"))?;
    let header_end = response
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or("Malformed HTTP response")?
        + 4;
    let head = String::from_utf8_lossy(&response[..header_end]);
    let chunked = header(&head, "transfer-encoding")
        .is_some_and(|encoding| encoding.eq_ignore_ascii_case("chunked"));
    let body = if chunked {
        dechunk(&response[header_end..])
    } else {
        response[header_end..].to_vec()
    };
    Ok(Response {
        status: head.split_whitespace().nth(1).unwrap_or("").to_string(),
        location: header(&head, "location").map(str::to_string),
        body: String::from_utf8_lossy(&body).into_owned(),
    })
}

// Tests that start processes are in tests/devserver.rs: a forked child
// briefly shares the parent's open files, which upsets the import-lock tests
// in this binary.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::AppDirs;

    #[test]
    fn missing_dev_scripts_are_reported() {
        let dir = tempfile::tempdir().unwrap();
        let backend = Backend::new(AppDirs::in_root(dir.path()));
        let session = DevServerSession::new(&backend);
        let root = dir.path().to_string_lossy();
        crate::trust::trust(&backend, &root, &root).unwrap();
        let error = session
            .start_dev_server(dir.path().to_string_lossy().to_string())
            .unwrap_err();
        assert!(error.contains("doesn't know how to preview this site"));
        assert_eq!(
            session.ping_dev_server().unwrap_err(),
            "No dev server running"
        );
        assert!(session.fetch_page("/".to_string()).is_err());
    }

    #[test]
    fn routes_are_inside_the_base_path() {
        let route = |path| without_base(path, "/docs");
        assert_eq!(route("/docs/a/"), "/a/");
        assert_eq!([route("/docs"), route("/docs/")], ["/", "/"]);
        assert_eq!([route("/"), route("/docsify/")], ["/", "/docsify/"]);
        assert_eq!(without_base("/docs/a", ""), "/docs/a");
    }

    #[test]
    fn redirects_are_followed_on_the_same_server_only() {
        let to = |location| local_path(4000, "/posts/first", location);
        assert_eq!(to("first/").as_deref(), Some("/posts/first/"));
        assert_eq!(to("/a/").as_deref(), Some("/a/"));
        assert_eq!(to("http://localhost:4000/a").as_deref(), Some("/a"));
        assert_eq!(to("https://example.org/a"), None);
    }

    #[test]
    fn ansi_sequences_are_stripped_from_logs() {
        assert_eq!(
            strip_ansi("\u{1b}[32mready\u{1b}[0m in 3ms"),
            "ready in 3ms"
        );
    }
}
