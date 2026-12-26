//! How a site is served for its preview.

use crate::posto::config::{parse_posto_index, POSTO_INDEX_PATH};
use crate::project::adapter::ProjectAdapter;
use crate::project::package_json::PackageJson;
use crate::types::ProjectIo;
use regex::Regex;
use std::sync::LazyLock;

/// Stands for the port to serve on in a command.
pub const PORT: &str = "{port}";
/// Stands for a second free port, for a server whose live reload has its own.
pub const RELOAD_PORT: &str = "{reload_port}";

/// A program that Posto can't install itself.
#[derive(Debug, PartialEq, Eq)]
pub struct Tool {
    /// As typed in a terminal.
    pub program: &'static str,
    pub label: &'static str,
    /// Makes it print its version.
    pub version_argument: &'static str,
    /// What to say when it's missing.
    pub missing: &'static str,
    /// What it prints when it's there but the site's packages for it aren't,
    /// any of these, and what to say then.
    pub packages: Option<(&'static [&'static str], &'static str)>,
}

impl Tool {
    /// What to tell the user if missing packages are why the server ended.
    pub fn lacks_packages(&self, output: &[String]) -> Option<String> {
        let (printed, told) = self.packages?;
        let says = |line: &String| printed.iter().any(|printed| line.contains(printed));
        let lacks = output.iter().any(says);
        lacks.then(|| told.to_string())
    }
}

/// A framework that refuses to serve a site twice, while the user may well be
/// running it in a terminal.
#[derive(Debug, PartialEq, Eq)]
pub struct SingleServer {
    pub label: &'static str,
    /// The program and what makes it serve.
    pub command: (&'static str, &'static str),
    /// Makes it run beside another.
    pub beside: &'static str,
    /// Makes it stop the other, which isn't Posto's to stop.
    pub instead: &'static str,
    /// What it prints when it refuses, with the other's address after `URL:`.
    pub refusal: &'static str,
    /// The versions that can run beside another.
    pub since: &'static str,
}

impl SingleServer {
    /// A site's script, so that it runs beside another server if the script
    /// ends by starting this one.
    fn beside_another(&self, script: &str) -> String {
        let last = script.rfind([';', '&', '|']).map_or(0, |end| end + 1);
        let (before, command) = script.split_at(last);
        let words: Vec<_> = command.split_whitespace().collect();
        let (program, serve) = self.command;
        let serves = words.windows(2).any(|words| {
            let name = words[0].rsplit('/').next();
            name == Some(program) && words[1] == serve
        });
        if !serves {
            return script.to_string();
        }
        let command = match words.contains(&self.instead) {
            true => command.replace(&format!(" {}", self.instead), ""),
            false => command.to_string(),
        };
        format!("{before}{command} {}", self.beside)
    }

    /// What to tell the user if that's why the server ended.
    pub fn refused(&self, output: &[String]) -> Option<String> {
        let mut lines = output.iter();
        lines.find(|line| line.contains(self.refusal))?;
        let address = lines.find_map(|line| line.trim().strip_prefix("URL:"));
        let at = address.map_or(String::new(), |url| format!(" at {}", url.trim()));
        let Self { label, since, .. } = self;
        Some(format!(
            "{label} is already serving this site{at}. Stop it where it was started, such as in \
             a terminal, then retry. With {label} {since} or later, both can run."
        ))
    }
}

/// Why a dev server ended, as it said last.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerFailure {
    /// For the user, with paths from the site's folder.
    pub message: String,
    /// The file it's about, relative to the site.
    pub file: Option<String>,
}

