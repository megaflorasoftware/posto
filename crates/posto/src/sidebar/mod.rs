//! The left pane: the site's files, or its media library.

use gpui_kit::{prelude::*, *};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SidebarView {
    Files,
    Media,
}

pub struct FilesSidebar {}

impl FilesSidebar {
    pub fn new(_: &mut Context<Self>) -> Self {
        Self {}
    }
}

impl Render for FilesSidebar {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full()
    }
}
