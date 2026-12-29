//! Choosing an image for a field, or media for the body.

use super::browser::{BrowserEvent, MediaBrowser, MediaItem, Place};
use super::credential::{CredentialInput, CredentialSubmitted};
use super::grid::{Card, CardGrid, GridEvent};
use super::import::{import_files, import_images, ImportRequest, Imported, OnImported};
use super::manage::{cancel_button, edit_item, labeled};
use super::tabs::tabs;
use super::{choose_files, problem, MediaContext};
use crate::backend::run;
use crate::form::{FieldForm, ImageRequest, ImageTarget};
use crate::rich_text::NodeRef;
use crate::theme::{ActiveColors as _, Token};
use crate::ui::{notify_error, notify_warning, ThemedField as _};
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogId;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{h_flex, v_flex, Disableable as _, Sizable as _, WindowExt as _};
use gpui_kit::{prelude::*, *};
use posto_core::{CdnSource, MediaEntry, MediaLibrary, ValuePath};
use posto_engine::media::image_library_assets::load_library;
use posto_engine::media::media_browser::{
    image_choices, image_picker_empty, image_picker_title, library_picker_title, CardModes,
    CdnObjectBrowser, CredentialPurpose, ImageChoice, MarkdownMediaPick, RichTextImagePicker,
    RichTextPickerGrid,
};
use posto_engine::media::media_io::{BackendMediaIo, MediaIo};
use posto_engine::media::public_media_files::{drop_folder, import_media_files};
use serde_json::Value;
use std::path::Path;
use std::rc::Rc;

const PICK: CardModes = CardModes {
    selection_mode: false,
    inline_selection: false,
    can_pick: true,
    can_edit: false,
    can_delete: false,
};

/// Lets the user choose an image for a form's field.
pub fn pick_field_image(
    context: &MediaContext,
    request: &ImageRequest,
    window: &mut Window,
    cx: &mut App,
) {
    let request = request.clone();
    match request.target.clone() {
        ImageTarget::Media { media, source } => {
            let title = image_picker_title(&media);
            let context = context.clone();
            let dialog =
                cx.new(|cx| FieldImagePicker::new(&context, request, media, source, window, cx));
            window.open_dialog(cx, move |frame, _, _| {
                frame.title(title.clone()).w(px(760.)).child(dialog.clone())
            });
        }
        ImageTarget::Library(library) => {
            let title = library_picker_title(&library);
            let context = context.clone();
            let dialog = cx.new(|cx| LibraryPicker::new(context, request, library, window, cx));
            window.open_dialog(cx, move |frame, _, _| {
                frame.title(title.clone()).w(px(760.)).child(dialog.clone())
            });
        }
    }
}

impl ImageRequest {
    fn answer(&self, image: Option<&str>, cx: &mut App) {
        set_image(&self.form, &self.path, image, cx);
    }
}

fn set_image(form: &WeakEntity<FieldForm>, path: &ValuePath, image: Option<&str>, cx: &mut App) {
    form.update(cx, |form, cx| form.set_image(path, image, cx))
        .ok();
}

fn clear_button(request: &ImageRequest) -> Button {
    let request = request.clone();
    Button::new("clear-image")
        .danger()
        .outline()
        .w_full()
        .label("Clear Image Selection")
        .on_click(move |_, window, cx| {
            request.answer(None, cx);
            window.close_dialog(cx);
        })
}

/// Whether opening a folder can start something: apps are folders on a Mac, and a site can
/// come with one and name it for its media.
fn can_start(folder: &Path) -> bool {
    let real = folder.canonicalize();
    cfg!(target_os = "macos") && real.map_or(true, |real| real.extension().is_some())
}

fn open_folder_button(label: &'static str, folder: String) -> Button {
    Button::new("open-folder")
        .w_full()
        .label(label)
        .on_click(move |_, window, cx| {
            let path = Path::new(&folder);
            if path.is_dir() && can_start(path) {
                cx.reveal_path(path);
            } else if path.is_dir() {
                cx.open_with_system(path);
            } else {
                notify_error("That folder doesn't exist yet.", window, cx);
            }
        })
}

