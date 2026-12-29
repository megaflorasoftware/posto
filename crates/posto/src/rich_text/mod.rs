//! The body editor: a formatted view of a markdown document.

pub mod components;
mod document;
mod drop;
mod find;
mod input_context;
mod keys;
mod look;
mod movement;
mod nodes;
mod rich_clipboard;
mod spelling;
mod text_block;
mod text_layout;
mod view;
mod wrap;

pub use drop::DropLocation;
pub use keys::init;
pub use nodes::{DraggedNode, NodeHost, NodeRef};
pub use posto_engine::body::NodeId;
pub use view::{AddComponent, RichText, RichTextEvent};
