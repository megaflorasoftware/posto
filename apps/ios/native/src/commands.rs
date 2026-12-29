//! Runs a command by name with the JSON arguments the frontend would pass
//! to Tauri's `invoke`, and serializes its result the way Tauri does. The
//! names and arguments are the Tauri mobile app's (src-tauri); the work is
//! `posto_backend`'s and `posto_engine`'s.

use serde::de::{self, DeserializeOwned, Deserializer, Visitor};
use serde::Serialize;
use serde_json::Value;

use crate::bridge::Bridge;

/// `posto_backend`'s modules, plus adapters for the commands that report
/// events: they emit what src-tauri's wrappers emit. A local function
/// shadows the glob import of the same name.
mod auth {
    pub use posto_backend::auth::*;

    use crate::bridge::Bridge;
    use posto_backend::Backend;

    pub async fn sign_in(app: &Bridge, backend: &Backend) -> Result<GitHubUser, String> {
        posto_backend::auth::sign_in(backend, |device| app.emit(&device)).await
    }
}

mod fs {
    pub use posto_backend::fs::*;
}

mod git {
    pub use posto_backend::git::*;

    use crate::bridge::Bridge;
    use posto_backend::FsChanged;

    pub fn pull_upstream(app: &Bridge, root: String) -> Result<String, String> {
        let result = posto_backend::git::pull_upstream(root.clone())?;
        app.emit(&FsChanged::root(root));
        Ok(result)
    }

    pub fn checkout_branch(
        app: &Bridge,
        root: String,
        name: String,
        create: bool,
        force: bool,
    ) -> Result<CheckoutOutcome, String> {
        let outcome = posto_backend::git::checkout_branch(root.clone(), name, create, force)?;
        if outcome.switched {
            app.emit(&FsChanged::root(root));
        }
        Ok(outcome)
    }
}

mod media {
    pub use posto_backend::media::*;

    use crate::channel::Channel;
    use posto_backend::media::publish::{PublishProgress, PublishRequest, PublishSummary};

    pub async fn media_publish(
        request: PublishRequest,
        on_progress: Channel<PublishProgress>,
    ) -> Result<PublishSummary, String> {
        posto_backend::media::media_publish(request, move |progress| on_progress.send(progress))
            .await
    }
}

mod repos {
    pub use posto_backend::repos::*;

    use crate::bridge::Bridge;
    use posto_backend::{Backend, FsChanged};

    pub fn clone_repo(app: &Bridge, backend: &Backend, url: String) -> Result<String, String> {
        let root = posto_backend::repos::clone_repo(backend, url, |progress| app.emit(&progress))?;
        app.emit(&FsChanged::root(root.clone()));
        Ok(root)
    }

    pub fn remove_repo(app: &Bridge, backend: &Backend, root: String) -> Result<(), String> {
        posto_backend::repos::remove_repo(backend, root.clone())?;
        app.emit(&FsChanged::root(root));
        Ok(())
    }
}

mod settings {
    pub use posto_backend::settings::*;
}

mod project {
    pub use posto_engine::mobile::*;

    use crate::channel::Channel;
    use posto_core::SiteConfig;
    use posto_engine::media::image_library_validation::ImageLibraryValidation;

    pub fn validate_library_images(
        root: String,
        config: SiteConfig,
        library: String,
        entries: Vec<String>,
        folders: Vec<String>,
        on_progress: Channel<ValidationProgress>,
    ) -> Result<ImageLibraryValidation, String> {
        let report = |progress| on_progress.send(progress);
        posto_engine::mobile::validate_library_images(
            root, config, library, entries, folders, report,
        )
    }
}

/// What only iOS asks for, beside the desktop: the app's themes, where images are,
/// and formatting. The host has a Prettier, which formats what's saved: the event
/// "format" has a text for it, and it answers with a command.
mod ios {
    use crate::bridge::Bridge;
    use posto_backend::format::{host, use_in};
    pub use posto_backend::settings::{get_format_on_save, set_format_on_save};
    use posto_backend::Backend;
    pub use posto_engine::mobile::{
        choose_theme, documents_with_image, format_saved_file, install_theme, list_themes,
        remove_theme, save_formatted_file, search_themes, theme_license, theme_picture,
    };

    /// From now on, the host formats.
    pub fn offer_formatter(app: &'static Bridge) {
        host::offer(|request| app.emit_serialized("format", &request));
    }

    pub fn answer_formatter(id: u64, text: Option<String>, error: Option<String>) {
        let why = || error.unwrap_or_else(|| "it gave no reason".to_string());
        host::answer(id, text.ok_or_else(why));
    }

