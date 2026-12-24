//! `String.prototype.localeCompare` through ICU collation.

use icu_collator::options::{CaseLevel, CollatorOptions, Strength};
use icu_collator::preferences::CollationNumericOrdering;
use icu_collator::{CollatorBorrowed, CollatorPreferences};
use std::cmp::Ordering;
use std::sync::OnceLock;

/// The `sensitivity` option of `Intl.Collator`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Sensitivity {
    /// Only base letters differ: `a` = `á` = `A`.
    Base,
    /// Base letters and accents differ: `a` != `á`, `a` = `A`.
    Accent,
    /// Base letters and case differ: `a` != `A`, `a` = `á`.
    Case,
    /// Everything differs. JavaScript's default for sorting.
    #[default]
    Variant,
}

/// The `localeCompare` options the TypeScript passes, with the locale left
/// `undefined`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct CompareOptions {
    pub sensitivity: Sensitivity,
    /// Runs of digits compare by value, so `2` sorts before `10`.
    pub numeric: bool,
}

/// `a.localeCompare(b, undefined, options)`.
pub fn locale_compare_with(a: &str, b: &str, options: CompareOptions) -> Ordering {
    match collator(options) {
        Some(collator) => collator.compare(a, b),
        // The collation data is compiled in, so this can't really happen;
        // code unit order at least keeps sorting deterministic.
        None => a.cmp(b),
    }
}

/// Building a collator resolves locale data, which is too slow to repeat
/// for every comparison in a sort, so there is one per option set for the
/// life of the process.
fn collator(options: CompareOptions) -> Option<&'static CollatorBorrowed<'static>> {
    static COLLATORS: [OnceLock<Option<CollatorBorrowed<'static>>>; 8] =
        [const { OnceLock::new() }; 8];
    let sensitivity_index = match options.sensitivity {
        Sensitivity::Base => 0,
        Sensitivity::Accent => 1,
        Sensitivity::Case => 2,
        Sensitivity::Variant => 3,
    };
    let index = sensitivity_index * 2 + usize::from(options.numeric);
    COLLATORS[index].get_or_init(|| build(options)).as_ref()
}

fn build(options: CompareOptions) -> Option<CollatorBorrowed<'static>> {
    // Node resolves `undefined` to the system locale (en-US here), whose
    // collation is the root collation.
    let mut prefs = CollatorPreferences::default();
    prefs.numeric_ordering = Some(if options.numeric {
        CollationNumericOrdering::True
    } else {
        CollationNumericOrdering::False
    });

    // ECMA-402 maps sensitivity onto ICU strength and case level.
    let mut collator_options = CollatorOptions::default();
    let (strength, case_level) = match options.sensitivity {
        Sensitivity::Base => (Strength::Primary, CaseLevel::Off),
        Sensitivity::Accent => (Strength::Secondary, CaseLevel::Off),
        Sensitivity::Case => (Strength::Primary, CaseLevel::On),
        Sensitivity::Variant => (Strength::Tertiary, CaseLevel::Off),
    };
    collator_options.strength = Some(strength);
    collator_options.case_level = Some(case_level);

    CollatorBorrowed::try_new(prefs, collator_options).ok()
}
