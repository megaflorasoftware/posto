//! A port of the `marked` 17.0.6 lexer with its default options (GFM, not
//! pedantic, no `breaks`).
//!
//! The body editor rewrites users' files from these tokens, so the port
//! reproduces marked's token streams exactly, quirks included;
//! `tests/marked_tokens.rs` checks it against marked's own output. marked
//! works on UTF-16 strings and JavaScript regexes: `jsregex` gives the
//! regexes JavaScript's meaning and `helpers` does UTF-16 arithmetic where
//! marked mixes lengths of different strings.

mod helpers;
mod jsregex;
mod lexer;
mod rules;
mod token;
mod tokenizer;

pub use lexer::{Level, Lexer, LexerState, LinkDef, TokenizerExtension};
pub use token::{tokens_json, TableCell, Token};

/// marked's final regex sources as `(name, source, flags)`, for the golden
/// test that checks them against the installed marked.
#[doc(hidden)]
pub fn rule_sources() -> impl Iterator<Item = (&'static str, &'static str, &'static str)> {
    rules::SOURCES.iter().copied()
}
