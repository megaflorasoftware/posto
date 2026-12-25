//! Eleventy's pages. It can list them itself. Until it has, they're where
//! their files are, unless a `permalink` says otherwise.

use super::{is_page, split_path, FileRoute, Listed, PageList, SiteFiles};
use crate::jsext::parse_json;
use crate::project::dev_server::{options_of, site_command};
use crate::project::serving::eleventy_input;
use crate::types::ProjectIo;
use regex::Regex;
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::LazyLock;

const TEMPLATES: [&str; 4] = ["md", "njk", "html", "liquid"];

pub(crate) fn eleventy_routes(site: &SiteFiles) -> Vec<FileRoute> {
    let input = eleventy_input(site.root, site.io);
    let mut shared = HashMap::new();
    let mut routes = Vec::new();
    for (file, whole) in site.entries() {
        let path = match input.as_str() {
            "" => whole,
            input => match whole
                .strip_prefix(input)
                .and_then(|path| path.strip_prefix('/'))
            {
                Some(path) => path,
                None => continue,
            },
        };
        let (folder, name, extension) = split_path(path);
        // Includes and data.
        if !TEMPLATES.contains(&extension) || path.split('/').any(|name| name.starts_with('_')) {
            continue;
        }
        let own = site
            .front_matter(whole)
            .and_then(|mut fields| fields.remove("permalink"));
        let permalink = own.or_else(|| folder_permalink(site, split_path(whole).0, &mut shared));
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
    folder: &str,
    known: &mut HashMap<String, Option<Value>>,
) -> Option<Value> {
    let folder = folder.trim_end_matches('/');
    if folder.is_empty() {
        return None;
    }
    if let Some(permalink) = known.get(folder) {
        return permalink.clone();
    }
    let (parent, name) = folder.rsplit_once('/').unwrap_or(("", folder));
    let own = ["11tydata.json", "json"].iter().find_map(|extension| {
        let source = site.read(&format!("{folder}/{name}.{extension}"))?;
        parse_json(&source).ok()?.get("permalink").cloned()
    });
    let permalink = own.or_else(|| folder_permalink(site, parent, known));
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
    let command = site_command(root, io).ok().flatten().unwrap_or_default();
    let options = options_of(
        &command,
        &["eleventy", "@11ty/eleventy"],
        &["--config", "--input", "--formats"],
    );
    PageList {
        // Written elsewhere, because plugins that resize images write them
        // even though Eleventy itself won't write anything.
        command: format!(
            "eleventy --to=json --quiet --output=\"{}\"{options}",
            PageList::SCRATCH
        ),
        environment: &[],
        parse,
    }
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