/// The images a field can have: the page's own, those in one media folder,
/// and those on its storage.
struct FieldImagePicker {
    root: String,
    request: ImageRequest,
    media: MediaEntry,
    images: Option<Result<Vec<ImageChoice>, String>>,
    stored: Option<Entity<StorageBrowser>>,
    scroll: ScrollHandle,
}

impl FieldImagePicker {
    fn new(
        context: &MediaContext,
        request: ImageRequest,
        media: MediaEntry,
        source: Option<CdnSource>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let root = context.root(cx);
        let document = request.form.upgrade();
        let document = document.map(|form| form.read(cx).form().path().to_string());
        let config = context.config(cx);
        let list = run(cx, {
            let (root, media) = (root.clone(), media.clone());
            move |_| image_choices(&root, &config, &media, document.as_deref())
        });
        cx.spawn(async move |this, cx| {
            let images = list.await;
            this.update(cx, |this, cx| {
                this.images = Some(images);
                cx.notify();
            })
            .ok();
        })
        .detach();
        let stored = source.map(|source| {
            let browser = cx.new(|cx| StorageBrowser::new(source, window, cx));
            let request = request.clone();
            cx.subscribe_in(&browser, window, move |_, _, event, window, cx| {
                let StoredImagePicked(url) = event;
                request.answer(Some(url), cx);
                window.close_dialog(cx);
            })
            .detach();
            browser
        });
        Self {
            root,
            request,
            media,
            images: None,
            stored,
            scroll: ScrollHandle::new(),
        }
    }

    fn pick(&self, index: usize, window: &mut Window, cx: &mut App) {
        let Some(Ok(images)) = &self.images else {
            return;
        };
        if let Some(output) = images.get(index).and_then(|image| image.output.as_ref()) {
            self.request.answer(Some(output), cx);
            window.close_dialog(cx);
        }
    }
}

fn section(title: &'static str) -> impl IntoElement {
    div()
        .text_sm()
        .font_weight(FontWeight::SEMIBOLD)
        .child(title)
}

impl Render for FieldImagePicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut content = v_flex().gap_3();
        match &self.images {
            None => content = content.child(h_flex().justify_center().py_8().child(Spinner::new())),
            Some(Err(error)) => content = content.child(problem("picker-error", error.clone())),
            Some(Ok(images)) if images.is_empty() => {
                let empty = image_picker_empty(
                    &self.media,
                    self.stored
                        .as_ref()
                        .map(|stored| &stored.read(cx).state.source),
                );
                content = content.children(empty.map(|empty| {
                    div()
                        .py_8()
                        .text_sm()
                        .text_center()
                        .text_color(cx.color(Token::TextMuted))
                        .child(empty)
                }));
            }
            Some(Ok(images)) => {
                let cards = images.iter().enumerate().map(|(index, image)| {
                    let (file, output) = (&image.file, &image.output);
                    let detail = output.clone().unwrap_or_else(|| file.path.clone());
                    Card::image(index, file.name.clone(), file.path.clone(), Some(detail))
                        .enabled(output.is_some())
                });
                let this = cx.weak_entity();
                let grid = CardGrid::new(
                    "picker-grid",
                    cards.collect(),
                    &self.scroll,
                    move |event, window, cx| {
                        if let GridEvent::Pick(index) = event {
                            this.update(cx, |this, cx| this.pick(index, window, cx))
                                .ok();
                        }
                    },
                )
                .modes(PICK);
                if self.stored.is_some() {
                    content = content.child(section("Waiting to upload"));
                }
                let height = if self.stored.is_some() { 220. } else { 440. };
                content = content.child(div().h(px(height)).child(grid));
            }
        }
        if let Some(stored) = &self.stored {
            content = content.child(section("On the CDN")).child(stored.clone());
        }
        let folder = format!("{}/{}", self.root, self.media.input);
        content.child(match self.request.clearable {
            true => clear_button(&self.request),
            false => open_folder_button("Open Media Folder", folder),
        })
    }
}

