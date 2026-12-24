//! The sidebar's view of the site's media.

use super::browser::{BrowserEvent, MediaBrowser, Place};
use super::import::{import_images, ImportRequest};
use super::index::{MediaFolder, MediaIndex};
use super::manage::{
    choose_destination, confirm_delete, edit_item, move_media, new_folder, validate_items, Moving,
};
use super::tabs::tabs;
use super::{choose_files, media_changed, LibraryPane, MediaContext, Wanted};
use crate::backend::run;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Sizable as _};
use gpui_kit::{prelude::*, *};
use posto_backend::devserver::DevServerSession;
use posto_core::MediaLibrary;
use posto_engine::media::dropped_images::dropped_image_paths;
use posto_engine::media::image_library_selection::selected_library_assets;
use posto_engine::media::media_browser::{
    asset_name, media_library_tabs, CardModes, MediaTab, PUBLIC_MEDIA_TAB, SOURCE_MEDIA_TAB,
};
use posto_engine::media::media_manage::original_library_filename;
use posto_engine::media::public_media_files::import_public_media;
use posto_engine::spotlight::SpotlightItem;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

/// A file of one of the libraries or folders.
#[derive(Clone)]
pub struct MediaFile {
    pub tab: MediaTab,
    /// As in [`LibraryPane::file`].
    pub id: String,
    pub preview: Option<String>,
}

pub struct MediaSidebar {
    context: MediaContext,
    tab: Option<String>,
    /// What each tab was left at.
    browsers: HashMap<String, Entity<MediaBrowser>>,
    importing: bool,
}

impl MediaSidebar {
    pub fn new(context: MediaContext, cx: &mut Context<Self>) -> Self {
        cx.observe(&context.site, |_, _, cx| cx.notify()).detach();
        Self {
            context,
            tab: None,
            browsers: HashMap::new(),
            importing: false,
        }
    }

