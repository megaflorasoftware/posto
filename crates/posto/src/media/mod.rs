//! Browsing, choosing and managing the site's images and other media.

mod browser;
mod columns;
mod credential;
mod drag;
mod grid;
mod import;
mod index;
mod library_pane;
mod manage;
mod pickers;
mod sidebar;
mod tabs;

pub use credential::{CredentialInput, CredentialSubmitted};
pub use drag::MediaDrag;
pub use grid::file_icon;
pub use import::{import_chosen, import_dropped};
pub use index::{EntryEvent, MediaIndex};
pub use library_pane::{LibraryEvent, LibraryPane, Wanted};
pub use manage::ask_to_leave;
pub use pickers::{edit_image, pick_field_image, pick_media, MediaTarget};
pub use sidebar::{MediaFile, MediaSidebar};

use crate::file_session::FileSession;
use crate::site::SiteSession;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{Sizable as _, WindowExt as _};
use gpui_kit::*;
use posto_backend::paths::PathExt as _;
use posto_backend::Backend;
use posto_core::project::entry_ids::{EntryIdSource, PATH_ENTRY_IDS};
use posto_core::{FileGroup, SiteConfig};
use posto_engine::current_file::FileChanges;
use posto_engine::media::image_library_references::MediaOutcome;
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

    pub fn config(&self, cx: &App) -> Arc<SiteConfig> {
        self.site.read(cx).data.schemas.config.clone()
    }

    /// How a library's entries are named.
    pub fn entry_ids(&self, library: &str, cx: &App) -> &'static dyn EntryIdSource {
        let data = &self.site.read(cx).data;
        data.project.library_ids(&data.schemas.config, library)
    }

    /// The same for a place that may be a library. A folder has no entries.
    fn library_ids_of(&self, place: &browser::Place, cx: &App) -> &'static dyn EntryIdSource {
        match place {
            browser::Place::Library { library, .. } => self.entry_ids(&library.collection, cx),
            browser::Place::Folder(_) => &PATH_ENTRY_IDS,
        }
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
    ///
    /// The work says which files it moved or removed.
    pub fn change<T: Send + 'static>(
        &self,
        work: impl FnOnce(Backend) -> (T, FileChanges) + Send + 'static,
        cx: &mut App,
    ) -> Task<Option<T>> {
        let index = self.index(cx);
        index.update(cx, |index, cx| index.hold(cx));
        let work = self
            .session
            .update(cx, |session, cx| session.move_files(cx, work));
        let context = self.clone();
        cx.spawn(async move |cx| {
            let result = work.await;
            cx.update(|cx| {
                index.update(cx, |index, cx| index.release(cx));
                context.refresh(cx)
            });
            result
        })
    }
}

/// The result of moving media, with what moved.
fn with_changes(
    result: Result<MediaOutcome, String>,
) -> (Result<MediaOutcome, String>, FileChanges) {
    let changes = result.as_ref().map(MediaOutcome::changes);
    let changes = changes.unwrap_or_default();
    (result, changes)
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
    paths.iter().map(|path| path.to_text()).collect()
}

/// Says that what changed isn't on the site yet.
fn media_changed(window: &mut Window, cx: &mut App) {
    let message = "Media updated. Publish when you are ready.";
    window.push_notification(Notification::success(message), cx);
}

fn problem(id: &'static str, message: impl Into<SharedString>) -> Alert {
    Alert::error(id, message.into()).small()
}
