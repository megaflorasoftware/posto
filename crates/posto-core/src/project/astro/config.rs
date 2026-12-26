//! Where an Astro site keeps things and how it's served, from its config.

use crate::js::JsValue;
use crate::project::astro::config_source::{source_folder, ASTRO_CONFIGS};
use crate::project::dev_server::{FrameworkServer, SingleServer};
use crate::project::js_config::JsConfig;
use crate::project::layout::{SiteLayout, SourceFolder, StaticFolder};
use crate::project::package_json::PackageJson;
use crate::project::settings::{base_path, folder_or};
use crate::types::ProjectIo;

static ASTRO: SingleServer = SingleServer {
    label: "Astro",
    command: ("astro", "dev"),
    // Versions without it take no notice of it.
    beside: "--ignore-lock",
    instead: "--force",
    refusal: "Another astro dev server is already running",
    since: "7.1",
};

pub(crate) fn astro_config(root: &str, io: &dyn ProjectIo) -> JsConfig {
    JsConfig::read(root, ASTRO_CONFIGS, io)
}

/// The major version of a package that the site has installed or, without it,
/// that its `package.json` asks for.
pub(crate) fn major_version(root: &str, io: &dyn ProjectIo, package: &str) -> Option<u32> {
    let read = |path: String| {
        let source = io.read_text_file_optional(&path).ok().flatten()?;
        PackageJson::parse(&source).ok()
    };
    read(format!("{root}/node_modules/{package}/package.json"))
        .and_then(|installed| installed.major())
        .or_else(|| read(format!("{root}/package.json"))?.major_of(package))
}

/// How Astro names the entries of a collection without a loader. With one, an
/// ID is the entry's `slug` or else its path, slugified.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OldIds {
    /// Before Astro 6, that's its `slug`, and its `id` is its file.
    Beside,
    /// Later, with `legacy.collectionsBackwardsCompat`, the file is its ID when
    /// it has no `slug`.
    Instead,
}

pub(crate) fn old_ids(root: &str, io: &dyn ProjectIo) -> Option<OldIds> {
    if major_version(root, io, "astro").is_some_and(|version| version < 6) {
        return Some(OldIds::Beside);
    }
    let config = astro_config(root, io);
    let compatible = config.get(&["legacy", "collectionsBackwardsCompat"]);
    (*compatible == JsValue::Bool(true)).then_some(OldIds::Instead)
}

pub(crate) fn astro_server(root: &str, io: &dyn ProjectIo) -> FrameworkServer {
    FrameworkServer {
        command: Some("npx astro dev --ignore-lock --port {port}".into()),
        plain_files: false,
        tool: None,
        single: Some(&ASTRO),
        base_path: base_path(astro_config(root, io).text(&["base"])),
    }
}

pub(crate) fn astro_output(root: &str, io: &dyn ProjectIo) -> Vec<String> {
    vec![folder_or(astro_config(root, io).text(&["outDir"]), "dist")]
}

pub(crate) fn astro_layout(root: &str, io: &dyn ProjectIo, output: &[String]) -> SiteLayout {
    let public = astro_config(root, io).text(&["publicDir"]);
    SiteLayout {
        source_folders: vec![SourceFolder {
            path: source_folder(root, io).unwrap_or_else(|| "src".into()),
            url: None,
        }],
        base: astro_server(root, io).base_path,
        page_files: true,
        ..SiteLayout::of(vec![StaticFolder::at_top(&folder_or(public, "public"))])
    }
    .outside(output)
}
