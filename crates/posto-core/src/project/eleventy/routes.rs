//! Eleventy's pages. It can list them itself. Until it has, they're where
//! their files are, unless a `permalink` says otherwise.

use super::config::{eleventy_config, eleventy_input, Given};
use super::site::{EleventySite, TEMPLATES, WEBC_PLUGIN};
use crate::js::JsValue;
use crate::project::conventions::site_files;
use crate::project::js_config::text;
use crate::project::routes::{is_page, split_path, FileRoute, Listed, PageList, SiteFiles};
use crate::types::ProjectIo;
use regex::Regex;
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::LazyLock;

pub(crate) fn eleventy_routes(site: &SiteFiles) -> Vec<FileRoute> {
    let settings = EleventySite::read(site.root, site.io);
    let mut shared = HashMap::new();
    let mut routes = Vec::new();
    for (file, whole) in site.entries().filter(|(_, path)| settings.is_page(path)) {
        let path = whole.strip_prefix(&settings.input).unwrap_or(whole);
        let (folder, name, _) = split_path(path.trim_start_matches('/'));
        let front = site.io.front_matter(&format!("{}/{whole}", site.root));
        // It can have a `permalink` that Posto can't read.
        if front.as_ref().is_some_and(|front| front.unread) {
            continue;
        }
        let own = front.and_then(|front| front.values.get("permalink").cloned());
        let parent = split_path(whole).0.trim_end_matches('/');
        let permalink = own.or_else(|| folder_permalink(site, &settings, parent, &mut shared));
        let route = match permalink {
            Some(Value::String(permalink)) => from_permalink(&permalink, folder, name),
            Some(_) => None,
            None => Some(conventional(folder, name)),
        };
        let route = route.filter(|route| is_page(route));
        routes.extend(route.map(|route| FileRoute::new(file.key(), &route, false)));
    }
    routes
}

/// `posts/2024/a` as `/posts/2024/a/`. A file named after its folder, or
/// `index`, is the folder's page.
fn conventional(folder: &str, name: &str) -> String {
    let parent = folder.trim_end_matches('/').rsplit('/').next();
    if name == "index" || parent == Some(name) {
        format!("/{folder}")
    } else {
        format!("/{folder}{name}/")
    }
}

/// The `permalink` that a folder's data file, or that of one around it, gives
/// to the files in it: `posts/posts.json`.
fn folder_permalink(
    site: &SiteFiles,
    settings: &EleventySite,
    folder: &str,
    known: &mut HashMap<String, Option<Value>>,
) -> Option<Value> {
    if let Some(permalink) = known.get(folder) {
        return permalink.clone();
    }
    let given = settings.folder_data(site.root, folder, site.io);
    let mut own = given.into_iter().rev();
    let own = own.find_map(|mut given| given.values.shift_remove("permalink"));
    let permalink = own.or_else(|| {
        let parent = folder.rsplit_once('/').map_or("", |(parent, _)| parent);
        let is_top = folder.is_empty() || folder == settings.input;
        (!is_top).then(|| folder_permalink(site, settings, parent, known))?
    });
    known.insert(folder.to_string(), permalink.clone());
    permalink
}

/// Where a `permalink` puts a page, as far as it can be told without running
/// its template.
fn from_permalink(permalink: &str, folder: &str, name: &str) -> Option<String> {
    static FILE_SLUG: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\{\{-?\s*page\.fileSlug\s*(?:\|\s*slugify\s*)?-?\}\}").unwrap()
    });
    static DATE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d{4}-\d{2}-\d{2}-").unwrap());
    let name = match name {
        "index" => folder.trim_end_matches('/').rsplit('/').next()?,
        name => name,
    };
    let slug = DATE.replace(name, "");
    let path = FILE_SLUG.replace_all(permalink, regex::NoExpand(&slug));
    if path.contains("{{") || path.contains("{%") {
        return None;
    }
    let path = path.strip_suffix("index.html").unwrap_or(&path);
    Some(format!("/{}", path.trim_start_matches('/')))
}

