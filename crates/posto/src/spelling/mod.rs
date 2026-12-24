//! The system's spell checker: NSSpellChecker on macOS, ISpellChecker on
//! Windows. Linux has none, as the old app's web view had none there.
//!
//! The UI thread waits for every check, a block or a field at a time.

#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod platform;
#[cfg(target_os = "windows")]
#[path = "windows.rs"]
mod platform;
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
mod platform {
    pub fn checker() -> Option<Box<dyn super::Checker>> {
        None
    }
}

use gpui_kit::base::input::{InputBaseState, InputModeKind, SpellChecker};
use gpui_kit::{App, Context, SharedString};
use std::cell::OnceCell;
use std::ops::Range;
use std::rc::Rc;

/// What each platform's checker does.
trait Checker {
    fn misspelled(&self, text: &str) -> Vec<Range<usize>>;
    fn guesses(&self, text: &str, word: Range<usize>) -> Vec<String>;
    fn learn(&self, word: &str);
    fn ignore(&self, word: &str);
}

/// One document's view of the spell checker. Words ignored in it stay
/// ignored only there; words learned go into the user's own dictionary.
pub struct Spelling(Box<dyn Checker>);

impl Spelling {
    /// `None` where the system has no spell checker, and always in tests, so
    /// that no test reads or changes the user's dictionary.
    pub fn new() -> Option<Rc<Self>> {
        if cfg!(test) {
            return None;
        }
        platform::checker().map(|checker| Rc::new(Self(checker)))
    }

    /// Knows every word but those in `wrong`, and records what it learns
    /// and ignores in `accepted`. For tests.
    #[cfg(test)]
    pub fn fake(wrong: &[&str], accepted: Rc<std::cell::RefCell<Vec<String>>>) -> Rc<Self> {
        let wrong = wrong.iter().map(|word| word.to_string()).collect();
        Rc::new(Self(Box::new(fake::Words { wrong, accepted })))
    }

    /// The UTF-8 byte ranges of the words in `text` the checker doesn't know,
    /// in order.
    pub fn misspelled(&self, text: &str) -> Vec<Range<usize>> {
        self.0.misspelled(text)
    }

    /// What the word at `word` in `text` may have been meant to be, best
    /// first. The text around it helps the checker choose.
    pub fn guesses(&self, text: &str, word: Range<usize>) -> Vec<String> {
        match text.get(word.clone()) {
            Some(_) => self.0.guesses(text, word),
            None => Vec::new(),
        }
    }

    /// Adds `word` to the user's dictionary, for every app.
    pub fn learn(&self, word: &str) {
        self.0.learn(word)
    }

    /// Accepts `word` in this document until it closes.
    pub fn ignore(&self, word: &str) {
        self.0.ignore(word)
    }
}

thread_local! {
    /// The text fields share one, as they share no document to ignore words in.
    static FIELDS: OnceCell<Option<Rc<Spelling>>> = const { OnceCell::new() };
}

/// Underlines a field's misspelled words and offers guesses on right click.
/// Only for prose: a field holding a name, path, address or code would be
/// all underlines.
pub fn check_field<M: InputModeKind>(
    field: &mut InputBaseState<M>,
    cx: &mut Context<InputBaseState<M>>,
) {
    let spelling = FIELDS.with(|fields| fields.get_or_init(Spelling::new).clone());
    let checker = spelling.map(|spelling| Rc::new(ForField(spelling)) as Rc<dyn SpellChecker>);
    field.set_spell_checker(checker, cx);
}

struct ForField(Rc<Spelling>);

impl SpellChecker for ForField {
    fn misspelled_words(&self, text: &str, _: &App) -> Vec<Range<usize>> {
        self.0.misspelled(text)
    }

    fn guesses(&self, word: &str, _: &App) -> Vec<SharedString> {
        let guesses = self.0.guesses(word, 0..word.len());
        guesses.into_iter().map(SharedString::from).collect()
    }

    fn learn(&self, word: &str, _: &mut App) {
        self.0.learn(word)
    }
}

/// Words that name things rather than say them. A form field called one of
/// these, or ending in one ("imageUrl", "canonical_path"), is left unchecked.
const NOT_PROSE: &[&str] = &[
    "slug",
    "url",
    "uri",
    "href",
    "src",
    "link",
    "path",
    "permalink",
    "email",
    "id",
    "key",
    "file",
    "filename",
    "username",
    "handle",
    "password",
    "token",
    "code",
    "color",
    "colour",
    "lang",
    "locale",
    "layout",
    "template",
    "icon",
    "class",
];

/// Whether a form field with this name, of this kind, holds prose worth
/// checking: a title or a description, not a slug or a link.
pub fn is_prose_field(name: &str, kind: &str) -> bool {
    if !matches!(kind, "string" | "text") {
        return false;
    }
    !name_words(name).any(|word| NOT_PROSE.contains(&word.as_str()))
}

