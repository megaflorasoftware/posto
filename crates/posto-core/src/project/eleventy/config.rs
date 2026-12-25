//! Where an Eleventy site keeps things and how it's served, from its config.

use crate::project::dev_server::FrameworkServer;
use crate::project::js_config::JsConfig;
use crate::project::settings::{base_path, folder_or, with_output};
use crate::types::ProjectIo;

/// What the config can be called, in the order Eleventy looks for them.
pub(crate) const CONFIGS: [&str; 4] = [
    ".eleventy.js",
    "eleventy.config.js",
    "eleventy.config.cjs",
    "eleventy.config.mjs",
];

pub(crate) fn eleventy_config(root: &str, io: &dyn ProjectIo) -> JsConfig {
    JsConfig::read(root, CONFIGS, io)
}

pub(crate) fn eleventy_server(root: &str, io: &dyn ProjectIo) -> FrameworkServer {
    FrameworkServer {
        command: Some("npx @11ty/eleventy --serve --port {port}".into()),
        plain_files: false,
        tool: None,
        single: None,
        base_path: base_path(eleventy_config(root, io).text(&["pathPrefix"])),
    }
}

/// The folder of the site's templates; empty for all of the site.
pub(crate) fn eleventy_input(root: &str, io: &dyn ProjectIo) -> String {
    let config = eleventy_config(root, io);
    let configured = config.text(&["dir", "input"]);
    folder_or(configured.or_else(|| config.given("setInputDirectory")), "")
}

pub(crate) fn eleventy_output(root: &str, io: &dyn ProjectIo) -> Vec<String> {
    let config = eleventy_config(root, io);
    let configured = config.text(&["dir", "output"]);
    let configured = configured.or_else(|| config.given("setOutputDirectory"));
    with_output(folder_or(configured, "_site"), &[".cache"])
}
