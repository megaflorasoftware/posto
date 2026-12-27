//! Dialogs that create, move, rename, edit, delete and check media.

use super::browser::{MediaBrowser, MediaItem, Place};
use super::credential::{CredentialInput, CredentialSubmitted};
use super::{media_changed, problem, MediaContext, MediaDrag};
use crate::backend::run;
use crate::form::{FieldForm, FormEvent, FormLayout};
use crate::theme::{ActiveColors as _, Token};
use crate::ui::{ThemedField as _, Thumbnail};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{h_flex, v_flex, Disableable as _, Icon, Sizable as _, WindowExt as _};
use gpui_kit::{prelude::*, *};
use posto_core::project::media_library::ImageLibraryAsset;
use posto_engine::current_file::FileChanges;
use posto_engine::form::Form;
use posto_engine::media::image_library_assets::load_library;
use posto_engine::media::image_library_metadata::image_library_metadata_fields;
use posto_engine::media::image_library_references::{left_behind_text, LeftBehind, MediaOutcome};
use posto_engine::media::image_library_validation::{
    has_image_detail_fields, not_applicable_text, validate_image_library_assets,
    validation_failures, validation_progress_text, validation_summary, ImageLibraryValidation,
    ValidationCredentialRequest, ValidationCredentials,
};
use posto_engine::media::media_browser::{CardModes, CredentialPurpose};
use posto_engine::media::media_io::{BackendMediaIo, MediaCredential};
use posto_engine::media::media_manage::{
    create_media_folder, delete_button_label, delete_dialog_text, delete_dialog_title,
    delete_file_media_items, delete_library_items, edit_dialog_title, filename_error,
    folder_name_error, folder_name_invalid, library_filename_error, move_dialog_title,
    original_library_filename, other_files, other_files_text, rename_file_media_item,
    save_library_edit, CdnDeleteContext, DeleteOutcome, LibraryEdit,
};
use posto_engine::media::media_moves::{
    prepare_file_media_move, prepare_image_library_move, FileMediaMoveInput, ImageLibraryMoveInput,
};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// Files or library entries, and folders, by path.
#[derive(Clone, Default)]
pub struct Moving {
    pub items: Vec<String>,
    pub folders: Vec<String>,
}

impl Moving {
    pub fn len(&self) -> usize {
        self.items.len() + self.folders.len()
    }

    /// What was dragged, by the paths it had then.
    pub fn dragged(drag: &MediaDrag) -> Self {
        let mut moving = Self::default();
        for item in &drag.selection.items {
            match item.kind {
                Some(_) => moving.items.push(item.id.clone()),
                None => moving.folders.push(item.id.clone()),
            }
        }
        moving
    }

    /// Without what's in `folder` already. A folder can't go into itself, nor
    /// anything along with it.
    pub fn into_folder(mut self, folder: &str) -> Option<Self> {
        let inside = |moving: &String| {
            let below = folder.strip_prefix(moving.as_str());
            below.is_some_and(|below| below.is_empty() || below.starts_with('/'))
        };
        if self.folders.iter().any(inside) {
            return None;
        }
        let elsewhere = |path: &String| path.rsplit_once('/').map(|(at, _)| at) != Some(folder);
        self.items.retain(elsewhere);
        self.folders.retain(elsewhere);
        (self.len() > 0).then_some(self)
    }

    /// The path something will have once this is in `folder`, if it moves.
    pub fn moved_path(&self, path: &str, folder: &str) -> Option<String> {
        self.items.iter().chain(&self.folders).find_map(|moving| {
            let below = path.strip_prefix(moving.as_str())?;
            let name = moving.rsplit('/').next()?;
            (below.is_empty() || below.starts_with('/')).then(|| format!("{folder}/{name}{below}"))
        })
    }

    /// Nothing is moved without the rest.
    fn all_there(&self, found: usize) -> Result<(), String> {
        match found == self.items.len() {
            true => Ok(()),
            false => Err("Some of these files aren't there any more.".to_string()),
        }
    }
}