/// The words in a field name, lowercased: `ogImageURL` and `og_image_url`
/// both give "og", "image" and "url".
fn name_words(name: &str) -> impl Iterator<Item = String> + '_ {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut previous: Option<char> = None;
    let chars: Vec<char> = name.chars().collect();
    for (index, &char) in chars.iter().enumerate() {
        if !char.is_alphanumeric() {
            words.push(std::mem::take(&mut word));
            previous = None;
            continue;
        }
        let next_lower = chars.get(index + 1).is_some_and(|next| next.is_lowercase());
        let starts_word = char.is_uppercase()
            && previous.is_some_and(|previous| previous.is_lowercase() || next_lower);
        if starts_word {
            words.push(std::mem::take(&mut word));
        }
        word.extend(char.to_lowercase());
        previous = Some(char);
    }
    words.push(word);
    words.into_iter().filter(|word| !word.is_empty())
}

/// Turns ranges counted in UTF-16 units, as both platforms count, into
/// ranges of UTF-8 bytes in `text`. Ranges past the end are dropped.
#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
fn byte_ranges(text: &str, ranges: impl IntoIterator<Item = Range<usize>>) -> Vec<Range<usize>> {
    // The byte offset at each UTF-16 offset that starts a character, and at the end.
    let mut bytes = Vec::with_capacity(text.len() + 1);
    for (offset, char) in text.char_indices() {
        bytes.push(Some(offset));
        if char.len_utf16() == 2 {
            bytes.push(None);
        }
    }
    bytes.push(Some(text.len()));
    let byte = |unit: usize| bytes.get(unit).copied().flatten();
    ranges
        .into_iter()
        .filter_map(|range| Some(byte(range.start)?..byte(range.end)?))
        .filter(|range| !range.is_empty())
        .collect()
}

/// The UTF-16 range of a UTF-8 byte range in `text`.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn utf16_range(text: &str, range: Range<usize>) -> Range<usize> {
    let units = |bytes: &str| bytes.encode_utf16().count();
    let start = units(&text[..range.start]);
    start..start + units(&text[range])
}

#[cfg(test)]
mod fake {
    use std::cell::RefCell;
    use std::ops::Range;
    use std::rc::Rc;

    pub struct Words {
        pub wrong: Vec<String>,
        pub accepted: Rc<RefCell<Vec<String>>>,
    }

    impl super::Checker for Words {
        fn misspelled(&self, text: &str) -> Vec<Range<usize>> {
            let accepted = self.accepted.borrow();
            let known = |word: &str| !self.wrong.iter().any(|wrong| wrong == word);
            text.split(|char: char| !char.is_alphanumeric())
                .filter(|word| !known(word) && !accepted.iter().any(|seen| seen == word))
                .map(|word| {
                    let start = word.as_ptr() as usize - text.as_ptr() as usize;
                    start..start + word.len()
                })
                .collect()
        }

        fn guesses(&self, text: &str, word: Range<usize>) -> Vec<String> {
            vec![text[word].chars().rev().collect()]
        }

        fn learn(&self, word: &str) {
            self.accepted.borrow_mut().push(word.to_string());
        }

        fn ignore(&self, word: &str) {
            self.accepted.borrow_mut().push(word.to_string());
        }
    }
}

#[cfg(test)]
// Single ranges are what the tests expect, not typos for arrays.
#[allow(clippy::single_range_in_vec_init)]
mod tests {
    use super::{byte_ranges, is_prose_field, name_words, utf16_range, Spelling};

    #[test]
    fn tests_never_reach_the_system_checker() {
        assert!(Spelling::new().is_none());
    }

    #[test]
    fn counts_utf16_units_as_bytes() {
        let text = "né 😀 wrod";
        // "wrod" starts after "né " (3 units), the emoji (2) and a space.
        assert_eq!(byte_ranges(text, [6..10]), [9..13]);
        assert_eq!(&text[9..13], "wrod");
        assert_eq!(utf16_range(text, 9..13), 6..10);
        assert_eq!(byte_ranges(text, [0..2]), [0..3]);
        // Inside the emoji, or past the end, there is no byte offset.
        assert!(byte_ranges(text, [4..5, 9..20]).is_empty());
    }

    #[test]
    fn splits_field_names_into_words() {
        let words = |name| name_words(name).collect::<Vec<_>>();
        assert_eq!(words("ogImageURL"), ["og", "image", "url"]);
        assert_eq!(words("og_image_url"), ["og", "image", "url"]);
        assert_eq!(words("URLSlug"), ["url", "slug"]);
        assert_eq!(words("title"), ["title"]);
    }

    #[test]
    fn checks_prose_fields_only() {
        assert!(is_prose_field("title", "string"));
        assert!(is_prose_field("description", "text"));
        assert!(is_prose_field("imageAlt", "string"));
        assert!(!is_prose_field("slug", "string"));
        assert!(!is_prose_field("canonicalUrl", "string"));
        assert!(!is_prose_field("hero-image-path", "string"));
        assert!(!is_prose_field("title", "number"));
        assert!(!is_prose_field("body", "code"));
    }
}
