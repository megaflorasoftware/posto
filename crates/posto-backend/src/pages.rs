//! Asks a site's framework which pages it has, for those that can say.

use std::path::Path;
use std::process::Stdio;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::devserver::{kill_process_tree, own_process_group, site_command};
use crate::env::setup_path;
use crate::proxy::lock;
use crate::{Backend, NativeIo};
use posto_core::project::detect::detect_project;
use posto_core::project::routes::{FileRoute, PageList};
use posto_core::project::Project;

/// Eleventy renders every page to list them.
const TIMEOUT: Duration = Duration::from_secs(120);

/// The commands that run now, by process.
static RUNNING: Mutex<Vec<u32>> = Mutex::new(Vec::new());

/// Stops the commands that run now, for app quit.
pub(crate) fn kill_listings() {
    for process in lock(&RUNNING).drain(..) {
        kill_process_tree(process);
    }
}

/// The pages that the framework of the site at `root` lists. `None` when it
/// can't, or fails to: its tools can be missing, and a site can have errors.
/// Blocks.
pub fn list_pages(backend: &Backend, root: &str) -> Option<Vec<FileRoute>> {
    crate::trust::require(backend, root).ok()?;
    let project = Project::from(detect_project(root, &NativeIo).ok()?);
    let list = project.page_list(root, &NativeIo)?;
    let printed = run(&list, Path::new(root), &setup_path(backend))?;
    let base_path = project.dev_server(root, &NativeIo).ok()?.base_path;
    let output = project.output_paths(root, &NativeIo);
    list.routes(root, &base_path, &output, &printed)
}

fn run(list: &PageList, root: &Path, path: &str) -> Option<String> {
    use std::io::Read;
    let scratch = Scratch::new()?;
    let folder = scratch.0.display().to_string();
    let mut command = site_command(
        &list.command.replace(PageList::SCRATCH, &folder),
        root,
        path,
    );
    command
        .envs(list.environment.iter().copied())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    own_process_group(&mut command);
    let mut child = command.spawn().ok()?;
    lock(&RUNNING).push(child.id());
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut printed = Vec::new();
        stdout.read_to_end(&mut printed).map(|_| printed)
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if started.elapsed() < TIMEOUT => {
                std::thread::sleep(Duration::from_millis(20));
            }
            _ => {
                kill_process_tree(child.id());
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    lock(&RUNNING).retain(|process| *process != child.id());
    let printed = reader.join().ok()?.ok()?;
    status?
        .success()
        .then(|| String::from_utf8_lossy(&printed).into_owned())
}

/// An empty folder that's deleted when it's no longer needed.
struct Scratch(std::path::PathBuf);

impl Scratch {
    fn new() -> Option<Self> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NUMBER: AtomicU64 = AtomicU64::new(0);
        let number = NUMBER.fetch_add(1, Ordering::Relaxed);
        let name = format!("posto-pages-{}-{number}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        std::fs::create_dir(&folder).ok()?;
        Some(Self(folder))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
