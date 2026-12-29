//! Gets a site's dev server running: checks what it needs, installs what's
//! missing once the user agrees, starts it and waits for it.

use super::{ServerStatus, SetupStep, StepId, StepStatus};
use crate::backend::backend;
use gpui_kit::{prelude::*, *};
use posto_backend::devserver::DevServerSession;
use posto_backend::{env, trust, Backend};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

const PING_INTERVAL: Duration = Duration::from_millis(500);
const PING_TIMEOUT: Duration = Duration::from_secs(60);

/// A window's dev server.
pub struct DevServer {
    backend: Backend,
    session: Arc<DevServerSession>,
    status: ServerStatus,
    root: Option<String>,
    run: Arc<Runs>,
    task: Option<Task<()>>,
}

/// Tells an outdated run from the current one. A run is a blocking call on
/// another thread, so it can't be interrupted, only kept from going further.
#[derive(Default)]
struct Runs {
    current: AtomicU64,
    /// Held while starting or stopping the process.
    process: Mutex<()>,
}

impl Runs {
    /// Runs `change` unless a newer run has begun.
    fn change_process<T>(
        &self,
        run: u64,
        change: impl FnOnce() -> Result<T, String>,
    ) -> Result<T, String> {
        let _guard = self.process.lock().unwrap_or_else(PoisonError::into_inner);
        if self.current.load(Ordering::SeqCst) != run {
            return Err("Replaced by a newer start".to_string());
        }
        change()
    }
}

