//! The one [`Backend`] every window works through.

use gpui_kit::{App, Global, Task};
use posto_backend::{devserver, Backend};

struct AppBackend(Backend);

impl Global for AppBackend {}

pub fn init(cx: &mut App) {
    let backend = open();
    cx.background_executor()
        .spawn({
            let backend = backend.clone();
            async move { devserver::kill_stale_servers(&backend) }
        })
        .detach();
    cx.on_app_quit(|_| async { devserver::kill_all_servers() })
        .detach();
    cx.set_global(AppBackend(backend));
}

/// Keeps everything in a folder of a test's own.
#[cfg(test)]
pub fn init_in(root: &std::path::Path, cx: &mut App) {
    cx.set_global(AppBackend(Backend::new(posto_backend::AppDirs::in_root(
        root,
    ))));
}

pub fn backend(cx: &App) -> Backend {
    cx.global::<AppBackend>().0.clone()
}

/// Runs blocking work on a background thread.
pub fn run<T: Send + 'static>(
    cx: &App,
    work: impl FnOnce(Backend) -> T + Send + 'static,
) -> Task<T> {
    let backend = backend(cx);
    cx.background_executor().spawn(async move { work(backend) })
}

/// Debug builds keep everything in `POSTO_DATA_DIR` when it's set, so trying
/// something out can't touch the installed app's settings or its dev server.
fn open() -> Backend {
    if cfg!(debug_assertions) {
        if let Some(root) = std::env::var_os("POSTO_DATA_DIR") {
            return Backend::new(posto_backend::AppDirs::in_root(root.as_ref()));
        }
    }
    Backend::desktop()
}
