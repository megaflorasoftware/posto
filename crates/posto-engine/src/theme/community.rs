//! Obsidian's list of community themes, which is where Posto's come from as
//! well. The list and the counts of downloads are plain files on the web.

use serde::Deserialize;
use serde_json::Value;
use url::Url;

pub const LIST_URL: &str =
    "https://raw.githubusercontent.com/obsidianmd/obsidian-releases/HEAD/community-css-themes.json";
pub const DOWNLOADS_URL: &str = "https://releases.obsidian.md/stats/theme";

#[derive(Clone, Debug, PartialEq)]
pub struct CommunityTheme {
    /// `owner/name` on GitHub.
    pub repo: String,
    pub name: String,
    pub author: String,
    /// Where to see a picture of it.
    pub screenshot: Option<String>,
    pub light: bool,
    pub dark: bool,
    pub downloads: u64,
}

#[derive(Deserialize)]
struct Listed {
    name: String,
    #[serde(default)]
    author: String,
    repo: String,
    #[serde(default)]
    screenshot: String,
    #[serde(default)]
    modes: Vec<String>,
}

/// Reads the list, with what's downloaded most first. Without `downloads` it's
/// in the order it has. An entry that can't be read is left out.
pub fn read_list(list: &str, downloads: Option<&str>) -> Result<Vec<CommunityTheme>, String> {
    let listed: Vec<Value> = serde_json::from_str(list).map_err(|error| error.to_string())?;
    let downloads: Value = downloads
        .and_then(|text| serde_json::from_str(text).ok())
        .unwrap_or_default();
    let theme = |entry: Value| {
        let entry: Listed = serde_json::from_value(entry).ok()?;
        let repo = repository(&entry.repo)?;
        let mode = |name: &str| entry.modes.is_empty() || entry.modes.iter().any(|on| on == name);
        Some(CommunityTheme {
            screenshot: (!entry.screenshot.is_empty())
                .then(|| file_url(&repo, &entry.screenshot))
                .flatten(),
            light: mode("light"),
            dark: mode("dark"),
            downloads: downloads[&entry.name]["download"].as_u64().unwrap_or(0),
            repo,
            name: entry.name,
            author: entry.author,
        })
    };
    let mut themes: Vec<_> = listed.into_iter().filter_map(theme).collect();
    themes.sort_by_key(|theme| std::cmp::Reverse(theme.downloads));
    Ok(themes)
}

/// Those that match a search, as places in the list: first the one that's
/// called that, then others by name, then by author. A link to a listed theme's repository finds it as well.
pub fn search(themes: &[CommunityTheme], query: &str) -> Vec<usize> {
    let whole = fold(query.trim());
    let words: Vec<&str> = whole.split_whitespace().collect();
    let repo = repository(query);
    let rank = |theme: &CommunityTheme| {
        if repo
            .as_ref()
            .is_some_and(|repo| repo.eq_ignore_ascii_case(&theme.repo))
        {
            return Some(0);
        }
        let name = fold(&theme.name);
        let all = |text: &str| words.iter().all(|word| text.contains(word));
        match () {
            _ if name == whole => Some(0),
            _ if words.first().is_none_or(|word| name.starts_with(word)) && all(&name) => Some(1),
            _ if all(&name) => Some(2),
            _ if all(&format!("{name} {}", fold(&theme.author))) => Some(3),
            _ => None,
        }
    };
    let mut found: Vec<_> = themes
        .iter()
        .enumerate()
        .filter_map(|(index, theme)| Some((rank(theme)?, index)))
        .collect();
    found.sort();
    found.into_iter().map(|(_, index)| index).collect()
}

/// Lowercase and without the accents theme names have, as in "Rosé Pine".
fn fold(text: &str) -> String {
    let plain = |letter: char| match letter {
        'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' => 'a',
        'ç' | 'ć' | 'č' => 'c',
        'é' | 'è' | 'ê' | 'ë' => 'e',
        'í' | 'ì' | 'î' | 'ï' => 'i',
        'ł' => 'l',
        'ñ' | 'ń' => 'n',
        'ó' | 'ò' | 'ô' | 'ö' | 'õ' | 'ø' => 'o',
        'š' | 'ś' => 's',
        'ú' | 'ù' | 'û' | 'ü' => 'u',
        'ž' | 'ź' | 'ż' => 'z',
        letter => letter,
    };
    text.to_lowercase().chars().map(plain).collect()
}

