//! Posto's project, schema, frontmatter and MDX logic, ported from
//! `packages/core`. No UI, no async runtime and no platform code.

pub mod body_syntax;
pub mod code;
pub mod document;
pub mod frontmatter;
pub mod github;
pub mod js;
pub(crate) mod jsext;
pub mod mdx;
pub mod media;
pub(crate) mod paths;
pub mod patterns;
pub mod posto;
pub mod project;
pub mod protect;
pub mod schema;
pub mod seo;
pub mod shortcodes;
pub mod types;
pub mod yaml;
pub mod zod;

pub use body_syntax::{BodySyntax, ComponentSyntax, TemplateSyntax};
pub use types::*;