impl DevServer {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let backend = backend(cx);
        Self {
            session: Arc::new(DevServerSession::new(&backend)),
            backend,
            status: ServerStatus::Idle,
            root: None,
            run: Arc::default(),
            task: None,
        }
    }

    pub fn status(&self) -> &ServerStatus {
        &self.status
    }

    pub fn session(&self) -> &Arc<DevServerSession> {
        &self.session
    }

    fn set_status(&mut self, status: ServerStatus, cx: &mut Context<Self>) {
        self.status = status;
        cx.notify();
    }

    fn begin_run(&mut self) -> u64 {
        self.task = None;
        self.run.current.fetch_add(1, Ordering::SeqCst) + 1
    }

    /// Checks the site's setup and starts its server, replacing any other.
    /// Pauses for [`Self::install`] if something is missing.
    pub fn start(&mut self, root: String, cx: &mut Context<Self>) {
        let run = self.begin_run();
        self.root = Some(root.clone());
        // What it needs is known once that's done.
        let status = ServerStatus::Setup {
            steps: vec![server_step(StepStatus::Active, "Checking…")],
            awaiting_install: false,
        };
        self.set_status(status, cx);

        let check = cx.background_executor().spawn({
            let (backend, session, runs) =
                (self.backend.clone(), self.session.clone(), self.run.clone());
            async move {
                // The previous server, perhaps another site's, has no use from here on.
                runs.change_process(run, || {
                    session.stop_dev_server();
                    Ok(())
                })
                .ok();
                if !trust::is_trusted(&backend, &root) {
                    return None;
                }
                Some(env::check_environment(&backend, root))
            }
        });
        self.task = Some(cx.spawn(async move |this, cx| {
            let environment = check.await;
            this.update(cx, |this, cx| {
                let Some(environment) = environment else {
                    return this.set_status(ServerStatus::Untrusted, cx);
                };
                let steps = match &environment {
                    Ok(environment) => setup_steps(environment),
                    Err(error) => vec![server_step(StepStatus::Error, error.clone())],
                };
                let has = |status| {
                    let mut needed = steps.iter().filter(|step| step.id != StepId::Server);
                    needed.any(|step| step.status == status)
                };
                // What the user has to install comes first.
                let failed = environment.is_err() || has(StepStatus::Error);
                let awaiting_install = !failed && has(StepStatus::Pending);
                this.set_status(
                    ServerStatus::Setup {
                        steps,
                        awaiting_install,
                    },
                    cx,
                );
                if !failed && !awaiting_install {
                    this.run_setup(run, cx);
                }
            })
            .ok();
        }));
    }

    /// The file, in full, that kept the server from starting.
    pub fn failed_file(&self) -> Option<String> {
        let ServerStatus::Setup { steps, .. } = &self.status else {
            return None;
        };
        let failed = steps
            .iter()
            .any(|step| step.id == StepId::Server && step.status == StepStatus::Error);
        let root = self.root.as_ref().filter(|_| failed)?;
        Some(format!("{root}/{}", self.session.failed_file()?))
    }

    pub fn restart(&mut self, cx: &mut Context<Self>) {
        if let Some(root) = self.root.clone() {
            self.start(root, cx);
        }
    }

    /// The user agreed to the pending steps.
    pub fn install(&mut self, cx: &mut Context<Self>) {
        if let ServerStatus::Setup {
            awaiting_install, ..
        } = &mut self.status
        {
            if std::mem::take(awaiting_install) {
                let run = self.begin_run();
                self.run_setup(run, cx);
                cx.notify();
            }
        }
    }

    pub fn stop(&mut self, cx: &mut Context<Self>) {
        let run = self.begin_run();
        self.root = None;
        let (session, runs) = (self.session.clone(), self.run.clone());
        cx.background_executor()
            .spawn(async move {
                runs.change_process(run, || {
                    session.stop_dev_server();
                    Ok(())
                })
                .ok();
            })
            .detach();
        self.set_status(ServerStatus::Idle, cx);
    }

    fn update_step(
        &mut self,
        id: StepId,
        status: StepStatus,
        detail: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) {
        if let ServerStatus::Setup { steps, .. } = &mut self.status {
            if let Some(step) = steps.iter_mut().find(|step| step.id == id) {
                step.status = status;
                step.detail = Some(detail.into()).filter(|detail| !detail.is_empty());
            }
        }
        cx.notify();
    }

    /// Runs the pending steps in order, then starts the server.
    fn run_setup(&mut self, run: u64, cx: &mut Context<Self>) {
        let (ServerStatus::Setup { steps, .. }, Some(root)) = (&self.status, self.root.clone())
        else {
            return;
        };
        let pending: Vec<StepId> = steps
            .iter()
            .filter(|step| step.status == StepStatus::Pending)
            .map(|step| step.id)
            .collect();
        self.task = Some(cx.spawn(async move |this, cx| {
            for id in pending {
                let working = if id == StepId::Server {
                    "Starting…"
                } else {
                    "Installing…"
                };
                let Ok(work) = this.update(cx, |this, cx| {
                    this.update_step(id, StepStatus::Active, working, cx);
                    this.step_work(id, run, root.clone(), cx)
                }) else {
                    return;
                };
                let outcome = match work.await {
                    Ok(StepOutcome::Started(port)) => wait_until_up(&this, port, cx).await,
                    other => other,
                };
                let done = this.update(cx, |this, cx| match outcome {
                    Ok(StepOutcome::Installed(detail)) => {
                        this.update_step(id, StepStatus::Done, detail, cx);
                        true
                    }
                    Ok(StepOutcome::Started(port)) => {
                        this.set_status(ServerStatus::Running { port }, cx);
                        true
                    }
                    Err(error) => {
                        this.update_step(id, StepStatus::Error, error, cx);
                        false
                    }
                });
                if !matches!(done, Ok(true)) {
                    return;
                }
            }
        }));
    }

    fn step_work(
        &self,
        id: StepId,
        run: u64,
        root: String,
        cx: &App,
    ) -> Task<Result<StepOutcome, String>> {
        let backend = self.backend.clone();
        let session = self.session.clone();
        let runs = self.run.clone();
        cx.background_executor().spawn(async move {
            match id {
                StepId::Node => env::install_node(&backend).map(StepOutcome::Installed),
                StepId::PackageManager => {
                    env::install_package_manager(&backend, root).map(StepOutcome::Installed)
                }
                StepId::Dependencies => env::install_dependencies(&backend, root)
                    .map(|()| StepOutcome::Installed(String::new())),
                StepId::Tool => unreachable!("only the user can install it"),
                StepId::Server => runs
                    .change_process(run, || session.start_dev_server(root))
                    .map(StepOutcome::Started),
            }
        })
    }
}

enum StepOutcome {
    /// With the version, for the steps that have one.
    Installed(String),
    /// The server was launched, with the preview on this port.
    Started(u16),
}

/// Polls until the server takes connections, exits or runs out of time.
async fn wait_until_up(
    this: &WeakEntity<DevServer>,
    port: u16,
    cx: &mut AsyncApp,
) -> Result<StepOutcome, String> {
    let started = Instant::now();
    loop {
        cx.background_executor().timer(PING_INTERVAL).await;
        let session = this
            .read_with(cx, |this, _| this.session.clone())
            .map_err(|error| error.to_string())?;
        let ping = cx
            .background_executor()
            .spawn(async move { session.ping_dev_server() });
        if ping.await? {
            return Ok(StepOutcome::Started(port));
        }
        if started.elapsed() > PING_TIMEOUT {
            return Err("Dev server did not start within 60 seconds.".to_string());
        }
    }
}