impl ServerFailure {
    /// The last error in what the server of the site at `root` printed.
    pub fn find(root: &str, output: &[String]) -> Option<Self> {
        static STYLE: LazyLock<Regex> =
            LazyLock::new(|| Regex::new("\u{1b}\\[[0-9;]*[A-Za-z]").expect("styles"));
        // `ERROR`, `[error]`, `Error:` or `YAMLException:`, after what a tool
        // starts its lines with.
        static ERROR: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(
                r"^\s*(?:[^|]{1,30}\|\s*)?(?:\[?(?:ERROR|error)\]?:?\s+|(?:\w+ )?\w*(?:Error|Exception):\s+)(.+)$",
            )
            .expect("errors")
        });
        let line = output.iter().rev().find_map(|line| {
            let line = STYLE.replace_all(line, "");
            let found = ERROR.captures(&line)?;
            Some(found[1].trim().to_string())
        })?;
        let prefix = format!("{}/", root.trim_end_matches('/'));
        // The last path is the closest to the cause.
        let Some(at) = line.rfind(&prefix) else {
            return Some(Self {
                message: line,
                file: None,
            });
        };
        static PLACE: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r#"^([^":]+?)((?::\d+)*)(?:[":)\s]|$)"#).expect("places"));
        let rest = &line[at + prefix.len()..];
        let quoted = line[..at].ends_with('"');
        let place = match quoted {
            true => rest.split('"').next().unwrap_or(rest),
            false => rest,
        };
        let found = PLACE.captures(place);
        let file = found.as_ref().map(|found| found[1].trim().to_string());
        let end = match (quoted, &found) {
            (true, _) => place.len(),
            (false, Some(found)) => found[1].len() + found[2].len(),
            (false, None) => rest.len(),
        };
        let reason = rest[end..].trim_start_matches(['"', ':', ')', ' ']);
        let message = match reason {
            "" => line.replace(&prefix, ""),
            reason => format!("{}: {reason}", rest[..end].trim()),
        };
        Some(Self { message, file })
    }
}

/// What a framework says about serving its sites.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FrameworkServer {
    /// For a site that has no command of its own.
    pub command: Option<String>,
    /// Without a command, the site's files are its pages.
    pub plain_files: bool,
    /// What the framework's command line needs, unless that's Node.
    pub tool: Option<&'static Tool>,
    pub single: Option<&'static SingleServer>,
    /// The path the site's pages are under: `/docs`, or nothing.
    pub base_path: String,
}

/// How to serve one site.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DevServer {
    command: Option<String>,
    /// It needs Node, and the site's packages if it has any.
    pub needs_node: bool,
    pub tool: Option<&'static Tool>,
    pub single: Option<&'static SingleServer>,
    pub base_path: String,
}

impl DevServer {
    /// `None` for a site to serve as the files it consists of.
    pub fn command(&self, port: u16, reload_port: u16) -> Option<String> {
        let command = self.command.as_ref()?;
        let command = command.replace(PORT, &port.to_string());
        Some(command.replace(RELOAD_PORT, &reload_port.to_string()))
    }
}

/// Whether a command line starts `program`, by itself or after another.
fn runs(command: &str, program: &str) -> bool {
    command
        .split(|char: char| char.is_whitespace() || ";&|()".contains(char))
        .any(|word| word == program)
}

/// The words of a command line, as they're written, by the commands in it.
fn commands_in(line: &str) -> Vec<Vec<&str>> {
    let mut commands = vec![Vec::new()];
    let (mut start, mut quote) = (None, None);
    for (at, char) in line.char_indices().chain([(line.len(), ' ')]) {
        let is_end = quote.is_none() && (char.is_whitespace() || "&|;".contains(char));
        if is_end || at == line.len() {
            let command = commands.last_mut().expect("there's one");
            command.extend(start.take().map(|start: usize| &line[start..at]));
            if "&|;".contains(char) {
                commands.push(Vec::new());
            }
            continue;
        }
        start = start.or(Some(at));
        match quote {
            Some(open) if open == char => quote = None,
            None if matches!(char, '"' | '\'') => quote = Some(char),
            _ => {}
        }
    }
    commands
}

/// Whether a word is one of `programs`, also at a path or with a version:
/// `node_modules/.bin/eleventy`, `@11ty/eleventy@3`.
fn is_program(word: &str, programs: &[&str]) -> bool {
    let word = word.trim_matches(['"', '\'']);
    let name = match word.rfind('@') {
        Some(at) if at > 0 && !word[at..].contains('/') => &word[..at],
        _ => word,
    };
    let is_at_path = |program: &&str| {
        let folder = name.strip_suffix(*program);
        folder.is_some_and(|folder| folder.is_empty() || folder.ends_with('/'))
    };
    programs.iter().any(is_at_path)
}

/// What a command line gives to one of `programs`, if it runs any.
pub(crate) fn arguments_of<'c>(command: &'c str, programs: &[&str]) -> Option<Vec<&'c str>> {
    commands_in(command).into_iter().find_map(|words| {
        let at = words.iter().position(|word| is_program(word, programs))?;
        // It's what these are for, and doesn't run.
        let before = at.checked_sub(1).map(|at| words[at]);
        let runs = !before.is_some_and(|word| ["cd", "install", "add", "i"].contains(&word));
        runs.then(|| words[at + 1..].to_vec())
    })
}

