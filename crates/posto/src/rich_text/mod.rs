//! The body editor: a formatted view of a markdown document.

mod document;
mod input_context;
mod keys;
mod movement;
mod node_ids;
mod nodes;
mod rich_clipboard;
mod text_block;
mod text_layout;
mod view;
mod wrap;

pub use keys::init;
pub use node_ids::NodeId;
pub use nodes::{DraggedNode, NodeHost, NodeRef};
pub use view::{RichText, RichTextEvent};
