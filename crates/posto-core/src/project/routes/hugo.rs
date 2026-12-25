//! Hugo's pages. It lists them itself in a moment, so until then only the
//! plainest rules count.

use super::{split_path, FileRoute, Listed, PageList, SiteFiles};
use crate::project::dev_server::{options_of, site_command};
use crate::project::serving::hugo_setting;
use crate::types::ProjectIo;

const CONTENT: [&str; 4] = ["md", "markdown", "html", "htm"];

pub(crate) fn hugo_routes(site: &SiteFiles) -> Vec<FileRoute> {
    let content = hugo_setting(site.root, "contentDir", site.io);
    let content = format!(
        "{}/",
        content
            .as_deref()
            .unwrap_or("content")
            .trim_matches(['.', '/'])
    );
    let route = |(file, whole): (&crate::types::FileEntry, &str)| {
        let (folder, name, extension) = split_path(whole.strip_prefix(&content)?);
        // With another dot, it's a translation.
        if !CONTENT.contains(&extension) || name.contains('.') {
            return None;
        }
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
        Some(FileRoute::new(file.key(), &format!("/{route}"), false))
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
