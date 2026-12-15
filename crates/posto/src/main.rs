#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod preview;
mod rich_text;
mod sidebar;
mod theme;
mod ui;
mod workspace;

use gpui_kit::assets::AllAssets;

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

/// `posto <folder>` opens that site straight away.
fn site_argument() -> Option<workspace::Site> {
    let path = std::env::args_os().nth(1)?;
    let root = std::fs::canonicalize(path)
        .ok()
        .filter(|path| path.is_dir())?;
    Some(workspace::Site {
        repo_root: root.clone(),
        root,
    })
}

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    application().with_assets(AllAssets).run(|cx| {
        gpui_kit::init(cx);
        app::init(cx);
        app::open_window(site_argument(), cx);
        cx.activate(true);
    });
}
