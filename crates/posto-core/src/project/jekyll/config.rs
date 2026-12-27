//! What a Jekyll site's `_config.yml` says: where things are, the part that
//! each file has, and how the site is served.

use crate::js::glob_match;
use crate::paths::{joined, literal, name_of};
use crate::project::dev_server::{FrameworkServer, Tool};
use crate::project::layout::{SiteLayout, StaticFolder};
use crate::project::settings::{base_path, data_setting, folder_or, text_of, with_output};
use crate::types::ProjectIo;
use chrono::{DateTime, FixedOffset, Local, Offset, Utc};
use jiff::{tz::TimeZone, Timestamp};
use serde_json::{Map, Value};

/// What the config can be called, in the order Jekyll looks for them.
pub(crate) const CONFIGS: [&str; 3] = ["_config.yml", "_config.yaml", "_config.toml"];

pub(crate) type Fields = Map<String, Value>;

/// Which files are Markdown, unless `markdown_ext` says so.
const MARKDOWN: &str = "markdown,mkdown,mkdn,mkd,md";

/// What Jekyll never reads, whatever the site excludes.
const EXCLUDED: [&str; 9] = [
    ".sass-cache",
    ".jekyll-cache",
    "gemfiles",
    "Gemfile",
    "node_modules",
    "vendor/bundle/",
    "vendor/cache/",
    "vendor/gems/",
    "vendor/ruby/",
];

/// What GitHub Pages' plugin leaves alone, though it makes pages of other
/// Markdown files without front matter.
const NOT_PAGES: [&str; 8] = [
    "LICENSE",
    "LICENCE",
    "COPYING",
    "CODE_OF_CONDUCT",
    "CONTRIBUTING",
    "ISSUE_TEMPLATE",
    "PULL_REQUEST_TEMPLATE",
    "README",
];