pub(crate) fn eleventy_page_list(root: &str, io: &dyn ProjectIo) -> PageList {
    let given = Given::read(root, io);
    let formats = match listed_formats(root, &given, io) {
        Some(formats) => format!(" --formats={formats}"),
        None => given.option("--formats"),
    };
    PageList {
        // Written elsewhere, because plugins that resize images write them
        // even though Eleventy itself won't write anything.
        command: format!(
            "eleventy --to=json --quiet --output=\"{}\"{}{}{formats}",
            PageList::SCRATCH,
            given.option("--config"),
            given.option("--input"),
        ),
        environment: &[],
        parse,
    }
}

/// The template formats to list the pages of, for a site with templates in
/// JavaScript: Eleventy 3 fails when it has to list those too. That takes all
/// the others, because naming any leaves out those that the config adds.
fn listed_formats(root: &str, given: &Given, io: &dyn ProjectIo) -> Option<String> {
    let input = format!("{root}/{}", eleventy_input(root, io));
    let scripts = ["js", "cjs", "mjs", "ts", "cts", "mts"];
    let scripts = site_files(input.trim_end_matches('/'), &[], &scripts, io).ok()?;
    if !scripts.iter().any(|path| path.contains(".11ty.")) {
        return None;
    }
    let config = eleventy_config(root, io);
    let split = |formats: &JsValue| -> Vec<String> {
        let formats: Vec<&str> = match formats {
            JsValue::String(formats) => formats.split(',').collect(),
            JsValue::Array(formats) => formats.iter().filter_map(text).collect(),
            _ => Vec::new(),
        };
        let formats = formats.into_iter().map(|format| format.trim().to_string());
        formats.filter(|format| !format.is_empty()).collect()
    };
    let own = given.formats.as_ref();
    let own = own.map(|formats| split(&JsValue::String(formats.clone())));
    let formats = own.filter(|formats| !formats.iter().any(|format| format == "*"));
    let mut formats = formats.unwrap_or_else(|| {
        let set = config.all_given("setTemplateFormats").next();
        let mut formats = split(set.unwrap_or_else(|| config.get(&["templateFormats"])));
        if formats.is_empty() {
            formats = [&TEMPLATES[..], &["11ty.js"]]
                .concat()
                .iter()
                .map(|format| format.to_string())
                .collect();
        }
        formats.extend(config.all_given("addTemplateFormats").flat_map(split));
        if config.imports(WEBC_PLUGIN) {
            formats.push("webc".into());
        }
        formats
    });
    let all = formats.len();
    formats.retain(|format| !format.starts_with("11ty"));
    (formats.len() < all && !formats.is_empty()).then(|| formats.join(","))
}

fn parse(printed: &str) -> Option<Listed> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Page {
        input_path: String,
        /// `false` for one that isn't written.
        url: Value,
    }
    // The site's config may print things of its own first.
    let starts = printed
        .match_indices('[')
        .map(|(start, _)| start)
        .filter(|start| *start == 0 || printed[..*start].ends_with('\n'));
    let pages: Vec<Page> = starts
        .filter_map(|start| {
            let mut values = serde_json::Deserializer::from_str(&printed[start..]).into_iter();
            values.next()?.ok()
        })
        .next()?;
    let pages = pages.into_iter().filter_map(|page| {
        let url = page.url.as_str()?.to_string();
        Some((page.input_path, url))
    });
    Some(pages.collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_can_come_after_other_output() {
        let printed = "[config] ready\n[\n  {\"url\": \"/a/\", \"inputPath\": \"./a.md\"},\n  \
                       {\"url\": false, \"inputPath\": \"./b.md\"}\n]\n";
        assert_eq!(parse(printed), Some(vec![("./a.md".into(), "/a/".into())]));
        assert_eq!(parse("Error: no such file"), None);
        assert_eq!(parse("[]"), Some(Vec::new()));
    }
}
