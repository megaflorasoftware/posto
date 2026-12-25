//! Jekyll's pages, by the rules in its own `url.rb`, `document.rb`, `page.rb`
//! and `frontmatter_defaults.rb`. It has no way to list them.

use super::{split_path, FileRoute, SiteFiles};
use crate::project::serving::jekyll_config;
use chrono::{DateTime, Local, NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Utc};
use regex::{Captures, Regex};
use serde_json::{Map, Value};
use std::sync::LazyLock;

const MARKDOWN: [&str; 5] = ["markdown", "mkdown", "mkdn", "mkd", "md"];

type Fields = Map<String, Value>;

pub(crate) fn jekyll_routes(site: &SiteFiles) -> Vec<FileRoute> {
    let config = Config::new(jekyll_config(site.root, site.io).unwrap_or_default());
    let route = |(file, path): (&crate::types::FileEntry, &str)| {
        let (_, _, extension) = split_path(path);
        let markdown = MARKDOWN.contains(&extension);
        if !(markdown || matches!(extension, "html" | "htm")) || config.is_excluded(path) {
            return None;
        }
        let Some(fields) = site.front_matter(path) else {
            // Copied as it is.
            let public = !markdown && !path.split('/').any(|name| name.starts_with('_'));
            return public.then(|| FileRoute::new(file.key(), &format!("/{path}"), true));
        };
        let (path, certain) = config.path_of(path, fields)?;
        Some(FileRoute::new(file.key(), &path, certain))
    };
    site.entries().filter_map(route).collect()
}

struct Config {
    settings: Fields,
    /// `date`, another style, or a template.
    permalink: String,
}

/// A post, or an entry of another collection.
struct Document<'a> {
    collection: &'a str,
    /// From the collection's folder, without its extension.
    path: &'a str,
    fields: &'a Fields,
    folders: Vec<&'a str>,
}

impl Config {
    fn new(settings: Fields) -> Self {
        let permalink = settings.get("permalink").and_then(Value::as_str);
        Self {
            permalink: permalink.unwrap_or("date").to_string(),
            settings,
        }
    }

    fn is_excluded(&self, path: &str) -> bool {
        let excluded = self.settings.get("exclude").and_then(Value::as_array);
        excluded.into_iter().flatten().any(|entry| {
            let entry = entry.as_str().unwrap_or_default().trim_matches('/');
            path.strip_prefix(entry)
                .is_some_and(|rest| !entry.is_empty() && (rest.is_empty() || rest.starts_with('/')))
        })
    }

    /// The settings of a collection whose entries have pages.
    fn collection(&self, name: &str) -> Option<Fields> {
        let settings = match self.settings.get("collections") {
            Some(Value::Object(collections)) => collections.get(name).cloned(),
            _ => None,
        };
        let settings = match settings {
            Some(Value::Object(settings)) => settings,
            _ => Fields::new(),
        };
        let output = settings.get("output") == Some(&Value::Bool(true));
        (name == "posts" || output).then_some(settings)
    }

    /// A file's fields on top of the defaults for files like it.
    fn with_defaults(&self, path: &str, kind: &str, own: Fields) -> Fields {
        let sets = self.settings.get("defaults").and_then(Value::as_array);
        let mut sets: Vec<(usize, bool, &Fields)> = sets
            .into_iter()
            .flatten()
            .filter_map(|set| {
                let scope = set.get("scope");
                let of_scope = |name: &str| scope.and_then(|scope| scope.get(name)?.as_str());
                let folder = of_scope("path").unwrap_or_default().trim_matches('/');
                let applies = path.starts_with(folder)
                    && of_scope("type").is_none_or(|scope| {
                        // Also `post`, as it used to be.
                        scope == kind || kind.strip_suffix('s') == Some(scope)
                    });
                let values = set.get("values")?.as_object()?;
                applies.then_some((folder.len(), of_scope("type").is_some(), values))
            })
            .collect();
        sets.sort_by_key(|(length, typed, _)| (*length, *typed));
        let mut fields = Fields::new();
        for (_, _, values) in sets {
            fields.extend(values.clone());
        }
        fields.extend(own);
        fields
    }

