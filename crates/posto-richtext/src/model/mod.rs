//! The document model: nodes, marks, the schema, content matching,
//! resolved positions, slices and text movement.

pub mod content;
pub mod fragment;
mod mark;
mod node;
mod node_ops;
mod resolved;
pub mod schema;
pub mod slice;
pub mod text;

pub use content::ContentMatch;
pub use fragment::Fragment;
pub use mark::{find_mark, remove_kind};
pub use node::*;
pub use resolved::{NodeRange, PositionError, ResolvedPos};
pub use schema::{check, check_content, mark_from_json, node_from_json, SchemaError};
pub use slice::{replace, ReplaceError, Slice};