struct StoredImagePicked(String);

type Request = Box<dyn FnOnce(&mut CdnObjectBrowser, &dyn MediaIo) + Send>;

/// Images already on a CDN, a folder at a time.
struct StorageBrowser {
    state: CdnObjectBrowser,
    credential: Option<Entity<CredentialInput>>,
    busy: bool,
    scroll: ScrollHandle,
}

impl EventEmitter<StoredImagePicked> for StorageBrowser {}

impl StorageBrowser {
    fn new(source: CdnSource, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            state: CdnObjectBrowser::new(source),
            credential: None,
            busy: false,
            scroll: ScrollHandle::new(),
        };
        this.update_state(Box::new(|state, io| state.load(io)), window, cx);
        this
    }

    /// Talks to the storage, then shows what came of it.
    fn update_state(&mut self, update: Request, window: &mut Window, cx: &mut Context<Self>) {
        self.busy = true;
        if let Some(input) = &self.credential {
            input.update(cx, |input, cx| input.set_pending(true, cx));
        }
        let mut state = self.state.clone();
        let updated = run(cx, move |_| {
            update(&mut state, &BackendMediaIo);
            state
        });
        cx.spawn_in(window, async move |this, cx| {
            let state = updated.await;
            this.update_in(cx, |this, window, cx| {
                this.busy = false;
                let asking = state.needs_credential && !state.dismissed;
                // A refused password stays as typed, to correct.
                if let Some(input) = this.credential.as_ref().filter(|_| asking) {
                    let error = state.credential_error.clone();
                    input.update(cx, |input, cx| input.refused(error, cx));
                    this.state = state;
                    cx.notify();
                    return;
                }
                this.credential = asking.then(|| {
                    let (source, error) = (state.source.clone(), state.credential_error.clone());
                    let purpose = CredentialPurpose::Browse;
                    let input =
                        cx.new(|cx| CredentialInput::new(source, purpose, error, window, cx));
                    cx.subscribe_in(&input, window, |this, _, event, window, cx| {
                        let CredentialSubmitted(credential) = event;
                        let credential = credential.clone();
                        let save: Request =
                            Box::new(move |state, io| state.save_credential(credential, io));
                        this.update_state(save, window, cx);
                    })
                    .detach();
                    input
                });
                this.state = state;
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }
}

impl Render for StorageBrowser {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The password form stays while what was typed is checked.
        if let Some(credential) = &self.credential {
            return credential.clone().into_any_element();
        }
        if self.busy {
            return h_flex()
                .justify_center()
                .py_8()
                .child(Spinner::new())
                .into_any_element();
        }
        let dismissed = self.state.needs_credential && self.state.dismissed;
        if let Some(message) = self
            .state
            .message()
            .filter(|_| self.state.error.is_some() && !dismissed)
        {
            return v_flex()
                .items_start()
                .gap_2()
                .child(problem("cdn-error", message))
                .child(
                    Button::new("retry-listing")
                        .ghost()
                        .small()
                        .label("Try again")
                        .on_click(cx.listener(|this, _, window, cx| {
                            let load: Request = Box::new(|state, io| state.load(io));
                            this.update_state(load, window, cx);
                        })),
                )
                .into_any_element();
        }
        if let Some(message) = self.state.message() {
            return div()
                .py_4()
                .text_sm()
                .text_color(cx.color(Token::TextMuted))
                .child(message)
                .into_any_element();
        }
        let images = self.state.images();
        let parent = self.state.parent_prefix().map(|prefix| {
            let path = prefix.clone();
            Card::parent(prefix, path)
        });
        let folders = self.state.folders().into_iter().map(|folder| {
            let path = folder.prefix.clone();
            Card::folder(folder.prefix, path, folder.name, Vec::new())
        });
        let files = images
            .iter()
            .enumerate()
            .map(|(index, image)| Card::stored(index, image.name.clone(), image.url.clone()));
        let cards = parent.into_iter().chain(folders).chain(files).collect();
        let this = cx.weak_entity();
        let grid = CardGrid::new(
            "stored-grid",
            cards,
            &self.scroll,
            move |event, window, cx| {
                this.update(cx, |this, cx| match event {
                    GridEvent::Open(prefix) => {
                        this.scroll.set_offset(Point::default());
                        let open: Request = Box::new(move |state, io| state.open(&prefix, io));
                        this.update_state(open, window, cx);
                    }
                    GridEvent::Pick(index) => {
                        if let Some(image) = images.get(index) {
                            cx.emit(StoredImagePicked(image.url.clone()));
                        }
                    }
                    _ => {}
                })
                .ok();
            },
        )
        .modes(PICK);
        div().h(px(260.)).child(grid).into_any_element()
    }
}

/// An entry from one library.
struct LibraryPicker {
    context: MediaContext,
    request: ImageRequest,
    library: MediaLibrary,
    browser: Entity<MediaBrowser>,
}

impl LibraryPicker {
    fn new(
        context: MediaContext,
        request: ImageRequest,
        library: MediaLibrary,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let place = Place::library(library.clone());
        let browser = cx.new(|cx| MediaBrowser::new(&context, place, PICK, cx));
        cx.subscribe_in(&browser, window, |this, _, event, window, cx| {
            if let BrowserEvent::Pick(MediaItem::Asset(asset)) = event {
                this.request.answer(Some(&asset.entry_id), cx);
                window.close_dialog(cx);
            }
        })
        .detach();
        Self {
            context,
            request,
            library,
            browser,
        }
    }

    fn import(&self, window: &mut Window, cx: &mut App) {
        let answer = self.request.clone();
        window.close_dialog(cx);
        let request = ImportRequest {
            library: self.library.clone(),
            anywhere: false,
            sources: Vec::new(),
            folder: String::new(),
            folder_chosen: false,
            on_imported: Rc::new(move |imported, _, cx| {
                if let Some(Imported::Library { entry_id, .. }) = imported.last() {
                    answer.answer(Some(entry_id), cx);
                }
            }),
        };
        import_images(&self.context, request, window, cx);
    }
}

impl Render for LibraryPicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let folder = self.browser.read(cx).open_directory(cx);
        v_flex()
            .gap_3()
            .child(div().h(px(440.)).child(self.browser.clone()))
            .child(picker_actions(
                match self.request.clearable {
                    true => clear_button(&self.request),
                    false => open_folder_button("Open Media Library", folder),
                },
                Button::new("import-image")
                    .primary()
                    .w_full()
                    .label("Import image")
                    .on_click(cx.listener(|this, _, window, cx| this.import(window, cx))),
            ))
    }
}

