//! NSSpellChecker, which follows the languages, learned words and automatic
//! language setting in System Settings > Keyboard > Text Input.

use super::{byte_ranges, utf16_range};
use objc2_app_kit::NSSpellChecker;
use objc2_foundation::{NSRange, NSString, NSTextCheckingType};
use std::ops::Range;

pub fn checker() -> Option<Box<dyn super::Checker>> {
    Some(Box::new(Checker {
        tag: NSSpellChecker::uniqueSpellDocumentTag(),
    }))
}

struct Checker {
    /// Keeps this document's ignored words apart from every other's.
    tag: isize,
}

impl super::Checker for Checker {
    fn misspelled(&self, text: &str) -> Vec<Range<usize>> {
        let string = NSString::from_str(text);
        let whole = NSRange::new(0, string.length());
        // SAFETY: no options dictionary or orthography is passed, and the word
        // count pointer may be null.
        let results = unsafe {
            NSSpellChecker::sharedSpellChecker()
                .checkString_range_types_options_inSpellDocumentWithTag_orthography_wordCount(
                    &string,
                    whole,
                    NSTextCheckingType::Spelling.0,
                    None,
                    self.tag,
                    None,
                    std::ptr::null_mut(),
                )
        };
        let ranges = results
            .to_vec()
            .into_iter()
            .filter(|result| result.resultType() == NSTextCheckingType::Spelling)
            .map(|result| {
                let range = result.range();
                range.location..range.location + range.length
            });
        byte_ranges(text, ranges)
    }

    fn guesses(&self, text: &str, word: Range<usize>) -> Vec<String> {
        let range = utf16_range(text, word);
        let string = NSString::from_str(text);
        let guesses = NSSpellChecker::sharedSpellChecker()
            .guessesForWordRange_inString_language_inSpellDocumentWithTag(
                NSRange::new(range.start, range.len()),
                &string,
                None,
                self.tag,
            );
        guesses.map_or_else(Vec::new, |guesses| {
            guesses
                .to_vec()
                .iter()
                .map(|guess| guess.to_string())
                .collect()
        })
    }

    fn learn(&self, word: &str) {
        NSSpellChecker::sharedSpellChecker().learnWord(&NSString::from_str(word));
    }

    fn ignore(&self, word: &str) {
        NSSpellChecker::sharedSpellChecker()
            .ignoreWord_inSpellDocumentWithTag(&NSString::from_str(word), self.tag);
    }
}

impl Drop for Checker {
    fn drop(&mut self) {
        NSSpellChecker::sharedSpellChecker().closeSpellDocumentWithTag(self.tag);
    }
}
