//! Templates for the page that an entry makes: `route` in `.posto/`, such as
//! `/{lang}/blog/{path}`.

use super::template::{expand, filtered, tokens, Filter, Token, FILTERS};
use regex::Regex;
use std::sync::LazyLock;

/// What a route can have besides `fields.<name>`.
pub(crate) const ROUTE_TOKENS: [&str; 5] = ["path", "name", "folder", "id", "lang"];

/// The tokens for where an entry's file is.
pub(crate) const PLACE_TOKENS: [&str; 3] = ["path", "name", "folder"];

fn quoted(names: &[&str]) -> String {
    let (last, others) = names.split_last().expect("some names");
    format!("{} and {last}", others.join(", "))
}

/// Why a template can't be used, to follow its key. A route with a mistake says
/// nothing: what's left of it could be another page's address.
pub(crate) fn mistake_in(template: &str) -> Option<String> {
    static BRACES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{([^{}]*)\}").expect("braces"));
    if !template.starts_with('/') {
        return Some("must start with /".into());
    }
    let around = BRACES.replace_all(template, "x");
    if around.contains(['{', '}']) {
        return Some("has a brace without the other one".into());
    }
    if around.starts_with("//") || around.contains(['?', '#', '\\']) {
        return Some("must be the path of a page in the site, without ? or #".into());
    }
    if around.split('/').any(|part| matches!(part, "." | "..")) {
        return Some("can't have . or .. in it".into());
    }
    BRACES.captures_iter(template).find_map(|captures| {
        let whole = &captures[0];
        let mut parts = captures[1].split('|');
        let name = parts.next().unwrap_or_default();
        let field = name.strip_prefix("fields.");
        if !field.is_some_and(|field| !field.is_empty()) && !ROUTE_TOKENS.contains(&name) {
            let hint = match name.strip_prefix("fields.").unwrap_or(name) {
                "" => String::new(),
                field => format!(", and a field is written {{fields.{field}}}"),
            };
            return Some(format!(
                "has {whole}, which isn't a token. There are {}{hint}",
                quoted(&ROUTE_TOKENS)
            ));
        }
        parts.find_map(|filter| match Filter::named(filter) {
            None => Some(format!(
                "has the filter \"{filter}\", which Posto doesn't know. There are {}",
                quoted(&FILTERS.map(|(name, _)| name))
            )),
            Some(filter) if filter.is_of_date() && field.is_none() => Some(format!(
                "has {whole}, and only a field can be a date, as in {{fields.date|year}}"
            )),
            Some(_) => None,
        })
    })
}

/// The names of the fields in a route.
pub(crate) fn route_fields(template: &str) -> impl Iterator<Item = String> + '_ {
    let fields = tokens(template).filter(|token| token.is_field);
    fields.map(|token| token.name.to_string())
}

/// Whether a route has a token of this name that isn't a field.
pub(crate) fn has_token(template: &str, name: &str) -> bool {
    tokens(template).any(|token| !token.is_field && token.name == name)
}

/// The address of an entry, as people read it. `value` gives what a token stands
/// for, or `None` if that's not known. Without all of them there's no address,
/// and neither if a filter leaves nothing of one.
pub(crate) fn route_of(template: &str, value: impl Fn(&Token) -> Option<String>) -> Option<String> {
    let filled = expand(template, |token| {
        let text = value(token)?;
        if text.is_empty() {
            return Some(text);
        }
        let part = |text: &str| filtered(&token.filters, text).filter(|text| !text.is_empty());
        if token.is_field {
            return part(&text);
        }
        // The slashes in a path are those of the address.
        let parts: Option<Vec<_>> = text.split('/').map(part).collect();
        Some(parts?.join("/"))
    })?;
    let parts: Vec<&str> = filled.split('/').filter(|part| !part.is_empty()).collect();
    if parts.iter().any(|part| matches!(*part, "." | "..")) {
        return None;
    }
    // What an empty token leaves at the end isn't meant as a slash there.
    let ends_in_field = template.ends_with('}')
        && template
            .rfind('{')
            .is_some_and(|at| template[at..].starts_with("{fields."));
    let is_closed = filled.ends_with('/') && (template.ends_with('/') || ends_in_field);
    let end = if is_closed && !parts.is_empty() {
        "/"
    } else {
        ""
    };
    Some(format!("/{}{end}", parts.join("/")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn route(template: &str, values: &[(&str, &str)]) -> Option<String> {
        route_of(template, |token| {
            let mut values = values.iter();
            let (_, value) = values.find(|(name, _)| *name == token.name)?;
            Some(value.to_string())
        })
    }

    #[test]
    fn empty_parts_leave_no_slashes() {
        for (template, values, expected) in [
            ("/blog/{path}", [("path", "a/b")], "/blog/a/b"),
            ("/blog/{path}", [("path", "")], "/blog"),
            ("/blog/{path}/", [("path", "")], "/blog/"),
            ("/{lang}/blog/", [("lang", "")], "/blog/"),
            ("/{path}/", [("path", "")], "/"),
            ("/{fields.link}", [("link", "/about/")], "/about/"),
            ("/{path}.html", [("path", "a")], "/a.html"),
            (
                "/{path|unnumbered|slug}",
                [("path", "1-A b/02.C")],
                "/a-b/c",
            ),
            ("/{fields.a|slug}", [("a", "A/B testing")], "/a-b-testing"),
            ("/{fields.a}", [("a", "x/y")], "/x/y"),
        ] {
            assert_eq!(
                route(template, &values).as_deref(),
                Some(expected),
                "{template}"
            );
        }
    }

    #[test]
    fn what_is_not_known_gives_no_route() {
        assert_eq!(route("/{fields.a}", &[]), None);
        assert_eq!(route("/{fields.a|year}", &[("a", "soon")]), None);
        assert_eq!(route("/{fields.a|slug}", &[("a", "日本語")]), None);
        assert_eq!(route("/{path|slug}", &[("path", "a/日本語")]), None);
        assert_eq!(route("/{fields.a}", &[("a", "../x")]), None);
    }

    #[test]
    fn mistakes_are_named() {
        for (template, expected) in [
            ("blog/{path}", "must start with /"),
            ("", "must start with /"),
            ("//example.com/{path}", "must be the path of a page"),
            ("/blog?post={id}", "must be the path of a page"),
            ("/blog/{path", "has a brace"),
            ("/blog/../{path}", "can't have . or .."),
            (
                "/{slug}",
                "has {slug}, which isn't a token. There are path, name, folder, id and lang, and \
                 a field is written {fields.slug}",
            ),
            (
                "/{}",
                "has {}, which isn't a token. There are path, name, folder, id and lang",
            ),
            ("/{path|upper}", "has the filter \"upper\""),
            (
                "/{path|year}",
                "has {path|year}, and only a field can be a date",
            ),
        ] {
            let found = mistake_in(template).unwrap_or_default();
            assert!(found.starts_with(expected), "{template}: {found}");
        }
        for template in [
            "/",
            "/{path}",
            "/{lang}/{fields.date|year}/{fields.seo.slug|slug}/",
        ] {
            assert_eq!(mistake_in(template), None, "{template}");
        }
    }
}
