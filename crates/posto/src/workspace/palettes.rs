//! "Open File…" and "Open Recent…". Ported from `OpenFileSpotlight.tsx` and
//! `RecentProjectsSpotlight.tsx`.

use super::{path_string, Workspace};
use crate::backend::run;
use crate::ui::{DrawLeading, Palette};
use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _};
use gpui_kit::{prelude::*, *};
use posto_backend::settings;
use posto_core::FileEntry;
use posto_engine::spotlight::{favicon_paths, open_file_items, recent_project_items};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// The side of a recent project's picture.
const FAVICON_SIZE: Pixels = px(34.);

impl Workspace {
    /// Searches exactly the files the sidebar shows.
    pub(super) fn open_file_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(site) = &self.site else { return };
        let site = site.read(cx);
        let items = open_file_items(
            &site.root(),
            &site.data.groups,
            Some(&site.data.schemas.config),
        );
        let this = cx.weak_entity();
        Palette::build(
            "Open a file…",
            "No recognized files found",
            items,
            move |file: &FileEntry, window, cx| {
                this.update(cx, |this, cx| {
                    this.open_file(file.clone(), true, window, cx)
                })
                .ok();
            },
        )
        .search_label("Search recognized files")
        .icon(|_| IconName::FileText)
        .open(window, cx);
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
                    let favicon = favicon_paths(&work_dir)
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