/// Moves things into a folder, updating whatever mentions them. Whether they
/// moved: the user may not want to, given what can't be updated.
pub fn move_media(
    context: &MediaContext,
    place: &Place,
    moving: Moving,
    destination: String,
    window: &mut Window,
    cx: &mut App,
) -> Task<Result<bool, String>> {
    let (config, groups) = (context.config(cx), context.groups(cx));
    let root = context.root(cx);
    let entry_ids = context.library_ids_of(place, cx);
    let place = place.clone();
    let work = move |left_behind| match &place {
        Place::Library { library, .. } => {
            let (assets, directories) = load_library(&root, library)?;
            let moving_assets: Vec<_> = assets
                .iter()
                .filter(|asset| moving.items.contains(&asset.metadata_path))
                .cloned()
                .collect();
            moving.all_there(moving_assets.len())?;
            prepare_image_library_move(ImageLibraryMoveInput {
                library_root: format!("{root}/{}", library.base),
                root: root.clone(),
                library: library.clone(),
                entry_ids,
                config: (*config).clone(),
                groups: groups.to_vec(),
                directories,
                assets,
                moving_assets,
                moving_directories: moving.folders.clone(),
                destination_directory: destination.clone(),
            })?
            .execute(left_behind)
        }
        Place::Folder(folder) => {
            let listed = folder.list(&root)?;
            let moving_files: Vec<_> = listed
                .files
                .iter()
                .filter(|file| moving.items.contains(&file.path))
                .cloned()
                .collect();
            moving.all_there(moving_files.len())?;
            prepare_file_media_move(FileMediaMoveInput {
                root: root.clone(),
                config: (*config).clone(),
                media_root: folder.root(&root),
                groups: groups.to_vec(),
                directories: listed.directories,
                files: listed.files,
                moving_files,
                moving_directories: moving.folders.clone(),
                destination_directory: destination.clone(),
            })?
            .execute(left_behind)
        }
    };
    change_media(context, work, window, cx)
}

/// Makes a change that rewrites what mentions the media, once the user agrees
/// to what can't be rewritten. Whether it was made.
pub fn change_media(
    context: &MediaContext,
    work: impl Fn(LeftBehind) -> Result<MediaOutcome, String> + Send + Sync + 'static,
    window: &mut Window,
    cx: &mut App,
) -> Task<Result<bool, String>> {
    let (context, work) = (context.clone(), Arc::new(work));
    window.spawn(cx, async move |cx| {
        let run = |left_behind, cx: &mut AsyncWindowContext| {
            let work = work.clone();
            let changed = cx.update(|_, cx| {
                context.change(move |_| super::with_changes(work(left_behind)), cx)
            });
            async move {
                let changed = changed.map_err(|error| error.to_string())?.await;
                changed.unwrap_or_else(|| Err("The window closed.".to_string()))
            }
        };
        let MediaOutcome::Asks(files) = run(LeftBehind::Ask, cx).await? else {
            return Ok(true);
        };
        let agreed = cx
            .update(|window, cx| ask_to_leave(files, window, cx))
            .map_err(|error| error.to_string())?;
        // Closing the question is a no.
        if agreed.recv().await.is_err() {
            return Ok(false);
        }
        run(LeftBehind::Leave, cx).await.map(|_| true)
    })
}

/// Shows the files that would keep a file's old address. The answer comes when
/// the user wants to go on regardless.
pub fn ask_to_leave(
    files: Vec<String>,
    window: &mut Window,
    cx: &mut App,
) -> async_channel::Receiver<()> {
    const SHOWN: usize = 8;
    let (agree, agreed) = async_channel::bounded(1);
    let text = left_behind_text(&files);
    let more = files.len().saturating_sub(SHOWN);
    window.open_dialog(cx, move |frame, _, cx| {
        let agree = agree.clone();
        let muted = cx.color(Token::TextMuted);
        let names = files.iter().take(SHOWN).cloned();
        let names = names.chain((more > 0).then(|| format!("and {more} more")));
        frame
            .title("Some files can't be updated")
            .w(px(440.))
            .child(
                v_flex()
                    .gap_3()
                    .child(div().text_sm().child(text.clone()))
                    .child(
                        v_flex()
                            .gap_1()
                            .text_xs()
                            .text_color(muted)
                            .children(names.map(|name| div().child(name))),
                    )
                    .child(
                        h_flex().justify_end().gap_2().child(cancel_button()).child(
                            Button::new("leave-behind")
                                .primary()
                                .small()
                                .label("Continue anyway")
                                .on_click(move |_, window, cx| {
                                    agree.try_send(()).ok();
                                    window.close_dialog(cx);
                                }),
                        ),
                    ),
            )
    });
    agreed
}

struct NewFolder {
    context: MediaContext,
    place: Place,
    /// Where it goes, relative to the place's root.
    directory: String,
    name: Entity<InputState>,
    created: Created,
    error: Option<String>,
    creating: bool,
}