    /// Formats what's saved in this site, if the settings say so.
    pub fn format_in(backend: &Backend, root: String) {
        use_in(backend, &root);
    }
}

/// A command `posto_invoke` accepts, as declared in src-tauri.
#[derive(Debug)]
pub struct Command {
    pub module: &'static str,
    pub name: &'static str,
    /// Awaited on the runtime; otherwise it runs on the blocking pool (or
    /// in place, for `inline` ones).
    pub is_async: bool,
    /// The parameter names, in order, as src-tauri declares them. `app`
    /// (the bridge, for events) and `backend` are injected; every other
    /// parameter is read from the arguments object under its camelCase name.
    pub params: &'static [&'static str],
}

/// Generates [`COMMANDS`] and the dispatcher from one table. Blocking
/// commands run on the blocking pool, so no command blocks the caller.
macro_rules! commands {
    ($($kind:tt $module:ident::$name:ident($($param:ident),*);)*) => {
        /// Every command `posto_invoke` accepts: src-tauri's
        /// `generate_handler!` list, minus the in-app browser commands that
        /// Swift handles natively, and then those that only iOS has.
        pub const COMMANDS: &[Command] = &[$(Command {
            module: stringify!($module),
            name: stringify!($name),
            is_async: commands!(@is_async $kind),
            params: &[$(stringify!($param)),*],
        }),*];

        async fn dispatch(invoke: Invoke) -> Result<String, String> {
            match invoke.command.as_str() {
                $(stringify!($name) => commands!(@call $kind invoke $module::$name($($param),*)),)*
                command => Err(format!("unknown command: {command}")),
            }
        }
    };
    (@is_async async) => { true };
    (@is_async sync) => { false };
    (@is_async inline) => { false };
    (@call async $invoke:ident $module:ident::$name:ident($($param:ident),*)) => {{
        $(let $param = param!($invoke, $param);)*
        Output($module::$name($($param),*).await).into_response()
    }};
    // Quick calls that never block run in place.
    (@call inline $invoke:ident $module:ident::$name:ident($($param:ident),*)) => {{
        $(let $param = param!($invoke, $param);)*
        Output($module::$name($($param),*)).into_response()
    }};
    (@call sync $invoke:ident $module:ident::$name:ident($($param:ident),*)) => {{
        $(let $param = param!($invoke, $param);)*
        let output = posto_backend::runtime::runtime()
            .spawn_blocking(move || $module::$name($($param),*))
            .await
            .map_err(|error| error.to_string())?;
        Output(output).into_response()
    }};
}

/// One argument for a command, by its parameter name.
macro_rules! param {
    ($invoke:ident, app) => {
        $invoke.bridge
    };
    ($invoke:ident, backend) => {
        $invoke.bridge.backend()
    };
    ($invoke:ident, $name:ident) => {
        $invoke.arg(stringify!($name))?
    };
}

