//! Hugo's pages. It lists them itself in a moment, so until then its rules
//! for where files go have to do. What they don't tell isn't listed here.

use super::permalinks::{expanded, rule_for, Rule, Spelling};
use crate::document::is_date_text;
use crate::js::scalar_string;
use crate::paths::{folder_of, joined, name_of};
use crate::project::dev_server::{options_of, site_command};
use crate::project::hugo::config::{ContentFolder, HugoConfig, NameLanguage};
use crate::project::routes::{split_path, FileRoute, Listed, PageList, SiteFiles};
use crate::types::ProjectIo;
use chrono::NaiveDate;
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};

const CONTENT: [&str; 4] = ["md", "markdown", "html", "htm"];

/// Where Hugo gets a page's date, unless the site says otherwise.
const DATES: [&str; 6] = [
    "date",
    "publishdate",
    "pubdate",
    "published",
    "lastmod",
    "modified",
];

pub(crate) fn hugo_routes(site: &SiteFiles, config: &HugoConfig) -> Vec<FileRoute> {
    let pages = Pages::read(site, config);
    let route = |(file, path): (&crate::types::FileEntry, &str)| {
        let route = pages.route(&pages.page(path)?)?;
        Some(FileRoute::new(file.key(), &route, false))
    };
    site.entries().filter_map(route).collect()
}

/// A file of the content, by its name.
struct Placed {
    /// Its folder in all of the site's content.
    folder: String,
    name: String,
    language: String,
}

/// The site's content, as far as one page's address depends on the others.
struct Pages<'a> {
    site: &'a SiteFiles<'a>,
    config: &'a HugoConfig,
    spelling: Spelling,
    default_language: String,
    /// Whether pages of the default language, and of others, have it in their
    /// address.
    in_address: (bool, bool),
    folders: Vec<ContentFolder>,
    /// The files that are the page of a section, by its folder and language.
    sections: HashMap<(String, String), String>,
    /// The folders that are one page, relative to the site.
    bundles: HashSet<String>,
}

/// A page, as far as its address can say something about it.
pub(super) struct Page<'a> {
    pages: &'a Pages<'a>,
    /// Its front matter, with the names in lower case.
    fields: Map<String, Value>,
    language: String,
    kind: &'static str,
    /// Its place in the content, as it's written and as Hugo compares them.
    written: String,
    path: String,
    /// What its file is called, or its folder's name if the file is an index.
    pub base_name: String,
    /// It's the page of a folder with others in it.
    pub is_branch: bool,
    /// The innermost section that it's in.
    pub section: String,
}

/// A path as Hugo compares them.
fn normalized(path: &str) -> String {
    path.to_lowercase().replace(' ', "-")
}

/// A value's text; `None` when there's none.
fn text_in(fields: &Map<String, Value>, name: &str) -> Option<String> {
    Some(scalar_string(fields.get(name)?)).filter(|text| !text.is_empty())
}

fn title_in(fields: &Map<String, Value>) -> Option<String> {
    // It's one part of a path.
    Some(text_in(fields, "title")?.replace(['/', '\\'], "-"))
}

/// The date that a name starts with, and what's after it.
fn dated(name: &str) -> Option<(NaiveDate, &str)> {
    let (date, rest) = name.split_at_checked(10)?;
    let date = NaiveDate::parse_from_str(date, "%Y-%m-%d").ok()?;
    Some((date, rest.trim_matches([' ', '-', '_'])))
}

impl<'a> Pages<'a> {
    fn read(site: &'a SiteFiles<'a>, config: &'a HugoConfig) -> Self {
        let several = config.languages().len() > 1;
        let in_subfolder = config.get(&["defaultContentLanguageInSubdir"]);
        let in_subfolder = in_subfolder == Some(&Value::Bool(true));
        let mut pages = Self {
            site,
            config,
            spelling: Spelling::of(config),
            default_language: config.default_language(),
            in_address: (several && in_subfolder, several),
            folders: config.content_folders(),
            sections: HashMap::new(),
            bundles: HashSet::new(),
        };
        for content in &pages.folders {
            let base = format!("{}/{}", site.root, content.path);
            let listed = site.io.list_dir_files_optional(&base, &CONTENT);
            for file in listed.ok().flatten().into_iter().flatten() {
                let inside = file.path.strip_prefix(&format!("{}/", site.root));
                let Some(placed) = inside.and_then(|path| pages.placed(path)) else {
                    continue;
                };
                let path = inside.unwrap_or_default().to_string();
                match placed.name.as_str() {
                    "_index" => {
                        let key = (normalized(&placed.folder), placed.language);
                        pages.sections.insert(key, path);
                    }
                    "index" => {
                        pages.bundles.insert(folder_of(&path).to_string());
                    }
                    _ => {}
                }
            }
        }
        pages
    }

