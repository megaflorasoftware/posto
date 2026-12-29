//! Dev server sessions against real processes: each window's server, and its
//! children, die with the session, and servers left by dead apps are reaped.

#![cfg(all(unix, feature = "desktop"))]

use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use posto_backend::devserver::{kill_all_servers, kill_stale_servers, DevServerSession};
use posto_backend::pages::list_pages;
use posto_backend::{AppDirs, Backend};

/// One test at a time: `kill_all_servers` reaches every session in the
/// process.
fn serial() -> MutexGuard<'static, ()> {
    static SERIAL: Mutex<()> = Mutex::new(());
    SERIAL.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A site whose dev script starts a long-lived child of its own, the way a
/// package-manager wrapper starts node, and records that child's pid.
fn sleepy_site(dir: &Path) -> PathBuf {
    let site = dir.join("site");
    std::fs::create_dir_all(site.join("node_modules/.bin")).unwrap();
    std::fs::write(
        site.join("package.json"),
        r#"{"scripts":{"dev":"sleep 60 & echo $! > child.pid; wait; :"}}"#,
    )
    .unwrap();
    site
}

fn wait_for(mut condition: impl FnMut() -> bool) -> bool {
    for _ in 0..100 {
        if condition() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

fn read_pid(path: &Path) -> Option<u32> {
    std::fs::read_to_string(path).ok()?.trim().parse().ok()
}

fn child_pid(site: &Path) -> u32 {
    assert!(wait_for(|| read_pid(&site.join("child.pid")).is_some()));
    read_pid(&site.join("child.pid")).unwrap()
}

fn alive(pid: u32) -> bool {
    Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// Where the backend keeps one pid file per running server.
fn pid_dir(backend: &Backend) -> PathBuf {
    backend.dirs().config_dir().unwrap().join("dev-servers")
}

fn pid_files(backend: &Backend) -> Vec<PathBuf> {
    std::fs::read_dir(pid_dir(backend))
        .map(|entries| entries.flatten().map(|entry| entry.path()).collect())
        .unwrap_or_default()
}

/// Nothing is started for a site that isn't trusted.
fn trust_all(backend: &Backend, folder: &Path) {
    let folder = folder.to_string_lossy();
    posto_backend::trust::trust(backend, &folder, &folder).unwrap();
}

#[test]
fn nothing_runs_for_a_site_that_isnt_trusted() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let backend = Backend::new(AppDirs::in_root(&dir.path().join("app")));
    let site = dir.path().join("site");
    let ran = dir.path().join("ran");
    let run = format!("touch {}", ran.display());
    std::fs::create_dir_all(site.join("node_modules")).unwrap();
    std::fs::create_dir_all(site.join(".posto")).unwrap();
    std::fs::write(site.join("astro.config.mjs"), "").unwrap();
    let package = serde_json::json!({ "scripts": { "dev": run } });
    std::fs::write(site.join("package.json"), package.to_string()).unwrap();
    let index = serde_json::json!({ "version": 1, "dev": { "command": run } });
    std::fs::write(site.join(".posto/index.json"), index.to_string()).unwrap();

    let session = DevServerSession::new(&backend);
    let root = site.to_string_lossy().to_string();
    let refused = |result: Result<(), String>| assert!(result.unwrap_err().contains("trusted"));
    refused(session.start_dev_server(root.clone()).map(|_| ()));
    refused(posto_backend::env::check_environment(&backend, root.clone()).map(|_| ()));
    refused(posto_backend::env::install_dependencies(
        &backend,
        root.clone(),
    ));
    refused(posto_backend::env::install_package_manager(&backend, root.clone()).map(|_| ()));
    refused(posto_backend::format::install(&backend, &root));
    assert!(list_pages(&backend, &root).is_none());
    std::thread::sleep(Duration::from_millis(300));
    assert!(!ran.exists());

    trust_all(&backend, &site);
    session.start_dev_server(root).unwrap();
    assert!(wait_for(|| ran.exists()));
}

fn sleeper() -> std::process::Child {
    Command::new("sleep")
        .arg("60")
        .process_group(0)
        .spawn()
        .unwrap()
}

#[test]
fn sessions_kill_their_process_tree_when_dropped() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let backend = Backend::new(AppDirs::in_root(dir.path()));
    trust_all(&backend, dir.path());
    let first_site = sleepy_site(&dir.path().join("a"));
    let second_site = sleepy_site(&dir.path().join("b"));

    let first = DevServerSession::new(&backend);
    let second = DevServerSession::new(&backend);
    let first_port = first
        .start_dev_server(first_site.to_string_lossy().to_string())
        .unwrap();
    let second_port = second
        .start_dev_server(second_site.to_string_lossy().to_string())
        .unwrap();
    assert_ne!(first_port, second_port, "each session has its own proxy");
    let first_child = child_pid(&first_site);
    let second_child = child_pid(&second_site);
    assert_eq!(pid_files(&backend).len(), 2);

    drop(first);
    assert!(wait_for(|| !alive(first_child)));
    assert!(alive(second_child), "other windows keep theirs");
    assert_eq!(pid_files(&backend).len(), 1);

    second.stop_dev_server();
    assert!(wait_for(|| !alive(second_child)));
    assert!(pid_files(&backend).is_empty());
}

#[test]
fn a_site_that_is_served_already_says_so() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let backend = Backend::new(AppDirs::in_root(dir.path()));
    trust_all(&backend, dir.path());
    let site = dir.path().join("site");
    std::fs::create_dir_all(site.join("node_modules/.bin")).unwrap();
    std::fs::write(site.join("astro.config.mjs"), "").unwrap();
    let refusal = "printf 'Another astro dev server is already running.\\n\\n  \
                   URL:  http://localhost:4321\\n' >&2; false";
    let package = serde_json::json!({ "scripts": { "dev": refusal } });
    std::fs::write(site.join("package.json"), package.to_string()).unwrap();

    let session = DevServerSession::new(&backend);
    session
        .start_dev_server(site.to_string_lossy().to_string())
        .unwrap();
    let mut ended = None;
    assert!(wait_for(|| {
        ended = session.ping_dev_server().err();
        ended.is_some()
    }));
    let ended = ended.unwrap();
    assert!(ended.contains("at http://localhost:4321."), "{ended}");
}

