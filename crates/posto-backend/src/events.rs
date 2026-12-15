//! What long-running operations report while they work. Each operation takes
//! a callback for its own events; there is no global event bus.
//!
//! The mobile wrappers forward events to TypeScript under the names in
//! `packages/ipc/src/index.ts`. Each payload's JSON is what that code reads,
//! and [`WireEvent::NAME`] is the event it listens for.

use serde::Serialize;

/// An event payload the mobile wrappers emit to TypeScript as `NAME`, with
/// the payload's JSON.
pub trait WireEvent: Serialize {
    const NAME: &'static str;
}

/// Files or folders that changed on disk, as absolute paths. The watcher
/// reports these; so do the wrappers after git or repository operations
/// that rewrite the working tree.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct FsChanged {
    pub paths: Vec<String>,
}

impl FsChanged {
    pub fn new(paths: Vec<String>) -> Self {
        Self { paths }
    }

    pub fn root(root: impl Into<String>) -> Self {
        Self {
            paths: vec![root.into()],
        }
    }
}

impl WireEvent for FsChanged {
    const NAME: &'static str = "fs-changed";
}

impl WireEvent for crate::auth::DeviceAuthorization {
    const NAME: &'static str = "auth-device-code";
}

#[cfg(feature = "mobile")]
impl WireEvent for crate::repos::CloneProgress {
    const NAME: &'static str = "clone-progress";
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fs_changed_is_a_plain_path_array() {
        let event = FsChanged::root("/repo");
        assert_eq!(serde_json::to_string(&event).unwrap(), r#"["/repo"]"#);
        assert_eq!(FsChanged::NAME, "fs-changed");
    }
}
