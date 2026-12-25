//! "Open File…" and "Open Recent…". Ported from `OpenFileSpotlight.tsx` and
//! `RecentProjectsSpotlight.tsx`.

use super::{path_string, PaneView, Workspace};
use crate::backend::run;
use crate::media::{file_icon, MediaFile, Wanted};
use crate::ui::{DrawLeading, Palette, Thumbnail};
use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _};
use gpui_kit::{prelude::*, *};
use posto_backend::{settings, NativeIo};
use posto_core::project::detect::detect_project;
use posto_core::project::registry::project_adapter;
use posto_core::FileEntry;
use posto_engine::spotlight::{
    favicon_paths, open_file_items, recent_project_items, SpotlightItem,
};
use posto_richtext::markdown::media::{media_kind, MediaKind};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// The side of a recent project's picture.
const FAVICON_SIZE: Pixels = px(34.);

/// The side of a media file's picture.
const PICTURE_SIZE: Pixels = px(28.);

enum Openable {
    File(Box<FileEntry>),
    Media(MediaFile),
}

/// Starts a row, in as much room as a picture takes.
fn icon(icon: IconName) -> DrawLeading {
    Rc::new(move |_, cx| {
        let icon = Icon::new(icon)
            .small()
            .text_color(cx.theme().muted_foreground);
        leading_box().child(icon).into_any_element()
    })
}

fn picture(path: Option<String>) -> DrawLeading {
    let image = path
        .as_deref()
        .is_none_or(|path| path.starts_with("http") || media_kind(path) == MediaKind::Image);
    if !image {
        return icon(file_icon(path.as_deref().unwrap_or_default()));
    }
    Rc::new(move |_, _| {
        leading_box()
            .overflow_hidden()
            .rounded(px(4.))
            .child(Thumbnail::new(path.clone(), 96))
            .into_any_element()
    })
}

fn leading_box() -> Div {
    div()
        .flex_none()
        .size(PICTURE_SIZE)
        .flex()
        .items_center()
        .justify_center()
}

impl Workspace {
    /// Searches the files the sidebar shows, and the site's media after them.
    pub(super) fn open_file_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(site) = &self.site else { return };
        let index = site.read(cx).media.clone();
        let (items, loading) = self.openable_items(cx);
        let this = cx.weak_entity();
        let palette = Palette::build("Open a file…", "No recognized files found", items, {
            let this = this.clone();
            move |picked: &Openable, window, cx| {
                this.update(cx, |this, cx| match picked {
                    Openable::File(file) => this.open_file((**file).clone(), true, window, cx),
                    Openable::Media(file) => this.open_media_file(file, window, cx),
                })
                .ok();
            }
        })
        .search_label("Search recognized files and media")
        .leading(|item| match item {
            Openable::File(_) => icon(IconName::FileText),
            Openable::Media(file) => picture(file.preview.clone()),
        });
        if !loading {
            palette.open(window, cx);
            return;
        }
        // The media comes along once all of it has been read.
        let palette = palette.loading().open(window, cx);
        palette.update(cx, |_, cx| {
            cx.observe(&index, move |palette, _, cx| {
                let items = this.update(cx, |this, cx| this.openable_items(cx));
                if let Ok((items, false)) = items {
                    palette.set_items(items, cx);
                }
            })
            .detach();
        });
    }

    /// What there is to open, and whether some of it is still being read.
    fn openable_items(&self, cx: &mut Context<Self>) -> (Vec<SpotlightItem<Openable>>, bool) {
        let Some(site) = &self.site else {
            return (Vec::new(), false);
        };
        let site = site.read(cx);
        let files = open_file_items(
            &site.root(),
            &site.data.groups,
            Some(&site.data.schemas.config),
        );
        let (media, loading) = match self.media.clone() {
            Some(media) => media.update(cx, |media, cx| media.search_items(cx)),
            None => (Vec::new(), false),
        };
        let files = files
            .into_iter()
            .map(|item| item.map(|file| Openable::File(Box::new(file))));
        let media = media.into_iter().map(|item| item.map(Openable::Media));
        (files.chain(media).collect(), loading)
    }

    /// Shows a file where it is in its library, which takes the editor's pane.
    fn open_media_file(&mut self, file: &MediaFile, window: &mut Window, cx: &mut Context<Self>) {
        if self.panes.view() == PaneView::Preview {
            self.show_panes(PaneView::Combined, cx);
        }
        let wanted = Wanted::Id(file.id.clone());
        self.open_library(file.tab.clone(), Some(wanted), window, cx);
    }

    /// The repository open in this window, whether or not a site in it is.
    fn current_repository(&self, cx: &App) -> Option<String> {
        match (&self.site, &self.choice) {
            (Some(site), _) => Some(path_string(&site.read(cx).site.repo_root)),
            (None, Some(choice)) => Some(choice.repo_root.clone()),
            (None, None) => None,
        }
    }

    /// Searches the repositories opened lately, other than this one.
    pub(super) fn open_recent_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.current_repository(cx);
        let items = recent_project_items(&self.recent, current.as_deref());
        let roots: Vec<String> = items.iter().map(|item| item.target.clone()).collect();
        // Rows show a folder until their project's picture is found.
        let favicons = Rc::new(RefCell::new(HashMap::new()));
        let this = cx.weak_entity();
        let palette = Palette::build(
            "Open a recent repository…",
            "No recent repositories found",
            items,
            move |root: &String, window, cx| {
                this.update(cx, |this, cx| {
                    this.open_repository(root.clone(), window, cx)
                })
                .ok();
            },
        )
        .search_label("Search recent repositories")
        .leading({
            let favicons = favicons.clone();
            move |root: &String| recent_project_icon(favicons.clone(), root.clone())
        })
        .open(window, cx);

        let found = run(cx, move |backend| {
            roots
                .into_iter()
                .filter_map(|root| {
                    let work_dir =
                        settings::get_work_dir(&backend, root.clone()).unwrap_or(root.clone());
                    let layout = detect_project(&work_dir, &NativeIo).ok()?;
                    let layout = project_adapter(layout.kind).layout(&work_dir, &NativeIo);
                    let favicon = favicon_paths(&work_dir, &layout)
                        .into_iter()
                        .find(|path| Path::new(path).is_file())?;
                    Some((root, PathBuf::from(favicon)))
                })
                .collect::<HashMap<_, _>>()
        });
        cx.spawn(async move |_, cx| {
            let found = found.await;
            *favicons.borrow_mut() = found;
            palette.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }
}

type Favicons = Rc<RefCell<HashMap<String, PathBuf>>>;

/// The project's favicon, or a folder when it has none or it can't be shown.
fn recent_project_icon(favicons: Favicons, root: String) -> DrawLeading {
    Rc::new(move |_, cx| {
        let favicon = favicons.borrow().get(&root).cloned();
        let (radius, background, color) = (
            cx.theme().radius,
            cx.theme().muted,
            cx.theme().muted_foreground,
        );
        let folder = move || {
            div()
                .size(FAVICON_SIZE)
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(radius)
                .bg(background)
                .text_color(color)
                .child(Icon::new(IconName::FolderGit2).with_size(px(17.)))
                .into_any_element()
        };
        match &favicon {
            Some(path) => img(path.clone())
                .size(FAVICON_SIZE)
                .flex_none()
                .rounded(radius)
                .object_fit(ObjectFit::Cover)
                .bg(background)
                .with_fallback(folder)
                .into_any_element(),
            None => folder(),
        }
    })
}
