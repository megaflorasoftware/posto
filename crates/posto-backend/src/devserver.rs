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
use std::time::Duration;

use crate::env::setup_path;
pub use crate::proxy::PreviewRoutes;
use crate::proxy::{connect_localhost, dechunk, lock, PreviewProxy};
use crate::Backend;

/// The single pid file the previous app wrote, one server at a time.
const LEGACY_PID_FILE: &str = "dev-server.pid";
/// One file per running server, named after its process (group) id and
/// holding the id of the app process that started it.
const PID_DIR: &str = "dev-servers";
const SERVER_LOG_LINES: usize = 400;

/// A running server: its process (the leader of its own process group on
/// Unix), the port it was told to use, and its pid file.
struct DevServer {
    child: Child,
    port: u16,
    pid_file: Option<PathBuf>,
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
        }
    }

    /// Starts the site's dev server in `root` (its `dev` or `start` script,
    /// or Eleventy) on a free port, replacing this session's previous
    /// server. Returns the port of the preview proxy, which the preview
    /// loads; the server itself stays internal. Use [`Self::ping_dev_server`]
    /// to learn when it's up.
    pub fn start_dev_server(&self, root: String) -> Result<u16, String> {
        let root_path = Path::new(&root);
        let port = free_port()?;
        let mut cmd = detect_dev_command(root_path, port, &setup_path(&self.backend))?;
        cmd.current_dir(root_path)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        own_process_group(&mut cmd);
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("Failed to start dev server: {e}"))?;

        lock(&self.logs).clear();
        if let Some(stdout) = child.stdout.take() {
            spool_server_output(stdout, self.logs.clone());
        }
        if let Some(stderr) = child.stderr.take() {
            spool_server_output(stderr, self.logs.clone());
        }
        let pid_file = write_pid_file(&self.backend, child.id());

        self.proxy.routes.reset();
        *lock(&self.proxy.upstream_port) = port;
        let server = DevServer {
            child,
            port,
            pid_file,
        };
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

    /// Tail of the current dev server's stdout/stderr, for the "info for
    /// developers" panel shown when the server fails to start.
    pub fn get_dev_server_logs(&self) -> Vec<String> {
        lock(&self.logs).clone()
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
        let up = ("localhost", server.port)
            .to_socket_addrs()
            .map(|mut addrs| {
                addrs.any(|a| TcpStream::connect_timeout(&a, Duration::from_millis(300)).is_ok())
            })
            .unwrap_or(false);
        if !up {
            if let Ok(Some(status)) = server.child.try_wait() {
                if let Some(server) = guard.take() {
                    kill_server(server);
                }
                return Err(format!("Dev server exited early ({status})"));
            }
        }
        Ok(up)
    }

    /// Fetches a page's HTML from the internal dev server, for SEO previews
    /// that parse the rendered <head>.
    pub fn fetch_page(&self, route: String) -> Result<String, String> {
        if !route.starts_with('/') || route.contains('\r') || route.contains('\n') {
            return Err(format!("Invalid route: {route}"));
        }
        let port = lock(&self.server)
            .as_ref()
            .map(|server| server.port)
            .ok_or("No dev server running")?;
        fetch_page_from(port, &route)
    }

    /// The page the preview shows and the one it's loading, as paths
    /// (`/blog/post`).
    pub fn routes(&self) -> PreviewRoutes {
        self.proxy.routes.get()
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

fn kill_server(mut server: DevServer) {
    kill_process_tree(server.child.id());
    let _ = server.child.kill();
    let _ = server.child.wait();
    if let Some(path) = server.pid_file.take() {
        let _ = std::fs::remove_file(path);
    }
}

/// Starts the server in its own process group, so the whole tree can be
/// signalled at once.
fn own_process_group(cmd: &mut Command) {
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
fn kill_process_tree(pid: u32) {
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

fn detect_dev_command(root: &Path, port: u16, base_path: &str) -> Result<Command, String> {
    let package_json = root.join("package.json");
    if package_json.exists() {
        let raw = std::fs::read_to_string(&package_json)
            .map_err(|e| format!("Failed to read package.json: {e}"))?;
        let parsed: serde_json::Value =
            serde_json::from_str(&raw).map_err(|e| format!("Invalid package.json: {e}"))?;
        let scripts = parsed.get("scripts").cloned().unwrap_or_default();
        let script_cmd = ["dev", "start"]
            .iter()
            .find_map(|s| scripts.get(*s).and_then(|v| v.as_str()))
            .map(str::to_string);
        if let Some(script_cmd) = script_cmd {
            if !root.join("node_modules").exists() {
                return Err(
                    "node_modules not found — run your package manager's install in the site directory first"
                        .to_string(),
                );
            }
            // Run the script directly with node_modules/.bin on PATH instead
            // of going through `npm/pnpm/yarn run`: package-manager wrappers
            // fail in odd ways without a TTY (pnpm deps checks, build-script
            // approval prompts) and disagree about arg passthrough ("--").
            // Most dev servers (vite, astro, eleventy, next) accept --port;
            // PORT covers the env-based ones.
            let mut cmd = shell_command(&format!("{script_cmd} --port {port}"));
            let bin = root.join("node_modules").join(".bin");
            cmd.env(
                "PATH",
                format!("{}{}{base_path}", bin.display(), path_separator()),
            );
            cmd.env("PORT", port.to_string());
            return Ok(cmd);
        }
    }
    let is_11ty = [
        ".eleventy.js",
        "eleventy.config.js",
        "eleventy.config.mjs",
        "eleventy.config.cjs",
    ]
    .iter()
    .any(|f| root.join(f).exists());
    if is_11ty || package_json.exists() {
        let mut cmd = shell_command(&format!("npx @11ty/eleventy --serve --port {port}"));
        cmd.env("PATH", base_path);
        return Ok(cmd);
    }
    Err("No dev/start script or Eleventy config found in this directory".to_string())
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
fn spool_server_output(reader: impl std::io::Read + Send + 'static, logs: Arc<Mutex<Vec<String>>>) {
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
    });
}

/// Fetches a page's HTML straight from the dev server. Done here so the
/// preview needs no CORS cooperation from the dev server.
fn fetch_page_from(port: u16, route: &str) -> Result<String, String> {
    use std::io::{Read, Write};
    let mut stream = connect_localhost(port).map_err(|e| e.to_string())?;
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .map_err(|e| e.to_string())?;
    let request = format!(
        "GET {route} HTTP/1.1\r\nHost: localhost:{port}\r\nAccept: text/html\r\nConnection: close\r\n\r\n"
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
    let head = String::from_utf8_lossy(&response[..header_end]).to_lowercase();
    let status = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .unwrap_or("");
    if !status.starts_with('2') {
        return Err(format!("Dev server returned {status} for {route}"));
    }
    let body = if head.contains("transfer-encoding: chunked") {
        dechunk(&response[header_end..])
    } else {
        response[header_end..].to_vec()
    };
    Ok(String::from_utf8_lossy(&body).into_owned())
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
        let error = session
            .start_dev_server(dir.path().to_string_lossy().to_string())
            .unwrap_err();
        assert!(error.contains("No dev/start script"));
        assert_eq!(
            session.ping_dev_server().unwrap_err(),
            "No dev server running"
        );
        assert!(session.fetch_page("/".to_string()).is_err());
    }

    #[test]
    fn ansi_sequences_are_stripped_from_logs() {
        assert_eq!(
            strip_ansi("\u{1b}[32mready\u{1b}[0m in 3ms"),
            "ready in 3ms"
        );
    }
}
