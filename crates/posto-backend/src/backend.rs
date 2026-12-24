use std::sync::Arc;

use crate::app_dirs::{AppDirs, APP_IDENTIFIER};
use crate::auth::AuthState;

/// The process-wide part of the backend: the app's directories and the
/// GitHub sign-in in progress. Make one at startup and clone it freely;
/// clones share everything.
#[derive(Clone)]
pub struct Backend {
    inner: Arc<Inner>,
}

struct Inner {
    dirs: AppDirs,
    auth: AuthState,
}

impl Backend {
    pub fn new(dirs: AppDirs) -> Self {
        Self {
            inner: Arc::new(Inner {
                dirs,
                auth: AuthState::default(),
            }),
        }
    }

    /// The desktop app's backend, on the folders the previous app used
    /// ([`AppDirs::for_identifier`] with [`APP_IDENTIFIER`]).
    pub fn desktop() -> Self {
        Self::new(AppDirs::for_identifier(APP_IDENTIFIER))
    }

    pub fn dirs(&self) -> &AppDirs {
        &self.inner.dirs
    }

    pub(crate) fn auth(&self) -> &AuthState {
        &self.inner.auth
    }
}

impl std::fmt::Debug for Backend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Backend")
            .field("dirs", &self.inner.dirs)
            .finish_non_exhaustive()
    }
}
