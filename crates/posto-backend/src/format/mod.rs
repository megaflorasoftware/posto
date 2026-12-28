//! Formatting what's saved the way the site formats its files.
//!
//! [`use_in`] says which sites that's for, and [`formatted`] is asked before a
//! file is written. The settings and the site's configuration are read each time,
//! so a change to either counts from the next save.
//!
//! A formatter never keeps a file from being saved. If it fails, takes too long or
//! does harm to the fields or to template tags, the file is written as it was given.

mod prettier;
mod tools;

pub use tools::{configured, usable, Formatter};

use crate::devserver::{kill_process_tree, own_process_group};
use crate::env::setup_path;
use crate::paths::PathExt as _;
use crate::{settings, Backend};
use posto_core::frontmatter::parse_entry;
use posto_core::project::data_document::data_document_format;
use posto_core::protect::{is_kept, Protected};
use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Mutex, PoisonError, RwLock};
use std::time::{Duration, Instant};
use tools::Setup;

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

/// `content` as the site has files at `path` formatted, if it does that and nothing
/// goes wrong. Blocks.
pub fn try_format(path: &str, content: &str) -> Option<String> {
    let (backend, root) = site_of(path)?;
    if content.trim().is_empty() || !settings::get_format_on_save(&backend) {
        return None;
    }
    let mut formatters = chosen(&backend, &root).into_iter();
    let formatter = formatters.find(|formatter| formatter.takes(path))?;
    let setup = Setup::find(&root, formatter);
    let format = |text: &str| run(&backend, &setup, path, text, SAVE_TIMEOUT);
    match format_with(&format, path, content) {
        Ok(formatted) => Some(formatted),
        Err(error) => {
            let label = formatter.label();
            eprintln!("{path} was saved without formatting it with {label}: {error}");
            None
        }
    }
}

/// The same, or `content` as it is. Blocks.
pub fn formatted(path: &str, content: String) -> String {
    try_format(path, &content).unwrap_or(content)
}

/// When formatting has to be done, for all of it.
static LIMIT: Mutex<Option<Instant>> = Mutex::new(None);

/// While this is there, formatters are stopped at the time it was made with.
pub struct Limit(());

impl Drop for Limit {
    fn drop(&mut self) {
        *LIMIT.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }
}

/// Stops formatters after `time`, those that are running included. For when something
/// can't wait longer, such as quitting.
pub fn limit(time: Duration) -> Limit {
    *LIMIT.lock().unwrap_or_else(PoisonError::into_inner) = Some(Instant::now() + time);
    Limit(())
}

/// The same for several files, by their paths. Blocks.
pub fn format_all(files: Vec<(String, String)>) -> Vec<String> {
    let next = AtomicUsize::new(0);
    let done: Vec<Mutex<String>> = files.iter().map(|_| Mutex::default()).collect();
    std::thread::scope(|scope| {
        for _ in 0..AT_ONCE.min(files.len()) {
            scope.spawn(|| loop {
                let at = next.fetch_add(1, Ordering::Relaxed);
                let Some((path, content)) = files.get(at) else {
                    return;
                };
                let text = formatted(path, content.clone());
                *done[at].lock().unwrap_or_else(PoisonError::into_inner) = text;
            });
        }
    });
    let text = |text: Mutex<String>| text.into_inner().unwrap_or_else(PoisonError::into_inner);
    done.into_iter().map(text).collect()
}

/// Gets the site's formatters ready, and says what's wrong if one can't run at all.
/// Blocks, and may download Prettier.
pub fn check(backend: &Backend, root: &str) -> Result<(), String> {
    if !settings::get_format_on_save(backend) {
        return Ok(());
    }
    let formatters = chosen(backend, root).into_iter();
    let results: Vec<_> = formatters
        .map(|formatter| check_one(backend, &Setup::find(root, formatter)))
        .collect();
    results.into_iter().collect()
}