fn step(
    id: StepId,
    label: impl Into<SharedString>,
    status: StepStatus,
    detail: impl Into<SharedString>,
) -> SetupStep {
    SetupStep {
        id,
        label: label.into(),
        status,
        detail: Some(detail.into()).filter(|detail| !detail.is_empty()),
    }
}

fn server_step(status: StepStatus, detail: impl Into<SharedString>) -> SetupStep {
    step(StepId::Server, "Dev server", status, detail)
}

fn setup_steps(environment: &env::EnvCheck) -> Vec<SetupStep> {
    let mut steps = Vec::new();
    if let Some(tool) = &environment.tool {
        let (status, detail) = match &tool.version {
            Ok(version) => (StepStatus::Done, version.clone()),
            Err(missing) => (StepStatus::Error, missing.to_string()),
        };
        steps.push(step(StepId::Tool, tool.label, status, detail));
    }
    if let Some(node) = &environment.node {
        let tool = |id, label: String, version: &Option<String>, missing: Option<&'static str>| {
            let (status, detail) = match (version, missing) {
                (Some(version), _) => (StepStatus::Done, version.clone()),
                (None, Some(missing)) => (StepStatus::Error, missing.to_string()),
                (None, None) => {
                    let detail = "Not found — will be installed";
                    (StepStatus::Pending, detail.to_string())
                }
            };
            step(id, label, status, detail)
        };
        let dependencies = if node.needs_install {
            (StepStatus::Pending, "Will be installed")
        } else {
            (StepStatus::Done, "")
        };
        steps.extend([
            tool(StepId::Node, "Node.js".to_string(), &node.version, None),
            tool(
                StepId::PackageManager,
                format!("Package manager ({})", node.package_manager),
                &node.package_manager_version,
                node.package_manager_missing,
            ),
            step(
                StepId::Dependencies,
                "Project dependencies",
                dependencies.0,
                dependencies.1,
            ),
        ]);
    }
    steps.push(server_step(StepStatus::Pending, ""));
    steps
}

#[cfg(test)]
mod tests {
    use super::{env, setup_steps, Ordering, Runs, StepStatus};

    fn node(installed: bool, modules: bool) -> env::NodeCheck {
        env::NodeCheck {
            version: installed.then(|| "v22.0.0".to_string()),
            package_manager: "pnpm".to_string(),
            package_manager_version: Some("10.0.0".to_string()),
            package_manager_missing: None,
            needs_install: !modules,
        }
    }

    fn statuses(
        node: Option<env::NodeCheck>,
        tool: Option<Result<String, &'static str>>,
    ) -> Vec<StepStatus> {
        let tool = tool.map(|version| env::ToolCheck {
            label: "Hugo",
            version,
        });
        setup_steps(&env::EnvCheck { node, tool })
            .iter()
            .map(|step| step.status)
            .collect()
    }

    #[test]
    fn only_missing_tools_are_pending() {
        use StepStatus::{Done, Pending};
        assert_eq!(
            statuses(Some(node(true, true)), None),
            [Done, Done, Done, Pending]
        );
        assert_eq!(
            statuses(Some(node(false, false)), None),
            [Pending, Done, Pending, Pending]
        );
    }

    #[test]
    fn a_package_manager_posto_cannot_install_is_left_to_the_user() {
        use StepStatus::{Done, Error, Pending};
        let missing = env::NodeCheck {
            package_manager_version: None,
            package_manager_missing: Some("Install it"),
            ..node(true, false)
        };
        assert_eq!(
            statuses(Some(missing), None),
            [Done, Error, Pending, Pending]
        );
    }

    #[test]
    fn only_what_the_site_needs_is_shown() {
        use StepStatus::{Done, Error, Pending};
        let hugo = |version| statuses(None, Some(version));
        assert_eq!(hugo(Ok("0.173.1".to_string())), [Done, Pending]);
        assert_eq!(hugo(Err("Install it")), [Error, Pending]);
        assert_eq!(statuses(None, None), [Pending]);
    }

    #[test]
    fn an_outdated_run_leaves_the_process_alone() {
        let runs = Runs::default();
        runs.current.store(2, Ordering::SeqCst);
        assert!(runs.change_process(1, || Ok(())).is_err());
        assert!(runs.change_process(2, || Ok(())).is_ok());
    }
}
