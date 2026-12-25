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
}

/// What a framework says about serving its sites.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FrameworkServer {
    /// For a site that has no command of its own.
    pub command: Option<String>,
    /// What the framework's command line needs, unless that's Node.
    pub tool: Option<&'static Tool>,
    /// The path the site's pages are under: `/docs`, or nothing.
    pub base_path: String,
}

/// How to serve one site.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DevServer {
    command: String,
    /// It needs Node, and the site's packages if it has any.
    pub needs_node: bool,
    pub tool: Option<&'static Tool>,
    pub base_path: String,
}

impl DevServer {
    pub fn command(&self, port: u16, reload_port: u16) -> String {
        self.command
            .replace(PORT, &port.to_string())
            .replace(RELOAD_PORT, &reload_port.to_string())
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
        .or_else(|| script.map(|script| format!("{script} --port {PORT}")))
        .or(framework.command)
        .ok_or(
            "Posto doesn't know how to preview this site. Add a \"dev\" script to package.json, \
             or a \"dev\" command to .posto/index.json.",
        )?;
    let has_packages = package
        .as_ref()
        .is_some_and(|package| package.dependencies().next().is_some());
    let needs_node = is_script
        || has_packages
        || ["node", "npm", "npx", "pnpm", "yarn"]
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
        command,
        needs_node,
        tool,
        base_path: framework.base_path,
    })
}
