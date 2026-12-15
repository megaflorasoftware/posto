//! The left pane: the site's files, or its media library.

mod files;

pub use files::{FilesEvent, FilesSidebar};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SidebarView {
    Files,
    Media,
}
