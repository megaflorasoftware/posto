//! Zola's pages, by the rules in its own `page.rs` and `section.rs`. It has no
//! way to list them.

use super::config::ZolaConfig;
use super::content::{in_content, section_of, sorted_by};
use crate::paths::{folder_of, joined, name_of};
use crate::project::routes::{split_path, FileRoute, SiteFiles};
use crate::schema::filename::slugify;
use regex::Regex;
use serde_json::Value;
use std::sync::LazyLock;

pub(super) fn zola_routes(site: &SiteFiles) -> Vec<FileRoute> {
    let config = ZolaConfig::read(site.root, site.io);
    let languages = config.languages();
    let slugifies = config.slugifies();
    let route = |(file, whole): (&crate::types::FileEntry, &str)| {
        let (_, name, extension) = split_path(in_content(whole)?);
        // Without front matter, Zola doesn't build the site.
        let fields = site.front_matter(whole).filter(|_| extension == "md")?;
        if fields.get("render") == Some(&Value::Bool(false)) {
            return None;
        }
        let (name, language) = match name.rsplit_once('.') {
            Some((name, code)) => {
                let mut known = languages.iter().skip(1);
                (
                    name,
                    Some(&known.find(|language| language.code == code)?.code),
                )
            }
            None => (name, None),
        };
        let text = |name: &str| fields.get(name)?.as_str().filter(|text| !text.is_empty());
        let folder = in_content(folder_of(whole)).unwrap_or_default();
        if let Some(path) = text("path") {
            let path = format!("/{}/", path.trim().trim_matches('/'));
            return Some(FileRoute::new(file.key(), &path, true));
        }
        let (path, certain) = if name == "_index" {
            (folder.to_string(), true)
        } else {
            let (parent, own) = match name {
                "index" => (folder_of(folder), name_of(folder)),
                name => (folder, name),
            };
            // The date in a name isn't in the address.
            static DATED: LazyLock<Regex> = LazyLock::new(|| {
                Regex::new(r"^\d{4}-\d{2}-\d{2}(?:T[\d:.]+(?:Z|[+-][\d:]+))?(?:\s?[_-](.+))?$")
                    .expect("dated names")
            });
            let dated = DATED.captures(own);
            let rest = dated.as_ref().and_then(|name| name.get(1));
            let own = rest.map_or(own, |rest| rest.as_str());
            let own = text("slug").unwrap_or(own);
            let sorted = sorted_by(site.root, section_of(whole), site.io);
            let is_listed = |by| fields.get(by).is_some_and(|value| !value.is_null());
            let has_place =
                sorted.is_none_or(|by| is_listed(by) || (by == "date" && dated.is_some()));
            // Zola writes letters of other scripts as they sound.
            let sure = slugifies && own.is_ascii();
            (joined(parent, &slugify(own)), sure && has_place)
        };
        let path = match language {
            Some(language) => joined(language, &path),
            None => path,
        };
        let path = match path.as_str() {
            "" => "/".to_string(),
            path => format!("/{path}/"),
        };
        Some(FileRoute::new(file.key(), &path, certain))
    };
    site.entries().filter_map(route).collect()
}
