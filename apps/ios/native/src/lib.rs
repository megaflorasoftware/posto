//! Posto's backend for the native iOS app: `posto_backend`'s commands behind
//! the C ABI in `include/posto_native.h`, under the names, arguments and
//! JSON of the Tauri mobile app's commands (src-tauri).

mod abi;
mod bridge;
mod channel;
mod commands;
mod editor;

pub use abi::{posto_init, posto_invoke, PostoEventCallback, PostoResponseCallback};
pub use commands::{Command, COMMANDS};