#[test]
fn a_plain_html_site_is_served_without_a_process() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let backend = Backend::new(AppDirs::in_root(dir.path()));
    trust_all(&backend, dir.path());
    let site = dir.path().join("site");
    std::fs::create_dir_all(site.join("blog")).unwrap();
    std::fs::write(site.join("index.html"), "<title>Home</title>").unwrap();
    std::fs::write(site.join("blog/index.html"), "<title>Blog</title>").unwrap();

    let session = DevServerSession::new(&backend);
    let proxy = session
        .start_dev_server(site.to_string_lossy().to_string())
        .unwrap();
    assert_eq!(session.ping_dev_server(), Ok(true));
    assert!(session.serves_files() && pid_files(&backend).is_empty());
    let page = session.fetch_page("/blog".to_string()).unwrap();
    assert_eq!(
        (&*page.route, &*page.html),
        ("/blog/", "<title>Blog</title>")
    );

    // Through the proxy, a page says where it is.
    let url = session.page_url(proxy, "/");
    let read = Command::new("curl").args(["-s", &url]).output().unwrap();
    let read = String::from_utf8(read.stdout).unwrap();
    assert!(read.contains("/__posto_route") && read.contains("Home"));

    session.stop_dev_server();
    assert!(!session.serves_files());
    assert!(session.fetch_page("/".to_string()).is_err());
}

#[test]
fn quitting_kills_every_session_server() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let backend = Backend::new(AppDirs::in_root(dir.path()));
    trust_all(&backend, dir.path());
    let site = sleepy_site(dir.path());
    let session = DevServerSession::new(&backend);
    session
        .start_dev_server(site.to_string_lossy().to_string())
        .unwrap();
    let child = child_pid(&site);

    kill_all_servers();
    assert!(wait_for(|| !alive(child)));
    assert!(pid_files(&backend).is_empty());
    assert_eq!(
        session.ping_dev_server().unwrap_err(),
        "No dev server running"
    );
}