fn picker_actions(first: Button, second: Button) -> impl IntoElement {
    h_flex()
        .gap_2()
        .child(div().flex_1().child(first))
        .child(div().flex_1().child(second))
}

/// The document that media is being chosen for.
pub struct MediaTarget {
    pub document_path: String,
}

type OnPick = Rc<dyn Fn(Vec<MarkdownMediaPick>, &mut Window, &mut App)>;

/// Lets the user choose media for the body. With `sources`, files dropped on
/// it, asks where to import them first.
pub fn pick_media(
    context: &MediaContext,
    target: MediaTarget,
    sources: Vec<String>,
    on_pick: impl Fn(Vec<MarkdownMediaPick>, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let context = context.clone();
    let importing = !sources.is_empty();
    let model = RichTextImagePicker::new(
        &context.root(cx),
        &target.document_path,
        &context.config(cx),
    );
    let on_pick: OnPick = Rc::new(on_pick);
    if importing {
        if model.libraries.is_empty() {
            let (root, config) = (context.root(cx), context.config(cx));
            let (into, folder) = drop_folder(&root, &config, &target.document_path);
            let picked = picked_files(model, on_pick);
            if let Some(why) = into.unserved() {
                notify_warning(why.to_string(), window, cx);
            }
            import_files(&context, into, folder, sources, picked, window, cx);
        } else {
            import_for(&context, model, sources, on_pick, window, cx);
        }
        return;
    }
    let dialog = cx.new(|cx| MediaPicker::new(context, model, on_pick, window, cx));
    let shown = dialog.clone();
    let id = window.open_dialog(cx, move |frame, _, cx| {
        frame
            .title(shown.read(cx).title())
            .w(px(760.))
            .child(shown.clone())
    });
    dialog.update(cx, |dialog, _| dialog.dialog = Some(id));
}

/// Hands files over as picked once they're imported.
fn picked_files(model: RichTextImagePicker, on_pick: OnPick) -> OnImported {
    Rc::new(move |imported, window, cx| {
        let files = imported.iter().filter_map(|imported| match imported {
            Imported::File(path) => Some(model.pick_file(path)),
            Imported::Library { .. } => None,
        });
        on_pick(files.collect(), window, cx);
    })
}

/// Imports images, then hands them over as picked.
fn import_for(
    context: &MediaContext,
    model: RichTextImagePicker,
    sources: Vec<String>,
    on_pick: OnPick,
    window: &mut Window,
    cx: &mut App,
) {
    let RichTextPickerGrid::Library { library, media, .. } = model.grid() else {
        return;
    };
    let request = ImportRequest {
        library: (*library).clone(),
        anywhere: true,
        sources,
        folder: String::new(),
        folder_chosen: false,
        on_imported: Rc::new(move |imported, window, cx| {
            let picks = imported.iter().filter_map(|imported| match imported {
                Imported::Library {
                    library: into,
                    image_path,
                    metadata,
                    ..
                } => model.pick_imported(&library, &media, into, image_path, metadata),
                Imported::File(path) => Some(model.pick_file(path)),
            });
            on_pick(picks.collect(), window, cx);
        }),
    };
    import_images(context, request, window, cx);
}

struct MediaPicker {
    context: MediaContext,
    model: RichTextImagePicker,
    browser: Entity<MediaBrowser>,
    on_pick: OnPick,
    importing: bool,
    error: Option<String>,
    /// Its own dialog, which may be under the import dialog it opened.
    dialog: Option<DialogId>,
}

impl MediaPicker {
    fn new(
        context: MediaContext,
        model: RichTextImagePicker,
        on_pick: OnPick,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            browser: Self::browser(&context, &model, window, cx),
            context,
            model,
            on_pick,
            importing: false,
            error: None,
            dialog: None,
        }
    }

    fn title(&self) -> String {
        let selected = self.model.effective_selection();
        let mut tabs = self.model.tabs().into_iter();
        let label = tabs.find(|tab| tab.value == selected).map(|tab| tab.label);
        format!("Choose from {}", label.unwrap_or_default())
    }

    fn browser(
        context: &MediaContext,
        model: &RichTextImagePicker,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<MediaBrowser> {
        let place = match model.grid() {
            RichTextPickerGrid::Library { library, .. } => Place::Library {
                library: *library,
                subset: String::new(),
            },
            RichTextPickerGrid::Folder(folder) => Place::Folder(folder),
        };
        let browser = cx.new(|cx| MediaBrowser::new(context, place, PICK, cx));
        cx.subscribe_in(&browser, window, |this, _, event, window, cx| {
            if let BrowserEvent::Pick(item) = event {
                let pick = match (item, this.model.grid()) {
                    (MediaItem::Asset(asset), RichTextPickerGrid::Library { media, .. }) => {
                        this.model.pick_asset(&media, asset)
                    }
                    (MediaItem::File(file), _) => Some(this.model.pick_file(&file.path)),
                    _ => None,
                };
                if let Some(pick) = pick {
                    this.pick(pick, window, cx);
                }
            }
        })
        .detach();
        browser
    }

    fn pick(&self, pick: MarkdownMediaPick, window: &mut Window, cx: &mut App) {
        window.close_dialog(cx);
        (self.on_pick)(vec![pick], window, cx);
    }

    fn import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let RichTextPickerGrid::Folder(into) = self.model.grid() else {
            // The import opens over the picker, so cancelling it comes back
            // here; importing closes both.
            let (model, on_pick, picker) = (self.model.clone(), self.on_pick.clone(), self.dialog);
            let on_pick: OnPick = Rc::new(move |picks, window, cx| {
                if picks.is_empty() {
                    return;
                }
                if let Some(picker) = picker {
                    window.close_dialog_by_id(picker, cx);
                }
                on_pick(picks, window, cx);
            });
            return import_for(&self.context, model, Vec::new(), on_pick, window, cx);
        };
        self.importing = true;
        self.error = None;
        let root = self.context.root(cx);
        let folder = self.browser.read(cx).directory().to_string();
        cx.spawn_in(window, async move |this, cx| {
            let paths = choose_files(false, cx).await;
            let Ok(import) = this.update(cx, |_, cx| {
                run(cx, move |backend| {
                    import_media_files(&backend, &root, &into, &folder, &paths, &mut |_| {})
                })
            }) else {
                return;
            };
            let imported = import.await;
            this.update_in(cx, |this, window, cx| {
                this.importing = false;
                match imported {
                    Ok(paths) => {
                        if let Some(path) = paths.first() {
                            this.context.refresh(cx);
                            this.pick(this.model.pick_file(path), window, cx);
                        }
                    }
                    Err(error) => this.error = Some(error),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }
}

impl Render for MediaPicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.weak_entity();
        let tabs = tabs(
            self.model.tabs(),
            &self.model.effective_selection(),
            move |tab, window, cx| {
                this.update(cx, |this, cx| {
                    this.model.select(tab);
                    let context = this.context.clone();
                    this.browser = Self::browser(&context, &this.model, window, cx);
                    cx.notify();
                })
                .ok();
            },
            cx,
        );
        let folder = self.browser.read(cx).open_directory(cx);
        let import = |label: &'static str| {
            Button::new("import-media")
                .primary()
                .w_full()
                .label(label)
                .loading(self.importing)
                .on_click(cx.listener(|this, _, window, cx| this.import(window, cx)))
        };
        let unserved = match self.model.grid() {
            RichTextPickerGrid::Folder(shown) => shown.unserved().map(str::to_string),
            RichTextPickerGrid::Library { .. } => None,
        };
        let unserved = unserved.map(|why| Alert::warning("media-unserved", why).small());
        let actions = match self.model.grid() {
            RichTextPickerGrid::Library { .. } => Some(picker_actions(
                open_folder_button("Open Media Library", folder),
                import("Import image"),
            )),
            RichTextPickerGrid::Folder(shown) => shown.is_editable().then(|| {
                picker_actions(
                    open_folder_button("Open folder", folder),
                    import("Import file"),
                )
            }),
        };
        v_flex()
            .gap_3()
            .child(tabs)
            .children(
                self.error
                    .clone()
                    .map(|error| problem("media-error", error)),
            )
            .children(unserved)
            .child(div().h(px(440.)).child(self.browser.clone()))
            .children(actions)
    }
}

/// Edits the image behind a node in the body: its library entry if it has
/// one, and otherwise just its address and description. `path` is the file it
/// is, or its URL.
pub fn edit_image(
    context: &MediaContext,
    node: NodeRef,
    path: Option<String>,
    window: &mut Window,
    cx: &mut App,
) {
    let root = context.root(cx);
    let libraries = context
        .config(cx)
        .media_libraries
        .clone()
        .unwrap_or_default();
    let found = run(cx, move |_| {
        let path = path?;
        // The innermost library that could hold it.
        let mut libraries: Vec<_> = libraries
            .into_iter()
            .filter(|library| {
                path.starts_with("http") || path.starts_with(&format!("{root}/{}/", library.base))
            })
            .collect();
        libraries.sort_by_key(|library| std::cmp::Reverse(library.base.len()));
        libraries.into_iter().find_map(|library| {
            let assets = load_library(&root, &library).ok()?.0;
            let asset = assets.into_iter().find(|asset| {
                asset.image_path.as_ref() == Some(&path) || asset.image_url.as_ref() == Some(&path)
            })?;
            Some((library, asset))
        })
    });
    let context = context.clone();
    window
        .spawn(cx, async move |cx| {
            let found = found.await;
            cx.update(|window, cx| match found {
                Some((library, asset)) => {
                    let place = Place::library(library);
                    edit_item(&context, place, MediaItem::Asset(asset), window, cx)
                }
                None => edit_image_node(node, window, cx),
            })
            .ok();
        })
        .detach();
}

struct ImageNodeDialog {
    node: NodeRef,
    src: Entity<InputState>,
    alt: Entity<InputState>,
}

fn edit_image_node(node: NodeRef, window: &mut Window, cx: &mut App) {
    let Some((src, alt)) = node.editor.upgrade().and_then(|editor| {
        let (_, image) = editor.read(cx).node(node.id)?;
        let attr = |name: &str| {
            let value = image.attrs.get(name).and_then(Value::as_str);
            value.unwrap_or_default().to_string()
        };
        Some((attr("src"), attr("alt")))
    }) else {
        return;
    };
    let dialog = cx.new(|cx| {
        let mut input = |value: String, prose: bool| {
            let input = cx.new(|cx| {
                let mut input = InputState::new(window, cx).default_value(value);
                if prose {
                    crate::spelling::check_field(&mut input, cx);
                }
                input
            });
            cx.subscribe_in(
                &input,
                window,
                |this: &mut ImageNodeDialog, _, event, window, cx| match event {
                    InputEvent::PressEnter { .. } => this.save(window, cx),
                    _ => cx.notify(),
                },
            )
            .detach();
            input
        };
        let (src, alt) = (input(src, false), input(alt, true));
        ImageNodeDialog { node, src, alt }
    });
    window.open_dialog(cx, move |frame, _, _| {
        frame.title("Edit image").w(px(420.)).child(dialog.clone())
    });
}

impl ImageNodeDialog {
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = |input: &Entity<InputState>| input.read(cx).value().trim().to_string();
        let (src, alt) = (text(&self.src), text(&self.alt));
        if src.is_empty() {
            return;
        }
        self.node
            .set_attrs(vec![("src", src.into()), ("alt", alt.into())], cx);
        window.close_dialog(cx);
    }
}

impl Render for ImageNodeDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let empty = self.src.read(cx).value().trim().is_empty();
        v_flex()
            .gap_3()
            .child(labeled(
                "Image path",
                Input::new(&self.src).themed(cx),
                None,
                cx,
            ))
            .child(labeled(
                "Alternative text",
                Input::new(&self.alt).themed(cx),
                None,
                cx,
            ))
            .child(
                h_flex().justify_end().gap_2().child(cancel_button()).child(
                    Button::new("save-image")
                        .primary()
                        .small()
                        .label("Save changes")
                        .disabled(empty)
                        .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                ),
            )
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::can_start;

    #[test]
    fn apps_are_not_opened_as_folders() {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        std::fs::create_dir(at("photos")).unwrap();
        std::fs::create_dir(at("Photos.app")).unwrap();
        std::os::unix::fs::symlink("Photos.app", at("pictures")).unwrap();
        assert!(!can_start(&at("photos")));
        assert!(can_start(&at("Photos.app")) && can_start(&at("pictures")));
    }
}