commands! {
    sync auth::auth_status();
    sync auth::retry_auth_status();
    async auth::sign_in(app, backend);
    inline auth::cancel_sign_in(backend);
    sync auth::sign_out();
    async auth::github_pages_url(owner, name);
    async auth::list_user_repos();
    async auth::list_workflow_runs(owner, name, branch);
    sync fs::list_files(root);
    sync fs::list_dir_files(dir, extensions);
    sync fs::list_dir_files_optional(dir, extensions);
    sync fs::path_exists(path, kind);
    sync fs::image_thumbnail(backend, path, max_width, max_height);
    sync fs::list_directories(dir);
    sync fs::list_child_directories(dir);
    sync fs::read_text_file(path);
    sync fs::read_text_file_optional(path);
    sync fs::write_text_file(path, content);
    sync fs::create_image_library_directory(library_root, directory_path);
    sync fs::create_file_media_directory(repository_root, media_root, directory);
    sync fs::import_image_library_asset(backend, plan);
    sync fs::write_temp_image(backend, bytes, extension);
    sync fs::read_image_bytes(path);
    sync fs::probe_image_is_heif(path);
    sync media::media_credential_exists(source);
    async media::media_credential_save(source, credential, prefix);
    sync media::media_credential_delete(source);
    async media::media_list_objects(source, prefix);
    sync media::media_placeholder(path);
    sync media::media_image_details(path);
    async media::media_publish(request, on_progress);
    sync media::media_publish_recover(root);
    sync settings::get_last_root(backend);
    sync settings::get_last_selection(backend);
    sync settings::get_work_dir(backend, root);
    sync settings::get_recent_roots(backend);
    sync settings::get_developer_mode(backend);
    sync settings::set_developer_mode(backend, enabled);
    sync settings::set_last_root(backend, root, work_dir);
    sync git::changed_files(root);
    sync git::changed_files_preview(root, writes, removals);
    sync git::revert_file(root, path, status);
    sync git::fetch_upstream(root);
    sync git::pull_upstream(app, root);
    sync git::publish(root, message);
    sync git::current_branch(root);
    sync git::list_branches(root);
    sync git::checkout_branch(app, root, name, create, force);
    sync project::repository_projects(root);
    sync project::load_project(root);
    sync project::affected_by(root, project, config, paths);
    sync project::list_site(root, config);
    sync project::match_files(root, config, paths);
    sync project::page_of_file(root, project, config, file);
    sync project::file_of_page(root, project, config, route);
    sync project::reference_options(root, project, config, collection, field, files);
    sync project::create_referenced_entry(root, project, config, collection, field, values);
    sync project::site_url(root, project);
    sync project::favicon(backend, root);
    sync project::list_components(root, project, config, document_path);
    sync project::imported_components(root, project, config, document_path, statements);
    sync project::component_fields(project, config, components);
    sync project::form_fields(root, collection, path, content, data_entry);
    sync project::save_file(path, base, content);
    sync project::save_data_entry(path, base, disk, content, entry);
    sync project::create_file(root, project, config, group);
    sync project::follow_filename_template(root, config, path, content);
    sync project::rename_entry(root, project, config, path, filename);
    sync project::regenerate_filename(root, project, config, path, content, template);
    sync project::entry_deletion(root, config, file);
    sync project::delete_entry(file, folder);
    sync project::collection_preferences(source);
    sync project::save_collection_preferences(root, collection, preferences);
    sync project::save_field_template(root, collection, path, schema);
    sync project::save_collection_order(root, order);
    sync project::list_media(root, config, folder);
    sync project::import_media(backend, root, config, folder, directory, sources);
    sync project::rename_media(root, config, folder, path, filename, agreed);
    sync project::move_media(root, config, folder, files, folders, destination, agreed);
    sync project::delete_media(root, config, folder, files, folders, agreed);
    sync project::save_library_image(root, project, config, library, asset, metadata, filename, agreed);
    sync project::move_library_images(root, project, config, library, entries, folders, destination, agreed);
    sync project::delete_library_images(root, config, library, entries, folders, agreed);
    sync project::library_validation_needs(root, config, library, entries, folders);
    sync project::validate_library_images(root, config, library, entries, folders, on_progress);
    sync project::plan_media_publish(root, config);
    sync project::count_pending_media(root, config);
    sync repos::clone_repo(app, backend, url);
    sync repos::doctor_repo(backend, root, expected_url);
    sync repos::list_repos(backend);
    sync repos::remove_repo(app, backend, root);
    sync ios::documents_with_image(root, config, path, entry_id, url);
    sync ios::list_themes(backend);
    sync ios::choose_theme(backend, id, appearance);
    sync ios::remove_theme(backend, id);
    sync ios::search_themes(backend, query);
    sync ios::theme_picture(backend, url);
    sync ios::install_theme(backend, repo);
    sync ios::theme_license(backend, id);
    sync ios::get_format_on_save(backend);
    sync ios::set_format_on_save(backend, enabled);
    sync ios::offer_formatter(app);
    sync ios::answer_formatter(id, text, error);
    sync ios::format_in(backend, root);
    sync ios::save_formatted_file(path, base, disk, content);
    sync ios::format_saved_file(path, disk);
}

/// Runs `command` and returns the response JSON for the host:
/// `{"ok": <return value>}` or `{"error": "<message>"}`.
pub(crate) async fn invoke(bridge: &'static Bridge, command: String, args_json: &str) -> String {
    let args = if args_json.trim().is_empty() {
        Value::Object(Default::default())
    } else {
        match serde_json::from_str(args_json) {
            Ok(args) => args,
            Err(error) => return error_json(&format!("invalid args JSON: {error}")),
        }
    };
    // Its own task, so a panicking command fails this request instead of
    // taking the response down with it.
    let name = command.clone();
    let result = posto_backend::runtime::spawn(dispatch(Invoke {
        bridge,
        command,
        args,
    }))
    .await;
    match result {
        Ok(Ok(response)) => response,
        Ok(Err(message)) => error_json(&message),
        Err(error) => error_json(&format!("command {name} failed: {error}")),
    }
}

pub(crate) fn error_json(message: &str) -> String {
    serde_json::json!({ "error": message }).to_string()
}

struct Invoke {
    bridge: &'static Bridge,
    command: String,
    args: Value,
}

