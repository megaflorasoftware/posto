//! ISpellChecker, for the first of the user's display languages Windows has
//! a dictionary for. Learned words go into the user's own dictionary.
//!
//! COM objects are called on the UI thread, which GPUI set up for COM.

use super::byte_ranges;
use std::ops::Range;
use windows::core::{HRESULT, PCWSTR, PWSTR};
use windows::Win32::Globalization::{
    GetUserPreferredUILanguages, ISpellChecker, ISpellCheckerFactory, SpellCheckerFactory,
    CORRECTIVE_ACTION_NONE, MUI_LANGUAGE_NAME,
};
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_INPROC_SERVER};

const S_OK: HRESULT = HRESULT(0);

struct Checker {
    checker: ISpellChecker,
}

/// A string as COM wants it: UTF-16, ending in a zero.
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// The user's display languages, most preferred first ("en-US", "de-DE").
fn user_languages() -> Vec<String> {
    let (mut count, mut length) = (0u32, 0u32);
    // SAFETY: the first call only measures, and the second fills a buffer of
    // the length the first asked for.
    unsafe {
        if GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, None, &mut length).is_err() {
            return Vec::new();
        }
        let mut buffer = vec![0u16; length as usize];
        let filled = GetUserPreferredUILanguages(
            MUI_LANGUAGE_NAME,
            &mut count,
            Some(PWSTR(buffer.as_mut_ptr())),
            &mut length,
        );
        if filled.is_err() {
            return Vec::new();
        }
        buffer
            .split(|unit| *unit == 0)
            .filter(|name| !name.is_empty())
            .map(String::from_utf16_lossy)
            .collect()
    }
}

pub fn checker() -> Option<Box<dyn super::Checker>> {
    // SAFETY: plain COM calls with arguments that outlive them.
    unsafe {
        let factory: ISpellCheckerFactory =
            CoCreateInstance(&SpellCheckerFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let language = user_languages().into_iter().find(|language| {
            let language = wide(language);
            factory
                .IsSupported(PCWSTR(language.as_ptr()))
                .is_ok_and(|supported| supported.as_bool())
        })?;
        let language = wide(&language);
        let checker = factory.CreateSpellChecker(PCWSTR(language.as_ptr())).ok()?;
        Some(Box::new(Checker { checker }))
    }
}

impl super::Checker for Checker {
    fn misspelled(&self, text: &str) -> Vec<Range<usize>> {
        let string = wide(text);
        let mut ranges = Vec::new();
        // SAFETY: `string` outlives the enumeration, and each error is read
        // only after `Next` filled it.
        unsafe {
            let Ok(errors) = self.checker.Check(PCWSTR(string.as_ptr())) else {
                return Vec::new();
            };
            loop {
                let mut error = None;
                if errors.Next(&mut error) != S_OK {
                    break;
                }
                let Some(error) = error else {
                    break;
                };
                let action = error.CorrectiveAction().unwrap_or(CORRECTIVE_ACTION_NONE);
                if let (Ok(start), Ok(length), false) = (
                    error.StartIndex(),
                    error.Length(),
                    action == CORRECTIVE_ACTION_NONE,
                ) {
                    ranges.push(start as usize..(start + length) as usize);
                }
            }
        }
        byte_ranges(text, ranges)
    }

    fn guesses(&self, text: &str, word: Range<usize>) -> Vec<String> {
        let word = wide(&text[word]);
        let mut guesses = Vec::new();
        // SAFETY: each string `Next` hands over is read once, then freed with
        // the allocator COM made it with.
        unsafe {
            let Ok(found) = self.checker.Suggest(PCWSTR(word.as_ptr())) else {
                return guesses;
            };
            loop {
                let mut item = [PWSTR::null()];
                let mut fetched = 0u32;
                if found.Next(&mut item, Some(&mut fetched)) != S_OK || fetched == 0 {
                    break;
                }
                if let Ok(guess) = item[0].to_string() {
                    guesses.push(guess);
                }
                CoTaskMemFree(Some(item[0].0 as *const _));
            }
        }
        guesses
    }

    fn learn(&self, word: &str) {
        let word = wide(word);
        // SAFETY: `word` outlives the call.
        if let Err(error) = unsafe { self.checker.Add(PCWSTR(word.as_ptr())) } {
            log::warn!("could not learn a word: {error}");
        }
    }

    fn ignore(&self, word: &str) {
        let word = wide(word);
        // SAFETY: `word` outlives the call.
        if let Err(error) = unsafe { self.checker.Ignore(PCWSTR(word.as_ptr())) } {
            log::warn!("could not ignore a word: {error}");
        }
    }
}
