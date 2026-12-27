//! Bringing images into a library: choose them, choose where they go, then
//! fill in each one's details.

use super::browser::{MediaBrowser, Place};
use super::manage::{beside_preview, labeled, metadata_form, preview_box};
use super::tabs::tabs;
use super::{choose_files, media_changed, path_strings, problem, MediaContext};
use crate::backend::run;
use crate::form::{FieldForm, FormEvent};
use crate::theme::{ActiveColors as _, Token, RADIUS};
use crate::ui::notify_error;
use gpui_kit::assets::IconName;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{
    h_flex, v_flex, Disableable as _, Icon, Selectable as _, Sizable as _, WindowExt as _,
};
use gpui_kit::{prelude::*, *};
use posto_backend::heif::prepare_image_source;
use posto_core::{MediaLibrary, MetadataExtension};
use posto_engine::form::{Form, Unsaved};
use posto_engine::media::dropped_images::dropped_image_paths;
use posto_engine::media::image_library_import::{
    details_for, draft_problems, shared_problems, DraftProblems, ImageLibraryImport,
    ImageLibraryImportDraft,
};
use posto_engine::media::image_library_metadata::image_library_metadata_fields;
use posto_engine::media::media_browser::{media_tabs, CardModes, MediaTab};
use posto_engine::media::media_io::BackendMediaIo;
use posto_engine::media::public_media_files::{import_media_files, MediaFolder};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

/// An image that was imported.
pub enum Imported {
    Library {
        library: Box<MediaLibrary>,
        entry_id: String,
        image_path: String,
        metadata: Map<String, Value>,
    },
    /// A file in a folder that isn't a library.
    File(String),
}

pub type OnImported = Rc<dyn Fn(Vec<Imported>, &mut Window, &mut App)>;

pub struct ImportRequest {
    pub library: MediaLibrary,
    /// Offer the site's other libraries and its static files too.
    pub anywhere: bool,
    /// Images chosen already.
    pub sources: Vec<String>,
    /// The folder in the library to start from.
    pub folder: String,
    /// Import into `folder`, without asking where.
    pub folder_chosen: bool,
    pub on_imported: OnImported,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Source,
    Location,
    Details,
}

struct ImportDialog {
    context: MediaContext,
    import: ImageLibraryImport,
    step: Step,
    anywhere: bool,
    folder_chosen: bool,
    /// Where the images go: a library, or a folder of static files.
    browser: Entity<MediaBrowser>,
    filename: Entity<InputState>,
    fields: Entity<FieldForm>,
    /// The source of the image whose details `fields` has.
    shown: Option<String>,
    /// The forms of the other images looked at, by source.
    left: HashMap<String, Form>,
    on_imported: OnImported,
    busy: bool,
}

/// Imports files dropped on a folder, which is where they go. A library asks for each image's details first.
pub fn import_into(
    context: &MediaContext,
    place: &Place,
    folder: String,
    paths: &[PathBuf],
    on_imported: OnImported,
    window: &mut Window,
    cx: &mut App,
) {
    let paths = path_strings(paths);
    let library = match place {
        Place::Library { library, .. } => library,
        Place::Folder(into) => {
            let into = into.clone();
            return import_files(context, into, folder, paths, on_imported, window, cx);
        }
    };
    let sources = match usable_images(&paths) {
        Ok(sources) => sources,
        Err(error) => return notify_error(error, window, cx),
    };
    if sources.is_empty() {
        return;
    }
    let request = ImportRequest {
        library: library.clone(),
        anywhere: true,
        sources,
        folder,
        folder_chosen: true,
        on_imported,
    };
    import_images(context, request, window, cx);
}

/// Copies files into a folder of `into`.
pub fn import_files(
    context: &MediaContext,
    into: MediaFolder,
    folder: String,
    paths: Vec<String>,
    on_imported: OnImported,
    window: &mut Window,
    cx: &mut App,
) {
    let root = context.root(cx);
    let work = run(cx, move |backend| {
        let mut landed = Vec::new();
        let result = import_media_files(&backend, &root, &into, &folder, &paths, &mut |path| {
            landed.push(Imported::File(path.to_string()))
        });
        (landed, result.err())
    });
    let context = context.clone();
    window
        .spawn(cx, async move |cx| {
            let (landed, error) = work.await;
            cx.update(|window, cx| {
                if !landed.is_empty() {
                    context.refresh(cx);
                    on_imported(landed, window, cx);
                    media_changed(window, cx);
                }
                if let Some(error) = error {
                    notify_error(error, window, cx);
                }
            })
            .ok();
        })
        .detach();
}

