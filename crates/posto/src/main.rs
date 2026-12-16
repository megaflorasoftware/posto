#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

// GPUI's macros name the crate they come from.
extern crate gpui_kit as gpui;

mod about;
mod app;
mod backend;
mod editor;
mod file_session;
mod form;
mod github;
mod media;
mod preferences;
mod preview;
mod publish;
mod rich_text;
mod schema;
mod seo;
mod settings_dialog;
mod sidebar;
mod site;
mod spelling;
mod theme;
mod ui;
mod updater;
mod web_images;
mod workspace;

use gpui_kit::assets::AllAssets;
use gpui_kit::TaskExt as _;
use std::path::PathBuf;
use workspace::Open;

/// The preview is a WebKitGTK view, which can only be embedded under X11, so
/// the whole app runs there (through XWayland on a Wayland desktop).
#[cfg(target_os = "linux")]
fn application() -> gpui_kit::Application {
    gpui_kit::platform::linux(gpui_kit::WindowingModes::X11)
}

#[cfg(not(target_os = "linux"))]
fn application() -> gpui_kit::Application {
    gpui_kit::application()
}

/// Without a graphics card, as in many virtual machines, the only Vulkan
/// driver is Mesa's software one. GPUI picks it, and it shows nothing at all
/// in GPUI's windows. With no Vulkan driver GPUI uses OpenGL, which works.
#[cfg(target_os = "linux")]
fn avoid_software_vulkan() {
    let exists = |path: &str| std::path::Path::new(path).exists();
    let render_node = std::fs::read_dir("/dev/dri").is_ok_and(|devices| {
        devices
            .flatten()
            .any(|device| device.file_name().to_string_lossy().starts_with("renderD"))
    });
    let graphics = render_node || exists("/dev/nvidia0") || exists("/dev/dxg");
    let chosen = ["VK_ICD_FILENAMES", "VK_DRIVER_FILES"]
        .iter()
        .any(|name| std::env::var_os(name).is_some());
    if !graphics && !chosen {
        std::env::set_var("VK_ICD_FILENAMES", "/nonexistent");
    }
}

/// `posto <folder>` opens that site instead of the last one.
fn folder_argument() -> Option<PathBuf> {
    full_path(std::env::args_os().nth(1)?.as_ref()).filter(|path| path.is_dir())
}

/// The folder's whole path. On Windows `canonicalize` would give the
/// `\\?\` form, which doesn't allow the `/` in site paths.
fn full_path(path: &std::path::Path) -> Option<PathBuf> {
    match cfg!(windows) {
        true => std::path::absolute(path),
        false => std::fs::canonicalize(path),
    }
    .ok()
}

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    // An app opened from the Finder or Dock doesn't get the shell's PATH, which
    // is where Node usually is. No other thread is running yet.
    if let Err(error) = posto_backend::env::fix_path_env() {
        log::warn!("could not read the shell's PATH: {error}");
    }
    #[cfg(target_os = "linux")]
    avoid_software_vulkan();
    let application = application().with_assets(AllAssets);
    application.on_reopen(app::reopen);
    application.run(|cx| {
        gpui_kit::init(cx);
        backend::init(cx);
        preferences::init(cx);
        publish::sources::init(cx);
        web_images::init(cx);
        app::init(cx);
        let open = folder_argument().map_or(Open::LastSite, Open::Repository);
        app::open_window(open, cx).detach_and_log_err(cx);
        cx.activate(true);
        updater::init(cx);
    });
}
