//! How each framework serves and builds its sites, read from its config as
//! far as that can be done without running it.

use crate::jsext::js_pattern;
use crate::project::data_document::{data_document_format, parse_data_document};
use crate::project::detect::{marker_paths, ProjectEvidence};
use crate::project::dev_server::{FrameworkServer, SingleServer, Tool};
use crate::types::{PathKind, ProjectIo};
use regex::Regex;
use serde_json::Value;
use std::sync::LazyLock;

static ASTRO: SingleServer = SingleServer {
    label: "Astro",
    command: ("astro", "dev"),
    // Versions without it take no notice of it.
    beside: "--ignore-lock",
    instead: "--force",
    refusal: "Another astro dev server is already running",
    since: "7.1",
};

static HUGO: Tool = Tool {
    program: "hugo",
    label: "Hugo",
    // It has no --version.
    version_argument: "version",
    missing: "Not found. Install it as described at gohugo.io/installation \
              (on a Mac: brew install hugo), then retry.",
};

static BUNDLER: Tool = Tool {
    program: "bundle",
    label: "Ruby and Bundler",
    version_argument: "--version",
    missing: "Not found. Install Ruby as described at jekyllrb.com/docs/installation, \
              then retry.",
};

static JEKYLL: Tool = Tool {
    program: "jekyll",
    label: "Jekyll",
    version_argument: "--version",
    missing: "Not found. Install it as described at jekyllrb.com/docs/installation, \
              then retry.",
};

/// The value of `name: '…'` in a JavaScript config, when it's written out.
pub(crate) fn js_string_field(source: &str, name: &str) -> Option<String> {
    let pattern = js_pattern(&format!(
        r#"(?m)(?:^|[{{s}},{{(])({name}){{s}}*:{{s}}*(?:'([^'"`]+)'|"([^'"`]+)"|`([^'"`$]+)`)"#
    ));
    let field = Regex::new(&pattern).ok()?;
    let captures = field.captures_iter(source).find(|captures| {
        let start = captures.get(1).map_or(0, |name| name.start());
        let before = source[..start].rsplit('\n').next().unwrap_or_default();
        !["//", "*", "/*"]
            .iter()
            .any(|comment| before.trim_start().starts_with(comment))
    })?;
    (2..=4)
        .find_map(|group| captures.get(group))
        .map(|value| value.as_str().to_string())
}

fn read_first(
    root: &str,
    names: impl IntoIterator<Item = &'static str>,
    io: &dyn ProjectIo,
) -> Option<String> {
    names.into_iter().find_map(|name| {
        io.read_text_file_optional(&format!("{root}/{name}"))
            .ok()
            .flatten()
    })
}

/// A top-level setting in the first of these YAML, TOML or JSON files to have
/// it. Hugo's keys come in any case.
fn data_setting(
    root: &str,
    paths: impl IntoIterator<Item = String>,
    key: &str,
    io: &dyn ProjectIo,
) -> Option<Value> {
    paths.into_iter().find_map(|path| {
        let source = io
            .read_text_file_optional(&format!("{root}/{path}"))
            .ok()??;
        let parsed = parse_data_document(&source, data_document_format(&path)?);
        match parsed.current_value()? {
            Value::Object(settings) => settings
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(key))
                .map(|(_, value)| value.clone()),
            _ => None,
        }
    })
}

/// `/docs` for `docs/`, `/docs/` and `https://example.org/docs/`; nothing for
/// a site at the top.
fn base_path(value: Option<String>) -> String {
    let value = value.unwrap_or_default();
    let path = match value.split_once("//") {
        Some((_, address)) => address.split_once('/').map_or("", |(_, path)| path),
        None => &value,
    };
    let path = path.trim_matches('/');
    if path.is_empty() {
        String::new()
    } else {
        format!("/{path}")
    }
}

/// A configured output folder, relative to the site. One outside of the site,
/// or the site itself, is left to its default.
fn output_folder(configured: Option<String>, default: &str) -> String {
    configured
        .map(|path| {
            let path = path.trim_end_matches('/');
            path.strip_prefix("./").unwrap_or(path).to_string()
        })
        .filter(|path| {
            !path.starts_with('/') && !path.split('/').any(|part| matches!(part, "" | "." | ".."))
        })
        .unwrap_or_else(|| default.to_string())
}

fn with_output(folder: String, others: &[&str]) -> Vec<String> {
    let mut paths = vec![folder];
    paths.extend(others.iter().map(|path| path.to_string()));
    paths
}

fn astro_setting(root: &str, name: &str, io: &dyn ProjectIo) -> Option<String> {
    let source = read_first(root, marker_paths(ProjectEvidence::AstroConfig), io)?;
    js_string_field(&source, name)
}

