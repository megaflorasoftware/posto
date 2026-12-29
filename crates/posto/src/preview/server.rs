//! What the preview's dev server is doing.

use gpui_kit::SharedString;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepId {
    Node,
    PackageManager,
    Dependencies,
    /// A program that only the user can install.
    Tool,
    Server,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepStatus {
    Pending,
    Active,
    Done,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetupStep {
    pub id: StepId,
    pub label: SharedString,
    pub status: StepStatus,
    pub detail: Option<SharedString>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ServerStatus {
    #[default]
    Idle,
    /// Nothing of the site may run before the user trusts it.
    Untrusted,
    /// Checks and installs running, or waiting for the Install button.
    Setup {
        steps: Vec<SetupStep>,
        awaiting_install: bool,
    },
    Running {
        port: u16,
    },
}

impl ServerStatus {
    pub fn port(&self) -> Option<u16> {
        match self {
            Self::Running { port } => Some(*port),
            _ => None,
        }
    }
}