    fn placed(&self, path: &str) -> Option<Placed> {
        let (content, inside) = self.folders.iter().find_map(|folder| {
            let inside = path.strip_prefix(&folder.path)?.strip_prefix('/')?;
            Some((folder, inside))
        })?;
        let (folder, name, extension) = split_path(inside);
        if !CONTENT.contains(&extension) {
            return None;
        }
        let (name, language) = match self.config.language_in(name) {
            NameLanguage::None => (name, content.language.clone()),
            NameLanguage::Is(name, code) => (name, Some(code)),
            NameLanguage::Off => return None,
        };
        Some(Placed {
            folder: joined(&content.section, folder.trim_end_matches('/')),
            name: name.to_string(),
            language: language.unwrap_or_else(|| self.default_language.clone()),
        })
    }

    /// The page that a file makes. What's beside an index file belongs to its
    /// page.
    fn page(&'a self, path: &str) -> Option<Page<'a>> {
        let Placed {
            folder: written,
            name,
            language,
        } = self.placed(path)?;
        let folder = normalized(&written);
        let is_index = name == "index";
        let from = if is_index { folder_of(path) } else { path };
        let mut above = from.match_indices('/').map(|(at, _)| &from[..at]);
        if above.any(|folder| self.bundles.contains(folder)) {
            return None;
        }
        let is_branch = name == "_index";
        let of_terms = || {
            let first = folder.split('/').next().unwrap_or_default();
            self.config.taxonomies().iter().any(|name| name == first)
        };
        let kind = match () {
            () if !is_branch => "page",
            () if folder.is_empty() => "home",
            () if !of_terms() => "section",
            () if folder.contains('/') => "term",
            () => "taxonomy",
        };
        let written = match is_branch || is_index {
            true => written,
            false => joined(&written, &name),
        };
        let in_folder = if is_index {
            folder_of(&folder)
        } else {
            &folder
        };
        let section = self.around(in_folder, &language).next();
        let section = section.unwrap_or_default().to_string();
        Some(Page {
            pages: self,
            fields: self.fields(path),
            language,
            kind,
            path: normalized(&written),
            base_name: name_of(&written).to_string(),
            written,
            is_branch,
            section,
        })
    }

    /// A file's front matter. One without any makes a page too.
    fn fields(&self, path: &str) -> Map<String, Value> {
        let fields = self.site.front_matter(path).unwrap_or_default();
        let fields = fields.into_iter();
        fields
            .map(|(name, value)| (name.to_lowercase(), value))
            .collect()
    }

    /// The sections around a folder, itself included, the innermost first.
    /// Below the top, only a folder with a page of its own is one.
    fn around<'f>(
        &'f self,
        folder: &'f str,
        language: &'f str,
    ) -> impl Iterator<Item = &'f str> + 'f {
        let folders = std::iter::successors(Some(folder), |folder| Some(folder_of(folder)));
        folders
            .take_while(|folder| !folder.is_empty())
            .filter(move |folder| {
                !folder.contains('/') || self.section_page(folder, language).is_some()
            })
    }

    fn section_page(&self, folder: &str, language: &str) -> Option<&String> {
        let key = (folder.to_string(), language.to_string());
        self.sections.get(&key)
    }

    fn route(&self, page: &Page) -> Option<String> {
        let spelling = self.spelling;
        let (of_default, of_others) = self.in_address;
        let has_language = match page.language == self.default_language {
            true => of_default,
            false => of_others,
        };
        let prefix = match has_language {
            true => format!("/{}", page.language),
            false => String::new(),
        };
        if let Some(url) = text_in(&page.fields, "url").filter(|_| page.kind != "home") {
            let url = match url.contains(':') {
                true => expanded(&url, page, spelling)?,
                false => url,
            };
            // It has the language in it, if it starts at the site's top.
            let prefix = if url.starts_with('/') { "" } else { &prefix };
            let names: Vec<_> = url.split('/').filter(|name| !name.is_empty()).collect();
            let end = match url.ends_with('/') || !url.contains('.') {
                true if !names.is_empty() => "/",
                _ => "",
            };
            return Some(format!("{prefix}/{}{end}", names.join("/")));
        }
        let path = match rule_for(self.config, &page.language, page.kind, &page.path) {
            Rule::Usual => page.usual_path()?,
            Rule::Pattern(pattern) => expanded(&pattern, page, spelling)?,
            Rule::Unknown => return None,
        };
        let path = spelling.sanitized(&path);
        let names: Vec<_> = path.split('/').filter(|name| !name.is_empty()).collect();
        Some(match names.is_empty() {
            true => format!("{prefix}/"),
            false => format!("{prefix}/{}/", names.join("/")),
        })
    }
}

