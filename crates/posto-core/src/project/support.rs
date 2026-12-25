//! Which project types have behavior beyond the generic fallback.

use crate::project::detect::ProjectType;

/// Project types with behavior beyond the generic fallback in this release.
pub const IMPLEMENTED_PROJECT_TYPES: [ProjectType; 4] = [
    ProjectType::Astro,
    ProjectType::Eleventy,
    ProjectType::Jekyll,
    ProjectType::Generic,
];

pub fn project_type_implemented(kind: ProjectType) -> bool {
    IMPLEMENTED_PROJECT_TYPES.contains(&kind)
}
