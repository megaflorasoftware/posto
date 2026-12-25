//! How a site is served for its preview.

use crate::posto::config::{parse_posto_index, POSTO_INDEX_PATH};
use crate::project::adapter::ProjectAdapter;
use crate::project::package_json::PackageJson;
use crate::types::ProjectIo;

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
    /// and what to say then.
    pub packages: Option<(&'static str, &'static str)>,
}

impl Tool {
    /// What to tell the user if missing packages are why the server ended.
    pub fn lacks_packages(&self, output: &[String]) -> Option<String> {
        let (printed, told) = self.packages?;
        let lacks = output.iter().any(|line| line.contains(printed));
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

/// The options in `keep`, with their values, that a command line gives to one
/// of `programs`: ` --config=a.js`.
pub(crate) fn options_of(command: &str, programs: &[&str], keep: &[&str]) -> String {
    let mut options = String::new();
    let mut words = command
        .split_whitespace()
        .skip_while(|word| !programs.contains(word))
        .skip(1)
        .take_while(|word| !word.starts_with(['&', '|', ';']))
        .peekable();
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

/// The command that a site configures in `.posto/index.json`, or its `dev` or
/// `start` script.
pub(crate) fn site_command(root: &str, io: &dyn ProjectIo) -> Result<Option<String>, String> {
    let package = package_json(root, io)?;
    let script = package.as_ref().and_then(PackageJson::dev_script);
    Ok(configured_command(root, io)?.or_else(|| script.map(str::to_string)))
}

fn package_json(root: &str, io: &dyn ProjectIo) -> Result<Option<PackageJson>, String> {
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