    /// One of [`Self::tabs`] on its own, for the editor's place.
    pub fn open_pane(
        &self,
        tab: MediaTab,
        wanted: Option<Wanted>,
        server: Arc<DevServerSession>,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<LibraryPane> {
        let place = self.place(&tab.value, cx);
        let context = self.context.clone();
        cx.new(|cx| LibraryPane::new(context, place, tab, wanted, server, window, cx))
    }

    fn library(&self, tab: &str, cx: &App) -> Option<MediaLibrary> {
        let config = self.context.config(cx);
        let mut libraries = config.media_libraries.iter().flatten();
        libraries.find(|library| library.collection == tab).cloned()
    }

    fn place(&self, tab: &str, cx: &App) -> Place {
        match self.library(tab, cx) {
            Some(library) => Place::library(library),
            None if tab == SOURCE_MEDIA_TAB => Place::Folder(MediaFolder::Source),
            None => Place::Folder(MediaFolder::Public),
        }
    }

    /// The libraries and folders to choose between.
    pub fn tabs(&self, cx: &App) -> Vec<MediaTab> {
        let config = self.context.config(cx);
        let source = config
            .media
            .iter()
            .any(|media| media.relative == Some(true) && media.input == "src");
        media_library_tabs(
            config.media_libraries.as_deref().unwrap_or_default(),
            source,
        )
    }

    /// Every file of them all by its name, to search, and whether some are still
    /// being read.
    pub fn search_items(&self, cx: &mut App) -> (Vec<SpotlightItem<MediaFile>>, bool) {
        let root = self.context.root(cx);
        let index = self.context.index(cx);
        let mut items = Vec::new();
        let mut loading = false;
        // Those of a library are in `src` as well.
        let mut listed = HashSet::new();
        for tab in self.tabs(cx) {
            let mut add = |id: &str, name: String, path: &str, preview: Option<String>| {
                let path = path.strip_prefix(&root).unwrap_or(path);
                items.push(SpotlightItem {
                    id: format!("media:{}:{id}", tab.value),
                    label: name,
                    description: format!("{} · {}", tab.label, path.trim_start_matches('/')),
                    target: MediaFile {
                        tab: tab.clone(),
                        id: id.to_string(),
                        preview,
                    },
                });
            };
            match self.place(&tab.value, cx) {
                Place::Library { library, .. } => {
                    let library = MediaIndex::library(&index, &library, cx);
                    loading |= library.loading;
                    for asset in &library.assets {
                        let path = asset.image_path.as_ref();
                        listed.extend(path.cloned());
                        let name = match path {
                            Some(_) => original_library_filename(asset),
                            None => asset_name(asset),
                        };
                        let preview = path.or(asset.image_url.as_ref()).cloned();
                        let path = path.unwrap_or(&asset.metadata_path);
                        add(&asset.metadata_path, name, path, preview);
                    }
                }
                Place::Folder(folder) => {
                    let folder = MediaIndex::folder(&index, folder, cx);
                    loading |= !folder.loaded;
                    for file in &folder.files {
                        if !listed.contains(&file.path) {
                            let preview = Some(file.path.clone());
                            add(&file.path, file.name.clone(), &file.path, preview);
                        }
                    }
                }
            }
        }
        (items, loading)
    }

    /// The tab shown: the first until one is chosen, and `public` when the
    /// chosen one is gone.
    fn selected(&self, tabs: &[MediaTab]) -> String {
        match &self.tab {
            None => tabs
                .first()
                .map_or(PUBLIC_MEDIA_TAB, |tab| tab.value.as_str())
                .to_string(),
            Some(tab) if tabs.iter().any(|known| known.value == *tab) => tab.clone(),
            Some(_) => PUBLIC_MEDIA_TAB.to_string(),
        }
    }

    fn browser(
        &mut self,
        tab: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<MediaBrowser> {
        if let Some(browser) = self.browsers.get(tab).cloned() {
            // Its schema may have changed.
            if let Some(library) = self.library(tab, cx) {
                browser.update(cx, |browser, _| browser.place = Place::library(library));
            }
            return browser;
        }
        let place = self.place(tab, cx);
        let editable = tab != SOURCE_MEDIA_TAB;
        let modes = CardModes {
            inline_selection: editable,
            can_edit: editable,
            can_delete: editable,
            ..CardModes::default()
        };
        let context = self.context.clone();
        let browser = cx.new(|cx| {
            let mut browser = MediaBrowser::new(&context, place, modes, cx).in_sidebar();
            browser.clear_on_escape(window, cx);
            browser
        });
        cx.observe(&browser, |_, _, cx| cx.notify()).detach();
        cx.subscribe_in(&browser, window, Self::on_browser_event)
            .detach();
        self.browsers.insert(tab.to_string(), browser.clone());
        browser
    }

    fn on_browser_event(
        &mut self,
        browser: &Entity<MediaBrowser>,
        event: &BrowserEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let place = browser.read(cx).place.clone();
        match event {
            BrowserEvent::Pick(_) => {}
            BrowserEvent::Edit(item) => edit_item(&self.context, place, item.clone(), window, cx),
            BrowserEvent::Delete(item) => {
                let deleting = Moving {
                    items: vec![item.id().to_string()],
                    folders: Vec::new(),
                };
                confirm_delete(&self.context, place, deleting, |_, _| {}, window, cx);
            }
            BrowserEvent::Move(drag, destination) => {
                let (folders, items): (Vec<_>, Vec<_>) = drag
                    .selection
                    .items
                    .iter()
                    .partition(|item| item.kind.is_none());
                let ids = |items: Vec<&posto_engine::media::media_browser::MediaDragItem>| {
                    items.into_iter().map(|item| item.id.clone()).collect()
                };
                let moving = Moving {
                    items: ids(items),
                    folders: ids(folders),
                };
                browser.update(cx, |browser, cx| browser.set_move_error(None, cx));
                let moved = move_media(&self.context, &place, moving, destination.clone(), cx);
                let browser = browser.downgrade();
                window
                    .spawn(cx, async move |cx| {
                        let moved = moved.await;
                        cx.update(|window, cx| {
                            browser
                                .update(cx, |browser, cx| match moved {
                                    Ok(()) => {
                                        browser.clear_selection(cx);
                                        media_changed(window, cx);
                                    }
                                    // It stays above the grid, as it did.
                                    Err(error) => browser.set_move_error(Some(error), cx),
                                })
                                .ok();
                        })
                        .ok();
                    })
                    .detach();
            }
            BrowserEvent::Files(paths, folder) => {
                self.take_files(browser, paths, folder, window, cx);
            }
        }
    }

    /// Imports images dropped from outside the app into `folder`, an
    /// absolute path inside what the browser shows.
    fn take_files(
        &mut self,
        browser: &Entity<MediaBrowser>,
        paths: &[String],
        folder: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let images = dropped_image_paths(paths);
        if images.is_empty() {
            return;
        }
        let place = browser.read(cx).place.clone();
        let root = place.root(&self.context.root(cx));
        let folder = folder.strip_prefix(&root).unwrap_or_default();
        let folder = folder.trim_matches('/').to_string();
        match place {
            Place::Library { library, .. } => import_images(
                &self.context,
                ImportRequest {
                    library,
                    anywhere: true,
                    sources: images,
                    folder,
                    folder_chosen: true,
                    on_imported: Rc::new(|_, _, _| {}),
                },
                window,
                cx,
            ),
            Place::Folder(_) => self.import_files(browser, images, folder, window, cx),
        }
    }

    /// Copies files into a folder of `public`.
    fn import_files(
        &mut self,
        browser: &Entity<MediaBrowser>,
        paths: Vec<String>,
        folder: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if paths.is_empty() || self.importing {
            return;
        }
        self.importing = true;
        browser.update(cx, |browser, cx| browser.set_import_error(None, cx));
        let browser = browser.downgrade();
        let root = self.context.root(cx);
        let imported = run(cx, move |backend| {
            let mut count = 0;
            let result = import_public_media(&backend, &root, &folder, &paths, &mut |_| count += 1);
            (count, result.err())
        });
        cx.spawn_in(window, async move |this, cx| {
            let (count, error) = imported.await;
            this.update_in(cx, |this, window, cx| {
                this.importing = false;
                if count > 0 {
                    this.context.refresh(cx);
                    media_changed(window, cx);
                }
                if let Some(error) = error {
                    // It stays above the grid, as it did.
                    browser
                        .update(cx, |browser, cx| browser.set_import_error(Some(error), cx))
                        .ok();
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn choose_files(
        &mut self,
        browser: &Entity<MediaBrowser>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let folder = browser.read(cx).directory().to_string();
        let browser = browser.clone();
        cx.spawn_in(window, async move |this, cx| {
            let paths = choose_files(true, cx).await;
            this.update_in(cx, |this, window, cx| {
                this.import_files(&browser, paths, folder, window, cx)
            })
            .ok();
        })
        .detach();
    }

    fn selected_items(browser: &Entity<MediaBrowser>, cx: &App) -> Moving {
        let selection = browser.read(cx).selection();
        Moving {
            items: selection.selected.iter().cloned().collect(),
            folders: selection.selected_directories.iter().cloned().collect(),
        }
    }

    fn validate(
        &mut self,
        browser: &Entity<MediaBrowser>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Place::Library { library, .. } = browser.read(cx).place.clone() else {
            return;
        };
        let listed = MediaIndex::library(&self.context.index(cx), &library, cx);
        let assets = selected_library_assets(&listed.assets, browser.read(cx).selection());
        validate_items(&self.context, library, assets, window, cx);
    }

    fn render_footer(
        &self,
        browser: &Entity<MediaBrowser>,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let place = browser.read(cx).place.clone();
        let in_library = match place {
            Place::Library { .. } => true,
            Place::Folder(MediaFolder::Public) => false,
            Place::Folder(MediaFolder::Source) => return None,
        };
        let selecting = !browser.read(cx).selection().is_empty();
        let select_all = in_library.then(|| {
            let (any, all) = browser.update(cx, |browser, cx| browser.selectable(cx));
            let browser = browser.clone();
            Button::new("select-all")
                .ghost()
                .small()
                .w_full()
                .label(if all {
                    "Deselect all items"
                } else {
                    "Select all items"
                })
                .disabled(!any)
                .on_click(move |_, window, cx| {
                    browser.update(cx, |browser, cx| browser.toggle_all(window, cx))
                })
        });
        let button =
            |id: &'static str, label: &'static str| Button::new(id).small().w_full().label(label);
        let buttons = if selecting {
            let move_items = button("move-items", "Move items").outline().on_click({
                let (context, browser, place) =
                    (self.context.clone(), browser.clone(), place.clone());
                move |_, window, cx| {
                    let moving = Self::selected_items(&browser, cx);
                    let browser = browser.clone();
                    let moved = move |_: &mut Window, cx: &mut App| {
                        browser.update(cx, |browser, cx| browser.clear_selection(cx))
                    };
                    choose_destination(&context, place.clone(), moving, moved, window, cx);
                }
            });
            let delete = button("delete-items", "Delete items").danger().on_click({
                let (context, browser) = (self.context.clone(), browser.clone());
                move |_, window, cx| {
                    let deleting = Self::selected_items(&browser, cx);
                    let browser = browser.clone();
                    let deleted = move |_: &mut Window, cx: &mut App| {
                        browser.update(cx, |browser, cx| browser.clear_selection(cx))
                    };
                    confirm_delete(&context, place.clone(), deleting, deleted, window, cx);
                }
            });
            let browser = browser.clone();
            vec![
                h_flex()
                    .gap_2()
                    .when(in_library, |row| {
                        let validate = button("validate-items", "Validate items").outline();
                        row.child(div().flex_1().child(validate.on_click(cx.listener(
                            move |this, _, window, cx| this.validate(&browser, window, cx),
                        ))))
                    })
                    .child(div().flex_1().child(move_items))
                    .into_any_element(),
                delete.into_any_element(),
            ]
        } else {
            let folder = button("new-folder", "New folder")
                .outline()
                .icon(IconName::FolderPlus)
                .on_click({
                    let (context, browser) = (self.context.clone(), browser.clone());
                    move |_, window, cx| {
                        let (place, directory) = {
                            let browser = browser.read(cx);
                            (browser.place.clone(), browser.directory().to_string())
                        };
                        new_folder(&context, place, directory, |_, _, _| {}, window, cx)
                    }
                });
            let import = match place {
                Place::Library { library, .. } => {
                    let context = self.context.clone();
                    button("import-images", "Import images").on_click(move |_, window, cx| {
                        let request = ImportRequest {
                            library: library.clone(),
                            anywhere: true,
                            sources: Vec::new(),
                            folder: String::new(),
                            folder_chosen: false,
                            on_imported: Rc::new(|_, _, _| {}),
                        };
                        import_images(&context, request, window, cx);
                    })
                }
                Place::Folder(_) => {
                    let browser = browser.clone();
                    button("import-files", "Import files")
                        .loading(self.importing)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.choose_files(&browser, window, cx)
                        }))
                }
            };
            vec![
                folder.into_any_element(),
                import.primary().icon(IconName::Upload).into_any_element(),
            ]
        };
        Some(
            v_flex()
                .flex_none()
                .py_2()
                .gap_2()
                .border_t_1()
                .border_color(cx.theme().border)
                .children(select_all)
                .children(buttons),
        )
    }
}

impl Render for MediaSidebar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let known = self.tabs(cx);
        let selected = self.selected(&known);
        let browser = self.browser(&selected, window, cx);
        let this = cx.weak_entity();
        let footer = self.render_footer(&browser, cx);
        let takes_files = browser.read(cx).takes_files();
        let highlight = cx.theme().primary.opacity(0.08);
        v_flex()
            .id("media-pane")
            .size_full()
            // Files dropped anywhere in the pane but on a folder go into the
            // folder shown, the tabs and buttons included.
            .when(takes_files, |pane| {
                let browser = browser.clone();
                pane.drag_over::<ExternalPaths>(move |pane, _, _, _| pane.bg(highlight))
                    .on_drop(cx.listener(move |this, files: &ExternalPaths, window, cx| {
                        cx.stop_propagation();
                        let folder = browser.read(cx).open_directory(cx);
                        let files = super::path_strings(files.paths());
                        this.take_files(&browser, &files, &folder, window, cx);
                    }))
            })
            .child(div().flex_none().pb_2().child(tabs(
                known,
                &selected,
                move |tab, _, cx| {
                    this.update(cx, |this, cx| {
                        this.tab = Some(tab.to_string());
                        cx.notify();
                    })
                    .ok();
                },
                cx,
            )))
            .child(div().flex_1().min_h_0().child(browser))
            .children(footer)
    }
}
