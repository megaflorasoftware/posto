//! Formatting what's saved the way the site formats its files.
//!
//! [`use_in`] says which sites that's for, and [`formatted`] is asked before a
//! file is written. The settings and the site's configuration are read each time,
//! so a change to either counts from the next save.
//!
//! A formatter never keeps a file from being saved. If it fails, takes too long or
//! does harm to the fields or to template tags, the file is written as it was given.

mod kramdown;
mod prettier;
mod reading;
mod tools;
mod trust;

pub use tools::{configured, usable, Formatter};

use crate::devserver::{force_kill_process_tree, kill_process_tree, own_process_group};
use crate::env::setup_path;
use crate::paths::PathExt as _;
use crate::{settings, Backend};
use posto_core::document::DocumentFormat;
use posto_core::frontmatter::parse_entry;
use posto_core::project::data_document::data_document_format;
use posto_core::project::jekyll;
use posto_core::protect::{is_kept, Protected};
use reading::Dialect;
use std::cell::RefCell;
use std::ffi::OsString;
use std::fmt;
use std::io::{Read, Write as _};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{mpsc, Arc, Mutex, OnceLock, PoisonError, RwLock};
use std::time::{Duration, Instant};
use tools::{Program, Setup};

/// How long a save waits for the formatter.
const SAVE_TIMEOUT: Duration = Duration::from_secs(10);
/// The first run can have more to do: dprint downloads its plugins.
const CHECK_TIMEOUT: Duration = Duration::from_secs(60);
/// How many files are formatted at once, each by a process of its own.
const AT_ONCE: usize = 6;

struct Site {
    root: String,
    /// The same with its links resolved, as some paths have them.
    canonical: String,
    backend: Backend,
}

static SITES: RwLock<Vec<Site>> = RwLock::new(Vec::new());

/// Formats what's saved in the site at `root` from now on, if its settings say so.
pub fn use_in(backend: &Backend, root: &str) {
    let mut sites = SITES.write().unwrap_or_else(PoisonError::into_inner);
    sites.retain(|site| site.root != root);
    let canonical = Path::new(root).canonical();
    sites.push(Site {
        root: root.to_string(),
        canonical: canonical.map_or_else(|_| root.to_string(), |path| path.to_text()),
        backend: backend.clone(),
    });
}

/// The innermost site that a file is in.
fn site_of(path: &str) -> Option<(Backend, String)> {
    let sites = SITES.read().unwrap_or_else(PoisonError::into_inner);
    let is_in = |root: &str| {
        path.strip_prefix(root)
            .is_some_and(|rest| rest.starts_with('/'))
    };
    sites
        .iter()
        .filter(|site| is_in(&site.root) || is_in(&site.canonical))
        .max_by_key(|site| site.root.len())
        .map(|site| (site.backend.clone(), site.root.clone()))
}

/// The formatters to use for a site: the one chosen for it, or else those it's set up
/// for.
fn chosen(backend: &Backend, root: &str) -> Vec<Formatter> {
    match settings::get_formatter(backend, root) {
        Some(formatter) => vec![formatter],
        None => configured(root),
    }
}

/// Why a file wasn't formatted.
#[derive(Debug, PartialEq)]
enum Failure {
    TooLong,
    /// It does harm to the file.
    Harm(&'static str),
    Other(String),
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::TooLong => "it took too long",
            Self::Harm(what) => what,
            Self::Other(why) => why,
        })
    }
}

impl From<String> for Failure {
    fn from(why: String) -> Self {
        Self::Other(why)
    }
}

/// Until when a file that's saved now can be formatted.
pub fn deadline() -> Instant {
    Instant::now() + SAVE_TIMEOUT
}

/// `content` as the site has files at `path` formatted, if it does that and nothing
/// goes wrong until `deadline`. Blocks.
pub fn try_format(path: &str, content: &str, deadline: Instant) -> Option<String> {
    try_formatters(path, content, deadline).unwrap_or_default()
}

/// The same. Fails if it took too long.
fn try_formatters(path: &str, content: &str, deadline: Instant) -> Result<Option<String>, Failure> {
    let Some((backend, root)) = site_of(path) else {
        return Ok(None);
    };
    if content.trim().is_empty() || !settings::get_format_on_save(&backend) {
        return Ok(None);
    }
    if time_left(deadline).is_zero() {
        return Err(Failure::TooLong);
    }
    if content.len() > LONGEST && data_document_format(path).is_none() {
        return Ok(None);
    }
    for formatter in chosen(&backend, &root) {
        let setup = Setup::find(&root, formatter);
        if !setup.takes(path) {
            continue;
        }
        let work = {
            let (backend, path, content) = (backend.clone(), path.to_string(), content.to_string());
            move || {
                let format = |text: &str| run(&backend, &setup, &path, text, deadline);
                format_with(&format, &path, &content)
            }
        };
        match checked(deadline, work) {
            Ok(formatted) => return Ok(Some(formatted)),
            Err(failure) => {
                let label = formatter.label();
                eprintln!("{path} was saved without formatting it with {label}: {failure}");
                match failure {
                    Failure::TooLong => return Err(failure),
                    Failure::Harm(_) => return Ok(None),
                    // One that's turned off for these files, say.
                    Failure::Other(_) => {}
                }
            }
        }
    }
    Ok(None)
}

