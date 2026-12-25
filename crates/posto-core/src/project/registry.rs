//! The adapter for each project type.
//!
//! The TypeScript also lets callers register adapters at runtime; nothing
//! uses that, and a fixed table keeps adapters `'static`.

use crate::project::adapter::ProjectAdapter;
use crate::project::astro::ASTRO_ADAPTER;
use crate::project::detect::ProjectType;
use crate::project::generic::{ELEVENTY_ADAPTER, GENERIC_ADAPTER, JEKYLL_ADAPTER};
use crate::project::hugo::HUGO_ADAPTER;

pub fn project_adapter(kind: ProjectType) -> &'static dyn ProjectAdapter {
    match kind {
        ProjectType::Astro => &ASTRO_ADAPTER,
        ProjectType::Eleventy => &ELEVENTY_ADAPTER,
        ProjectType::Hugo => &HUGO_ADAPTER,
        ProjectType::Jekyll => &JEKYLL_ADAPTER,
        ProjectType::Generic => &GENERIC_ADAPTER,
    }
}
