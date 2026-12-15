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

/// The site's URL from, in order of confidence: the framework config (the
/// adapter's sources, such as Astro's `site`), `public/CNAME`, then
/// package.json's `homepage`. Blocks. An unreadable candidate stops the
/// search with an error rather than passing for a missing file.
pub fn resolve_site_url(
    root: &str,
    adapter: &dyn ProjectAdapter,
    io: &dyn ProjectIo,
) -> Result<Option<String>, String> {
    for candidate in adapter.site_url_sources(root) {
        if let Some(source) = io.read_text_file_optional(&candidate.path)? {
            if source.is_empty() {
                continue;
            }
            let extracted = (candidate.extract)(&source).unwrap_or_default();
            if let Some(url) = normalize_url(&extracted) {
                return Ok(Some(url));
            }
        }
    }

    if let Some(cname) = io.read_text_file_optional(&format!("{root}/public/CNAME"))? {
        let host = cname
            .split('\n')
            .map(|line| line.strip_suffix('\r').unwrap_or(line))
            .find(|line| !crate::date_values::js_trim(line).is_empty());
        if let Some(url) = host.and_then(normalize_url) {
            return Ok(Some(url));
        }
    }

    if let Some(package) = io.read_text_file_optional(&format!("{root}/package.json"))? {
        // A malformed package.json has nothing to say.
        if let Ok(Value::Object(package)) = serde_json::from_str::<Value>(&package) {
            if let Some(url) = package
                .get("homepage")
                .and_then(Value::as_str)
                .and_then(normalize_url)
            {
                return Ok(Some(url));
            }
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
