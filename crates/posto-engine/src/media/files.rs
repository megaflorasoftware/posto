//! The files behind the addresses that a site's content has, and the images a
//! page keeps beside it.

use super::image_library_references::default_library_media;
use posto_core::js::decode_uri_component;
use posto_core::media::paths::{
    media_input_path, resolve_media, resolve_media_for_value, resolve_relative_media_path,
};
use posto_core::media::sources::is_remote_media_url;
use posto_core::project::layout::first_existing;
use posto_core::{Field, MediaEntry, SiteConfig};
use serde_json::{Map, Value};

/// Something in a site's content that may refer to a file.
pub struct Reference<'a> {
    pub root: &'a str,
    pub config: &'a SiteConfig,
    /// The document it's in, unless it's on a page.
    pub document: Option<&'a str>,
    /// The field it's the value of; the default one for any other text.
    pub field: &'a Field,
    /// The document's values, which a media folder can depend on.
    pub values: &'a Map<String, Value>,
    pub value: &'a str,
}

impl Reference<'_> {
    /// The local files it could mean, the most specific place first.
    pub fn candidates(&self) -> Vec<String> {
        let (root, config, value) = (self.root, self.config, self.value);
        if value.is_empty() || is_remote_media_url(value) {
            return Vec::new();
        }
        // Malformed escapes stay as they are.
        let decoded = decode_uri_component(value).unwrap_or_else(|| value.to_string());
        let rooted = value.starts_with('/');
        let beside = || {
            let document = self.document.filter(|_| !rooted)?;
            resolve_relative_media_path(document, value)
        };
        let of_page = value.starts_with('.')
            || self
                .document
                .is_some_and(|document| config.layout.page_folder(root, document).is_some());
        let media: Vec<MediaEntry> = [
            resolve_media_for_value(config, self.field, value, self.values),
            resolve_media(config, self.field, Some(self.values)),
        ]
        .into_iter()
        .flatten()
        .chain(config.media.iter().cloned())
        .chain(
            config
                .media_libraries
                .iter()
                .flatten()
                .map(default_library_media),
        )
        .collect();
        let address = format!("/{}", value.trim_start_matches('/'));
        let mut files: Vec<String> = Vec::new();
        let found = beside()
            .filter(|_| of_page)
            .into_iter()
            .chain(
                media
                    .iter()
                    .filter_map(|media| media_input_path(root, media, &decoded, self.document)),
            )
            .chain(config.layout.files_at(root, &address))
            .chain(beside());
        for file in found {
            if !files.contains(&file) {
                files.push(file);
            }
        }
        files
    }

    /// The file it means: of the candidates the first there is, or else where
    /// it would be. Looks at the disk if there are several.
    pub fn file(&self) -> Option<String> {
        first_existing(self.candidates(), |path| {
            std::path::Path::new(path).is_file()
        })
    }
}

/// The images of a page as a media folder of its own.
pub fn page_media(root: &str, config: &SiteConfig, document: &str) -> Option<MediaEntry> {
    let folder = config.layout.page_folder(root, document)?;
    Some(MediaEntry {
        name: "page".to_string(),
        output: folder.clone(),
        input: folder,
        relative: Some(true),
        ..MediaEntry::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use posto_core::project::layout::{SiteLayout, SourceFolder, StaticFolder};

    fn hugo() -> SiteConfig {
        let layout = SiteLayout {
            static_folders: vec![StaticFolder::at_top("static")],
            source_folders: vec![SourceFolder {
                path: "assets".into(),
                url: Some(String::new()),
            }],
            base: "/docs".into(),
            page_files: true,
            ..SiteLayout::default()
        };
        SiteConfig {
            media: layout.media(),
            layout,
            ..SiteConfig::default()
        }
    }

    fn candidates(config: &SiteConfig, document: &str, value: &str) -> Vec<String> {
        Reference {
            root: "/site",
            config,
            document: Some(document),
            field: &Field::default(),
            values: &Map::new(),
            value,
        }
        .candidates()
    }

    #[test]
    fn a_page_with_its_own_folder_is_looked_in_first() {
        let config = hugo();
        assert_eq!(
            candidates(&config, "/site/content/trip/index.md", "a%20b.png"),
            [
                "/site/content/trip/a b.png",
                "/site/static/a b.png",
                "/site/assets/a b.png"
            ]
        );
        assert_eq!(
            candidates(&config, "/site/content/trip.md", "a.png"),
            [
                "/site/static/a.png",
                "/site/assets/a.png",
                "/site/content/a.png"
            ]
        );
        assert_eq!(
            candidates(&config, "/site/content/trip/index.md", "/docs/a.png")[0..1],
            ["/site/static/docs/a.png"]
        );
        assert!(
            candidates(&config, "/site/content/trip/index.md", "/docs/a.png")
                .contains(&"/site/static/a.png".to_string())
        );
    }
}