impl Invoke {
    /// Reads a parameter the way Tauri does: from the camelCase key, where a
    /// missing key is `None` for an `Option` and an error otherwise.
    fn arg<T: DeserializeOwned>(&self, name: &str) -> Result<T, String> {
        let key = camel_case(name);
        let item = ArgItem {
            command: &self.command,
            key: &key,
            args: &self.args,
        };
        crate::channel::with_invoke_bridge(self.bridge, || T::deserialize(item)).map_err(|error| {
            format!(
                "invalid args `{key}` for command `{}`: {error}",
                self.command
            )
        })
    }
}

/// Tauri's default argument naming (`max_width` → `maxWidth`).
fn camel_case(name: &str) -> String {
    let mut words = name.split('_').filter(|word| !word.is_empty());
    let mut key = words.next().unwrap_or_default().to_string();
    for word in words {
        let mut chars = word.chars();
        if let Some(first) = chars.next() {
            key.extend(first.to_uppercase());
            key.push_str(chars.as_str());
        }
    }
    key
}

/// One argument, looked up in the arguments object only when deserialized,
/// so `Option` parameters can treat a missing key as `None`. Mirrors Tauri's
/// `CommandItem` deserializer.
struct ArgItem<'a> {
    command: &'a str,
    key: &'a str,
    args: &'a Value,
}

impl<'a> ArgItem<'a> {
    fn value(&self) -> Result<&'a Value, serde_json::Error> {
        self.args.get(self.key).ok_or_else(|| {
            de::Error::custom(format!(
                "command {} missing required key {}",
                self.command, self.key
            ))
        })
    }
}

macro_rules! pass {
    ($method:ident $(, $arg:ident: $ty:ty)*) => {
        fn $method<V: Visitor<'a>>(self, $($arg: $ty,)* visitor: V) -> Result<V::Value, Self::Error> {
            self.value()?.$method($($arg,)* visitor)
        }
    };
}

impl<'a> Deserializer<'a> for ArgItem<'a> {
    type Error = serde_json::Error;

    pass!(deserialize_any);
    pass!(deserialize_bool);
    pass!(deserialize_i8);
    pass!(deserialize_i16);
    pass!(deserialize_i32);
    pass!(deserialize_i64);
    pass!(deserialize_u8);
    pass!(deserialize_u16);
    pass!(deserialize_u32);
    pass!(deserialize_u64);
    pass!(deserialize_f32);
    pass!(deserialize_f64);
    pass!(deserialize_char);
    pass!(deserialize_str);
    pass!(deserialize_string);
    pass!(deserialize_bytes);
    pass!(deserialize_byte_buf);
    pass!(deserialize_unit);
    pass!(deserialize_unit_struct, name: &'static str);
    pass!(deserialize_newtype_struct, name: &'static str);
    pass!(deserialize_seq);
    pass!(deserialize_tuple, len: usize);
    pass!(deserialize_tuple_struct, name: &'static str, len: usize);
    pass!(deserialize_map);
    pass!(deserialize_struct, name: &'static str, fields: &'static [&'static str]);
    pass!(deserialize_enum, name: &'static str, variants: &'static [&'static str]);
    pass!(deserialize_identifier);
    pass!(deserialize_ignored_any);

    fn deserialize_option<V: Visitor<'a>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        match self.args.get(self.key) {
            Some(value) => value.deserialize_option(visitor),
            None => visitor.visit_none(),
        }
    }
}

/// A command's return value, turned into the response the way Tauri does:
/// `Ok`/`Err` for a `Result`, and any other value is a success.
struct Output<T>(T);

/// Picked for `Output<Result<..>>`, ahead of [`ValueOutput`] (autoref
/// specialization, as in Tauri's command macro).
trait ResultOutput {
    fn into_response(self) -> Result<String, String>;
}

impl<T: Serialize, E: std::fmt::Display> ResultOutput for Output<Result<T, E>> {
    fn into_response(self) -> Result<String, String> {
        match self.0 {
            Ok(value) => ok_json(&value),
            Err(error) => Err(error.to_string()),
        }
    }
}

trait ValueOutput {
    fn into_response(self) -> Result<String, String>;
}

impl<T: Serialize> ValueOutput for &Output<T> {
    fn into_response(self) -> Result<String, String> {
        ok_json(&self.0)
    }
}

fn ok_json<T: Serialize>(value: &T) -> Result<String, String> {
    let json = serde_json::to_string(value).map_err(|error| error.to_string())?;
    Ok(format!(r#"{{"ok":{json}}}"#))
}

#[cfg(test)]
mod tests {
    use super::camel_case;

    #[test]
    fn argument_keys_are_camel_case() {
        assert_eq!(camel_case("root"), "root");
        assert_eq!(camel_case("max_width"), "maxWidth");
        assert_eq!(camel_case("on_progress"), "onProgress");
        assert_eq!(camel_case("target_metadata_path"), "targetMetadataPath");
    }
}