    /// Where a file's page is, and whether that's sure.
    fn path_of(&self, path: &str, own: Fields) -> Option<(String, bool)> {
        let text = |name: &str| self.settings.get(name)?.as_str();
        let collections = text("collections_dir")
            .unwrap_or_default()
            .trim_matches('/');
        let in_collection = match collections {
            "" => Some(path),
            folder => path
                .strip_prefix(folder)
                .and_then(|path| path.strip_prefix('/')),
        };
        let special = in_collection.unwrap_or(path);
        let folders: Vec<&str> = split_path(special).0.split_terminator('/').collect();
        let marked = folders.iter().position(|name| name.starts_with('_'));
        let Some(marked) = marked else {
            let fields = self.with_defaults(path, "pages", own);
            return Some((self.page(path, &fields)?, true));
        };
        let kind = &folders[marked][1..];
        let collection = if kind == "drafts" { "posts" } else { kind };
        // Only posts can be in a folder of their category.
        if marked > 0 && collection != "posts" {
            return None;
        }
        let settings = self.collection(collection)?;
        let fields = self.with_defaults(path, kind, own);
        let start: usize = folders[..=marked].iter().map(|name| name.len() + 1).sum();
        let (folder, name, _) = split_path(&special[start..]);
        let document = Document {
            collection,
            path: &special[start..start + folder.len() + name.len()],
            fields: &fields,
            folders: folders[..marked].to_vec(),
        };
        if fields.get("published") == Some(&Value::Bool(false)) {
            return None;
        }
        let template = fields
            .get("permalink")
            .or_else(|| settings.get("permalink"))
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| match collection {
                "posts" => self.posts_template().to_string(),
                _ => self.with_suffix("/:collection/:path"),
            });
        Some((document.fill(&template)?, false))
    }

    fn posts_template(&self) -> &str {
        match self.permalink.as_str() {
            "date" => "/:categories/:year/:month/:day/:title:output_ext",
            "pretty" => "/:categories/:year/:month/:day/:title/",
            "ordinal" => "/:categories/:year/:y_day/:title:output_ext",
            "weekdate" => "/:categories/:year/W:week/:short_day/:title:output_ext",
            "none" => "/:categories/:title:output_ext",
            template => template,
        }
    }

    /// Pages end the way posts do.
    fn with_suffix(&self, template: &str) -> String {
        let suffix = match self.permalink.as_str() {
            "pretty" => "/",
            "date" | "ordinal" | "none" => ":output_ext",
            template if template.ends_with('/') => "/",
            template if template.ends_with(":output_ext") => ":output_ext",
            _ => "",
        };
        format!("{template}{suffix}")
    }

    fn page(&self, path: &str, fields: &Fields) -> Option<String> {
        if fields.get("published") == Some(&Value::Bool(false)) {
            return None;
        }
        let (folder, name, _) = split_path(path);
        let template = match fields.get("permalink").and_then(Value::as_str) {
            Some(permalink) => permalink.to_string(),
            None if name == "index" => "/:path/".to_string(),
            None => self.with_suffix("/:path/:basename"),
        };
        let filled = template
            .replace(":path", folder.trim_end_matches('/'))
            .replace(":basename", name)
            .replace(":output_ext", ".html");
        Some(cleaned(&filled))
    }
}

/// With one slash at a time.
fn cleaned(path: &str) -> String {
    let mut out = String::from("/");
    for char in path.chars() {
        if char != '/' || !out.ends_with('/') {
            out.push(char);
        }
    }
    out
}

/// Runs of what isn't a letter or a digit become a `-`. `pretty` keeps more.
fn slugified(text: &str, pretty: bool) -> String {
    static PLAIN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^\p{M}\p{L}\p{Nd}]+").unwrap());
    static PRETTY: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"[^\p{M}\p{L}\p{Nd}._~!$&'()+,;=@]+").unwrap());
    let pattern = if pretty { &PRETTY } else { &PLAIN };
    let slug = pattern.replace_all(text, "-");
    let slug = slug.strip_prefix('-').unwrap_or(&slug);
    let slug = slug.strip_suffix('-').unwrap_or(slug);
    match pretty {
        true => slug.to_string(),
        false => slug.to_lowercase(),
    }
}

