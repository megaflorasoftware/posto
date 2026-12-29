//! The body editor without an interface: what it shows of components, how they
//! are moved and added, and what "/" offers. The desktop and iOS apps draw it.

pub mod components;
pub mod facts;
pub mod node_ids;
pub mod session;
pub mod slash;
pub mod usage;
pub mod view;

pub use facts::Facts;
pub use node_ids::{NodeId, NodeIds};
pub use usage::Usage;
