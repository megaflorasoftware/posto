//! How each framework serves and builds its sites, read from its config as
//! far as that can be done without running it.

use crate::astro::config_source::ASTRO_CONFIGS;
use crate::project::data_document::{data_document_format, parse_data_document};
use crate::project::detect::{marker_paths, ProjectEvidence};
use crate::project::dev_server::{FrameworkServer, SingleServer, Tool};
use crate::project::js_config::JsConfig;
use crate::types::{PathKind, ProjectIo};
use serde_json::{Map, Value};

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
    packages: None,
};

static BUNDLER: Tool = Tool {
    program: "bundle",
    label: "Ruby and Bundler",
    version_argument: "--version",
    missing: "Not found. Install Ruby as described at jekyllrb.com/docs/installation, \
              then retry.",
    // In all of its messages about gems that aren't installed.
    packages: Some((
        "`bundle install`",
        "This site's gems aren't installed. Run \"bundle install\" in the site's folder, \
         then retry.",
    )),
};

static JEKYLL: Tool = Tool {
    program: "jekyll",
    label: "Jekyll",
    version_argument: "--version",
    missing: "Not found. Install it as described at jekyllrb.com/docs/installation, \
              then retry.",
    packages: None,
};

/// The settings in the first of these YAML, TOML or JSON files for which
/// `found` has something.
pub(crate) fn data_setting<T>(
    root: &str,
    paths: impl IntoIterator<Item = String>,
    io: &dyn ProjectIo,
    found: impl Fn(&Map<String, Value>) -> Option<T>,
) -> Option<T> {
    paths.into_iter().find_map(|path| {
        let source = io
            .read_text_file_optional(&format!("{root}/{path}"))
            .ok()??;
        let parsed = parse_data_document(&source, data_document_format(&path)?);
        match parsed.current_value()? {
            Value::Object(settings) => found(&settings),
            _ => None,
        }
    })
}

/// A top-level setting. Hugo's keys come in any case.
pub(crate) fn value_of<'a>(settings: &'a Map<String, Value>, key: &str) -> Option<&'a Value> {
    let mut settings = settings.iter();
    let (_, value) = settings.find(|(name, _)| name.eq_ignore_ascii_case(key))?;
    Some(value)
}

fn text_of(settings: &Map<String, Value>, key: &str) -> Option<String> {
    value_of(settings, key)?.as_str().map(str::to_string)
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

/// A configured folder, relative to the site. One outside of the site, or the
/// site itself, is left to its default.
pub(crate) fn folder_or(configured: Option<String>, default: &str) -> String {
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

pub(crate) fn astro_config(root: &str, io: &dyn ProjectIo) -> JsConfig {
    JsConfig::read(root, ASTRO_CONFIGS, io)
}

pub(crate) fn astro_server(root: &str, io: &dyn ProjectIo) -> FrameworkServer {
    FrameworkServer {
        command: Some("npx astro dev --ignore-lock --port {port}".into()),
        plain_files: false,
        tool: None,
        single: Some(&ASTRO),
        base_path: base_path(astro_config(root, io).text(&["base"])),
    }
}

pub(crate) fn astro_output(root: &str, io: &dyn ProjectIo) -> Vec<String> {
    vec![folder_or(astro_config(root, io).text(&["outDir"]), "dist")]
}

pub(crate) fn eleventy_config(root: &str, io: &dyn ProjectIo) -> JsConfig {
    JsConfig::read(root, marker_paths(ProjectEvidence::EleventyConfig), io)
}

pub(crate) fn eleventy_server(root: &str, io: &dyn ProjectIo) -> FrameworkServer {
    FrameworkServer {
        command: Some("npx @11ty/eleventy --serve --port {port}".into()),
        plain_files: false,
        tool: None,
        single: None,
        base_path: base_path(eleventy_config(root, io).text(&["pathPrefix"])),
    }
}

/// The folder of the site's templates; empty for all of the site.
pub(crate) fn eleventy_input(root: &str, io: &dyn ProjectIo) -> String {
    let config = eleventy_config(root, io);
    let configured = config.text(&["dir", "input"]);
    folder_or(configured.or_else(|| config.given("setInputDirectory")), "")
}

pub(crate) fn eleventy_output(root: &str, io: &dyn ProjectIo) -> Vec<String> {
    let config = eleventy_config(root, io);
    let configured = config.text(&["dir", "output"]);
    let configured = configured.or_else(|| config.given("setOutputDirectory"));
    with_output(folder_or(configured, "_site"), &[".cache"])
}

/// A site without a framework may be plain HTML.
pub(crate) fn plain_server(root: &str, io: &dyn ProjectIo) -> Result<FrameworkServer, String> {
    Ok(FrameworkServer {
        plain_files: io.path_exists(&format!("{root}/index.html"), Some(PathKind::File))?,
        ..FrameworkServer::default()
    })
}

/// What Hugo reads in an environment, the most specific first.
fn hugo_files(environment: &str) -> impl Iterator<Item = String> {
    let folders = [
        format!("config/{environment}/"),
        "config/_default/".into(),
        String::new(),
    ];
    folders.into_iter().flat_map(|folder| {
        ["hugo", "config"].into_iter().flat_map(move |name| {
            let folder = folder.clone();
            ["toml", "yaml", "yml", "json"]
                .iter()
                .map(move |extension| format!("{folder}{name}.{extension}"))
        })
    })
}

/// A setting as `hugo server` has it.
pub(crate) fn hugo_value(root: &str, key: &str, io: &dyn ProjectIo) -> Option<Value> {
    data_setting(root, hugo_files("development"), io, |settings| {
        value_of(settings, key).cloned()
    })
}

pub(crate) fn hugo_setting(root: &str, key: &str, io: &dyn ProjectIo) -> Option<String> {
    data_setting(root, hugo_files("development"), io, |settings| {
        text_of(settings, key)
    })
}

/// Where the site is once it's built.
pub(crate) fn hugo_address(root: &str, io: &dyn ProjectIo) -> Option<String> {
    data_setting(root, hugo_files("production"), io, |settings| {
        text_of(settings, "baseURL")
    })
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
        folder_or(hugo_setting(root, "publishDir", io), "public"),
        &["resources", ".hugo_build.lock"],
    )
}

pub(crate) fn jekyll_config(root: &str, io: &dyn ProjectIo) -> Option<Map<String, Value>> {
    let files = marker_paths(ProjectEvidence::JekyllConfig).into_iter();
    data_setting(root, files.map(str::to_string), io, |settings| {
        Some(settings.clone())
    })
}

pub(crate) fn jekyll_setting(root: &str, key: &str, io: &dyn ProjectIo) -> Option<String> {
    text_of(&jekyll_config(root, io)?, key)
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
        folder_or(jekyll_setting(root, "destination", io), "_site"),
        &[
            ".jekyll-cache",
            ".jekyll-metadata",
            ".sass-cache",
            "vendor/bundle",
        ],
    )
}