/// Gets the new folder's path, relative to the place's root.
type Created = std::rc::Rc<dyn Fn(String, &mut Window, &mut App)>;

/// Asks for the name of a folder to create in `directory`, which is relative to
/// the place's root.
pub fn new_folder(
    context: &MediaContext,
    place: Place,
    directory: String,
    created: impl Fn(String, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let context = context.clone();
    let dialog = cx.new(|cx| {
        let name = cx.new(|cx| InputState::new(window, cx));
        cx.subscribe_in(
            &name,
            window,
            |this: &mut NewFolder, _, event, window, cx| match event {
                InputEvent::PressEnter { .. } => this.create(window, cx),
                _ => cx.notify(),
            },
        )
        .detach();
        name.update(cx, |name, cx| name.focus(window, cx));
        NewFolder {
            context,
            place,
            directory,
            name,
            created: std::rc::Rc::new(created),
            error: None,
            creating: false,
        }
    });
    window.open_dialog(cx, move |frame, _, _| {
        frame.title("New folder").w(px(380.)).child(dialog.clone())
    });
}

impl NewFolder {
    fn create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.name.read(cx).value().to_string();
        if folder_name_invalid(&name) || self.creating {
            return;
        }
        self.creating = true;
        self.error = None;
        let root = self.context.root(cx);
        let media_root = self.place.root(&root);
        let in_library = matches!(self.place, Place::Library { .. });
        let directory = self.directory.clone();
        let path = match directory.as_str() {
            "" => name.trim().to_string(),
            directory => format!("{directory}/{}", name.trim()),
        };
        let created = run(cx, move |_| {
            let repository = (!in_library).then_some(root.as_str());
            create_media_folder(&media_root, repository, &directory, &name)
        });
        cx.spawn_in(window, async move |this, cx| {
            let created = created.await;
            this.update_in(cx, |this, window, cx| {
                this.creating = false;
                match created {
                    Ok(()) => {
                        window.close_dialog(cx);
                        (this.created)(path, window, cx);
                        this.context.refresh(cx);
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

impl Render for NewFolder {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let name = self.name.read(cx).value();
        let error = folder_name_error(&name).map(str::to_string);
        v_flex()
            .gap_3()
            .children(
                self.error
                    .clone()
                    .map(|error| problem("folder-error", error)),
            )
            .child(labeled(
                "Folder name",
                Input::new(&self.name).themed(cx),
                error,
                cx,
            ))
            .child(
                h_flex().justify_end().gap_2().child(cancel_button()).child(
                    Button::new("create-folder")
                        .primary()
                        .small()
                        .label("Create folder")
                        .loading(self.creating)
                        .disabled(folder_name_invalid(&name))
                        .on_click(cx.listener(|this, _, window, cx| this.create(window, cx))),
                ),
            )
    }
}

pub fn cancel_button() -> Button {
    Button::new("cancel")
        .small()
        .label("Cancel")
        .on_click(|_, window, cx| window.close_dialog(cx))
}

/// An input under its label, with what's wrong with it.
pub fn labeled(
    label: &'static str,
    input: impl IntoElement,
    error: Option<String>,
    cx: &App,
) -> impl IntoElement {
    v_flex()
        .gap_1()
        .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(label))
        .child(input)
        .children(error.map(|error| {
            div()
                .text_xs()
                .text_color(cx.color(Token::TextError))
                .child(error)
        }))
}

struct DeleteDialog {
    context: MediaContext,
    place: Place,
    deleting: Moving,
    /// Of the button that deletes, for Enter to press.
    button: FocusHandle,
    deleted: Moved,
    /// What's in the folders besides media, once that's known.
    others: Vec<String>,
    error: Option<String>,
    busy: bool,
}

/// Asks before deleting, and stays open until it's done, saying what went
/// wrong if anything did. `deleted` runs once anything is gone.
pub fn confirm_delete(
    context: &MediaContext,
    place: Place,
    deleting: Moving,
    deleted: impl Fn(&mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let title = delete_dialog_title(deleting.len());
    let button = cx.focus_handle();
    let before = window.focused(cx);
    let dialog = cx.new(|cx| {
        let mut dialog = DeleteDialog {
            context: context.clone(),
            button: button.clone(),
            place,
            deleting,
            deleted: std::rc::Rc::new(deleted),
            others: Vec::new(),
            error: None,
            busy: false,
        };
        dialog.find_others(cx);
        dialog
    });
    window.open_dialog(cx, move |frame, _, _| {
        let before = before.clone();
        frame
            .title(title.clone())
            .w(px(380.))
            .child(dialog.clone())
            // The keyboard doesn't find the way back by itself after Tab.
            .on_close(move |_, window, cx| {
                let before = before.clone();
                window.defer(cx, move |window, cx| {
                    if let Some(before) = before.filter(|_| !window.has_active_dialog(cx)) {
                        before.focus(window, cx);
                    }
                });
            })
    });
    button.focus(window, cx);
}

impl DeleteDialog {
    /// Looks for files in the folders that the library doesn't show. Deleting
    /// looks again, and asks about any that weren't mentioned.
    fn find_others(&mut self, cx: &mut Context<Self>) {
        if self.deleting.folders.is_empty() {
            return;
        }
        let root = self.context.root(cx);
        let (place, folders) = (self.place.clone(), self.deleting.folders.clone());
        let found = cx.background_executor().spawn(async move {
            let assets = match &place {
                Place::Library { library, .. } => load_library(&root, library),
                Place::Folder(_) => Ok(Default::default()),
            };
            let assets = assets.map(|(assets, _)| assets).unwrap_or_default();
            other_files(&place.root(&root), &folders, &assets)
        });
        cx.spawn(async move |this, cx| {
            let others = found.await;
            this.update(cx, |this, cx| {
                this.others = others;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.error = None;
        let (deleting, agreed) = (self.deleting.clone(), self.others.clone());
        let deleted = delete_media(&self.context, &self.place, deleting, agreed, cx);
        cx.spawn_in(window, async move |this, cx| {
            let outcome = deleted.await;
            this.update_in(cx, |this, window, cx| {
                this.busy = false;
                if !outcome.asks.is_empty() {
                    this.others = outcome.asks;
                    return cx.notify();
                }
                if outcome.error.is_none() {
                    window.close_dialog(cx);
                }
                // What did go is gone, whatever happened after.
                if !outcome.deleted.is_empty() {
                    (this.deleted)(window, cx);
                }
                this.error = outcome.error;
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }
}

impl Render for DeleteDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self.deleting.len();
        v_flex()
            .gap_3()
            .children(
                self.error
                    .clone()
                    .map(|error| problem("delete-error", error)),
            )
            .child(div().text_sm().child(delete_dialog_text(count)))
            .children(other_files_text(&self.others).map(|text| div().text_sm().child(text)))
            .child(
                h_flex().justify_end().gap_2().child(cancel_button()).child(
                    Button::new("delete-items")
                        .track_focus(&self.button)
                        .danger()
                        .small()
                        .icon(gpui_kit::assets::IconName::Trash)
                        .label(delete_button_label(count))
                        .loading(self.busy)
                        .on_click(cx.listener(|this, _, window, cx| this.delete(window, cx))),
                ),
            )
    }
}

/// Deletes without asking, unless there's more in the folders than media and
/// the files `agreed` to. What did go is gone, whatever failed after.
pub fn delete_media(
    context: &MediaContext,
    place: &Place,
    deleting: Moving,
    agreed: Vec<String>,
    cx: &mut App,
) -> Task<DeleteOutcome> {
    let root = context.root(cx);
    let sources = context.config(cx).cdn_sources.clone().unwrap_or_default();
    let place = place.clone();
    let delete = move || match place {
        Place::Library { library, .. } => {
            let assets = match load_library(&root, &library) {
                Ok((assets, _)) => assets,
                Err(error) => {
                    return DeleteOutcome {
                        error: Some(error),
                        ..DeleteOutcome::default()
                    }
                }
            };
            let chosen: Vec<_> = assets
                .iter()
                .filter(|asset| deleting.items.contains(&asset.metadata_path))
                .cloned()
                .collect();
            let library_root = format!("{root}/{}", library.base);
            let cdn = CdnDeleteContext { root, sources };
            delete_library_items(
                &library_root,
                &chosen,
                &deleting.folders,
                &assets,
                Some(&cdn),
                &agreed,
            )
        }
        Place::Folder(folder) => delete_file_media_items(
            &folder.root(&root),
            &deleting.items,
            &deleting.folders,
            &agreed,
        ),
    };
    let work = context.change(
        move |_| {
            let outcome = delete();
            let changes = outcome.changes();
            (outcome, changes)
        },
        cx,
    );
    cx.spawn(async move |_| {
        work.await.unwrap_or_else(|| DeleteOutcome {
            error: Some("The window closed.".to_string()),
            ..DeleteOutcome::default()
        })
    })
}

type Moved = std::rc::Rc<dyn Fn(&mut Window, &mut App)>;

struct MoveDialog {
    context: MediaContext,
    moving: Moving,
    browser: Entity<MediaBrowser>,
    moved: Moved,
    error: Option<String>,
    busy: bool,
}

pub fn choose_destination(
    context: &MediaContext,
    place: Place,
    moving: Moving,
    moved: impl Fn(&mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let title = move_dialog_title(moving.len());
    let context = context.clone();
    let dialog = cx.new(|cx| MoveDialog {
        browser: cx.new(|cx| MediaBrowser::new(&context, place, CardModes::default(), cx)),
        context,
        moving,
        moved: std::rc::Rc::new(moved),
        error: None,
        busy: false,
    });
    window.open_dialog(cx, move |frame, _, _| {
        frame.title(title.clone()).w(px(760.)).child(dialog.clone())
    });
}

impl MoveDialog {
    fn move_here(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.busy = true;
        self.error = None;
        let (place, destination) = {
            let browser = self.browser.read(cx);
            (browser.place.clone(), browser.open_directory(cx))
        };
        let moved = move_media(
            &self.context,
            &place,
            self.moving.clone(),
            destination,
            window,
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let moved = moved.await;
            this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match moved {
                    Ok(false) => {}
                    Ok(true) => {
                        window.close_dialog(cx);
                        (this.moved)(window, cx);
                        media_changed(window, cx);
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

impl Render for MoveDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .gap_3()
            .child(
                div()
                    .text_sm()
                    .text_color(cx.color(Token::TextMuted))
                    .child("Choose a destination folder."),
            )
            .children(self.error.clone().map(|error| problem("move-error", error)))
            .child(div().h(px(400.)).child(self.browser.clone()))
            .child(
                Button::new("move-here")
                    .primary()
                    .w_full()
                    .label("Move here")
                    .loading(self.busy)
                    .on_click(cx.listener(|this, _, window, cx| this.move_here(window, cx))),
            )
    }
}

/// Renaming a file, or changing a library image's details too.
struct EditDialog {
    context: MediaContext,
    place: Place,
    item: MediaItem,
    filename: Entity<InputState>,
    fields: Option<Entity<FieldForm>>,
    error: Option<String>,
    busy: bool,
}

pub fn edit_item(
    context: &MediaContext,
    place: Place,
    item: MediaItem,
    window: &mut Window,
    cx: &mut App,
) {
    let name = match &item {
        MediaItem::File(file) => file.name.clone(),
        MediaItem::Asset(asset) => original_library_filename(asset),
    };
    let context = context.clone();
    let dialog = cx.new(|cx| {
        let filename = cx.new(|cx| InputState::new(window, cx).default_value(name));
        cx.subscribe_in(
            &filename,
            window,
            |this: &mut EditDialog, _, event, window, cx| match event {
                InputEvent::PressEnter { .. } => this.save(window, cx),
                _ => cx.notify(),
            },
        )
        .detach();
        let fields = match (&item, &place) {
            (MediaItem::Asset(asset), Place::Library { library, .. }) => {
                let form = Form::record(
                    &asset.metadata_path,
                    image_library_metadata_fields(library),
                    &asset.metadata,
                );
                Some(metadata_form(&context, form, window, cx))
            }
            _ => None,
        };
        EditDialog {
            context,
            place,
            item,
            filename,
            fields,
            error: None,
            busy: false,
        }
    });
    window.open_dialog(cx, move |frame, _, cx| {
        frame
            .title(dialog.read(cx).title(cx))
            .w(px(760.))
            .child(dialog.clone())
    });
}

/// A library image's details as a form, inside a dialog that redraws with it.
pub fn metadata_form<T: 'static>(
    context: &MediaContext,
    form: Form,
    window: &mut Window,
    cx: &mut Context<T>,
) -> Entity<FieldForm> {
    let fields = cx.new(|cx| FieldForm::new(context.site.clone(), form, FormLayout::Page, cx));
    cx.observe(&fields, |_, _, cx| cx.notify()).detach();
    let context = context.clone();
    cx.subscribe_in(&fields, window, move |_, _, event, window, cx| {
        if let FormEvent::PickImage(request) = event {
            super::pick_field_image(&context, request, window, cx);
        }
    })
    .detach();
    fields
}

impl EditDialog {
    /// A library image's title follows its new name as it's typed; a file's
    /// stays as it was.
    fn title(&self, cx: &App) -> String {
        match &self.item {
            MediaItem::File(file) => edit_dialog_title(&file.name),
            MediaItem::Asset(_) => edit_dialog_title(&self.filename.read(cx).value()),
        }
    }

    fn filename_error(&self, cx: &App) -> Option<String> {
        let filename = self.filename.read(cx).value();
        match &self.item {
            MediaItem::File(file) => filename_error(&file.name, &filename),
            MediaItem::Asset(asset) => library_filename_error(asset, &filename),
        }
    }

    /// Whether all of it can be saved. What was wrong with the entry before
    /// doesn't count.
    fn valid(&self, cx: &App) -> bool {
        self.filename_error(cx).is_none()
            && self
                .fields
                .as_ref()
                .is_none_or(|fields| fields.read(cx).form().unsaved().is_empty())
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || !self.valid(cx) {
            return;
        }
        let filename = self.filename.read(cx).value().to_string();
        let root = self.context.root(cx);
        let groups = self.context.groups(cx);
        let saved = match (&self.item, &self.place, &self.fields) {
            (MediaItem::File(file), place, _) => {
                if file.name == filename {
                    window.close_dialog(cx);
                    return;
                }
                let (path, media_root) = (file.path.clone(), place.root(&root));
                let config = self.context.config(cx);
                let work = move |left_behind| {
                    rename_file_media_item(
                        &root,
                        &media_root,
                        &config,
                        &groups,
                        &path,
                        &filename,
                        left_behind,
                    )
                };
                change_media(&self.context, work, window, cx)
            }
            (MediaItem::Asset(asset), Place::Library { library, .. }, Some(fields)) => {
                let metadata = fields.read(cx).form().draft_values();
                let (asset, library) = (asset.clone(), library.clone());
                let config = self.context.config(cx);
                let entry_ids = self.context.entry_ids(&library.collection, cx);
                let work = move |left_behind| {
                    save_library_edit(LibraryEdit {
                        root: &root,
                        config: &config,
                        groups: &groups,
                        library: &library,
                        entry_ids,
                        asset: &asset,
                        metadata: &metadata,
                        filename: &filename,
                        left_behind,
                    })
                };
                change_media(&self.context, work, window, cx)
            }
            _ => return,
        };
        self.busy = true;
        self.error = None;
        cx.spawn_in(window, async move |this, cx| {
            let saved = saved.await;
            this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match saved {
                    Ok(false) => {}
                    Ok(true) => {
                        window.close_dialog(cx);
                        media_changed(window, cx);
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

    fn delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let deleting = Moving {
            items: vec![self.item.id().to_string()],
            folders: Vec::new(),
        };
        self.busy = true;
        self.error = None;
        let deleted = delete_media(&self.context, &self.place, deleting, Vec::new(), cx);
        cx.spawn_in(window, async move |this, cx| {
            let deleted = deleted.await;
            this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match deleted.error {
                    None => window.close_dialog(cx),
                    Some(error) => this.error = Some(error),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }
}

impl Render for EditDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (preview, url, delete) = match &self.item {
            MediaItem::File(file) => (Some(file.path.clone()), None, "Delete file"),
            MediaItem::Asset(asset) => (
                asset.image_path.clone().or_else(|| asset.image_url.clone()),
                asset.image_url.clone(),
                "Delete image",
            ),
        };
        let name = match url {
            Some(url) => labeled(
                "CDN URL",
                div()
                    .text_xs()
                    .text_color(cx.color(Token::TextMuted))
                    .child(url),
                None,
                cx,
            )
            .into_any_element(),
            None => {
                let error = self.filename_error(cx);
                let input = Input::new(&self.filename).themed(cx);
                labeled("Filename", input, error, cx).into_any_element()
            }
        };
        let valid = self.valid(cx);
        let form = v_flex()
            .gap_3()
            .child(name)
            .children(self.fields.clone())
            .child(
                h_flex()
                    .pt_1()
                    .justify_between()
                    .child(
                        Button::new("delete-item")
                            .ghost()
                            .small()
                            .icon(gpui_kit::assets::IconName::Trash)
                            .label(delete)
                            .text_color(cx.color(Token::TextError))
                            .disabled(self.busy)
                            .on_click(cx.listener(|this, _, window, cx| this.delete(window, cx))),
                    )
                    .child(
                        Button::new("save-item")
                            .primary()
                            .small()
                            .label("Save changes")
                            .loading(self.busy)
                            .disabled(!valid)
                            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                    ),
            );
        v_flex()
            .gap_3()
            .children(self.error.clone().map(|error| problem("edit-error", error)))
            .child(beside_preview(preview_box(preview, cx), form, None))
    }
}

/// A file as large as fits, or an icon for what it is.
pub fn preview_box(path: Option<String>, cx: &App) -> Div {
    let image = path.as_deref().is_none_or(|path| {
        use posto_richtext::markdown::media::{media_kind, MediaKind};
        path.starts_with("http") || media_kind(path) == MediaKind::Image
    });
    div()
        .relative()
        .w_full()
        .h(px(340.))
        .overflow_hidden()
        .flex()
        .items_center()
        .justify_center()
        .rounded(cx.radius())
        .border_1()
        .border_color(cx.color(Token::BackgroundModifierBorder))
        .bg(cx.color(Token::BackgroundPrimaryAlt))
        .text_color(cx.color(Token::TextMuted))
        .child(match path {
            Some(path) if !image => Icon::new(super::grid::file_icon(&path))
                .with_size(px(44.))
                .into_any_element(),
            path => Thumbnail::new(path, 1200).contain().into_any_element(),
        })
}

/// `end` stays below the form while that scrolls.
pub fn beside_preview(
    preview: impl IntoElement,
    form: impl IntoElement,
    end: Option<AnyElement>,
) -> impl IntoElement {
    let form = div()
        .id("item-details")
        .max_h(px(480.))
        .overflow_y_scroll()
        .child(form);
    h_flex()
        .items_start()
        .gap_5()
        .child(div().flex_1().min_w_0().child(preview))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_3()
                .child(form)
                .children(end),
        )
}

enum Checking {
    NotApplicable(String),
    NeedsPassword(Entity<CredentialInput>),
    Running,
    Done(ImageLibraryValidation),
    Failed(String),
}

/// Brings entries up to date with what their library's schema takes from the
/// image.
struct ValidateDialog {
    context: MediaContext,
    library: posto_core::MediaLibrary,
    assets: Vec<ImageLibraryAsset>,
    credentials: Option<ValidationCredentials>,
    state: Checking,
    checked: Arc<AtomicUsize>,
}

pub fn validate_items(
    context: &MediaContext,
    library: posto_core::MediaLibrary,
    assets: Vec<ImageLibraryAsset>,
    window: &mut Window,
    cx: &mut App,
) {
    let context = context.clone();
    let dialog = cx.new(|cx| {
        let sources = context.config(cx).cdn_sources.clone().unwrap_or_default();
        let applicable = has_image_detail_fields(&library);
        let mut dialog = ValidateDialog {
            credentials: Some(ValidationCredentials::new(&library, &assets, &sources)),
            state: match applicable {
                true => Checking::Running,
                false => Checking::NotApplicable(not_applicable_text(&library)),
            },
            context,
            library,
            assets,
            checked: Arc::default(),
        };
        if applicable {
            dialog.ask(
                Box::new(|credentials| credentials.next_request(&BackendMediaIo)),
                window,
                cx,
            );
        }
        dialog
    });
    window.open_dialog(cx, move |frame, _, _| {
        frame
            .title("Validate items")
            .w(px(420.))
            .child(dialog.clone())
    });
}

type NextRequest = Result<Option<ValidationCredentialRequest>, String>;

impl ValidateDialog {
    /// Asks for the storage passwords this needs, one after another, then
    /// starts checking.
    fn ask(
        &mut self,
        next: Box<dyn FnOnce(&mut ValidationCredentials) -> NextRequest + Send>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mut credentials) = self.credentials.take() else {
            return;
        };
        self.state = Checking::Running;
        let asked = run(cx, move |_| {
            let request = next(&mut credentials);
            (credentials, request)
        });
        cx.spawn_in(window, async move |this, cx| {
            let (credentials, request) = asked.await;
            this.update_in(cx, |this, window, cx| {
                this.credentials = Some(credentials);
                match request {
                    Ok(Some(request)) => {
                        let input = cx.new(|cx| {
                            CredentialInput::new(
                                request.source,
                                CredentialPurpose::Upload,
                                request.error,
                                window,
                                cx,
                            )
                        });
                        cx.subscribe_in(&input, window, |this, _, event, window, cx| {
                            let CredentialSubmitted(credential) = event;
                            let credential: Option<MediaCredential> = credential.clone();
                            this.ask(
                                Box::new(move |credentials| {
                                    credentials.submit(credential, &BackendMediaIo)
                                }),
                                window,
                                cx,
                            );
                        })
                        .detach();
                        this.state = Checking::NeedsPassword(input);
                    }
                    Ok(None) => this.check(window, cx),
                    Err(error) => this.state = Checking::Failed(error),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn check(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.state = Checking::Running;
        let sources = self
            .context
            .config(cx)
            .cdn_sources
            .clone()
            .unwrap_or_default();
        let (library, assets) = (self.library.clone(), self.assets.clone());
        let checked = self.checked.clone();
        let result = self.context.change(
            move |_| {
                let checked = validate_image_library_assets(
                    &library,
                    &assets,
                    &sources,
                    &BackendMediaIo,
                    &mut |done, _| checked.store(done, Ordering::Relaxed),
                );
                (checked, FileChanges::default())
            },
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let result = result.await;
            this.update_in(cx, |this, window, cx| {
                this.state = match result {
                    Some(result) => {
                        if !result.updated.is_empty() {
                            media_changed(window, cx);
                        }
                        Checking::Done(result)
                    }
                    None => Checking::Failed("The window closed.".to_string()),
                };
                cx.notify();
            })
            .ok();
        })
        .detach();
        // The count moves on another thread.
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            let running = this.update(cx, |this, cx| {
                cx.notify();
                matches!(this.state, Checking::Running)
            });
            if !running.unwrap_or(false) {
                break;
            }
        })
        .detach();
    }
}

impl Render for ValidateDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let text = |text: String| div().text_sm().child(text);
        let content = match &self.state {
            Checking::NotApplicable(reason) => text(reason.clone()).into_any_element(),
            Checking::NeedsPassword(input) => input.clone().into_any_element(),
            Checking::Running => {
                let done = self.checked.load(Ordering::Relaxed);
                h_flex()
                    .gap_2()
                    .child(Spinner::new().small())
                    .child(text(validation_progress_text(done, self.assets.len())))
                    .into_any_element()
            }
            Checking::Failed(error) => problem("validate-error", error.clone()).into_any_element(),
            Checking::Done(result) => v_flex()
                .gap_3()
                .child(text(validation_summary(result)))
                .children(validation_failures(result).map(|(title, failures)| {
                    v_flex()
                        .id("validation-failures")
                        .max_h(px(240.))
                        .overflow_y_scroll()
                        .gap_1()
                        .text_sm()
                        .child(div().text_color(cx.color(Token::TextError)).child(title))
                        .children(failures)
                }))
                .into_any_element(),
        };
        let busy = matches!(self.state, Checking::Running | Checking::NeedsPassword(_));
        v_flex().gap_3().child(content).child(
            h_flex().justify_end().child(
                Button::new("close")
                    .small()
                    .label("Close")
                    .disabled(busy)
                    .on_click(|_, window, cx| window.close_dialog(cx)),
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    // Not everything, as that would have GPUI's `test` with it.
    use super::Moving;

    fn moving(items: &[&str], folders: &[&str]) -> Moving {
        let owned = |paths: &[&str]| paths.iter().map(|path| path.to_string()).collect();
        Moving {
            items: owned(items),
            folders: owned(folders),
        }
    }

    #[test]
    fn only_moves_what_is_elsewhere() {
        let both = moving(&["/s/a/one.png", "/s/two.png"], &["/s/b"]);
        let into = both.clone().into_folder("/s/a").unwrap();
        assert_eq!(
            (into.items, into.folders),
            (vec!["/s/two.png".into()], vec!["/s/b".into()])
        );
        assert!(moving(&["/s/a/one.png"], &[]).into_folder("/s/a").is_none());
        assert!(moving(&[], &["/s/b"]).into_folder("/s").is_none());
        // Not into itself, nor anything in it, but beside it.
        assert!(both.clone().into_folder("/s/b").is_none());
        assert!(both.clone().into_folder("/s/b/c").is_none());
        assert!(both.into_folder("/s/bc").is_some());
    }

    #[test]
    fn knows_where_things_go() {
        let both = moving(&["/s/one.png"], &["/s/b"]);
        let to = |path| both.moved_path(path, "/s/a");
        assert_eq!(to("/s/one.png").as_deref(), Some("/s/a/one.png"));
        assert_eq!(to("/s/b/c/deep.png").as_deref(), Some("/s/a/b/c/deep.png"));
        assert_eq!(to("/s/b").as_deref(), Some("/s/a/b"));
        assert_eq!(to("/s/bc/x.png"), None);
    }
}
