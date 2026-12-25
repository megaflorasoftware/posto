//! Where an Astro site keeps things and how it's served, from its config.

use crate::project::astro::config_source::{source_folder, ASTRO_CONFIGS};
use crate::project::dev_server::{FrameworkServer, SingleServer};
use crate::project::js_config::JsConfig;
use crate::project::layout::{SiteLayout, SourceFolder, StaticFolder};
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
