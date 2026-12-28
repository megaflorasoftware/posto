//! The formatter that an app has itself, for phones, where nothing else can run: Prettier,
//! in the app's JavaScript engine.

use super::tools::{Formatter, Setup};
use super::{options, time_left, Failure};
use serde::Serialize;
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::Instant;

/// A text for the app to format.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    /// For [`answer`].
    pub id: u64,
    pub path: String,
    pub text: String,
    /// As Prettier has them.
    pub options: Map<String, Value>,
}

type Ask = dyn Fn(Request) + Send + Sync;
type Answer = Result<String, String>;

static ASK: OnceLock<Box<Ask>> = OnceLock::new();
/// Who waits for an answer, and until when.
static WAITING: Mutex<BTreeMap<u64, (Sender<Answer>, Instant)>> = Mutex::new(BTreeMap::new());

/// Has the app format from now on, one text after the other. It gives each to [`answer`].
pub fn offer(ask: impl Fn(Request) + Send + Sync + 'static) {
    let _ = ASK.set(Box::new(ask));
}

pub(super) fn is_offered() -> bool {
    ASK.get().is_some()
}

/// What the app made of the text of a [`Request`], or why it can't format it.
pub fn answer(id: u64, answer: Answer) {
    let mut waiting = WAITING.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((sender, _)) = waiting.remove(&id) {
        // Nobody may wait any more.
        let _ = sender.send(answer);
    }
}

/// Has the app format `text` as the file at `path`. Blocks.
pub(super) fn run(
    setup: &Setup,
    path: &str,
    text: &str,
    deadline: Instant,
) -> Result<String, Failure> {
    static IDS: AtomicU64 = AtomicU64::new(1);
    let ask = ASK.get().filter(|_| setup.formatter == Formatter::Prettier);
    let ask = ask.ok_or_else(|| "it can't run on this device".to_string())?;
    let Some(options) = options::find(setup, path)? else {
        return Ok(text.to_string());
    };
    let id = IDS.fetch_add(1, Ordering::Relaxed);
    let (sender, receiver) = mpsc::channel();
    {
        let mut waiting = WAITING.lock().unwrap_or_else(PoisonError::into_inner);
        // The app can't stop one that takes too long, and has no time for others meanwhile.
        let now = Instant::now();
        if waiting.values().any(|(_, end)| *end < now) {
            return Err(Failure::TooLong);
        }
        waiting.insert(id, (sender, deadline));
    }
    ask(Request {
        id,
        path: path.to_string(),
        text: text.to_string(),
        options,
    });
    let answer = receiver.recv_timeout(time_left(deadline));
    let formatted = answer.map_err(|_| Failure::TooLong)??;
    if formatted.trim().is_empty() && !text.trim().is_empty() {
        return Err("it returned nothing".to_string().into());
    }
    Ok(formatted)
}
