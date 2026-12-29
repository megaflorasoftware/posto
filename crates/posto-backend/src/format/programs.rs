//! Running formatters as programs, which only computers can.

use super::tools::{Formatter, Setup};
use super::{chosen, patience, prettier, time_left, trust, Failure};
use crate::devserver::{force_kill_process_tree, kill_process_tree, own_process_group};
use crate::env::setup_path;
use crate::paths::PathExt as _;
use crate::{settings, Backend};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::{Read, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{mpsc, Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// The first run can have more to do: dprint downloads its plugins.
const CHECK_TIMEOUT: Duration = Duration::from_secs(60);

/// A program and its first arguments.
type Program = (PathBuf, Vec<OsString>);

/// Why a site's formatter doesn't work.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// What to tell the user.
    Failed(String),
    /// These packages are missing, which [`install`] can get. Ask first: they come from
    /// the internet, and run on this computer.
    Missing {
        label: &'static str,
        packages: Vec<String>,
    },
}

/// Gets the site's formatters ready, and says what's wrong if one can't run at all.
/// Blocks, and may download Prettier.
pub fn check(backend: &Backend, root: &str) -> Result<(), Trouble> {
    if !settings::get_format_on_save(backend) || !crate::trust::is_trusted(backend, root) {
        return Ok(());
    }
    let formatters = chosen(backend, root).into_iter();
    let results: Vec<_> = formatters
        .map(|formatter| check_one(backend, &Setup::find(root, formatter)))
        .collect();
    results.into_iter().collect()
}

/// Installs what [`check`] says is missing. Blocks.
pub fn install(backend: &Backend, root: &str) -> Result<(), String> {
    crate::trust::require(backend, root)?;
    for formatter in chosen(backend, root) {
        let setup = Setup::find(root, formatter);
        if let Some(program) = setup.with_uv(backend, &[]) {
            let end = Instant::now() + CHECK_TIMEOUT;
            let result = run_program(backend, &setup, program, "posto.md", "Posto\n", end);
            result.map_err(|error| format!("Could not install {}: {error}", formatter.label()))?;
        }
    }
    Ok(())
}

fn check_one(backend: &Backend, setup: &Setup) -> Result<(), Trouble> {
    let formatter = setup.formatter;
    let label = formatter.label();
    let failed = |why: &str| {
        Err(Trouble::Failed(format!(
            "{label} can't format this site: {why}"
        )))
    };
    // Until the site's packages are installed, which the preview offers.
    let waits = || setup.why_not.map_or(Ok(()), failed);
    if setup.is_dependency && setup.program(backend).is_none() {
        return waits();
    }
    let (name, text) = match formatter {
        Formatter::Mdformat | Formatter::Rumdl => ("posto.md", "Posto\n"),
        Formatter::Taplo => ("posto.toml", "posto = 1\n"),
        _ => ("posto.json", "{}\n"),
    };
    let path = format!("{}/{name}", setup.folder.to_text());
    if setup.arguments(&path).is_none() {
        return match setup.can_install {
            true => waits(),
            false => failed("its configuration could run code, and the site has no packages"),
        };
    }
    if formatter == Formatter::Prettier && setup.program(backend).is_none() {
        prettier::install(backend).map_err(Trouble::Failed)?;
        if setup.program(backend).is_none() {
            return failed("it needs Node.js");
        }
    }
    let Some(program) = setup.program(backend) else {
        return failed("it isn't installed");
    };
    let is_offline = program.1.iter().any(|argument| argument == "--offline");
    let end = Instant::now() + CHECK_TIMEOUT;
    match run_program(backend, setup, program, &path, text, end) {
        Ok(_) => Ok(()),
        Err(_) if is_offline => Err(Trouble::Missing {
            label,
            packages: setup.requirements().unwrap_or_default(),
        }),
        // It's for other files.
        Err(_) if formatter == Formatter::Biome => Ok(()),
        Err(failure) => failed(&failure.to_string()),
    }
}

impl Setup {
    /// The program to run. The site's own, one that's installed for everything, or
    /// else one that can be had without the site: Posto's Prettier, and what `uv` has
    /// for pre-commit's Python hooks.
    pub fn program(&self, backend: &Backend) -> Option<Program> {
        let path = setup_path(backend);
        let everywhere = |name: &str| {
            let found = std::env::split_paths(&path).find_map(|folder| program_in(&folder, name));
            found.filter(|program| self.has_packages || trust::is_program_itself(program, name))
        };
        let name = self.formatter.program_name();
        let mut installs = self.installs.iter();
        if let Some(program) = installs.find_map(|folder| program_in(folder, name)) {
            return Some((program, Vec::new()));
        }
        // It's to be the version that the site asks for.
        if self.is_dependency {
            return None;
        }
        if let Some(program) = everywhere(name) {
            return Some((program, Vec::new()));
        }
        if self.formatter == Formatter::Prettier {
            let script = prettier::installed(backend)?;
            return Some((self.node(backend)?, vec![script.into()]));
        }
        // Only what's there already. Getting it takes someone's permission.
        self.with_uv(backend, &["--offline"])
    }

    /// Node.js, which can be a program that chooses a version by the site's folder. Before
    /// its packages are installed, it's the one for everything.
    pub fn node(&self, backend: &Backend) -> Option<PathBuf> {
        let path = setup_path(backend);
        let found = std::env::split_paths(&path).find_map(|folder| program_in(&folder, "node"))?;
        match self.has_packages {
            true => Some(found),
            false => itself(backend, &found, &path),
        }
    }

    /// The same as `uv` runs it.
    pub fn with_uv(&self, backend: &Backend, options: &[&str]) -> Option<Program> {
        let mut requirements = self.requirements()?.into_iter();
        let path = setup_path(backend);
        let uv = std::env::split_paths(&path).find_map(|folder| program_in(&folder, "uv"));
        let uv = uv.filter(|uv| self.has_packages || trust::is_program_itself(uv, "uv"))?;
        let mut arguments: Vec<OsString> = ["tool", "run"].map(OsString::from).to_vec();
        arguments.extend(options.iter().map(OsString::from));
        arguments.extend(["--from".into(), requirements.next()?.into()]);
        for package in requirements {
            arguments.extend(["--with".into(), package.into()]);
        }
        arguments.push(self.formatter.program_name().into());
        Some((uv, arguments))
    }
}

/// Has the formatter read `content` as the file at `path`. Blocks.
pub(super) fn run(
    backend: &Backend,
    setup: &Setup,
    path: &str,
    content: &str,
    deadline: Instant,
) -> Result<String, Failure> {
    let program = setup.program(backend);
    let program = program.ok_or_else(|| "it isn't installed".to_string())?;
    run_program(backend, setup, program, path, content, deadline)
}

fn run_program(
    backend: &Backend,
    setup: &Setup,
    (program, first): Program,
    path: &str,
    content: &str,
    deadline: Instant,
) -> Result<String, Failure> {
    if time_left(deadline).is_zero() {
        return Err(Failure::TooLong);
    }
    // ESLint leaves out what isn't in its folder, which it knows without links.
    let folder = setup.folder.canonical();
    let folder = folder.unwrap_or_else(|_| setup.folder.clone());
    let path = setup.real_path(path);
    let arguments = setup.arguments(&path).ok_or_else(|| {
        "its configuration could run code, and the site's packages aren't installed".to_string()
    })?;
    let mut command = Command::new(program);
    command
        .args(first)
        .args(arguments)
        .current_dir(folder)
        .env("PATH", path_for(backend, setup))
        .env("NO_COLOR", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    own_process_group(&mut command);
    let mut child = command
        .spawn()
        .map_err(|error| format!("it couldn't be started: {error}"))?;
    let (output, errors) = (
        Pipe::read(child.stdout.take()),
        Pipe::read(child.stderr.take()),
    );
    let input = child.stdin.take();
    let text = content.to_string();
    // It may start writing before it has read everything.
    std::thread::spawn(move || input.map(|mut input| input.write_all(text.as_bytes())));
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if time_left(deadline).is_zero() => {
                // Nothing is left to do it when the app is gone.
                match patience().and_then(|patience| patience.end()) {
                    Some(_) => kill(&mut child),
                    None => drop(std::thread::spawn(move || stop(child))),
                }
                return Err(Failure::TooLong);
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(3)),
            Err(error) => return Err(format!("it failed: {error}").into()),
        }
    };
    let (output, errors) = (output.finish(), errors.finish());
    if setup.formatter == Formatter::Eslint {
        let output = eslint_output(&output, content);
        return output.ok_or_else(|| first_line(&errors).into());
    }
    if !status.success() {
        return Err(first_line(&errors).into());
    }
    let formatted = String::from_utf8(output)
        .map_err(|_| "it returned something that isn't text".to_string())?;
    if formatted.trim().is_empty() && !content.trim().is_empty() {
        return Err("it returned nothing".to_string().into());
    }
    Ok(formatted)
}

