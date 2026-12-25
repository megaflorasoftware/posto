//! What the Search/Socials tab shows for a page: the text of each card and
//! where its images come from. Ported from the helpers inside
//! `SeoPreview.tsx`; the page's `<head>` is read by
//! [`posto_core::seo::head::parse_seo_head`].
//!
//! ```ignore
//! let seo = parse_seo_head(&session.fetch_page(route.clone())?); // blocks
//! let cards = SeoCards::new(&seo, &route, port, site_url.as_deref());
//! let image = seo_local_asset(cards.card_image.as_deref(), root, config, port, &cdn_urls);
//! let shown = seo_image_source(&image, |path| Path::new(path).exists()); // stats a file
//! ```

use crate::media::files::Reference;
use posto_core::media::sources::is_remote_media_url;
use posto_core::project::routes::readable_route;
use posto_core::seo::head::{truncate_seo_text, SeoData};
use posto_core::{Field, SiteConfig};
use serde_json::Map;

/// The address the cards show for the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SeoDisplayUrl {
    pub host: String,
    /// `example.com › blog › post`, as Google writes it.
    pub breadcrumb: String,
    pub full: String,
}

/// The page's canonical address (or `og:url`) when it has one, else where it is
/// on the site at `address`. The dev server's when that isn't known either.
///
/// Hugo and Jekyll make canonical addresses of the dev server's, which don't
/// count.
pub fn seo_display_url(
    seo: Option<&SeoData>,
    route: &str,
    port: u16,
    address: Option<&str>,
) -> SeoDisplayUrl {
    let is_public = |url: &str| {
        url::Url::parse(url)
            .is_ok_and(|url| !matches!(url.host_str(), Some("localhost" | "127.0.0.1") | None))
    };
    let on_site = address.map(|address| format!("{}{route}", address.trim_end_matches('/')));
    let canonical = seo
        .and_then(|seo| seo.canonical.clone().or_else(|| seo.og_url.clone()))
        .filter(|canonical| !canonical.is_empty())
        .filter(|canonical| on_site.is_none() || is_public(canonical))
        .or(on_site);
    if let Some(url) = canonical
        .as_deref()
        .and_then(|canonical| url::Url::parse(canonical).ok())
    {
        let host = url.host_str().unwrap_or_default().to_string();
        let path = match url.path() {
            "/" => String::new(),
            path => breadcrumb_path(&readable_route(path)),
        };
        return SeoDisplayUrl {
            breadcrumb: format!("{host}{path}"),
            host,
            full: canonical.unwrap_or_default(),
        };
    }
    let path = if route == "/" {
        String::new()
    } else {
        breadcrumb_path(&readable_route(route))
    };
    SeoDisplayUrl {
        host: "localhost".to_string(),
        breadcrumb: format!("localhost{path}"),
        full: format!("http://localhost:{port}{route}"),
    }
}

fn breadcrumb_path(path: &str) -> String {
    path.replace('/', " › ")
}

/// Each card's text, already clipped to what the real surface shows.
/// `None` is text the page is missing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SeoCards {
    pub url: SeoDisplayUrl,
    /// Google's site name: `og:site_name`, else the host.
    pub site_name: String,
    pub google_title: Option<String>,
    pub google_description: Option<String>,
    /// Shared by both Twitter / X cards.
    pub card_title: Option<String>,
    pub card_description: Option<String>,
    pub facebook_title: Option<String>,
    pub facebook_description: Option<String>,
    /// The page's `twitter:card` when it isn't the large card shown.
    pub twitter_card_note: Option<String>,
    /// `twitter:image`, else `og:image`, as written in the page.
    pub card_image: Option<String>,
    /// The page's icon, else `/favicon.ico`.
    pub favicon: String,
}

/// Messages for text the page is missing, by card line.
pub const MISSING_TITLE: &str = "Missing <title>";
pub const MISSING_DESCRIPTION: &str = "Missing meta description";
pub const MISSING_OG_TITLE: &str = "Missing og:title";
pub const MISSING_OG_DESCRIPTION: &str = "Missing og:description";

impl SeoCards {
    pub fn new(seo: &SeoData, route: &str, port: u16, address: Option<&str>) -> Self {
        let url = seo_display_url(Some(seo), route, port, address);
        // `a ?? b` in the TypeScript: the first value that is there, even
        // an empty one, which then counts as missing.
        let first = |values: &[&Option<String>]| {
            values
                .iter()
                .find_map(|value| value.as_ref())
                .filter(|value| !value.is_empty())
                .cloned()
        };
        let clip = |text: Option<String>, max| text.map(|text| truncate_seo_text(&text, max));
        Self {
            site_name: seo.og_site_name.clone().unwrap_or_else(|| url.host.clone()),
            google_title: clip(first(&[&seo.title, &seo.og_title]), 60),
            google_description: clip(first(&[&seo.description, &seo.og_description]), 160),
            card_title: clip(first(&[&seo.twitter_title, &seo.og_title, &seo.title]), 70),
            card_description: clip(
                first(&[
                    &seo.twitter_description,
                    &seo.og_description,
                    &seo.description,
                ]),
                125,
            ),
            facebook_title: clip(first(&[&seo.og_title, &seo.title]), 90),
            facebook_description: clip(first(&[&seo.og_description, &seo.description]), 110),
            twitter_card_note: seo
                .twitter_card
                .clone()
                .filter(|card| !card.is_empty() && card != "summary_large_image"),
            card_image: first(&[&seo.twitter_image, &seo.og_image]),
            favicon: seo
                .favicon
                .clone()
                .unwrap_or_else(|| "/favicon.ico".to_string()),
            url,
        }
    }
}

