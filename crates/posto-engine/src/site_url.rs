//! The open site's public URL, for links to the live page. Ported from
//! `useSiteUrl.ts`.

use posto_core::project::adapter::ProjectAdapter;
use posto_core::ProjectIo;
use serde_json::Value;

/// A URL as the browser would write it, adding `https://` when there's no
/// scheme. `None` when it isn't one.
pub fn normalize_url(value: &str) -> Option<String> {
    let trimmed = crate::date_values::js_trim(value);
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    let with_protocol = if lower.starts_with("http://") || lower.starts_with("https://") {
        trimmed.to_string()
    } else {
        format!("https://{trimmed}")
    };
    url::Url::parse(&with_protocol).ok().map(String::from)
}

/// The host a URL is at, with its port if it names one.
pub fn site_host(url: &str) -> Option<String> {
    let url = url::Url::parse(url).ok()?;
    let host = url.host_str()?;
    Some(match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_string(),
    })
}

/// Whether a starter or a dev server would have put it there.
fn is_placeholder(url: &url::Url) -> bool {
    let host = url.host_str().unwrap_or_default();
    let host = host.strip_prefix("www.").unwrap_or(host);
    matches!(
        host,
        "localhost"
            | "127.0.0.1"
            | "0.0.0.0"
            | "[::1]"
            | "example.com"
            | "example.org"
            | "example.net"
    ) || host.ends_with(".localhost")
}

/// Whether it's about the site's code, such as its repository, and not the
/// site itself.
fn is_code_host(url: &url::Url) -> bool {
    let host = url.host_str().unwrap_or_default();
    let host = host.strip_prefix("www.").unwrap_or(host);
    [
        "github.com",
        "gitlab.com",
        "bitbucket.org",
        "codeberg.org",
        "git.sr.ht",
        "sr.ht",
        "npmjs.com",
    ]
    .contains(&host)
}

/// The address of the site's first page: `base_path` is added if the address
/// doesn't have it yet.
fn site_address(address: &str, base_path: &str) -> Option<String> {
    let mut url = url::Url::parse(&normalize_url(address)?).ok()?;
    if is_placeholder(&url) {
        return None;
    }
    if !base_path.is_empty() && !url.path().trim_end_matches('/').ends_with(base_path) {
        let path = format!("{}{base_path}/", url.path().trim_end_matches('/'));
        url.set_path(&path);
    }
    Some(url.into())
}

fn base_path(root: &str, adapter: &dyn ProjectAdapter, io: &dyn ProjectIo) -> String {
    let server = adapter.dev_server(root, io);
    server.map(|server| server.base_path).unwrap_or_default()
}

/// The URL in the framework's config, such as Astro's `site`. Blocks.
pub fn configured_site_url(
    root: &str,
    adapter: &dyn ProjectAdapter,
    io: &dyn ProjectIo,
) -> Option<String> {
    let address = adapter.site_address(root, io)?;
    // Hugo's can do without a scheme, or be no more than a path.
    let address = match address.strip_prefix("//") {
        Some(rest) => format!("https://{rest}"),
        None => address,
    };
    let (scheme, _) = address.split_once("://")?;
    ["http", "https"]
        .contains(&scheme.to_ascii_lowercase().as_str())
        .then(|| site_address(&address, &base_path(root, adapter, io)))?
}

