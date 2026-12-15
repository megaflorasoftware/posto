//! One tokio runtime for the whole process, for the async (HTTP) half of the
//! crate. Callers on other executors, such as GPUI's, run those functions
//! with [`block_on`] from a background thread.

use std::future::Future;
use std::sync::OnceLock;

use tokio::runtime::Runtime;

/// The process-wide runtime, started on first use and never shut down.
pub fn runtime() -> &'static Runtime {
    static RUNTIME: OnceLock<Runtime> = OnceLock::new();
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .thread_name("posto-backend")
            .build()
            .expect("failed to start the async runtime")
    })
}

/// Runs one of this crate's async functions to completion on the calling
/// thread, with the runtime's reactor and timers available to it.
///
/// Call it from a plain background thread (GPUI's `background_spawn`, a
/// `std::thread`), never from inside an async task: tokio panics when a
/// runtime blocks inside another.
pub fn block_on<F: Future>(future: F) -> F::Output {
    runtime().block_on(future)
}

/// Starts `future` on the runtime without waiting for it.
pub fn spawn<F>(future: F) -> tokio::task::JoinHandle<F::Output>
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    runtime().spawn(future)
}

/// Moves blocking work (file system, git, image decoding) off an async
/// task onto the runtime's blocking pool. Works from any executor.
pub(crate) async fn blocking<T: Send + 'static>(
    task: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    runtime()
        .spawn_blocking(task)
        .await
        .map_err(|error| error.to_string())?
}

#[cfg(test)]
mod tests {
    #[test]
    fn block_on_runs_timers_and_blocking_work() {
        let value = super::block_on(async {
            tokio::time::sleep(std::time::Duration::from_millis(1)).await;
            super::blocking(|| Ok(2 + 2)).await
        });
        assert_eq!(value, Ok(4));
    }

    #[test]
    fn panicking_blocking_work_is_an_error() {
        let result = super::block_on(super::blocking::<()>(|| panic!("boom")));
        assert!(result.is_err());
    }
}