/// Where an image in the page's metadata can be read from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SeoAsset {
    /// A file in the site, or a CDN URL.
    pub path: Option<String>,
    /// The same image from the dev server, when the file can't be read.
    pub fallback_src: Option<String>,
}

/// Meta tags usually carry production URLs, so only the path matters: it
/// is looked up in the site's media folders and static files. Images on a
/// CDN have no local copy, so their URL is used as it is.
pub fn seo_local_asset(
    src: Option<&str>,
    root: &str,
    config: &SiteConfig,
    port: u16,
    cdn_public_urls: &[String],
) -> SeoAsset {
    let Some(src) = src.filter(|src| !src.is_empty()) else {
        return SeoAsset::default();
    };
    if cdn_public_urls
        .iter()
        .any(|base| src.starts_with(&format!("{base}/")))
    {
        return SeoAsset {
            path: Some(src.to_string()),
            fallback_src: None,
        };
    }
    let base = format!("http://localhost:{port}");
    let Some(pathname) = url::Url::parse(&base)
        .and_then(|base| base.join(src))
        .ok()
        .map(|url| url.path().to_string())
    else {
        return SeoAsset::default();
    };
    let reference = Reference {
        root,
        config,
        document: None,
        field: &Field::default(),
        values: &Map::new(),
        value: &pathname,
    };
    SeoAsset {
        path: reference.file(),
        fallback_src: Some(format!("{base}{pathname}")),
    }
}