/// How long someone waits for formatters, which can get shorter while they run: when a
/// window or the app closes, there's no time left.
#[derive(Default)]
pub struct Patience(Mutex<Option<Instant>>);

thread_local! {
    /// Whose files are being saved on this thread.
    static PATIENCE: RefCell<Option<Arc<Patience>>> = const { RefCell::new(None) };
}

impl Patience {
    /// Formatters have to be done by then, those that are running included.
    pub fn ends_at(&self, end: Instant) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(end);
    }

    /// Runs work that saves files, with this patience for all of it.
    pub fn during<T>(self: &Arc<Self>, work: impl FnOnce() -> T) -> T {
        with_patience(Some(self.clone()), work)
    }

    fn end(&self) -> Option<Instant> {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn with_patience<T>(patience: Option<Arc<Patience>>, work: impl FnOnce() -> T) -> T {
    /// Back to what it was, also after a panic.
    struct Before(Option<Arc<Patience>>);
    impl Drop for Before {
        fn drop(&mut self) {
            PATIENCE.set(self.0.take());
        }
    }
    let _before = Before(PATIENCE.replace(patience));
    work()
}

fn patience() -> Option<Arc<Patience>> {
    PATIENCE.with_borrow(Clone::clone)
}

/// When formatting has to be done for the app to quit: soon, for all windows together.
pub fn end_of_quitting() -> Instant {
    static END: OnceLock<Instant> = OnceLock::new();
    *END.get_or_init(end_of_closing)
}

/// The same for a window that closes.
pub fn end_of_closing() -> Instant {
    Instant::now() + Duration::from_secs(2)
}

/// Several files formatted, by their paths, or as they are. Blocks.
pub fn format_all(files: Vec<(String, String)>) -> Vec<String> {
    let next = AtomicUsize::new(0);
    // Once is enough to wait for one that hangs.
    let hangs = AtomicBool::new(false);
    let patience = patience();
    let done: Vec<Mutex<Option<String>>> = files.iter().map(|_| Mutex::default()).collect();
    std::thread::scope(|scope| {
        for _ in 0..AT_ONCE.min(files.len()) {
            scope.spawn(|| {
                with_patience(patience.clone(), || loop {
                    let at = next.fetch_add(1, Ordering::Relaxed);
                    let file = files.get(at).filter(|_| !hangs.load(Ordering::Relaxed));
                    let Some((path, content)) = file else {
                        return;
                    };
                    match try_formatters(path, content, deadline()) {
                        Ok(text) => *done[at].lock().unwrap_or_else(PoisonError::into_inner) = text,
                        Err(_) => hangs.store(true, Ordering::Relaxed),
                    }
                })
            });
        }
    });
    let done = done.into_iter();
    let done = done.map(|text| text.into_inner().unwrap_or_else(PoisonError::into_inner));
    let files = files.into_iter().map(|(_, content)| content);
    let all = done.zip(files);
    all.map(|(text, content)| text.unwrap_or(content)).collect()
}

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
    if !settings::get_format_on_save(backend) {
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

/// The longest page that's formatted, in bytes. Comparing one that's four times as long can
/// take half a minute, and few are half of it.
const LONGEST: usize = 100_000;

/// Runs what compares pages, which must never keep one from being saved. The parser stops
/// the app for a few pages it can't read, very deep ones need room, and some take longer
/// than anyone waits. Those are left to end by themselves.
fn checked<T: Send + 'static>(
    deadline: Instant,
    work: impl FnOnce() -> Result<T, Failure> + Send + 'static,
) -> Result<T, Failure> {
    const STACK: usize = 64 << 20;
    const STEP: Duration = Duration::from_millis(20);
    let unknown = Failure::Harm("what it would change can't be told");
    let (sender, receiver) = mpsc::channel();
    let patience = patience();
    let thread = std::thread::Builder::new().stack_size(STACK);
    let started = thread.spawn(move || drop(sender.send(with_patience(patience, work))));
    if started.is_err() {
        return Err(unknown);
    }
    loop {
        match receiver.recv_timeout(STEP) {
            Ok(result) => return result,
            Err(RecvTimeoutError::Disconnected) => return Err(unknown),
            // The formatter itself gets a moment to be stopped.
            Err(RecvTimeoutError::Timeout) if time_left(deadline).is_zero() => {
                let last = receiver.recv_timeout(STEP * 5);
                return last.unwrap_or(Err(Failure::TooLong));
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

/// Whether the file at `path` says the same in both. Blocks.
pub fn reads_the_same(path: &str, before: &str, after: &str) -> bool {
    let is_page = data_document_format(path).is_none();
    if is_page && before.len().max(after.len()) > LONGEST {
        return false;
    }
    let texts = [path, before, after].map(str::to_string);
    let is_same = checked(deadline(), move || {
        let [path, before, after] = &texts;
        let is_same = says_the_same(path, before, after);
        Ok(is_same && (!is_page || is_the_same_page(path, before, after)))
    });
    is_same.unwrap_or(false)
}

/// `content` formatted, without harm to its fields and to what isn't Markdown in it.
/// If the formatter does any, it gets the text again without what it doesn't know.
fn format_with(
    format: &dyn Fn(&str) -> Result<String, Failure>,
    path: &str,
    content: &str,
) -> Result<String, Failure> {
    let formatted = format(content)?;
    let keeps_fields = says_the_same(path, content, &formatted);
    let is_page = data_document_format(path).is_none();
    let is_harmless = |formatted: &String| {
        says_the_same(path, content, formatted)
            && (!is_page || is_the_same_page(path, content, formatted))
    };
    if is_harmless(&formatted) {
        return Ok(formatted);
    }
    if !is_page {
        return Err(Failure::Harm("it would change what the file says"));
    }
    // Biome and a plain mdformat take frontmatter for Markdown.
    let body = parse_entry(path, content).body;
    let (head, text) = match content.strip_suffix(&body).filter(|_| !keeps_fields) {
        Some(head) => {
            let start = body.len() - body.trim_start_matches(['\r', '\n']).len();
            (&content[..head.len() + start], &body[start..])
        }
        None => ("", content),
    };
    if text.trim().is_empty() {
        return Ok(content.to_string());
    }
    let formatted = match Protected::new(text, is_mdx(path)) {
        Some(protected) => protected.restore(&format(&protected.text)?),
        None => Some(format(text)?),
    };
    let formatted = formatted
        .map(|formatted| format!("{head}{formatted}"))
        .filter(is_harmless)
        .ok_or(Failure::Harm("it would change more than the layout"))?;
    // It often does no harm to its own layout, which is then what it would leave as
    // it is, as when a site checks that its files are formatted.
    Ok(format(&formatted)
        .ok()
        .filter(is_harmless)
        .unwrap_or(formatted))
}

fn is_mdx(path: &str) -> bool {
    path.to_ascii_lowercase().ends_with(".mdx")
}

/// Whether the text is the same in both, and everything in it that isn't Markdown.
fn is_the_same_page(path: &str, before: &str, after: &str) -> bool {
    let [was, is] = [before, after].map(|text| parse_entry(path, text).body);
    let has = |name: &str| {
        let mut folders = Path::new(path).ancestors().skip(1);
        folders.any(|folder| folder.join(name).exists())
    };
    let nuxt = ["nuxt.config.ts", "nuxt.config.js", "nuxt.config.mjs"];
    let dialect = Dialect {
        is_mdx: is_mdx(path),
        is_mdc: nuxt.into_iter().any(has),
        is_kramdown: jekyll::CONFIGS.into_iter().any(has),
    };
    is_kept(&was, &is) && reading::is_same(&was, &is, dialect)
}

/// Whether the fields are the same in both, with their comments.
fn says_the_same(path: &str, before: &str, after: &str) -> bool {
    let words = |text: &str| -> Vec<char> {
        let body = parse_entry(path, text).body;
        let fields = text.strip_suffix(body.as_str()).unwrap_or(text);
        fields.chars().filter(|ch| ch.is_alphabetic()).collect()
    };
    if words(before) != words(after) {
        return false;
    }
    // Only the first of several documents in a file is read.
    let is_yaml = data_document_format(path) == Some(DocumentFormat::Yaml);
    if is_yaml && before.lines().skip(1).any(|line| line.starts_with("---")) {
        return before == after;
    }
    let [before, after] = [before, after].map(|text| parse_entry(path, text));
    before.error == after.error
        && before.had_frontmatter == after.had_frontmatter
        && before.doc.error().is_none() == after.doc.error().is_none()
        && before.doc.to_value() == after.doc.to_value()
}

/// Has the formatter read `content` as the file at `path`. Blocks.
fn run(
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

/// Until `deadline`, or until nobody waits any more.
fn time_left(deadline: Instant) -> Duration {
    let end = patience().and_then(|patience| patience.end());
    let end = end.map_or(deadline, |end| end.min(deadline));
    end.saturating_duration_since(Instant::now())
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
fn eslint_output(output: &[u8], content: &str) -> Option<String> {
    let files: Vec<serde_json::Value> = serde_json::from_slice(output).ok()?;
    let fixed = files.first().and_then(|file| file["output"].as_str());
    Some(fixed.unwrap_or(content).to_string())
}

#[cfg(test)]
mod tests;