/// Imports images dropped on a part of the window that has no use for them.
/// Where to is asked, starting from `open` if a library is.
pub fn import_dropped(
    context: &MediaContext,
    open: Option<MediaLibrary>,
    paths: &[PathBuf],
    window: &mut Window,
    cx: &mut App,
) {
    let sources = dropped_image_paths(&path_strings(paths));
    if !sources.is_empty() {
        import_somewhere(context, open, sources, window, cx);
    }
}

/// The same for images yet to be chosen.
pub fn import_chosen(
    context: &MediaContext,
    open: Option<MediaLibrary>,
    window: &mut Window,
    cx: &mut App,
) {
    import_somewhere(context, open, Vec::new(), window, cx);
}

fn import_somewhere(
    context: &MediaContext,
    open: Option<MediaLibrary>,
    sources: Vec<String>,
    window: &mut Window,
    cx: &mut App,
) {
    let libraries = context.config(cx).media_libraries.clone();
    let first = || libraries.unwrap_or_default().into_iter().next();
    let Some(library) = open.or_else(first) else {
        let message = "This project has no editable media library.";
        window.push_notification(Notification::error(message), cx);
        return;
    };
    let request = ImportRequest {
        library,
        anywhere: true,
        sources,
        folder: String::new(),
        folder_chosen: false,
        on_imported: Rc::new(|_, _, _| {}),
    };
    import_images(context, request, window, cx);
}

pub fn import_images(
    context: &MediaContext,
    request: ImportRequest,
    window: &mut Window,
    cx: &mut App,
) {
    let context = context.clone();
    let sources = request.sources.clone();
    let dialog = cx.new(|cx| ImportDialog::new(context, request, window, cx));
    if !sources.is_empty() {
        dialog.update(cx, |dialog, cx| dialog.set_sources(sources, window, cx));
    }
    window.open_dialog(cx, move |frame, _, cx| {
        frame
            .title(dialog.read(cx).title(cx))
            .w(px(760.))
            .child(dialog.clone())
    });
}

fn draft_form(library: &MediaLibrary, draft: Option<&ImageLibraryImportDraft>) -> Form {
    let metadata = draft.map(|draft| draft.metadata.clone());
    let fields = image_library_metadata_fields(library);
    Form::record("", fields, &metadata.unwrap_or_default())
}

impl ImportDialog {
    fn new(
        context: MediaContext,
        request: ImportRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let root = context.root(cx);
        let folder = request.folder_chosen.then_some(request.folder.as_str());
        let import = ImageLibraryImport::new(
            &root,
            request.library.clone(),
            context.entry_ids(&request.library.collection, cx),
            &[],
            folder,
        );
        let filename = cx.new(|cx| InputState::new(window, cx));
        cx.subscribe(&filename, |this: &mut Self, filename, event, cx| {
            if let InputEvent::Change = event {
                let name = filename.read(cx).value().to_string();
                let index = this.import.index;
                this.import
                    .update_draft(index, |draft| draft.filename = name);
                cx.notify();
            }
        })
        .detach();
        let form = draft_form(&request.library, None);
        let fields = metadata_form(&context, form, window, cx);
        cx.subscribe(&fields, |this: &mut Self, fields, event, cx| {
            if let FormEvent::Changed(_) = event {
                let metadata = fields.read(cx).form().draft_values();
                let index = this.import.index;
                this.import
                    .update_draft(index, |draft| draft.metadata = metadata);
                cx.notify();
            }
        })
        .detach();
        let place = Place::Library {
            library: request.library,
            subset: request.folder,
        };
        Self {
            browser: cx.new(|cx| MediaBrowser::new(&context, place, CardModes::default(), cx)),
            context,
            import,
            step: Step::Source,
            anywhere: request.anywhere,
            folder_chosen: request.folder_chosen,
            filename,
            fields,
            shown: None,
            left: HashMap::new(),
            on_imported: request.on_imported,
            busy: false,
        }
    }

    /// The values typed for a draft that can't be saved.
    fn unsaved(&self, draft: &ImageLibraryImportDraft, cx: &App) -> Vec<Unsaved> {
        let path = &draft.source_image_path;
        if self.shown.as_ref() == Some(path) {
            return self.fields.read(cx).form().unsaved();
        }
        self.left.get(path).map(Form::unsaved).unwrap_or_default()
    }

