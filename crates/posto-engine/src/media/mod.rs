//! Media libraries, public media and the pickers built on them, without any UI
//! (`packages/editor/src`'s media modules, hooks and the logic inside its
//! media components). Functions that touch disk block; call them off the UI
//! thread.

pub(crate) mod addresses;
pub mod dropped_images;
pub mod entry_save;
pub mod files;
pub mod image_library_assets;
pub mod image_library_import;
pub mod image_library_items;
pub mod image_library_metadata;
pub mod image_library_references;
pub mod image_library_selection;
pub mod image_library_validation;
pub mod media_browser;
pub mod media_io;
pub mod media_manage;
pub mod media_moves;
pub mod mentions;
pub mod ordered_map;
pub mod paths;
pub mod public_media_files;
pub mod site_text;