pub(crate) fn astro_server(root: &str, io: &dyn ProjectIo) -> FrameworkServer {
    FrameworkServer {
        command: Some("npx astro dev --ignore-lock --port {port}".into()),
        plain_files: false,
        tool: None,
        single: Some(&ASTRO),
        base_path: base_path(astro_setting(root, "base", io)),
    }
}

pub(crate) fn astro_output(root: &str, io: &dyn ProjectIo) -> Vec<String> {
    vec![output_folder(astro_setting(root, "outDir", io), "dist")]
}

pub(crate) fn eleventy_server(root: &str, io: &dyn ProjectIo) -> FrameworkServer {
    let config = read_first(root, marker_paths(ProjectEvidence::EleventyConfig), io);
    let prefix = config.and_then(|source| js_string_field(&source, "pathPrefix"));
    FrameworkServer {
        command: Some("npx @11ty/eleventy --serve --port {port}".into()),
        plain_files: false,
        tool: None,
        single: None,
        base_path: base_path(prefix),
    }
}

pub(crate) fn eleventy_output(root: &str, io: &dyn ProjectIo) -> Vec<String> {
    static FOLDERS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\bdir\s*:\s*\{[^}]*\}").unwrap());
    static SETTER: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"setOutputDirectory\(\s*["'`]([^"'`$]+)["'`]"#).unwrap());
    let config = read_first(root, marker_paths(ProjectEvidence::EleventyConfig), io);
    let configured = config.and_then(|source| {
        let folders = FOLDERS.find(&source);
        folders
            .and_then(|folders| js_string_field(folders.as_str(), "output"))
            .or_else(|| Some(SETTER.captures(&source)?[1].to_string()))
    });
    with_output(output_folder(configured, "_site"), &[".cache"])
}

/// A site without a framework may be plain HTML.
pub(crate) fn plain_server(root: &str, io: &dyn ProjectIo) -> Result<FrameworkServer, String> {
    Ok(FrameworkServer {
        plain_files: io.path_exists(&format!("{root}/index.html"), Some(PathKind::File))?,
        ..FrameworkServer::default()
    })
}

/// What `hugo server` reads, the most specific first.
pub(crate) fn hugo_config(root: &str, key: &str, io: &dyn ProjectIo) -> Option<Value> {
    let files = ["config/development/", "config/_default/", ""]
        .iter()
        .flat_map(|folder| {
            ["hugo", "config"].iter().flat_map(move |name| {
                ["toml", "yaml", "yml", "json"]
                    .iter()
                    .map(move |extension| format!("{folder}{name}.{extension}"))
            })
        });
    data_setting(root, files, key, io)
}

fn text(value: Value) -> Option<String> {
    value.as_str().map(str::to_string)
}

fn hugo_setting(root: &str, key: &str, io: &dyn ProjectIo) -> Option<String> {
    hugo_config(root, key, io).and_then(text)
}

pub(crate) fn hugo_server(root: &str, io: &dyn ProjectIo) -> FrameworkServer {
    FrameworkServer {
        // From memory, or it would leave pages that link to localhost in
        // public/.
        command: Some(
            "hugo server --port {port} --renderToMemory --buildDrafts --buildFuture".into(),
        ),
        plain_files: false,
        tool: Some(&HUGO),
        single: None,
        base_path: base_path(hugo_setting(root, "baseURL", io)),
    }
}

pub(crate) fn hugo_output(root: &str, io: &dyn ProjectIo) -> Vec<String> {
    with_output(
        output_folder(hugo_setting(root, "publishDir", io), "public"),
        &["resources", ".hugo_build.lock"],
    )
}

fn jekyll_setting(root: &str, key: &str, io: &dyn ProjectIo) -> Option<String> {
    let files = marker_paths(ProjectEvidence::JekyllConfig).into_iter();
    data_setting(root, files.map(str::to_string), key, io).and_then(text)
}

pub(crate) fn jekyll_server(root: &str, io: &dyn ProjectIo) -> Result<FrameworkServer, String> {
    let bundled = io.path_exists(&format!("{root}/Gemfile"), None)?;
    let (runner, tool) = if bundled {
        ("bundle exec jekyll", &BUNDLER)
    } else {
        ("jekyll", &JEKYLL)
    };
    Ok(FrameworkServer {
        // Its live reload always takes the same port unless told otherwise,
        // and a second window's server would fail over that.
        command: Some(format!(
            "{runner} serve --port {{port}} --livereload --livereload-port {{reload_port}} \
             --drafts --future"
        )),
        plain_files: false,
        tool: Some(tool),
        single: None,
        base_path: base_path(jekyll_setting(root, "baseurl", io)),
    })
}

pub(crate) fn jekyll_output(root: &str, io: &dyn ProjectIo) -> Vec<String> {
    with_output(
        output_folder(jekyll_setting(root, "destination", io), "_site"),
        &[
            ".jekyll-cache",
            ".jekyll-metadata",
            ".sass-cache",
            "vendor/bundle",
        ],
    )
}
