//! Open bodies. What's typed has to be on the screen at once, so these calls
//! answer in place instead of through a callback, and take no backend: the
//! demo has them too.

use std::collections::HashMap;
use std::ffi::{c_char, CStr, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};

use posto_engine::body::session::{Answer, BodyContext, BodySession, Request};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::commands::error_json;

type Session = Arc<Mutex<BodySession>>;

static SESSIONS: LazyLock<Mutex<HashMap<u64, Session>>> = LazyLock::new(Mutex::default);
static NEXT: AtomicU64 = AtomicU64::new(1);

/// About a body as a whole. Anything else is a [`Request`] to it.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", tag = "op")]
enum Call {
    Open {
        context: Box<BodyContext>,
        body: String,
    },
    SetContext {
        editor: u64,
        context: Box<BodyContext>,
    },
    /// Reads the components that the body has and can have, which takes a while.
    /// The body can be edited meanwhile.
    Read {
        editor: u64,
        #[serde(default)]
        all: bool,
    },
    Close {
        editor: u64,
    },
}

/// A panic leaves a session as it was before what it was asked, or in between
/// two whole steps of that.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn session(editor: u64) -> Result<Session, String> {
    let sessions = lock(&SESSIONS);
    let session = sessions.get(&editor).cloned();
    session.ok_or_else(|| "This file is no longer open.".to_string())
}

fn read(session: &Session, all: bool) -> Result<Answer, String> {
    let reading = lock(session).reading(all);
    let surroundings = reading.read();
    let mut session = lock(session);
    session.set_surroundings(surroundings);
    session.handle(Request::Refresh)
}

fn answer(request: Value) -> Result<Value, String> {
    let is_call = matches!(
        request["op"].as_str(),
        Some("open" | "setContext" | "read" | "close")
    );
    let json = |answer: Answer| serde_json::to_value(answer).map_err(|error| error.to_string());
    if !is_call {
        let session = session(request["editor"].as_u64().unwrap_or_default())?;
        let request = Request::deserialize(request).map_err(|error| error.to_string())?;
        let answer = lock(&session).handle(request)?;
        return json(answer);
    }
    match Call::deserialize(request).map_err(|error| error.to_string())? {
        Call::Open { context, body } => {
            let mut opened = BodySession::new(*context, &body);
            // Bodies that Posto can't write without changing them open as text.
            let loss = opened.loss();
            let update = opened.handle(Request::Draw)?;
            let editor = NEXT.fetch_add(1, Ordering::Relaxed);
            lock(&SESSIONS).insert(editor, Arc::new(Mutex::new(opened)));
            Ok(json!({"editor": editor, "loss": loss, "update": json(update)?}))
        }
        Call::SetContext { editor, context } => {
            let session = session(editor)?;
            let reading = lock(&session).set_context(*context);
            let surroundings = reading.read();
            let mut session = lock(&session);
            session.set_surroundings(surroundings);
            json(session.handle(Request::Refresh)?)
        }
        Call::Read { editor, all } => json(read(&session(editor)?, all)?),
        Call::Close { editor } => {
            lock(&SESSIONS).remove(&editor);
            Ok(Value::Null)
        }
    }
}

/// Answers one request about an open body, `{"op": ..., "editor": ...}`, with
/// `{"ok": <answer>}` or `{"error": "<message>"}`. Give the answer back to
/// `posto_editor_free`.
///
/// # Safety
///
/// `request_json` must be null or a valid NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn posto_editor(request_json: *const c_char) -> *mut c_char {
    let request = match request_json.is_null() {
        true => None,
        false => CStr::from_ptr(request_json).to_str().ok(),
    };
    let answered = catch_unwind(AssertUnwindSafe(|| {
        let request = request.ok_or("the request must be a UTF-8 string")?;
        let request = serde_json::from_str(request).map_err(|error| error.to_string())?;
        answer(request)
    }));
    let answer = match answered {
        Ok(Ok(answer)) => json!({ "ok": answer }).to_string(),
        Ok(Err(message)) => error_json(&message),
        Err(_) => error_json("the editor failed"),
    };
    // JSON escapes NUL.
    CString::new(answer).unwrap_or_default().into_raw()
}

/// # Safety
///
/// `answer` must be null or come from `posto_editor`, and is gone afterwards.
#[no_mangle]
pub unsafe extern "C" fn posto_editor_free(answer: *mut c_char) {
    if !answer.is_null() {
        drop(CString::from_raw(answer));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(request: Value) -> Value {
        let request = CString::new(request.to_string()).unwrap();
        unsafe {
            let answer = posto_editor(request.as_ptr());
            let text = CStr::from_ptr(answer).to_str().unwrap().to_string();
            posto_editor_free(answer);
            serde_json::from_str(&text).unwrap()
        }
    }

    #[test]
    fn a_body_is_opened_edited_and_closed() {
        let context = json!({
            "root": "/nowhere",
            "project": {"type": "astro", "sources": ["astro"], "signals": [], "hasPostoDir": false},
            "config": {"content": []},
            "path": "/nowhere/a.md",
        });
        let opened = call(json!({"op": "open", "context": context, "body": "Hi\n"}));
        let editor = opened["ok"]["editor"]
            .as_u64()
            .unwrap_or_else(|| panic!("{opened}"));
        assert_eq!(
            opened["ok"]["update"]["blocks"]["with"][0]["kind"],
            "paragraph"
        );
        let insert = json!({"op": "insert", "editor": editor, "range": [3, 3], "text": "!"});
        assert_eq!(call(insert)["ok"]["edited"], true);
        assert_eq!(
            call(json!({"op": "read", "editor": editor}))["ok"]["unread"],
            false
        );
        let body = json!({"op": "body", "editor": editor});
        assert_eq!(call(body.clone())["ok"]["body"], "Hi!\n");
        assert!(call(json!({"op": "nothing", "editor": editor}))["error"].is_string());
        call(json!({"op": "close", "editor": editor}));
        assert!(call(body)["error"].is_string());
    }
}