/// The repository a link or `owner/name` is about.
pub fn repository(text: &str) -> Option<String> {
    let text = text.trim();
    // Without what a browser's address bar has after the path.
    let text = text.split(['?', '#']).next()?.trim_end_matches('/');
    let lower = text.to_ascii_lowercase();
    let hosts = [
        "https://github.com/",
        "http://github.com/",
        "https://www.github.com/",
        "www.github.com/",
        "github.com/",
        "git@github.com:",
    ];
    let host = hosts.iter().find(|host| lower.starts_with(**host));
    let path = host.map_or(text, |host| &text[host.len()..]);
    let mut parts = path.split('/');
    let (owner, name) = (parts.next()?, parts.next()?);
    let name = name.strip_suffix(".git").unwrap_or(name);
    // Only a link goes on after the name.
    if path == text && parts.next().is_some() {
        return None;
    }
    let valid = |part: &str| {
        let letter = |byte: u8| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte);
        !part.is_empty() && part.bytes().all(letter) && !part.bytes().all(|byte| byte == b'.')
    };
    (valid(owner) && valid(name)).then(|| format!("{owner}/{name}"))
}

/// What says which release of a theme is the one to install.
pub fn manifest_url(repo: &str) -> Option<String> {
    file_url(repo, "manifest.json")
}

/// Where a theme's stylesheet may be, the best place first: in the release that
/// its manifest names, which is the one Obsidian installs, or among its files.
/// Themes from before there were manifests have a file by another name.
pub fn stylesheet_urls(repo: &str, manifest: Option<&str>) -> Vec<String> {
    let manifest: Value = manifest
        .and_then(|text| serde_json::from_str(text).ok())
        .unwrap_or_default();
    let released = manifest["version"].as_str().and_then(|version| {
        let mut url = Url::parse("https://github.com").ok()?;
        url.path_segments_mut()
            .ok()?
            .extend(repo.split('/'))
            .extend(["releases", "download", version, "theme.css"]);
        Some(url.into())
    });
    let mut files = ["theme.css", "obsidian.css"];
    if manifest.is_null() {
        files.reverse();
    }
    let files = files.iter().filter_map(|file| file_url(repo, file));
    released.into_iter().chain(files).collect()
}

/// Where a theme's license may be, the best place first. Nearly all have it by one
/// of these names. GitHub knows the others as well, and is asked last, as it only
/// answers so many questions an hour.
pub fn license_urls(repo: &str) -> Vec<String> {
    let files = ["LICENSE", "LICENSE.md", "LICENSE.txt"];
    let files = files.iter().filter_map(|file| file_url(repo, file));
    let github = repository(repo).map(|repo| format!("{GITHUB_API}/repos/{repo}/license"));
    files.chain(github).collect()
}

const GITHUB_API: &str = "https://api.github.com";

fn file_url(repo: &str, path: &str) -> Option<String> {
    let mut url = Url::parse("https://raw.githubusercontent.com").ok()?;
    let path = path.trim().trim_start_matches("./").trim_start_matches('/');
    url.path_segments_mut()
        .ok()?
        .extend(repo.split('/'))
        .push("HEAD")
        .extend(path.split('/'));
    Some(url.into())
}

/// What's known of a theme that only a link was pasted to.
pub fn from_repository(repo: String) -> CommunityTheme {
    let (owner, name) = repo.split_once('/').unwrap_or(("", &repo));
    CommunityTheme {
        name: name.to_string(),
        author: owner.to_string(),
        screenshot: None,
        light: false,
        dark: false,
        downloads: 0,
        repo: repo.clone(),
    }
}

