//! The tokens in templates, such as `{fields.date|year}`: a name, and filters
//! that each make something else of what the one before gave. Filenames, media
//! folders, fields and routes all have these. What a name stands for is up to
//! each of them.

use super::filename::slugify;
use crate::document::is_date_text;
use crate::jsext::js_trim;
use regex::{Captures, Regex};
use std::sync::LazyLock;

/// What a token does with its value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Filter {
    /// Lowercase, with a `-` for whatever isn't a letter or a digit.
    Slug,
    /// Without the number that files are ordered by.
    Unnumbered,
    Year,
    Month,
    Day,
}

/// The names that templates have for filters.
pub(crate) const FILTERS: [(&str, Filter); 5] = [
    ("slug", Filter::Slug),
    ("unnumbered", Filter::Unnumbered),
    ("year", Filter::Year),
    ("month", Filter::Month),
    ("day", Filter::Day),
];

impl Filter {
    pub fn named(name: &str) -> Option<Self> {
        let mut filters = FILTERS.iter();
        filters
            .find(|(known, _)| *known == name)
            .map(|(_, filter)| *filter)
    }

    /// Whether it takes a part of a date.
    pub fn is_of_date(self) -> bool {
        matches!(self, Self::Year | Self::Month | Self::Day)
    }

    /// `None` for a part of a date that isn't one.
    fn apply(self, text: &str) -> Option<String> {
        match self {
            Self::Slug => Some(slugify(text)),
            Self::Unnumbered => {
                let parts = text.split('/').map(unnumbered);
                Some(parts.collect::<Vec<_>>().join("/"))
            }
            Self::Year => date_part(text, 0),
            Self::Month => date_part(text, 1),
            Self::Day => date_part(text, 2),
        }
    }
}

/// `intro` for `01-intro` and `2. intro`. A number with another one after it,
/// as in `2024-05-01` or `1.2`, doesn't say an order, and neither does all of a
/// name.
fn unnumbered(name: &str) -> &str {
    let after = name.trim_start_matches(|c: char| c.is_ascii_digit());
    let rest = after.trim_start_matches(['-', '.', '_', ' ']);
    let between = &after[..after.len() - rest.len()];
    let is_order = after.len() < name.len()
        && between.contains(['-', '.', '_'])
        && !rest.is_empty()
        && !rest.starts_with(|c: char| c.is_ascii_digit());
    if is_order {
        rest
    } else {
        name
    }
}

/// The year, month or day of a date as it's written, whatever its time zone.
/// Months and days have two digits, as in filenames.
fn date_part(text: &str, part: usize) -> Option<String> {
    let text = js_trim(text);
    if !is_date_text(text) {
        return None;
    }
    let mut parts = text.split(|c: char| !c.is_ascii_digit());
    Some(format!("{:0>2}", parts.nth(part)?))
}

/// What a value is after some filters, in their order.
pub(crate) fn filtered(filters: &[Filter], text: &str) -> Option<String> {
    let text = js_trim(text).to_string();
    let mut filters = filters.iter();
    filters.try_fold(text, |text, filter| filter.apply(&text))
}

/// One `{…}` in a template.
pub(crate) struct Token<'t> {
    pub name: &'t str,
    /// It starts with `fields.`, which isn't in `name`.
    pub is_field: bool,
    pub filters: Vec<Filter>,
}

static TOKEN: LazyLock<Regex> = LazyLock::new(|| {
    let filters = FILTERS.map(|(name, _)| name).join("|");
    Regex::new(&format!(
        r"\{{(?:fields\.)?([^}}|]+)((?:\|(?:{filters}))*)\}}"
    ))
    .expect("tokens")
});

impl<'t> Token<'t> {
    fn of(captures: &Captures<'t>) -> Self {
        let text = |group| captures.get(group).map_or("", |found| found.as_str());
        Self {
            name: text(1),
            is_field: text(0).starts_with("{fields."),
            filters: text(2).split('|').filter_map(Filter::named).collect(),
        }
    }
}

pub(crate) fn tokens(template: &str) -> impl Iterator<Item = Token<'_>> {
    TOKEN
        .captures_iter(template)
        .map(|captures| Token::of(&captures))
}

/// A template with what `value` gives for its tokens, unless that's nothing for
/// one of them. Braces with anything else in them stay as they are.
pub(crate) fn expand(
    template: &str,
    mut value: impl FnMut(&Token) -> Option<String>,
) -> Option<String> {
    let mut missing = false;
    let mut out = String::with_capacity(template.len());
    let mut done = 0;
    for captures in TOKEN.captures_iter(template) {
        let whole = captures.get(0).map_or(0..0, |whole| whole.range());
        out.push_str(&template[done..whole.start]);
        done = whole.end;
        match value(&Token::of(&captures)) {
            Some(text) => out.push_str(&text),
            None => missing = true,
        }
    }
    out.push_str(&template[done..]);
    (!missing).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_that_order_files_go() {
        for (name, expected) in [
            ("01-intro", "intro"),
            ("2.intro", "intro"),
            ("2. Intro", "Intro"),
            ("10_a/2-b/c", "a/b/c"),
            ("intro", "intro"),
            ("404", "404"),
            ("01-", "01-"),
            ("3 things", "3 things"),
            ("2024-05-01-hello", "2024-05-01-hello"),
            ("1.2-notes", "1.2-notes"),
        ] {
            let found = filtered(&[Filter::Unnumbered], name);
            assert_eq!(found.as_deref(), Some(expected), "{name}");
        }
    }

    #[test]
    fn dates_have_parts() {
        let parts = |text| [Filter::Year, Filter::Month, Filter::Day].map(|f| f.apply(text));
        let day = ["2024", "05", "01"].map(|part| Some(part.to_string()));
        for date in [
            "2024-05-01",
            "2024-5-1",
            "2024-05-01T23:30:00-08:00",
            "2024-05-01 10:00:00 +0000",
        ] {
            assert_eq!(parts(date), day, "{date}");
        }
        for text in ["2024", "2024-05-01-hello", "May 1, 2024", ""] {
            assert_eq!(parts(text), [None, None, None], "{text}");
        }
    }

    #[test]
    fn filters_apply_in_order() {
        let of =
            |template: &str| expand(template, |token| filtered(&token.filters, "01-Hello World"));
        assert_eq!(of("/{a|unnumbered|slug}").as_deref(), Some("/hello-world"));
        assert_eq!(of("/{a|slug}").as_deref(), Some("/01-hello-world"));
        assert_eq!(of("/{a|year}"), None);
        // Not a token of ours.
        assert_eq!(of("{a|upper}").as_deref(), Some("{a|upper}"));
    }
}