impl Document<'_> {
    /// The date in the file's name, and the rest of the name.
    fn dated_name(&self) -> (Option<NaiveDate>, &str) {
        static DATED: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"^(\d{2,4})-(\d{1,2})-(\d{1,2})-(.*)$").unwrap());
        let name = split_path(self.path).0.len();
        let name = &self.path[name..];
        let Some(dated) = DATED.captures(name) else {
            return (None, name);
        };
        let number = |group: usize| dated[group].parse::<u32>().unwrap_or_default();
        let date = NaiveDate::from_ymd_opt(number(1) as i32, number(2), number(3));
        (date, dated.get(4).map_or(name, |rest| rest.as_str()))
    }

    fn date(&self) -> Option<NaiveDateTime> {
        let own = self.fields.get("date").and_then(Value::as_str);
        own.and_then(local_date)
            .or_else(|| Some(self.dated_name().0?.and_time(NaiveTime::MIN)))
    }

    fn categories(&self) -> Vec<String> {
        let listed = match self.fields.get("categories") {
            Some(Value::String(names)) => names.split_whitespace().map(str::to_string).collect(),
            Some(Value::Array(names)) => names.iter().map(crate::js::scalar_string).collect(),
            _ => Vec::new(),
        };
        let single = self.fields.get("category").and_then(Value::as_str);
        let folders = self.folders.iter().map(|name| name.to_string());
        let mut categories: Vec<String> = Vec::new();
        for name in folders.chain(listed).chain(single.map(str::to_string)) {
            if !categories.contains(&name) {
                categories.push(name);
            }
        }
        categories
    }

    fn fill(&self, template: &str) -> Option<String> {
        static KEY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r":([a-z_]+)").unwrap());
        let mut known = true;
        let filled = KEY.replace_all(template, |key: &Captures| {
            let name = &key[1];
            // `:month_:day`
            let shorter = name.strip_suffix('_');
            let value = self
                .value(name)
                .or_else(|| Some(format!("{}_", self.value(shorter?)?)));
            known &= value.is_some();
            value.unwrap_or_default()
        });
        let filled = cleaned(&filled);
        known.then_some(filled)
    }

    fn value(&self, key: &str) -> Option<String> {
        let own_slug = self.fields.get("slug").map(crate::js::scalar_string);
        let slug = || {
            let name = self.dated_name().1.trim_end_matches('.').to_string();
            own_slug.clone().unwrap_or(name)
        };
        let date = |format: &str| Some(self.date()?.format(format).to_string());
        match key {
            "output_ext" => Some(".html".into()),
            "collection" => Some(self.collection.into()),
            "path" => Some(self.path.trim_end_matches('.').into()),
            "name" => Some(slugified(self.path.rsplit('/').next()?, false)),
            "title" => Some(slugified(&slug(), true)),
            "slug" => Some(slugified(&slug(), false)),
            "categories" => Some(self.categories().join("/").to_lowercase()),
            "slugified_categories" => {
                let names = self.categories();
                let names: Vec<_> = names.iter().map(|name| slugified(name, false)).collect();
                Some(names.join("/"))
            }
            "year" => date("%Y"),
            "short_year" => date("%y"),
            "month" => date("%m"),
            "i_month" => date("%-m"),
            "short_month" => date("%b"),
            "long_month" => date("%B"),
            "day" => date("%d"),
            "i_day" => date("%-d"),
            "short_day" => date("%a"),
            "long_day" => date("%A"),
            "y_day" => date("%j"),
            "week" => date("%V"),
            "w_year" => date("%G"),
            "w_day" => date("%u"),
            "hour" => date("%H"),
            "minute" => date("%M"),
            "second" => date("%S"),
            _ => None,
        }
    }
}

/// A date in front matter, by this computer's clock, as Jekyll sees it. One
/// with seconds but no time zone is in UTC, because YAML says so.
fn local_date(text: &str) -> Option<NaiveDateTime> {
    let text = text.trim().replacen('T', " ", 1);
    for format in [
        "%Y-%m-%d %H:%M:%S%.f %z",
        "%Y-%m-%d %H:%M:%S%.f%z",
        "%Y-%m-%d %H:%M %z",
    ] {
        let text = text
            .strip_suffix('Z')
            .map_or(text.clone(), |text| format!("{text}+0000"));
        if let Ok(date) = DateTime::parse_from_str(&text, format) {
            return Some(date.with_timezone(&Local).naive_local());
        }
    }
    if let Ok(date) = NaiveDateTime::parse_from_str(&text, "%Y-%m-%d %H:%M:%S%.f") {
        return Some(
            Utc.from_utc_datetime(&date)
                .with_timezone(&Local)
                .naive_local(),
        );
    }
    if let Ok(date) = NaiveDateTime::parse_from_str(&text, "%Y-%m-%d %H:%M") {
        return Some(date);
    }
    let day = NaiveDate::parse_from_str(&text, "%Y-%m-%d").ok()?;
    Some(day.and_time(NaiveTime::MIN))
}