#[test]
fn stale_servers_of_dead_apps_are_reaped() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let backend = Backend::new(AppDirs::in_root(dir.path()));
    trust_all(&backend, dir.path());
    let config = backend.dirs().config_dir().unwrap();
    std::fs::create_dir_all(pid_dir(&backend)).unwrap();

    // A server whose app has exited.
    let mut orphan = sleeper();
    let mut dead_app = Command::new("true").spawn().unwrap();
    let dead_app_pid = dead_app.id();
    dead_app.wait().unwrap();
    let orphan_file = pid_dir(&backend).join(format!("{}.pid", orphan.id()));
    std::fs::write(&orphan_file, dead_app_pid.to_string()).unwrap();

    // The previous app's single pid file is always stale at startup.
    let mut legacy = sleeper();
    std::fs::write(config.join("dev-server.pid"), legacy.id().to_string()).unwrap();

    // A server this (still running) app owns stays.
    let mut owned = sleeper();
    let owned_file = pid_dir(&backend).join(format!("{}.pid", owned.id()));
    std::fs::write(&owned_file, std::process::id().to_string()).unwrap();

    kill_stale_servers(&backend);
    assert!(!orphan_file.exists());
    assert!(!config.join("dev-server.pid").exists());
    assert!(owned_file.exists());
    assert!(wait_for(|| orphan.try_wait().unwrap().is_some()));
    assert!(wait_for(|| legacy.try_wait().unwrap().is_some()));
    assert!(owned.try_wait().unwrap().is_none());

    let _ = owned.kill();
    let _ = owned.wait();
}

#[test]
fn a_damaged_pid_file_kills_nothing() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let backend = Backend::new(AppDirs::in_root(dir.path()));
    trust_all(&backend, dir.path());
    let config = backend.dirs().config_dir().unwrap();
    std::fs::create_dir_all(pid_dir(&backend)).unwrap();
    // As groups, these are this test's own and every process there is.
    std::fs::write(config.join("dev-server.pid"), "0").unwrap();
    std::fs::write(pid_dir(&backend).join("0.pid"), "").unwrap();
    std::fs::write(pid_dir(&backend).join("4294967295.pid"), "").unwrap();

    kill_stale_servers(&backend);
    assert!(pid_files(&backend).is_empty());
}

#[test]
fn a_framework_lists_its_pages_without_writing_in_the_site() {
    use std::os::unix::fs::PermissionsExt;
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let backend = Backend::new(AppDirs::in_root(dir.path()));
    trust_all(&backend, dir.path());
    let site = dir.path().join("site");
    let programs = site.join("node_modules/.bin");
    std::fs::create_dir_all(&programs).unwrap();
    std::fs::write(site.join("eleventy.config.js"), "").unwrap();
    let root = site.to_string_lossy().into_owned();
    // It isn't installed.
    assert_eq!(list_pages(&backend, &root), None);

    let eleventy = programs.join("eleventy");
    let script = "#!/bin/sh\necho \"$@\" > ../arguments\necho ready\necho loud >&2\n\
                  echo '[{\"url\":\"/b/\",\"inputPath\":\"./a.md\"},{\"url\":\"/_site/\",\"inputPath\":\"./_site/index.html\"}]'\n";
    std::fs::write(&eleventy, script).unwrap();
    std::fs::set_permissions(&eleventy, std::fs::Permissions::from_mode(0o755)).unwrap();
    let pages = list_pages(&backend, &root).unwrap();
    let pages: Vec<_> = pages
        .iter()
        .map(|page| (&*page.file, &*page.route))
        .collect();
    assert_eq!(pages, [(&*format!("{root}/a.md"), "/b/")]);
    let arguments = std::fs::read_to_string(dir.path().join("arguments")).unwrap();
    let output = arguments.trim().split("--output=").nth(1).unwrap();
    assert!(
        !output.starts_with(&root) && !Path::new(output).exists(),
        "{output}"
    );

    std::fs::write(&eleventy, format!("{script}exit 1\n")).unwrap();
    assert_eq!(list_pages(&backend, &root), None);
}