/// The site's URL from, in order of confidence: the framework config (see
/// [`configured_site_url`]), the `CNAME` that GitHub Pages reads from the
/// built site or the repository, then package.json's `homepage`. Blocks. An
/// unreadable candidate stops the search with an error rather than passing for
/// a missing file.
pub fn resolve_site_url(
    root: &str,
    adapter: &dyn ProjectAdapter,
    io: &dyn ProjectIo,
) -> Result<Option<String>, String> {
    if let Some(url) = configured_site_url(root, adapter, io) {
        return Ok(Some(url));
    }

    let base_path = base_path(root, adapter, io);
    let mut folders = adapter.static_folders(root, io);
    folders.push(String::new());
    for folder in folders {
        let path = format!("{root}/{folder}/CNAME").replace("//", "/");
        let Some(cname) = io.read_text_file_optional(&path)? else {
            continue;
        };
        let host = cname
            .split('\n')
            .map(|line| line.strip_suffix('\r').unwrap_or(line))
            .find(|line| !crate::date_values::js_trim(line).is_empty());
        if let Some(url) = host.and_then(|host| site_address(host, &base_path)) {
            return Ok(Some(url));
        }
    }

    if let Some(package) = io.read_text_file_optional(&format!("{root}/package.json"))? {
        // A malformed package.json has nothing to say.
        if let Ok(Value::Object(package)) = serde_json::from_str::<Value>(&package) {
            let homepage = package.get("homepage").and_then(Value::as_str);
            let homepage = homepage.and_then(normalize_url);
            let url = homepage.and_then(|homepage| url::Url::parse(&homepage).ok());
            return Ok(url
                .filter(|url| !is_code_host(url) && !is_placeholder(url))
                .map(String::from));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use posto_core::project::detect::ProjectType;
    use posto_core::project::registry::project_adapter;
    use posto_core::{DirFile, PathKind};
    use std::collections::BTreeMap;

    struct Files(BTreeMap<&'static str, &'static str>);

    impl ProjectIo for Files {
        fn path_exists(&self, path: &str, _: Option<PathKind>) -> Result<bool, String> {
            Ok(self.0.contains_key(path))
        }
        fn read_text_file_optional(&self, path: &str) -> Result<Option<String>, String> {
            Ok(self.0.get(path).map(|text| text.to_string()))
        }
        fn list_dir_files_optional(
            &self,
            _: &str,
            _: &[&str],
        ) -> Result<Option<Vec<DirFile>>, String> {
            Ok(None)
        }
    }

    fn resolve(files: &[(&'static str, &'static str)]) -> Option<String> {
        let io = Files(files.iter().copied().collect());
        resolve_site_url("/site", project_adapter(ProjectType::Generic), &io).expect("readable")
    }

    #[test]
    fn normalizes_urls() {
        assert_eq!(
            normalize_url(" example.com ").as_deref(),
            Some("https://example.com/")
        );
        assert_eq!(
            normalize_url("HTTP://Example.com/a").as_deref(),
            Some("http://example.com/a")
        );
        assert_eq!(normalize_url(""), None);
        assert_eq!(normalize_url("http://"), None);
    }

    fn configured(kind: ProjectType, path: &'static str, source: &'static str) -> Option<String> {
        let package = ("/site/package.json", r#"{"homepage":"https://x.dev"}"#);
        let io = Files([(path, source), package].into_iter().collect());
        configured_site_url("/site", project_adapter(kind), &io)
    }

    #[test]
    fn frameworks_know_their_address() {
        let astro = |source| configured(ProjectType::Astro, "/site/astro.config.mjs", source);
        assert_eq!(
            astro("export default { /* site: 'https://old.dev', */ site: 'https://me.github.io', base: 'repo' }")
                .as_deref(),
            Some("https://me.github.io/repo/")
        );
        assert_eq!(astro("export default {}"), None);
        assert_eq!(
            astro("export default { site: 'https://example.com' }"),
            None
        );
        assert_eq!(
            astro("export default { site: 'http://localhost:4321' }"),
            None
        );

        let hugo = |source| configured(ProjectType::Hugo, "/site/hugo.toml", source);
        assert_eq!(
            hugo("baseURL = 'https://me.dev/blog/'").as_deref(),
            Some("https://me.dev/blog/")
        );
        assert_eq!(
            hugo("baseURL = '//me.dev'").as_deref(),
            Some("https://me.dev/")
        );
        assert_eq!(hugo("baseURL = '/blog/'"), None);
        assert_eq!(hugo("baseURL = 'https://example.org/'"), None);

        let jekyll = |source| configured(ProjectType::Jekyll, "/site/_config.yml", source);
        assert_eq!(
            jekyll("url: https://me.dev # live\nbaseurl: /docs").as_deref(),
            Some("https://me.dev/docs/")
        );
        assert_eq!(jekyll("url: \"\"\nbaseurl: /docs"), None);
    }

    #[test]
    fn a_cname_is_where_the_framework_serves_it_from() {
        let find = |kind, files: &[(&'static str, &'static str)]| {
            let io = Files(files.iter().copied().collect());
            resolve_site_url("/site", project_adapter(kind), &io).expect("readable")
        };
        let hugo = [
            ("/site/static/CNAME", "me.dev\n"),
            ("/site/hugo.toml", "baseURL = '/'"),
        ];
        assert_eq!(
            find(ProjectType::Hugo, &hugo).as_deref(),
            Some("https://me.dev/")
        );
        let config = "export default { publicDir: './files', base: '/docs' }";
        let astro = [
            ("/site/files/CNAME", "me.dev"),
            ("/site/astro.config.mjs", config),
        ];
        assert_eq!(
            find(ProjectType::Astro, &astro).as_deref(),
            Some("https://me.dev/docs/")
        );
        for kind in [
            ProjectType::Jekyll,
            ProjectType::Eleventy,
            ProjectType::Generic,
        ] {
            let url = find(kind, &[("/site/CNAME", "me.dev")]);
            assert_eq!(url.as_deref(), Some("https://me.dev/"));
        }
    }

    #[test]
    fn a_repository_is_not_the_site() {
        for homepage in [
            "https://github.com/someone/starter#readme",
            "https://www.gitlab.com/someone/starter",
            "https://example.org",
            "http://localhost:3000",
        ] {
            let package = format!(r#"{{"homepage":"{homepage}"}}"#);
            let files = [("/site/package.json", &*package.leak())];
            assert_eq!(resolve(&files), None, "{homepage}");
        }
        let pages = r#"{"homepage":"https://someone.github.io/site"}"#;
        assert_eq!(
            resolve(&[("/site/package.json", pages)]).as_deref(),
            Some("https://someone.github.io/site")
        );
    }

    #[test]
    fn a_host_is_without_scheme_and_path() {
        let host = |url| site_host(url);
        assert_eq!(
            host("https://www.example.com/docs/").as_deref(),
            Some("www.example.com")
        );
        assert_eq!(
            host("http://example.com:8080/").as_deref(),
            Some("example.com:8080")
        );
        assert_eq!(host("nothing"), None);
    }

    #[test]
    fn falls_back_from_cname_to_package_json() {
        assert_eq!(
            resolve(&[
                ("/site/public/CNAME", "\n  blog.example.com\n"),
                ("/site/package.json", r#"{"homepage":"https://x.dev"}"#)
            ])
            .as_deref(),
            Some("https://blog.example.com/")
        );
        assert_eq!(
            resolve(&[("/site/package.json", r#"{"homepage":"x.dev/docs"}"#)]).as_deref(),
            Some("https://x.dev/docs")
        );
        assert_eq!(resolve(&[("/site/package.json", "{ broken")]), None);
    }
}
