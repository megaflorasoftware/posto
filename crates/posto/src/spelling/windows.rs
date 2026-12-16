//! ISpellChecker, for the first of the user's display languages Windows has
//! a dictionary for. Learned words go into the user's own dictionary.
//!
//! Each checker lives on a thread of its own. Windows checks spelling in
//! another process, and a UI thread that waits for one handles its window's
//! messages meanwhile, in the middle of whatever GPUI was doing.

use super::byte_ranges;
use std::ops::Range;
use std::sync::mpsc;
use windows::core::{HRESULT, PCWSTR, PWSTR};
use windows::Win32::Globalization::{
    GetUserPreferredUILanguages, ISpellChecker, ISpellCheckerFactory, SpellCheckerFactory,
    CORRECTIVE_ACTION_NONE, MUI_LANGUAGE_NAME,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
    COINIT_MULTITHREADED,
};

const S_OK: HRESULT = HRESULT(0);

type Job = Box<dyn FnOnce(&ISpellChecker) + Send>;

/// Sends work to the checker's thread, which ends when this is dropped.
struct Checker {
    jobs: mpsc::Sender<Job>,
}

impl Checker {
    /// Runs `work` on the checker's thread and waits for what it returns.
    fn ask<T: Send + 'static>(
        &self,
        work: impl FnOnce(&ISpellChecker) -> T + Send + 'static,
    ) -> Option<T> {
        let (answer, answered) = mpsc::channel();
        let job: Job = Box::new(move |checker| {
            let _ = answer.send(work(checker));
        });
        self.jobs.send(job).ok()?;
        answered.recv().ok()
    }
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
    let (jobs, incoming) = mpsc::channel::<Job>();
    let (ready, started) = mpsc::channel();
    let work = move || {
        // SAFETY: paired with the call below, on this thread.
        let initialized = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if initialized.is_err() {
            return;
        }
        {
            let checker = create();
            let _ = ready.send(checker.is_some());
            if let Some(checker) = checker {
                for job in incoming {
                    job(&checker);
                }
            }
        }
        // SAFETY: every COM object made here is gone.
        unsafe { CoUninitialize() };
    };
    std::thread::Builder::new()
        .name("spelling".into())
        .spawn(work)
        .ok()?;
    let found = started.recv().unwrap_or(false);
    found.then(|| Box::new(Checker { jobs }) as Box<dyn super::Checker>)
}

fn create() -> Option<ISpellChecker> {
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
        factory.CreateSpellChecker(PCWSTR(language.as_ptr())).ok()
    }
}

/// The misspelled words in `string`, in UTF-16 units.
fn check(checker: &ISpellChecker, string: &[u16]) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    // SAFETY: `string` ends in a zero and outlives the enumeration, and each
    // error is read only after `Next` filled it.
    unsafe {
        let Ok(errors) = checker.Check(PCWSTR(string.as_ptr())) else {
            return ranges;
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
    ranges
}

fn suggest(checker: &ISpellChecker, word: &[u16]) -> Vec<String> {
    let mut guesses = Vec::new();
    // SAFETY: `word` ends in a zero, and each string `Next` hands over is read
    // once, then freed with the allocator COM made it with.
    unsafe {
        let Ok(found) = checker.Suggest(PCWSTR(word.as_ptr())) else {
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

impl super::Checker for Checker {
    fn misspelled(&self, text: &str) -> Vec<Range<usize>> {
        let string = wide(text);
        let ranges = self.ask(move |checker| check(checker, &string));
        byte_ranges(text, ranges.unwrap_or_default())
    }

    fn guesses(&self, text: &str, word: Range<usize>) -> Vec<String> {
        let word = wide(&text[word]);
        self.ask(move |checker| suggest(checker, &word))
            .unwrap_or_default()
    }

    fn learn(&self, word: &str) {
        let word = wide(word);
        // SAFETY: `word` ends in a zero and outlives the call.
        let learned = self.ask(move |checker| unsafe { checker.Add(PCWSTR(word.as_ptr())) });
        if let Some(Err(error)) = learned {
            log::warn!("could not learn a word: {error}");
        }
    }

    fn ignore(&self, word: &str) {
        let word = wide(word);
        // SAFETY: `word` ends in a zero and outlives the call.
        let ignored = self.ask(move |checker| unsafe { checker.Ignore(PCWSTR(word.as_ptr())) });
        if let Some(Err(error)) = ignored {
            log::warn!("could not ignore a word: {error}");
        }
    }
}
