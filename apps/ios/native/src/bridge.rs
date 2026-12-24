//! The engine `posto_init` starts: the backend and the host's event callback.

use posto_backend::{AppDirs, Backend, WireEvent};
use serde::Serialize;

type EventSink = dyn Fn(&str, &str) + Send + Sync;

/// The backend every command runs against, and where its events go.
pub(crate) struct Bridge {
    backend: Backend,
    on_event: Box<EventSink>,
}

impl Bridge {
    pub(crate) fn new(
        dirs: AppDirs,
        on_event: impl Fn(&str, &str) + Send + Sync + 'static,
    ) -> Self {
        Self {
            backend: Backend::new(dirs),
            on_event: Box::new(on_event),
        }
    }

    pub(crate) fn backend(&self) -> &Backend {
        &self.backend
    }

    /// Sends `payload` to the host as the event TypeScript listens for.
    pub(crate) fn emit<E: WireEvent>(&self, payload: &E) {
        self.emit_serialized(E::NAME, payload);
    }

    /// Sends any serializable payload under `event`. Event names are fixed
    /// strings in this crate, so they never need Tauri's validation.
    pub(crate) fn emit_serialized(&self, event: &str, payload: &impl Serialize) {
        if let Ok(payload) = serde_json::to_string(payload) {
            (self.on_event)(event, &payload);
        }
    }
}