    /// What's wrong with the drafts, naming the image when there are several.
    fn problems(&self, cx: &App) -> DraftProblems {
        let of = |draft| draft_problems(&self.import.library, draft, &self.unsaved(draft, cx));
        let drafts = &self.import.drafts;
        if let [draft] = &drafts[..] {
            return of(draft);
        }
        let (mut blocking, mut left_out) = (Vec::new(), Vec::new());
        for draft in drafts {
            let found = of(draft);
            let named = |problem| (draft.filename.as_str(), problem);
            blocking.extend(found.blocking.into_iter().map(named));
            left_out.extend(found.left_out.into_iter().map(named));
        }
        DraftProblems {
            blocking: shared_problems(&blocking),
            left_out: shared_problems(&left_out),
        }
    }

    fn title(&self, cx: &App) -> String {
        let count = match self.import.drafts.len() {
            0 | 1 => String::new(),
            count => format!(" ({count} images)"),
        };
        match self.step {
            Step::Source => "Choose images to import".to_string(),
            Step::Location => {
                let place = match &self.browser.read(cx).place {
                    Place::Library { library, .. } => library.collection.clone(),
                    Place::Folder(folder) => folder.label().to_string(),
                };
                format!("Choose a location in {place}{count}")
            }
            Step::Details => format!("Import into {}{count}", self.import.library.collection),
        }
    }