/// The options in `keep`, with their values, that a command line gives to one
/// of `programs`: ` --config=a.js`.
pub(crate) fn options_of(command: &str, programs: &[&str], keep: &[&str]) -> String {
    let mut options = String::new();
    let words = arguments_of(command, programs).unwrap_or_default();
    let mut words = words.into_iter().peekable();
    while let Some(word) = words.next() {
        let name = word.split('=').next().unwrap_or(word);
        if !keep.contains(&name) {
            continue;
        }
        options.push(' ');
        options.push_str(word);
        if name == word {
            options.extend(
                words
                    .next_if(|value| !value.starts_with('-'))
                    .map(|value| format!(" {value}")),
            );
        }
    }
    options
}

/// The value of an option, unless only a shell would know it.
pub(crate) fn option_value(arguments: &[&str], name: &str) -> Option<String> {
    let given = arguments.iter().enumerate().rev().find_map(|(at, word)| {
        let rest = word.strip_prefix(name)?;
        match rest.strip_prefix('=') {
            Some(value) => Some(value),
            None if rest.is_empty() => {
                let next = arguments.get(at + 1).copied();
                next.filter(|value| !value.starts_with('-'))
            }
            None => None,
        }
    })?;
    let value: String = given
        .chars()
        .filter(|char| !"\"'".contains(*char))
        .collect();
    (!value.contains(['$', '`'])).then_some(value)
}

/// The command that a site configures in `.posto/index.json`, or its `dev` or
/// `start` script.
pub(crate) fn site_command(root: &str, io: &dyn ProjectIo) -> Result<Option<String>, String> {
    let package = package_json(root, io)?;
    let script = package.as_ref().and_then(PackageJson::dev_script);
    Ok(configured_command(root, io)?.or_else(|| script.map(str::to_string)))
}

pub(crate) fn package_json(root: &str, io: &dyn ProjectIo) -> Result<Option<PackageJson>, String> {
    io.read_text_file_optional(&format!("{root}/package.json"))?
        .map(|source| PackageJson::parse(&source))
        .transpose()
}

fn configured_command(root: &str, io: &dyn ProjectIo) -> Result<Option<String>, String> {
    let index = io.read_text_file_optional(&format!("{root}/{POSTO_INDEX_PATH}"))?;
    Ok(index.and_then(|source| parse_posto_index(&source).dev_command))
}

/// The command from `.posto/index.json`, else the site's `dev` or `start`
/// script, else the framework's own.
pub fn dev_server(
    root: &str,
    adapter: &dyn ProjectAdapter,
    io: &dyn ProjectIo,
) -> Result<DevServer, String> {
    let package = package_json(root, io)?;
    let configured = configured_command(root, io)?;
    let script = package.as_ref().and_then(PackageJson::dev_script);
    let framework = adapter.dev_server(root, io)?;
    let is_script = configured.is_none() && script.is_some();
    let command = configured
        // Most dev servers take --port.
        .or_else(|| {
            let script = script?;
            let script = match framework.single {
                Some(single) => single.beside_another(script),
                None => script.to_string(),
            };
            Some(format!("{script} --port {PORT}"))
        })
        .or(framework.command);
    let Some(command) = command else {
        if !framework.plain_files {
            return Err(
                "Posto doesn't know how to preview this site. Add a \"dev\" script to \
                 package.json, or a \"dev\" command to .posto/index.json."
                    .into(),
            );
        }
        return Ok(DevServer {
            command: None,
            needs_node: false,
            tool: None,
            single: None,
            base_path: String::new(),
        });
    };
    let has_packages = package
        .as_ref()
        .is_some_and(|package| package.dependencies().next().is_some());
    let needs_node = is_script
        || has_packages
        || ["node", "npm", "npx", "pnpm", "yarn", "bun", "bunx"]
            .iter()
            .any(|program| runs(&command, program));
    let tool = framework.tool.filter(|tool| {
        // Such as `hugo-bin`, which is installed with the site's packages.
        let packaged = package.as_ref().is_some_and(|package| {
            package
                .dependencies()
                .any(|name| name.contains(tool.program))
        });
        runs(&command, tool.program) && !packaged
    });
    Ok(DevServer {
        command: Some(command),
        needs_node,
        tool,
        single: framework.single,
        base_path: framework.base_path,
    })
}