/// The part a file has in a site.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Part<'a> {
    Page,
    /// In this folder: `_posts`, or `travel/_posts` for a category.
    Post(&'a str),
    Draft(&'a str),
    /// An entry of a collection from `_config.yml`.
    Entry(&'a str),
}

/// What `_config.yml` says.
pub(crate) struct JekyllSite {
    pub settings: Fields,
    /// GitHub builds the site, with plugins that aren't in its config.
    pub on_github: bool,
}

impl JekyllSite {
    pub fn read(root: &str, io: &dyn ProjectIo) -> Self {
        let gemfile = io.read_text_file_optional(&format!("{root}/Gemfile"));
        Self {
            settings: jekyll_config(root, io).unwrap_or_default(),
            on_github: match gemfile {
                Ok(Some(gems)) => gems.contains("github-pages"),
                Ok(None) => true,
                Err(_) => false,
            },
        }
    }

    pub fn text(&self, name: &str) -> Option<&str> {
        self.settings.get(name)?.as_str()
    }

    pub fn folder(&self, name: &str, default: &str) -> String {
        folder_or(self.text(name).map(str::to_string), default)
    }

    pub fn texts(&self, name: &str) -> impl Iterator<Item = &str> {
        let listed = match self.settings.get(name) {
            Some(Value::Array(items)) => items.as_slice(),
            Some(item) => std::slice::from_ref(item),
            None => &[],
        };
        listed.iter().filter_map(Value::as_str)
    }

    /// The types of Markdown files.
    pub fn markdown(&self) -> impl Iterator<Item = &str> {
        let own = self.text("markdown_ext").unwrap_or(MARKDOWN);
        own.split(',').map(str::trim)
    }

    pub fn is_markdown(&self, extension: &str) -> bool {
        self.markdown().any(|known| known == extension)
    }

    /// The types of files that can be pages.
    pub fn extensions(&self) -> Vec<&str> {
        self.markdown().chain(["html", "htm"]).collect()
    }

    /// The folder that the collections' folders are in; mostly the site's.
    pub fn collections_folder(&self) -> &str {
        self.text("collections_dir")
            .unwrap_or_default()
            .trim_matches('/')
    }

    /// A path from the folder that the collections are in.
    pub fn in_collections<'p>(&self, path: &'p str) -> Option<&'p str> {
        match self.collections_folder() {
            "" => Some(path),
            folder => path.strip_prefix(folder)?.strip_prefix('/'),
        }
    }

    /// The collections in the config, with their settings, in its order.
    pub fn collections(&self) -> Vec<(&str, Fields)> {
        match self.settings.get("collections") {
            Some(Value::Object(collections)) => collections
                .iter()
                .map(|(name, settings)| {
                    let settings = settings.as_object().cloned();
                    (name.as_str(), settings.unwrap_or_default())
                })
                .collect(),
            Some(Value::Array(names)) => names
                .iter()
                .filter_map(|name| Some((name.as_str()?, Fields::new())))
                .collect(),
            _ => Vec::new(),
        }
    }

    /// A time by the site's clock, which its `timezone` sets, or else this
    /// computer's.
    pub fn local(&self, time: DateTime<Utc>) -> DateTime<FixedOffset> {
        let Some(name) = self.text("timezone").filter(|name| !name.is_empty()) else {
            return time.with_timezone(&Local).fixed_offset();
        };
        // The system takes a name it doesn't know for UTC.
        let zone = TimeZone::get(name).or_else(|_| TimeZone::posix(name));
        let zone = zone.unwrap_or(TimeZone::UTC);
        let offset = Timestamp::from_second(time.timestamp()).map(|time| zone.to_offset(time));
        let seconds = offset.map_or(0, |offset| offset.seconds());
        let offset = FixedOffset::east_opt(seconds).unwrap_or(Utc.fix());
        time.with_timezone(&offset)
    }

    fn is_included(&self, path: &str) -> bool {
        self.texts("include")
            .any(|pattern| is_named_by(pattern, path) || is_named_by(pattern, name_of(path)))
    }

    /// The part the file at `path` has. `None` when Jekyll doesn't read it.
    pub fn part<'p>(&self, path: &'p str) -> Option<Part<'p>> {
        let ends = path.match_indices('/').map(|(end, _)| end);
        let parents: Vec<&str> = ends.map(|end| &path[..end]).collect();
        let excluded = self.texts("exclude").chain(EXCLUDED).any(|pattern| {
            let mut all = parents.iter().chain([&path]);
            all.any(|path| is_named_by(pattern, path)) || path.starts_with(pattern)
        });
        if excluded && !self.is_included(path) {
            return None;
        }
        for folder in &parents {
            let name = name_of(folder);
            if !name.starts_with(['_', '.', '#', '~']) {
                continue;
            }
            // Only posts can be in a folder of their category.
            let from_collections = self.in_collections(folder);
            match name {
                "_posts" if from_collections.is_some() => return Some(Part::Post(folder)),
                "_drafts" if from_collections.is_some() => return Some(Part::Draft(folder)),
                _ => {}
            }
            let is_collection = from_collections == Some(name)
                && self
                    .collections()
                    .iter()
                    .any(|(known, _)| *known == &name[1..]);
            if is_collection {
                return Some(Part::Entry(&name[1..]));
            }
            if !self.is_included(folder) {
                return None;
            }
        }
        let special = name_of(path).starts_with(['_', '.', '#', '~']);
        (!special || self.is_included(path)).then_some(Part::Page)
    }

    /// [`JekyllSite::part`] of a path from the site's folder, where that isn't
    /// the one Jekyll reads.
    pub fn part_in_site<'p>(&self, path: &'p str) -> Option<Part<'p>> {
        let inside = match self.folder("source", "").as_str() {
            "" => path,
            source => path.strip_prefix(source)?.strip_prefix('/')?,
        };
        self.part(inside)
    }

    /// Whether a file without front matter becomes a page all the same.
    pub fn is_bare_page(&self, path: &str) -> bool {
        let (name, extension) = name_of(path).rsplit_once('.').unwrap_or((path, ""));
        self.on_github
            && self.is_markdown(extension)
            && !NOT_PAGES
                .iter()
                .any(|known| known.eq_ignore_ascii_case(name))
    }

    /// The defaults for the files of a type (`posts`, `pages` or another
    /// collection's name), with the folder or glob they're for. Each replaces
    /// what the ones before it say.
    pub fn defaults(&self, kind: &str) -> Vec<(String, &Fields)> {
        let sets = self.settings.get("defaults").and_then(Value::as_array);
        let mut sets: Vec<(usize, bool, String, &Fields)> = sets
            .into_iter()
            .flatten()
            .filter_map(|set| {
                let of_scope = |name: &str| set.get("scope")?.get(name)?.as_str();
                // Also `post`, as it used to be.
                let applies = of_scope("type").is_none_or(|scope| {
                    scope == kind || (kind.strip_suffix('s') == Some(scope) && is_built_in(kind))
                });
                let path = of_scope("path").unwrap_or_default();
                let path = path.trim_start_matches('/');
                let length = path.len();
                // It's what a path starts with: `pro` is also for `projects.md`.
                let path = match path {
                    "" => String::new(),
                    path if path.contains('*') => path.trim_end_matches('/').to_string(),
                    path => match path.strip_suffix('/') {
                        Some(folder) => folder.to_string(),
                        None => format!("{}*", literal(path)),
                    },
                };
                // Entries go by their path from the collections' folder.
                let path = match kind {
                    "pages" => path,
                    _ => {
                        let inner = self.in_collections(&path).unwrap_or(&path);
                        joined(self.collections_folder(), inner)
                    }
                };
                let values = set.get("values")?.as_object()?;
                applies.then_some((length, of_scope("type").is_some(), path, values))
            })
            .collect();
        sets.sort_by_key(|(length, typed, ..)| (*length, *typed));
        sets.into_iter()
            .map(|(_, _, path, values)| (path, values))
            .collect()
    }
}