fn check_one(backend: &Backend, setup: &Setup) -> Result<(), String> {
    let formatter = setup.formatter;
    if setup.program(backend).is_none() {
        // The preview offers to install the site's packages.
        if setup.is_dependency {
            return Ok(());
        }
        if formatter == Formatter::Prettier {
            prettier::install(backend)?;
        }
    }
    let label = formatter.label();
    if setup.program(backend).is_none() {
        let reason = match formatter {
            Formatter::Prettier => "it needs Node.js",
            _ => "it isn't installed",
        };
        return Err(format!("{label} can't format this site: {reason}"));
    }
    let (name, text) = match formatter {
        Formatter::Mdformat | Formatter::Rumdl => ("posto.md", "Posto\n"),
        Formatter::Taplo => ("posto.toml", "posto = 1\n"),
        _ => ("posto.json", "{}\n"),
    };
    let path = format!("{}/{name}", setup.folder.to_text());
    match (formatter, run(backend, setup, &path, text, CHECK_TIMEOUT)) {
        // Such as a plugin that isn't installed.
        (Formatter::Prettier, Err(error)) => {
            Err(format!("{label} can't format this site: {error}"))
        }
        // The others also fail for a kind of file they aren't set up for.
        _ => Ok(()),
    }
}

/// `content` formatted, without harm to its fields and to what isn't Markdown in it.
/// If the formatter does any, it gets the text again without what it doesn't know.
fn format_with(
    format: &dyn Fn(&str) -> Result<String, String>,
    path: &str,
    content: &str,
) -> Result<String, String> {
    let formatted = format(content)?;
    let keeps_fields = says_the_same(path, content, &formatted);
    let is_page = data_document_format(path).is_none();
    if keeps_fields && (!is_page || is_kept(content, &formatted)) {
        return Ok(formatted);
    }
    if !is_page {
        return Err("it would change what the file says".to_string());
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
    let formatted = match Protected::new(text) {
        Some(protected) => protected.restore(&format(&protected.text)?),
        None => Some(format(text)?),
    };
    let is_harmless =
        |formatted: &String| says_the_same(path, content, formatted) && is_kept(content, formatted);
    let formatted = formatted
        .map(|formatted| format!("{head}{formatted}"))
        .filter(is_harmless)
        .ok_or("it would change more than the layout")?;
    // It often does no harm to its own layout, which is then what it would leave as
    // it is, as when a site checks that its files are formatted.
    Ok(format(&formatted)
        .ok()
        .filter(is_harmless)
        .unwrap_or(formatted))
}

/// Whether the fields are the same in both.
fn says_the_same(path: &str, before: &str, after: &str) -> bool {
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
    timeout: Duration,
) -> Result<String, String> {
    let label = setup.formatter.label();
    let (program, first) = setup
        .program(backend)
        .ok_or_else(|| format!("{label} isn't installed"))?;
    // ESLint leaves out what isn't in its folder, which it knows without links.
    let folder = setup.folder.canonical();
    let folder = folder.unwrap_or_else(|_| setup.folder.clone());
    let path = match path.strip_prefix(&setup.folder.to_text()) {
        Some(rest) => format!("{}{rest}", folder.to_text()),
        None => path.to_string(),
    };
    let mut command = Command::new(program);
    command
        .args(first)
        .args(setup.formatter.arguments(&path))
        .current_dir(folder)
        .env("PATH", setup_path(backend))
        .env("NO_COLOR", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    own_process_group(&mut command);
    let mut child = command
        .spawn()
        .map_err(|error| format!("{label} couldn't be started: {error}"))?;
    let id = child.id();
    let input = child.stdin.take();
    let text = content.to_string();
    // It may start writing before it has read everything.
    std::thread::spawn(move || input.map(|mut input| input.write_all(text.as_bytes())));
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || sender.send(child.wait_with_output()));
    let timeout = Instant::now() + timeout;
    let output = loop {
        let limit = *LIMIT.lock().unwrap_or_else(PoisonError::into_inner);
        let end = limit.map_or(timeout, |limit| limit.min(timeout));
        let left = end.saturating_duration_since(Instant::now());
        // The limit can come while it runs.
        if let Ok(output) = receiver.recv_timeout(left.min(Duration::from_millis(50))) {
            break output.map_err(|error| format!("{label} failed: {error}"))?;
        }
        if left.is_zero() {
            kill_process_tree(id);
            return Err(format!("{label} took too long"));
        }
    };
    if setup.formatter == Formatter::Eslint {
        return eslint_output(&output.stdout, content).ok_or_else(|| first_line(&output.stderr));
    }
    if !output.status.success() {
        return Err(first_line(&output.stderr));
    }
    let formatted = String::from_utf8(output.stdout)
        .map_err(|_| format!("{label} returned something that isn't text"))?;
    if formatted.trim().is_empty() && !content.trim().is_empty() {
        return Err(format!("{label} returned nothing"));
    }
    Ok(formatted)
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