/// How often something was downloaded, in short.
pub fn readable_count(count: u64) -> String {
    match count {
        0..1_000 => count.to_string(),
        1_000..1_000_000 => format!("{}k", count / 1_000),
        _ => format!("{:.1}M", count as f64 / 1_000_000.),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str = r#"[
        {"name": "Nordic", "author": "One", "repo": "one/nordic", "screenshot": "a b.png ", "modes": ["dark"]},
        {"name": "Rosé Pine", "author": "Two", "repo": "two/pine", "screenshot": "./img/x.png", "modes": ["dark", "light"]},
        {"name": "Obsidian Nord", "author": "Three", "repo": "three/nord", "modes": ["light"], "legacy": true},
        {"name": "Bad", "repo": "../../etc"},
        {"nonsense": true}
    ]"#;
    const DOWNLOADS: &str =
        r#"{"Obsidian Nord": {"download": 50}, "Rosé Pine": {"download": 100}}"#;

    #[test]
    fn reads_the_list() {
        let themes = read_list(LIST, Some(DOWNLOADS)).unwrap();
        let names: Vec<_> = themes.iter().map(|theme| theme.name.as_str()).collect();
        assert_eq!(names, ["Rosé Pine", "Obsidian Nord", "Nordic"]);
        assert_eq!(
            themes[0].screenshot.as_deref(),
            Some("https://raw.githubusercontent.com/two/pine/HEAD/img/x.png")
        );
        assert!(themes[2]
            .screenshot
            .as_ref()
            .unwrap()
            .ends_with("a%20b.png"));
        assert!(themes[2].dark && !themes[2].light);
        // It's as good without the counts.
        assert_eq!(read_list(LIST, None).unwrap().len(), 3);
        assert_eq!(read_list(LIST, Some("<html>")).unwrap().len(), 3);
        assert!(read_list("<html>", None).is_err());
    }

    #[test]
    fn finds_themes() {
        let themes = read_list(LIST, Some(DOWNLOADS)).unwrap();
        let names = |query: &str| {
            let found = search(&themes, query);
            found
                .into_iter()
                .map(|index| themes[index].name.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(""), ["Rosé Pine", "Obsidian Nord", "Nordic"]);
        assert_eq!(names("nord"), ["Nordic", "Obsidian Nord"]);
        assert_eq!(names("obsidian nord")[0], "Obsidian Nord");
        assert_eq!(names("rose pine"), ["Rosé Pine"]);
        assert_eq!(names("three"), ["Obsidian Nord"]);
        assert_eq!(names("https://github.com/Two/pine"), ["Rosé Pine"]);
        assert!(names("missing").is_empty());
    }

    #[test]
    fn prefers_what_was_released() {
        let raw = "https://raw.githubusercontent.com/a/b/HEAD";
        let files = [format!("{raw}/theme.css"), format!("{raw}/obsidian.css")];
        let urls = stylesheet_urls("a/b", Some(r#"{"version": "1.2.0"}"#));
        let released = "https://github.com/a/b/releases/download/1.2.0/theme.css";
        assert_eq!(urls[0], released);
        assert_eq!(urls[1..], files);
        assert_eq!(stylesheet_urls("a/b", Some("{}")), files);
        let old: Vec<_> = files.iter().rev().cloned().collect();
        assert_eq!(stylesheet_urls("a/b", None), old);
        // It stays within the repository's releases.
        let urls = stylesheet_urls("a/b", Some(r#"{"version": "../../../x"}"#));
        assert!(
            urls[0].contains("/a/b/releases/download/..%2F"),
            "{}",
            urls[0]
        );
    }

    #[test]
    fn asks_github_for_a_license_last() {
        let urls = license_urls("a/b");
        assert!(urls[0].ends_with("/a/b/HEAD/LICENSE"));
        assert_eq!(urls[3], "https://api.github.com/repos/a/b/license");
        assert_eq!(urls.len(), 4);
    }

    #[test]
    fn reads_repositories() {
        for (text, repo) in [
            ("kepano/obsidian-minimal", Some("kepano/obsidian-minimal")),
            ("https://github.com/a/b", Some("a/b")),
            ("https://github.com/a/b.git", Some("a/b")),
            (" github.com/a/b/tree/main/src ", Some("a/b")),
            ("https://GitHub.com/A/b?tab=readme-ov-file", Some("A/b")),
            ("https://github.com/a/b#readme", Some("a/b")),
            ("git@github.com:a/b.git", Some("a/b")),
            ("nord", None),
            ("a/b/c", None),
            ("../..", None),
            ("light / dark", None),
            ("https://example.com/a/b", None),
            ("https://evil.example/github.com/a/b", None),
        ] {
            assert_eq!(repository(text).as_deref(), repo, "{text}");
        }
    }

    #[test]
    fn counts_are_short() {
        for (count, text) in [
            (7, "7"),
            (1_999, "1k"),
            (585_478, "585k"),
            (2_853_603, "2.9M"),
        ] {
            assert_eq!(readable_count(count), text);
        }
    }

    #[test]
    fn names_a_pasted_repository() {
        let theme = from_repository("kepano/flexoki-obsidian".to_string());
        assert_eq!(theme.name, "flexoki-obsidian");
        assert_eq!(theme.author, "kepano");
    }
}
