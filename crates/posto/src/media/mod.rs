//! Browsing, choosing and managing the site's images and other media.

mod browser;
mod credential;
mod drag;
mod grid;
mod import;
mod index;
mod manage;
mod pickers;
mod sidebar;
mod tabs;

pub use drag::MediaDrag;
pub use import::import_dropped;
pub use index::MediaIndex;
pub use pickers::{edit_image, pick_field_image, pick_media, MediaTarget};
pub use sidebar::MediaSidebar;

use crate::file_session::FileSession;
use crate::site::SiteSession;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{Sizable as _, WindowExt as _};
use gpui_kit::*;
use posto_backend::Backend;
use posto_core::{FileGroup, PagesConfig};
use std::path::PathBuf;
use std::sync::Arc;

/// The site, and the open file that changes to its media may rewrite.
#[derive(Clone)]
pub struct MediaContext {
    pub site: Entity<SiteSession>,
    pub session: Entity<FileSession>,
}

impl MediaContext {
    pub fn index(&self, cx: &App) -> Entity<MediaIndex> {
        self.site.read(cx).media.clone()
    }

    pub fn root(&self, cx: &App) -> String {
        self.site.read(cx).root()
    }

    pub fn config(&self, cx: &App) -> Arc<PagesConfig> {
        self.site.read(cx).data.schemas.config.clone()
    }

    pub fn groups(&self, cx: &App) -> Arc<Vec<FileGroup>> {
        self.site.read(cx).data.groups.clone()
    }

    /// Reads the media and the site again.
    pub fn refresh(&self, cx: &mut App) {
        self.index(cx).update(cx, |index, cx| index.refresh(cx));
        self.site.update(cx, |site, cx| site.refresh([], cx));
    }

    /// Runs work that moves, renames or deletes media, which can rewrite the
    /// documents that mention it. Open edits are saved first so none are lost,
    /// and everything is read again after.
    pub fn change<T: Send + 'static>(
        &self,
        work: impl FnOnce(Backend) -> T + Send + 'static,
        cx: &mut App,
    ) -> Task<Option<T>> {
        let index = self.index(cx);
        index.update(cx, |index, cx| index.save_entries(cx));
        let work = self.session.update(cx, |session, cx| {
            session.update_file(cx, |file| file.flush_pending_save());
            session.run_exclusive(cx, work)
        });
        let context = self.clone();
        cx.spawn(async move |cx| {
            let result = work.await;
            cx.update(|cx| {
                context.refresh(cx);
                context.session.update(cx, |session, cx| {
                    session.update_file(cx, |file| file.reload_from_disk())
                });
            });
            result
        })
    }
}

/// Asks for files to bring into the site.
async fn choose_files(multiple: bool, cx: &mut AsyncWindowContext) -> Vec<String> {
    let paths = cx.update(|_, cx| {
        cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple,
            prompt: Some("Choose".into()),
        })
    });
    let Ok(paths) = paths else { return Vec::new() };
    match paths.await {
        Ok(Ok(Some(paths))) => path_strings(&paths),
        _ => Vec::new(),
    }
}

pub fn path_strings(paths: &[PathBuf]) -> Vec<String> {
    let text = |path: &PathBuf| path.to_string_lossy().into_owned();
    paths.iter().map(text).collect()
}

/// Says that what changed isn't on the site yet.
fn media_changed(window: &mut Window, cx: &mut App) {
    let message = "Media updated. Publish when you are ready.";
    window.push_notification(Notification::success(message), cx);
}

fn problem(id: &'static str, message: impl Into<SharedString>) -> Alert {
    Alert::error(id, message.into()).small()
}
