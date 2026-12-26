//! What `.posto/index.json` says of the site itself: where its static files are,
//! what its build writes, and its address and languages.
//!
//! [`Project`](crate::project::Project) reads this whenever it's asked about the
//! site, so that whoever asks gets it together with what the framework says.

use super::check::{child, Report};
use super::config::{parse_posto_index, POSTO_INDEX_PATH};
use super::definition::site_path;
use super::places::MISSING_PLACE;
use crate::jsext::js_trim;
use crate::project::layout::{mounted_at, StaticFolder};
use crate::types::{Language, PathKind, ProjectIo};
use serde_json::{Map, Value};
use std::sync::LazyLock;

/// `None` leaves something to the framework.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SiteSettings {
    /// The folders served as they are, instead of the framework's.
    pub static_folders: Option<Vec<StaticFolder>>,
    /// What the build writes besides what the framework says, as given. Whether
    /// it can be followed depends on what's in there.
    pub output: Vec<String>,
    /// The path that the site's pages are under: `/docs`, or nothing.
    pub base: Option<String>,
    pub address: Option<String>,
    /// The first is the default.
    pub languages: Option<Vec<Language>>,
}

fn list<'a>(value: Option<&'a Value>, key: &str) -> impl Iterator<Item = &'a Value> {
    let items = value.and_then(|value| value.get(key));
    items.and_then(Value::as_array).into_iter().flatten()
}

/// A path that addresses start with, such as `/docs`.
fn is_address_path(text: &str) -> bool {
    let bad = |c: char| c.is_control() || "?#\\".contains(c);
    text.starts_with('/')
        && !text.starts_with("//")
        && !text.contains(bad)
        && !text.split('/').any(|part| part == "..")
}

fn is_web_address(text: &str) -> bool {
    let address = url::Url::parse(text);
    address.is_ok_and(|url| matches!(url.scheme(), "http" | "https") && url.has_host())
}

/// Whether this can be in a file's name as its language: `fr` or `pt-BR`.
fn is_language(code: &str) -> bool {
    static CODE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"\A[A-Za-z0-9]+(?:[-_][A-Za-z0-9]+)*\z").expect("language codes")
    });
    CODE.is_match(code)
}

fn static_folder(value: &Value) -> Option<StaticFolder> {
    let path = site_path(value.get("path")?.as_str()?)?;
    let url = match value.get("url") {
        None => "/",
        // Without its address, content would get a wrong one.
        Some(url) => url.as_str().filter(|url| is_address_path(url))?,
    };
    Some(StaticFolder::at(&path, &mounted_at(url)))
}

fn languages(value: &Value) -> Option<Vec<Language>> {
    let mut languages: Vec<Language> = Vec::new();
    for item in value.as_array()? {
        let code = item.get("code").and_then(Value::as_str);
        let Some(code) = code.filter(|code| is_language(code)) else {
            continue;
        };
        if !languages.iter().any(|known| known.code == code) {
            let folder = item.get("folder").and_then(Value::as_str);
            languages.push(Language {
                code: code.to_string(),
                folder: folder.and_then(site_path).filter(|path| !path.is_empty()),
            });
        }
    }
    // A list with nothing but mistakes in it says nothing.
    let is_read = !languages.is_empty() || value.as_array().is_some_and(Vec::is_empty);
    is_read.then_some(languages)
}

impl SiteSettings {
    pub(super) fn parse(doc: &Map<String, Value>) -> Self {
        let site = doc.get("site");
        let text = |key: &str| Some(js_trim(site?.get(key)?.as_str()?));
        let folders: Vec<_> = list(site, "static").filter_map(static_folder).collect();
        let base = text("base").filter(|base| is_address_path(base));
        let address = text("address").filter(|address| is_web_address(address));
        Self {
            static_folders: (!folders.is_empty()).then_some(folders),
            output: list(site, "output")
                .filter_map(|path| site_path(path.as_str()?))
                .collect(),
            base: base.map(mounted_at),
            address: address.map(str::to_string),
            languages: doc.get("languages").and_then(languages),
        }
    }

    /// Those of the site at `root`. What can't be read says nothing here, and is
    /// reported with the site's schemas.
    pub fn read(root: &str, io: &dyn ProjectIo) -> Self {
        let index = io.read_text_file_optional(&format!("{root}/{POSTO_INDEX_PATH}"));
        index
            .ok()
            .flatten()
            .map(|source| parse_posto_index(&source).site)
            .unwrap_or_default()
    }

    /// Folders that aren't there.
    pub(super) fn report_missing(&self, root: &str, io: &dyn ProjectIo, report: &mut Report) {
        let folders = self.static_folders.iter().flatten();
        let folders = folders.map(|folder| ("site.static", folder.path.as_str()));
        let languages = self.languages.iter().flatten();
        let languages = languages.filter_map(|known| Some(("languages", known.folder.as_deref()?)));
        for (key, path) in folders.chain(languages) {
            let full = format!("{root}/{path}");
            // What can't be looked at may be there.
            let kind = Some(PathKind::Directory);
            if io.path_exists(full.trim_end_matches('/'), kind) == Ok(false) {
                let reason = format!("names {path}, and the site has no such folder");
                report.add(MISSING_PLACE, key, reason);
            }
        }
    }
}

/// Mistakes in the settings, as far as their text tells.
pub(super) fn check_site(doc: &Map<String, Value>, report: &mut Report) {
    let site = doc.get("site");
    for (index, folder) in list(site, "static").enumerate() {
        let key = format!("site.static[{index}]");
        let text = |name: &str| folder.get(name).and_then(Value::as_str);
        if text("path").is_some_and(|path| site_path(path).is_none()) {
            report.add(
                "bad-path",
                &child(&key, "path"),
                "must be a folder in the site",
            );
        }
        if text("url").is_some_and(|url| !is_address_path(url)) {
            let reason = "must be a path that starts with /, such as /images";
            report.add("bad-address", &child(&key, "url"), reason);
        }
    }
    for (index, path) in list(site, "output").enumerate() {
        if path.as_str().is_some_and(|path| site_path(path).is_none()) {
            let key = format!("site.output[{index}]");
            report.add("bad-path", &key, "must be a folder in the site");
        }
    }
    let text = |key: &str| site?.get(key)?.as_str().map(js_trim);
    if text("base").is_some_and(|base| !is_address_path(base)) {
        let reason = "must be a path that starts with /, such as /docs";
        report.add("bad-address", "site.base", reason);
    }
    if text("address").is_some_and(|address| !is_web_address(address)) {
        let reason = "must be a whole address, such as https://example.com";
        report.add("bad-address", "site.address", reason);
    }
    let mut codes = Vec::new();
    let languages = doc.get("languages").and_then(Value::as_array);
    for (index, language) in languages.into_iter().flatten().enumerate() {
        let key = format!("languages[{index}]");
        let text = |name: &str| language.get(name).and_then(Value::as_str);
        if let Some(code) = text("code") {
            if !is_language(code) {
                let reason = "must be a language's code, such as fr or pt-BR";
                report.add("bad-name", &child(&key, "code"), reason);
            } else if codes.contains(&code) {
                let reason = format!("is \"{code}\" again, so it isn't used");
                report.add("repeated-name", &child(&key, "code"), reason);
            }
            codes.push(code);
        }
        let is_folder = |path: &str| site_path(path).is_some_and(|path| !path.is_empty());
        if text("folder").is_some_and(|path| !is_folder(path)) {
            report.add(
                "bad-path",
                &child(&key, "folder"),
                "must be a folder in the site",
            );
        }
    }
}
