//! What to tell the user about a site: mistakes in its settings, and what of its
//! schemas Posto can't use. Every app lists the same ones, quietly, in one row
//! that opens them.

use crate::schemas::Schemas;
use posto_core::project::detect::ProjectInfo;
use posto_core::project::routes::FileRoute;
use posto_core::Diagnostic;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Notice {
    #[serde(flatten)]
    pub diagnostic: Diagnostic,
    /// Nothing in the site needs fixing for it, so it's for developer mode.
    pub technical: bool,
}

impl Notice {
    fn new(diagnostic: Diagnostic) -> Self {
        // What isn't known to be technical is shown: a mistake that nobody sees
        // is worse than a notice too many.
        let technical =
            diagnostic.feature == "media-library" || diagnostic.code == "unresolved-reference";
        Self {
            diagnostic,
            technical,
        }
    }

    pub fn is_shown(&self, developer_mode: bool) -> bool {
        developer_mode || !self.technical
    }
}

/// All there is to tell about a site. `routes` are its pages, by the
/// framework's conventions and `.posto/`.
pub fn site_notices(project: &ProjectInfo, schemas: &Schemas, routes: &[FileRoute]) -> Vec<Notice> {
    let about_site = |feature: &str, code: &str, message: &String| Diagnostic {
        feature: feature.into(),
        collection: None,
        code: code.into(),
        message: message.clone(),
    };
    let unread = schemas.error.iter();
    let unread = unread.map(|error| about_site("schemas", "unreadable", error));
    let project = project.diagnostic.iter();
    let project = project.map(|message| about_site("project", "project-type", message));
    let found = schemas.config.diagnostics.iter().flatten().cloned();
    unread
        .chain(project)
        .chain(found)
        .chain(schemas.check_routes(routes))
        .map(Notice::new)
        .collect()
}