    fn set_sources(&mut self, paths: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        self.busy = true;
        self.import.error = None;
        let prepared = run(cx, move |backend| {
            paths
                .into_iter()
                .map(|path| prepare_image_source(&backend, path))
                .collect::<Result<Vec<_>, _>>()
        });
        cx.spawn_in(window, async move |this, cx| {
            let prepared = prepared.await;
            this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match prepared {
                    Ok(paths) => {
                        let paths = this.import.set_sources(&paths);
                        this.forget_forms();
                        this.prefill(paths, cx);
                        this.step = match this.folder_chosen {
                            true => Step::Details,
                            false => Step::Location,
                        };
                        this.show_draft(0, window, cx);
                    }
                    Err(error) => this.import.error = Some(error),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn choose_sources(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            let paths = choose_files(true, cx).await;
            this.update_in(cx, |this, window, cx| this.take_sources(&paths, window, cx))
                .ok();
        })
        .detach();
    }

    /// Goes on with the images among files chosen or dropped.
    fn take_sources(&mut self, paths: &[String], window: &mut Window, cx: &mut Context<Self>) {
        match usable_images(paths) {
            Ok(images) => self.set_sources(images, window, cx),
            Err(error) => {
                self.import.error = Some(error.to_string());
                cx.notify();
            }
        }
    }

    /// Fills in what the schema takes from each photo, such as its size.
    fn prefill(&self, paths: Vec<String>, cx: &mut Context<Self>) {
        let library = self.import.library.clone();
        cx.spawn(async move |this, cx| {
            for path in paths {
                let read = {
                    let (library, path) = (library.clone(), path.clone());
                    cx.background_executor()
                        .spawn(async move { details_for(&library, &path, &BackendMediaIo) })
                };
                let Some(details) = read.await else { continue };
                let updated = this.update(cx, |this, cx| {
                    if this.import.library.collection != library.collection {
                        return;
                    }
                    this.import.details_read(&path, &library, &details);
                    this.show_metadata(cx);
                    cx.notify();
                });
                if updated.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn show_metadata(&self, cx: &mut Context<Self>) {
        if let Some(draft) = self.import.drafts.get(self.import.index) {
            let metadata = draft.metadata.clone();
            self.fields.update(cx, |fields, cx| {
                fields.update_form(cx, |form| form.set_values(metadata))
            });
        }
    }

    /// The drafts are new, and so are their forms.
    fn forget_forms(&mut self) {
        self.shown = None;
        self.left.clear();
    }

    fn show_draft(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        // What couldn't be saved stays with its image while others are shown.
        if let Some(path) = self.shown.take() {
            let form = self.fields.read(cx).form().clone();
            self.left.insert(path, form);
        }
        self.import.index = index;
        let draft = self.import.drafts.get(index);
        let name = draft.map(|draft| draft.filename.clone());
        self.shown = draft.map(|draft| draft.source_image_path.clone());
        let left = self.shown.as_ref().and_then(|path| self.left.remove(path));
        let form = match (left, draft) {
            (Some(mut form), Some(draft)) => {
                form.set_values(draft.metadata.clone());
                form
            }
            _ => draft_form(&self.import.library, draft),
        };
        self.filename.update(cx, |input, cx| {
            input.set_value(name.unwrap_or_default(), window, cx)
        });
        self.fields.update(cx, |fields, cx| {
            fields.replace_form(form, Default::default(), cx)
        });
        cx.notify();
    }

    /// Where images can go.
    fn places(&self, cx: &App) -> Vec<MediaTab> {
        let mut tabs = media_tabs(&self.context.config(cx), None);
        tabs.retain(|tab| tab.folder.as_ref().is_none_or(MediaFolder::is_editable));
        tabs
    }

    fn select_tab(&mut self, tab: &str, window: &mut Window, cx: &mut Context<Self>) {
        let libraries = self
            .context
            .config(cx)
            .media_libraries
            .clone()
            .unwrap_or_default();
        let library = libraries
            .into_iter()
            .find(|library| library.collection == tab);
        let place = match library {
            Some(library) => {
                self.import.entry_ids = self.context.entry_ids(&library.collection, cx);
                let paths = self.import.retarget(library.clone());
                self.forget_forms();
                self.prefill(paths, cx);
                self.show_draft(0, window, cx);
                Place::library(library)
            }
            None => {
                let mut tabs = self.places(cx).into_iter();
                let folder = tabs
                    .find(|known| known.value == tab)
                    .and_then(|tab| tab.folder);
                let Some(folder) = folder else { return };
                Place::Folder(folder)
            }
        };
        let context = self.context.clone();
        self.browser = cx.new(|cx| MediaBrowser::new(&context, place, CardModes::default(), cx));
        cx.notify();
    }

    fn choose_location(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let browser = self.browser.read(cx);
        let directory = browser.directory();
        match &browser.place {
            Place::Library { subset, .. } => {
                let parts = [subset.as_str(), directory];
                let parts: Vec<_> = parts.into_iter().filter(|part| !part.is_empty()).collect();
                self.import.folder = parts.join("/");
                self.step = Step::Details;
                cx.notify();
            }
            Place::Folder(into) => {
                let (into, directory) = (into.clone(), directory.to_string());
                self.import_into_folder(into, directory, window, cx);
            }
        }
    }

    fn import_into_folder(
        &mut self,
        into: MediaFolder,
        directory: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let drafts = self.import.drafts.iter();
        let paths: Vec<_> = drafts
            .map(|draft| draft.source_image_path.clone())
            .collect();
        let root = self.context.root(cx);
        self.busy = true;
        self.import.error = None;
        let work = run(cx, move |backend| {
            let mut landed = Vec::new();
            let result =
                import_media_files(&backend, &root, &into, &directory, &paths, &mut |path| {
                    landed.push(Imported::File(path.to_string()))
                });
            let left = paths[landed.len().min(paths.len())..].to_vec();
            (landed, left, result.err())
        });
        cx.spawn_in(window, async move |this, cx| {
            let (landed, left, error) = work.await;
            this.update_in(cx, |this, window, cx| {
                if !landed.is_empty() && error.is_some() {
                    this.import.set_sources(&left);
                    this.show_draft(0, window, cx);
                }
                this.finish(landed, error, window, cx);
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn import_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.busy = true;
        self.import.error = None;
        let mut import = self.import.clone();
        let work = run(cx, move |backend| {
            let mut landed = Vec::new();
            let library = import.library.clone();
            import.execute(&backend, &BackendMediaIo, &mut |result, draft| {
                landed.push(Imported::Library {
                    library: Box::new(library.clone()),
                    entry_id: result.entry_id.clone(),
                    image_path: result.image_path.clone(),
                    metadata: draft.metadata.clone(),
                });
            });
            (import, landed)
        });
        cx.spawn_in(window, async move |this, cx| {
            let (import, landed) = work.await;
            this.update_in(cx, |this, window, cx| {
                let error = import.error.clone();
                this.import = import;
                if error.is_some() {
                    this.show_draft(0, window, cx);
                }
                this.finish(landed, error, window, cx);
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Closes once everything landed, and otherwise says why not.
    fn finish(
        &mut self,
        landed: Vec<Imported>,
        error: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.busy = false;
        let any = !landed.is_empty();
        if any {
            self.context.refresh(cx);
        }
        if error.is_none() {
            window.close_dialog(cx);
        }
        self.import.error = error;
        if any {
            (self.on_imported)(landed, window, cx);
            media_changed(window, cx);
        }
        cx.notify();
    }

    fn render_source(&self, cx: &mut Context<Self>) -> AnyElement {
        let (highlight, chosen) = (
            cx.color(Token::InteractiveAccent),
            cx.color(Token::BackgroundModifierActiveHover),
        );
        if self.busy {
            return h_flex()
                .h(px(220.))
                .justify_center()
                .child(Spinner::new())
                .into_any_element();
        }
        h_flex()
            .id("import-drop")
            .h(px(220.))
            .justify_center()
            .gap_8()
            .rounded(RADIUS)
            .border_2()
            .border_dashed()
            .border_color(cx.color(Token::BackgroundModifierBorder))
            .drag_over::<ExternalPaths>(move |area, _, _, _| {
                area.border_color(highlight).bg(chosen)
            })
            .on_drop(cx.listener(|this, files: &ExternalPaths, window, cx| {
                cx.stop_propagation();
                this.take_sources(&path_strings(files.paths()), window, cx);
            }))
            .child(Icon::new(IconName::Upload).with_size(px(42.)))
            .child(
                v_flex()
                    .items_start()
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Drop images here"),
                    )
                    .child(
                        div()
                            .pb_3()
                            .text_sm()
                            .text_color(cx.color(Token::TextMuted))
                            .child("or choose them from your device"),
                    )
                    .child(
                        Button::new("choose-images")
                            .primary()
                            .label("Choose images")
                            .on_click(
                                cx.listener(|this, _, window, cx| this.choose_sources(window, cx)),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn render_location(&self, cx: &mut Context<Self>) -> AnyElement {
        let browser = self.browser.read(cx);
        let (selected, in_folder) = match &browser.place {
            Place::Library { library, .. } => (library.collection.clone(), false),
            Place::Folder(folder) => (MediaTab::from(folder.clone()).value, true),
        };
        let count = self.import.drafts.len();
        let label = match (in_folder, count) {
            (false, _) => "Choose location".to_string(),
            (true, 1) => "Import image here".to_string(),
            (true, count) => format!("Import {count} images here"),
        };
        v_flex()
            .gap_3()
            .when(self.anywhere, |step| {
                let this = cx.weak_entity();
                step.child(tabs(
                    self.places(cx),
                    &selected,
                    move |tab, window, cx| {
                        this.update(cx, |this, cx| this.select_tab(tab, window, cx))
                            .ok();
                    },
                    cx,
                ))
            })
            .child(div().h(px(400.)).child(self.browser.clone()))
            .child(
                Button::new("choose-location")
                    .primary()
                    .w_full()
                    .label(label)
                    .loading(self.busy)
                    .on_click(cx.listener(|this, _, window, cx| this.choose_location(window, cx))),
            )
            .into_any_element()
    }

    fn render_details(&self, cx: &mut Context<Self>) -> AnyElement {
        let (index, count) = (self.import.index, self.import.drafts.len());
        let Some(draft) = self.import.drafts.get(index) else {
            return div().into_any_element();
        };
        let library = &self.import.library;
        let problems = self.problems(cx);
        let mut names = self.import.drafts.iter().map(|draft| &draft.filename);
        let ready = names.all(|name| !name.is_empty()) && problems.blocking.is_empty();
        let path = &draft.source_image_path;
        let extension = path.rsplit('.').next().unwrap_or_default().to_lowercase();
        let pager = |id: &'static str, icon: IconName, label: &'static str, to: Option<usize>| {
            Button::new(id)
                .small()
                .icon(icon)
                .accessibility_label(label)
                .disabled(to.is_none())
                .on_click(cx.listener(move |this, _, window, cx| {
                    if let Some(to) = to {
                        this.show_draft(to, window, cx);
                    }
                }))
        };
        let previous = index.checked_sub(1);
        let next = (index + 1 < count).then_some(index + 1);
        let preview = preview_box(Some(path.clone()), cx).when(count > 1, |preview| {
            preview.child(
                h_flex()
                    .absolute()
                    .bottom(px(8.))
                    .left(px(8.))
                    .right(px(8.))
                    .justify_between()
                    .child(pager(
                        "previous-image",
                        IconName::ChevronLeft,
                        "Previous image",
                        previous,
                    ))
                    .child(
                        div()
                            .px_2()
                            .rounded_full()
                            .bg(cx.color(Token::BackgroundModifierMessage))
                            .text_color(cx.color_on(Token::BackgroundModifierMessage))
                            .text_xs()
                            .child(format!("{} / {count}", index + 1)),
                    )
                    .child(pager(
                        "next-image",
                        IconName::ChevronRight,
                        "Next image",
                        next,
                    )),
            )
        });
        let muted = cx.color(Token::TextMuted);
        let note = match self.import.folder.as_str() {
            "" => "Importing at the library root".to_string(),
            folder => format!("Importing into {folder}"),
        };
        let filename = Input::new(&self.filename).suffix(
            div()
                .text_xs()
                .text_color(muted)
                .child(format!(".{extension}")),
        );
        let missing = draft.filename.is_empty().then(|| "Required".to_string());
        let extensions = &library.metadata_extensions;
        let form = v_flex()
            .gap_3()
            .child(labeled("Filename (framework ID)", filename, missing, cx))
            .child(div().text_xs().text_color(muted).child(note))
            .when(extensions.len() > 1, |form| {
                let chosen = draft.metadata_extension;
                let choices = extensions.iter().map(|extension| {
                    let extension = *extension;
                    let name = extension_name(extension);
                    Button::new(name)
                        .outline()
                        .small()
                        .label(name)
                        .selected(chosen == Some(extension))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let index = this.import.index;
                            this.import.update_draft(index, |draft| {
                                draft.metadata_extension = Some(extension)
                            });
                            cx.notify();
                        }))
                });
                let choices = h_flex().gap_1().children(choices.collect::<Vec<_>>());
                form.child(labeled("Metadata format", choices, None, cx))
            })
            .child(self.fields.clone());
        // Stays in view however long the form is.
        let end = v_flex()
            .gap_3()
            .when(!problems.blocking.is_empty(), |form| {
                let needed = problems.blocking.join("; ");
                let message = format!("The site needs these before it can build: {needed}.");
                form.child(Alert::error("import-blocked", message).small())
            })
            .when(!problems.left_out.is_empty(), |form| {
                let left_out = problems.left_out.join("; ");
                let message = format!("These values won't be imported: {left_out}.");
                form.child(Alert::warning("import-left-out", message).small())
            })
            .child(
                Button::new("import-images")
                    .primary()
                    .w_full()
                    .label(match count {
                        1 => "Import image".to_string(),
                        count => format!("Import {count} images"),
                    })
                    .loading(self.busy)
                    .disabled(!ready)
                    .on_click(cx.listener(|this, _, window, cx| this.import_all(window, cx))),
            );
        beside_preview(preview, form, Some(end.into_any_element())).into_any_element()
    }
}

/// The images among files chosen or dropped, or why there are none to use.
/// The file chooser can't be limited to images, so this does it after.
fn usable_images(paths: &[String]) -> Result<Vec<String>, &'static str> {
    let images = dropped_image_paths(paths);
    match images.is_empty() && !paths.is_empty() {
        true => Err("Choose supported image files."),
        false => Ok(images),
    }
}

fn extension_name(extension: MetadataExtension) -> &'static str {
    match extension {
        MetadataExtension::Json => ".json",
        MetadataExtension::Yaml => ".yaml",
        MetadataExtension::Yml => ".yml",
    }
}

impl Render for ImportDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let error = self.import.error.clone();
        let step = match self.step {
            Step::Source => self.render_source(cx),
            Step::Location => self.render_location(cx),
            Step::Details => self.render_details(cx),
        };
        v_flex()
            .gap_3()
            .children(error.map(|error| problem("import-error", error)))
            .child(step)
    }
}

#[cfg(test)]
mod tests {
    use super::usable_images;

    fn paths(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    #[test]
    fn keeps_only_the_images_chosen() {
        let chosen = paths(&["/a/notes.txt", "/a/photo.HEIC", "/a/b.webp", "/a/c.pdf"]);
        assert_eq!(
            usable_images(&chosen),
            Ok(paths(&["/a/photo.HEIC", "/a/b.webp"]))
        );
    }

    #[test]
    fn says_so_when_nothing_chosen_is_an_image() {
        let chosen = paths(&["/a/notes.txt", "/a/c.pdf"]);
        assert_eq!(usable_images(&chosen), Err("Choose supported image files."));
        // Cancelling chooses nothing, which isn't a problem.
        assert_eq!(usable_images(&[]), Ok(Vec::new()));
    }
}
