//! Hugo's pages. It lists them itself in a moment, so until then only the
//! plainest rules count.

use crate::project::dev_server::{options_of, site_command};
use crate::project::hugo::config::HugoConfig;
use crate::project::routes::{split_path, FileRoute, Listed, PageList, SiteFiles};
use crate::types::ProjectIo;
use serde_json::Value;

const CONTENT: [&str; 4] = ["md", "markdown", "html", "htm"];

pub(crate) fn hugo_routes(site: &SiteFiles, config: &HugoConfig) -> Vec<FileRoute> {
    let folders = config.content_folders();
    let languages = config.languages();
    let default = config.default_language();
    let in_subfolder = config.get(&["defaultContentLanguageInSubdir"]);
    let in_subfolder = in_subfolder == Some(&Value::Bool(true));
    let route = |(file, whole): (&crate::types::FileEntry, &str)| {
        let (content, path) = folders.iter().find_map(|folder| {
            let inside = whole.strip_prefix(&folder.path)?.strip_prefix('/')?;
            Some((folder, inside))
        })?;
        let (folder, name, extension) = split_path(path);
        if !CONTENT.contains(&extension) {
            return None;
        }
        // With another dot, it's a translation.
        let (name, language) = match name.rsplit_once('.') {
            Some((name, code)) => {
                let mut known = languages.iter();
                let known = known.find(|language| language.code.eq_ignore_ascii_case(code));
                (name, Some(known?.code.clone()))
            }
            None => (name, content.language.clone()),
        };
        let folder = match content.section.as_str() {
            "" => folder.to_string(),
            section => format!("{section}/{folder}"),
        };
        let folder = folder.as_str();
        let fields = site.front_matter(whole)?;
        let text = |name: &str| fields.get(name)?.as_str().filter(|text| !text.is_empty());
        let route = match (text("url"), name, text("slug")) {
            (Some(url), _, _) => url.to_string(),
            (None, "_index", _) => folder.to_string(),
            (None, "index", None) => folder.to_string(),
            (None, "index", Some(slug)) => {
                let parent = folder.trim_end_matches('/').rsplit_once('/');
                format!("{}/{slug}/", parent.map_or("", |(parent, _)| parent))
            }
            (None, name, slug) => format!("{folder}{}/", slug.unwrap_or(name)),
        };
        let route = route
            .trim_start_matches('/')
            .to_lowercase()
            .replace(' ', "-");
        // The default language's pages are at the top, unless set otherwise.
        let language = language.filter(|language| in_subfolder || *language != default);
        let route = match language.filter(|_| languages.len() > 1) {
            Some(language) => format!("/{language}/{route}"),
            None => format!("/{route}"),
        };
        Some(FileRoute::new(file.key(), &route, false))
    };
    site.entries().filter_map(route).collect()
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