impl Page<'_> {
    /// Where its file says.
    fn usual_path(&self) -> Option<String> {
        // Whether a section's slug counts, for its own address and for those
        // below it, depends on Hugo's version.
        let mut around = self.pages.around(&self.section, &self.language);
        let moves = |folder: &str| {
            let page = self.pages.section_page(folder, &self.language);
            page.is_some_and(|path| text_in(&self.pages.fields(path), "slug").is_some())
        };
        if around.any(moves) {
            return None;
        }
        let path = match self.pages.config.get(&["disablePathToLower"]) {
            Some(Value::Bool(true)) => self.written.replace(' ', "-"),
            _ => self.path.clone(),
        };
        Some(match self.slug().filter(|_| !self.is_branch) {
            Some(slug) => joined(folder_of(&path), &slug),
            None => path,
        })
    }

    pub fn title(&self) -> Option<String> {
        match self.kind {
            // A term can have parts.
            "taxonomy" | "term" => text_in(&self.fields, "title"),
            _ => title_in(&self.fields),
        }
    }

    pub fn slug(&self) -> Option<String> {
        text_in(&self.fields, "slug").or_else(|| {
            let from_name = self.date_source()? == ":filename";
            let (_, name) = dated(&self.base_name).filter(|_| from_name)?;
            (!name.is_empty()).then(|| name.to_string())
        })
    }

    /// The first of the places for a date that has one.
    fn date_source(&self) -> Option<String> {
        let own = self.pages.config.get(&["frontmatter", "date"]);
        let own = match own {
            Some(Value::Array(names)) => names.iter().filter_map(Value::as_str).collect(),
            Some(Value::String(name)) => vec![name.as_str()],
            _ => vec![":default"],
        };
        let names = own.into_iter().flat_map(|name| match name {
            ":default" => DATES.to_vec(),
            name => vec![name],
        });
        let mut names = names.map(str::to_lowercase);
        names.find(|name| match name.as_str() {
            ":filename" => dated(&self.base_name).is_some(),
            // Those of the file, or of its last commit.
            name if name.starts_with(':') => true,
            name => text_in(&self.fields, name).is_some(),
        })
    }

    pub fn date(&self) -> Option<NaiveDate> {
        let source = self.date_source()?;
        if source == ":filename" {
            return Some(dated(&self.base_name)?.0);
        }
        // The day as it's written, whatever its time zone is.
        let text = text_in(&self.fields, &source).filter(|text| is_date_text(text))?;
        let day = text.split(['T', 't', ' ', '\t']).next()?;
        NaiveDate::parse_from_str(day, "%Y-%m-%d").ok()
    }

    /// The slug, or else the title, of each section around it. `None` when one
    /// has neither, as Hugo then makes up a title.
    pub fn section_names(&self) -> Option<Vec<String>> {
        let around = self.pages.around(&self.section, &self.language);
        let names = around.map(|folder| {
            let page = self.pages.section_page(folder, &self.language)?;
            let fields = self.pages.fields(page);
            text_in(&fields, "slug").or_else(|| title_in(&fields))
        });
        let mut names = names.collect::<Option<Vec<_>>>()?;
        names.reverse();
        Some(names)
    }
}

pub(crate) fn hugo_page_list(root: &str, io: &dyn ProjectIo) -> PageList {
    let command = site_command(root, io).ok().flatten().unwrap_or_default();
    let mut options = options_of(
        &command,
        &["hugo"],
        &[
            "--config",
            "--configDir",
            "--contentDir",
            "-c",
            "--environment",
            "-e",
            "--theme",
            "-t",
        ],
    );
    if !options.contains(" --environment") && !options.contains(" -e") {
        // What its server uses, instead of what its builds do.
        options.push_str(" --environment development");
    }
    PageList {
        command: format!("hugo list all{options}"),
        // Its lock file would be a new file in the site.
        environment: &[("HUGO_NOBUILDLOCK", "true")],
        parse,
    }
}

fn parse(printed: &str) -> Option<Listed> {
    // Warnings come first.
    let start = match printed.starts_with("path,") {
        true => 0,
        false => printed.find("\npath,")? + 1,
    };
    let mut rows = csv_rows(&printed[start..]).into_iter();
    let header = rows.next()?;
    let address = header.iter().position(|name| name == "permalink")?;
    let pages = rows.filter_map(|mut row| {
        // A bundle without a page of its own has no address.
        let address = row
            .get(address)
            .filter(|address| !address.is_empty())?
            .clone();
        Some((row.swap_remove(0), address))
    });
    Some(pages.collect())
}

fn csv_rows(text: &str) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let (mut row, mut cell) = (Vec::new(), String::new());
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(char) = chars.next() {
        match char {
            '"' if quoted && chars.peek() == Some(&'"') => {
                cell.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            ',' if !quoted => row.push(std::mem::take(&mut cell)),
            '\n' if !quoted => {
                row.push(std::mem::take(&mut cell));
                rows.push(std::mem::take(&mut row));
            }
            '\r' if !quoted => {}
            char => cell.push(char),
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_has_an_address_for_each_file() {
        let printed = "WARN  Module \"base\" is not compatible\n\
                       path,slug,title,draft,permalink,kind\n\
                       content/a.md,,\"One, \"\"two\"\"\nthree\",false,https://x.dev/a/,page\n\
                       content/hidden/index.md,,Hidden,false,,page\n";
        assert_eq!(
            parse(printed),
            Some(vec![("content/a.md".into(), "https://x.dev/a/".into())])
        );
        assert_eq!(parse("Error: module not found"), None);
    }
}