fn is_built_in(kind: &str) -> bool {
    matches!(kind, "posts" | "pages")
}

/// Whether a pattern of `include` or `exclude` is for this file or folder.
fn is_named_by(pattern: &str, path: &str) -> bool {
    let pattern = pattern.trim_start_matches('/');
    if pattern.contains(['*', '?', '[']) {
        // Its `*` takes slashes too.
        return glob_match(pattern, path) || glob_match(pattern, name_of(path));
    }
    pattern.trim_end_matches('/') == path
}

static BUNDLER: Tool = Tool {
    program: "bundle",
    label: "Ruby and Bundler",
    version_argument: "--version",
    missing: "Not found. Install Ruby as described at jekyllrb.com/docs/installation, \
              then retry.",
    // The first is in all of its messages about gems that aren't installed. When
    // Jekyll itself is elsewhere, it only gives the error.
    packages: Some((
        &["`bundle install`", "Bundler::GemNotFound"],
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

pub(crate) fn jekyll_config(root: &str, io: &dyn ProjectIo) -> Option<Map<String, Value>> {
    data_setting(root, CONFIGS.map(str::to_string), io, |settings| {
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

/// Jekyll serves the site's folder, but for what it keeps to itself.
pub(crate) fn jekyll_layout(root: &str, io: &dyn ProjectIo, output: &[String]) -> SiteLayout {
    let config = jekyll_config(root, io).unwrap_or_default();
    let source = config.get("source").and_then(Value::as_str);
    let excluded = config.get("exclude").and_then(Value::as_array);
    let excluded = excluded.into_iter().flatten();
    let except = excluded
        .filter_map(Value::as_str)
        .chain(["vendor", "node_modules"])
        .map(|path| path.trim_matches('/').to_string())
        .collect();
    let folder = StaticFolder {
        except,
        skips_underscored: true,
        ..StaticFolder::at_top(&folder_or(source.map(str::to_string), ""))
    };
    SiteLayout {
        base: jekyll_server(root, io)
            .map(|server| server.base_path)
            .unwrap_or_default(),
        ..SiteLayout::of(vec![folder])
    }
    .outside(output)
}