/// The image to draw: the file while it exists, otherwise the dev server's
/// copy. `exists` is asked only about local paths.
pub fn seo_image_source(asset: &SeoAsset, exists: impl Fn(&str) -> bool) -> Option<String> {
    match &asset.path {
        Some(path) if is_remote_media_url(path) || exists(path) => Some(path.clone()),
        _ => asset.fallback_src.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use posto_core::MediaEntry;

    fn media() -> SiteConfig {
        SiteConfig {
            media: vec![MediaEntry {
                name: "images".into(),
                input: "src/assets".into(),
                output: "/assets".into(),
                ..MediaEntry::default()
            }],
            ..SiteConfig::default()
        }
    }

    #[test]
    fn shows_the_canonical_address_as_a_breadcrumb() {
        let seo = SeoData {
            canonical: Some("https://example.com/blog/post/".into()),
            og_url: Some("https://other.dev/".into()),
            ..SeoData::default()
        };
        assert_eq!(
            seo_display_url(Some(&seo), "/blog/post/", 4321, None),
            SeoDisplayUrl {
                host: "example.com".into(),
                breadcrumb: "example.com › blog › post › ".into(),
                full: "https://example.com/blog/post/".into(),
            }
        );
        let home = SeoData {
            og_url: Some("https://example.com:8080".into()),
            ..SeoData::default()
        };
        assert_eq!(
            seo_display_url(Some(&home), "/", 4321, None).breadcrumb,
            "example.com"
        );
    }

    #[test]
    fn falls_back_to_the_dev_server_address() {
        let local = |seo: Option<&SeoData>, route| seo_display_url(seo, route, 4321, None);
        assert_eq!(
            local(None, "/"),
            SeoDisplayUrl {
                host: "localhost".into(),
                breadcrumb: "localhost".into(),
                full: "http://localhost:4321/".into(),
            }
        );
        assert_eq!(local(None, "/a/b").breadcrumb, "localhost › a › b");
        // An empty canonical hides og:url, as `??` does.
        let empty = SeoData {
            canonical: Some(String::new()),
            og_url: Some("https://example.com/".into()),
            ..SeoData::default()
        };
        assert_eq!(local(Some(&empty), "/").host, "localhost");
        let broken = SeoData {
            canonical: Some("not a url".into()),
            ..SeoData::default()
        };
        assert_eq!(local(Some(&broken), "/").host, "localhost");
    }

    #[test]
    fn falls_back_to_the_sites_address() {
        let full = |canonical: Option<&str>, route| {
            let seo = SeoData {
                canonical: canonical.map(str::to_string),
                ..SeoData::default()
            };
            seo_display_url(Some(&seo), route, 4321, Some("https://me.dev/docs/"))
        };
        let url = full(None, "/h%C3%A9/");
        assert_eq!(url.full, "https://me.dev/docs/h%C3%A9/");
        assert_eq!(url.breadcrumb, "me.dev › docs › hé › ");
        let hugo = Some("http://localhost:1313/docs/a/");
        assert_eq!(full(hugo, "/a/").full, "https://me.dev/docs/a/");
        let own = Some("https://other.dev/a/");
        assert_eq!(full(own, "/a/").full, "https://other.dev/a/");
    }

    #[test]
    fn cards_pick_tags_in_each_surface_s_order() {
        let seo = SeoData {
            title: Some("Title".into()),
            description: Some("Description".into()),
            og_title: Some("OG title".into()),
            og_description: Some(String::new()),
            twitter_title: Some("Tweet title".into()),
            twitter_card: Some("summary".into()),
            og_image: Some("/og.png".into()),
            ..SeoData::default()
        };
        let cards = SeoCards::new(&seo, "/", 4321, None);
        assert_eq!(cards.google_title.as_deref(), Some("Title"));
        assert_eq!(cards.google_description.as_deref(), Some("Description"));
        assert_eq!(cards.card_title.as_deref(), Some("Tweet title"));
        // og:description is there but empty, so it counts as missing.
        assert_eq!(cards.card_description, None);
        assert_eq!(cards.facebook_title.as_deref(), Some("OG title"));
        assert_eq!(cards.facebook_description, None);
        assert_eq!(cards.twitter_card_note.as_deref(), Some("summary"));
        assert_eq!(cards.card_image.as_deref(), Some("/og.png"));
        assert_eq!(cards.favicon, "/favicon.ico");
        assert_eq!(cards.site_name, "localhost");

        let large = SeoData {
            twitter_card: Some("summary_large_image".into()),
            og_site_name: Some("My site".into()),
            ..SeoData::default()
        };
        let cards = SeoCards::new(&large, "/", 4321, None);
        assert_eq!(cards.twitter_card_note, None);
        assert_eq!(cards.site_name, "My site");
        assert_eq!(cards.google_title, None);
    }

    #[test]
    fn cards_clip_long_text() {
        let seo = SeoData {
            title: Some("word ".repeat(20)),
            ..SeoData::default()
        };
        let cards = SeoCards::new(&seo, "/", 4321, None);
        let google = cards.google_title.expect("title");
        assert!(google.ends_with('…'));
        assert_eq!(google.chars().count(), 60);
        assert_eq!(cards.card_title.expect("title").chars().count(), 70);
        assert_eq!(cards.facebook_title.expect("title").chars().count(), 90);
    }

    #[test]
    fn finds_images_in_media_then_public() {
        let cdn = vec!["https://cdn.example.com".to_string()];
        let config = SiteConfig::default();
        let asset =
            |src, config: &SiteConfig| seo_local_asset(Some(src), "/site", config, 4321, &cdn);
        assert_eq!(
            asset("https://example.com/assets/a.png", &media()),
            SeoAsset {
                path: Some("/site/src/assets/a.png".into()),
                fallback_src: Some("http://localhost:4321/assets/a.png".into()),
            }
        );
        assert_eq!(
            asset("/og/card.png?v=2", &media()),
            SeoAsset {
                path: Some("/site/public/og/card.png".into()),
                fallback_src: Some("http://localhost:4321/og/card.png".into()),
            }
        );
        assert_eq!(
            asset("card.png", &config).path.as_deref(),
            Some("/site/public/card.png")
        );
        assert_eq!(
            asset("https://cdn.example.com/x/y.jpg", &media()),
            SeoAsset {
                path: Some("https://cdn.example.com/x/y.jpg".into()),
                fallback_src: None,
            }
        );
        assert_eq!(
            seo_local_asset(None, "/site", &config, 4321, &cdn),
            SeoAsset::default()
        );
        assert_eq!(
            seo_local_asset(Some(""), "/site", &config, 4321, &cdn),
            SeoAsset::default()
        );
    }

    #[test]
    fn draws_the_file_or_the_dev_server_copy() {
        let asset = SeoAsset {
            path: Some("/site/public/a.png".into()),
            fallback_src: Some("http://localhost:1/a.png".into()),
        };
        assert_eq!(
            seo_image_source(&asset, |_| true).as_deref(),
            Some("/site/public/a.png")
        );
        assert_eq!(
            seo_image_source(&asset, |_| false).as_deref(),
            Some("http://localhost:1/a.png")
        );
        let remote = SeoAsset {
            path: Some("https://cdn.example.com/a.png".into()),
            fallback_src: None,
        };
        assert_eq!(
            seo_image_source(&remote, |_| false).as_deref(),
            Some("https://cdn.example.com/a.png")
        );
        assert_eq!(seo_image_source(&SeoAsset::default(), |_| true), None);
    }
}