/// Where a formatter finds programs. Many are scripts for Node.js.
fn path_for(backend: &Backend, setup: &Setup) -> OsString {
    let path = setup_path(backend);
    let node = setup.node(backend).filter(|_| !setup.has_packages);
    let folder = node
        .as_deref()
        .and_then(Path::parent)
        .map(Path::to_path_buf);
    let folders = folder.into_iter().chain(std::env::split_paths(&path));
    std::env::join_paths(folders).unwrap_or_else(|_| path.into())
}

/// Ends a formatter with all it started, whether it wants to or not. Blocks.
fn stop(mut child: Child) {
    kill_process_tree(child.id());
    let end = Instant::now() + Duration::from_secs(1);
    while Instant::now() < end {
        if let Ok(Some(_)) = child.try_wait() {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    kill(&mut child);
}

/// The same at once.
fn kill(child: &mut Child) {
    force_kill_process_tree(child.id());
    let _ = child.kill();
    let _ = child.wait();
}

/// What a process writes. Another one that it leaves behind can keep this open, so
/// the end of the process is what counts.
struct Pipe {
    text: Arc<Mutex<Vec<u8>>>,
    done: mpsc::Receiver<()>,
}

impl Pipe {
    fn read(pipe: Option<impl Read + Send + 'static>) -> Self {
        let text = Arc::new(Mutex::new(Vec::new()));
        let (sender, done) = mpsc::channel();
        let into = text.clone();
        let mut pipe = pipe;
        std::thread::spawn(move || {
            let mut part = [0; 16 * 1024];
            while let Some(length) = pipe_part(pipe.as_mut(), &mut part) {
                let mut text = into.lock().unwrap_or_else(PoisonError::into_inner);
                text.extend_from_slice(&part[..length]);
            }
            let _ = sender.send(());
        });
        Self { text, done }
    }

    /// All of it, once the process has ended.
    fn finish(self) -> Vec<u8> {
        let _ = self.done.recv_timeout(Duration::from_millis(500));
        let mut text = self.text.lock().unwrap_or_else(PoisonError::into_inner);
        std::mem::take(&mut *text)
    }
}

/// How much was read, until there's no more.
fn pipe_part(pipe: Option<&mut impl Read>, part: &mut [u8]) -> Option<usize> {
    let pipe = pipe?;
    loop {
        match pipe.read(part) {
            Ok(0) => return None,
            Ok(length) => return Some(length),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return None,
        }
    }
}

fn first_line(error: &[u8]) -> String {
    let error = String::from_utf8_lossy(error);
    let line = error.lines().map(str::trim).find(|line| !line.is_empty());
    line.unwrap_or("it gave no reason").to_string()
}

/// What ESLint made of `content`. It also reports what it can't fix, which doesn't
/// matter here, and has no output for a file that's right or that it doesn't take.
pub(super) fn eslint_output(output: &[u8], content: &str) -> Option<String> {
    let files: Vec<serde_json::Value> = serde_json::from_slice(output).ok()?;
    let fixed = files.first().and_then(|file| file["output"].as_str());
    Some(fixed.unwrap_or(content).to_string())
}

/// The Node.js that `node` runs in Posto's own folder.
fn itself(backend: &Backend, node: &Path, path: &str) -> Option<PathBuf> {
    /// One that can't be had isn't asked for again right away.
    const AGAIN: Duration = Duration::from_secs(60);
    type Known = BTreeMap<PathBuf, (Option<PathBuf>, Instant)>;
    static KNOWN: Mutex<Known> = Mutex::new(BTreeMap::new());
    let all = || KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    let known = all().get(node).cloned();
    if let Some((node, _)) = known.filter(|(node, at)| node.is_some() || at.elapsed() < AGAIN) {
        return node;
    }
    let real = where_it_is(backend, node, path);
    all().insert(node.to_path_buf(), (real.clone(), Instant::now()));
    real
}

fn where_it_is(backend: &Backend, node: &Path, path: &str) -> Option<PathBuf> {
    const LONGEST: Duration = Duration::from_secs(5);
    let folder = backend.dirs().data_dir().ok()?;
    std::fs::create_dir_all(&folder).ok()?;
    let mut command = Command::new(node);
    command
        .args(["-p", "process.execPath"])
        .current_dir(folder)
        .env("PATH", path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    own_process_group(&mut command);
    let mut child = command.spawn().ok()?;
    let end = Instant::now() + LONGEST;
    let status = loop {
        match child.try_wait().ok()? {
            Some(status) => break status,
            None if Instant::now() > end => {
                kill(&mut child);
                return None;
            }
            None => std::thread::sleep(Duration::from_millis(5)),
        }
    };
    // It's one line, which fits in the pipe.
    let mut output = String::new();
    child.stdout.take()?.read_to_string(&mut output).ok()?;
    let real = PathBuf::from(output.trim());
    (status.success() && real.is_file()).then_some(real)
}

fn program_in(folder: &Path, name: &str) -> Option<PathBuf> {
    let endings: &[&str] = if cfg!(windows) {
        &[".exe", ".cmd"]
    } else {
        &[""]
    };
    endings
        .iter()
        .map(|ending| folder.join(format!("{name}{ending}")))
        .find(|program| program.is_file())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::AppDirs;
    use std::os::unix::fs::PermissionsExt as _;

    /// A program that chooses Node.js by the folder it's run in, as those of mise do.
    #[test]
    fn node_is_the_one_for_everything() {
        let dir = tempfile::tempdir().unwrap();
        let backend = Backend::new(AppDirs::in_root(&dir.path().join("app")));
        let add = |name: &str, script: &str| {
            let path = dir.path().join(name);
            std::fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
            let mode = std::fs::Permissions::from_mode(0o755);
            std::fs::set_permissions(&path, mode).unwrap();
            path
        };
        let path = std::env::var("PATH").unwrap();
        let real = add("real", "");
        let node = add("node", &format!("echo '{}'", real.display()));
        for _ in 0..2 {
            assert_eq!(itself(&backend, &node, &path), Some(real.clone()));
        }
        assert_eq!(itself(&backend, &add("fails", "exit 1"), &path), None);
        let hangs = add("hangs", "sleep 60");
        let start = Instant::now();
        for _ in 0..2 {
            assert_eq!(itself(&backend, &hangs, &path), None);
        }
        assert!(start.elapsed() < Duration::from_secs(8), "it's asked once");
    }
}
