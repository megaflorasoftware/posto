//! Searching a select's choices, as the TypeScript's select (Mantine's) and
//! the mobile drawer filter them. Ported from `AdaptiveSelect.tsx`.

use crate::date_values::js_trim;
use crate::form_model::SelectValue;

/// Choices whose label contains the search (ignoring case and surrounding
/// spaces), at most `limit` of them. While the search box still shows the
/// selected choice's label, every choice is offered.
pub fn select_search_results(
    options: &[SelectValue],
    search: &str,
    selected: Option<&str>,
    limit: Option<usize>,
) -> Vec<SelectValue> {
    let selected_label = selected
        .and_then(|value| options.iter().find(|option| option.value == value))
        .map(|option| option.label.as_str());
    let query = if selected_label == Some(search) {
        String::new()
    } else {
        js_trim(search).to_lowercase()
    };
    options
        .iter()
        .filter(|option| option.label.to_lowercase().contains(&query))
        .take(limit.unwrap_or(usize::MAX))
        .cloned()
        .collect()
}

/// How many values a text field suggests at once.
const SUGGESTED: usize = 8;

/// The known values to offer for what's typed: those that start with it, then
/// those that have it somewhere. `taken` are the values of a list's other items.
pub fn suggestions(known: &[String], typed: &str, taken: &[&str]) -> Vec<String> {
    let query = js_trim(typed).to_lowercase();
    let mut found: Vec<(bool, &String)> = known
        .iter()
        .filter(|value| *value != typed && !taken.contains(&value.as_str()))
        .filter_map(|value| {
            let at = value.to_lowercase().find(&query)?;
            Some((at > 0, value))
        })
        .collect();
    // Known values are in the order of how much they're used.
    found.sort_by_key(|(inside, _)| *inside);
    let found = found.into_iter().take(SUGGESTED);
    found.map(|(_, value)| value.clone()).collect()
}

/// The form's select fields show at most this many choices; search narrows
/// large sets (icon-name enums, say).
pub const SELECT_FIELD_LIMIT: usize = 50;

/// The mobile drawer's filter, and the custom value a tags input offers to
/// add ("Add “…”") when no choice has it.
pub fn drawer_options(
    options: &[SelectValue],
    query: &str,
    allow_custom: bool,
) -> (Vec<SelectValue>, Option<String>) {
    let normalized = js_trim(query).to_lowercase();
    let filtered = options
        .iter()
        .filter(|option| normalized.is_empty() || option.label.to_lowercase().contains(&normalized))
        .cloned()
        .collect();
    let custom = (allow_custom
        && !normalized.is_empty()
        && !options
            .iter()
            .any(|option| option.value.to_lowercase() == normalized))
    .then(|| js_trim(query).to_string());
    (filtered, custom)
}

/// A tags input choice toggles: removed when present, else added at the end.
pub fn toggle_tag(values: &[String], value: &str) -> Vec<String> {
    if values.iter().any(|current| current == value) {
        values
            .iter()
            .filter(|current| *current != value)
            .cloned()
            .collect()
    } else {
        let mut next = values.to_vec();
        next.push(value.to_string());
        next
    }
}

/// The labels a tags input shows for its values; unknown values show as
/// themselves.
pub fn tag_labels(options: &[SelectValue], values: &[String]) -> Vec<String> {
    values
        .iter()
        .map(|value| {
            options
                .iter()
                .find(|option| option.value == *value)
                .map_or_else(|| value.clone(), |option| option.label.clone())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options(labels: &[(&str, &str)]) -> Vec<SelectValue> {
        labels
            .iter()
            .map(|(value, label)| SelectValue {
                value: value.to_string(),
                label: label.to_string(),
            })
            .collect()
    }

    #[test]
    fn filters_by_label_and_limits() {
        let all = options(&[
            ("a", "Apple"),
            ("b", "Banana"),
            ("c", "Cherry"),
            ("p", "Pineapple"),
        ]);
        let found = select_search_results(&all, " APPLE ", None, None);
        assert_eq!(found, options(&[("a", "Apple"), ("p", "Pineapple")]));
        assert_eq!(select_search_results(&all, "", None, Some(2)).len(), 2);
        // The box shows the selected label: everything is offered.
        assert_eq!(
            select_search_results(&all, "Banana", Some("b"), None).len(),
            4
        );
    }

    #[test]
    fn drawer_offers_custom_values() {
        let all = options(&[("rust", "Rust")]);
        assert_eq!(
            drawer_options(&all, " go ", true),
            (Vec::new(), Some("go".into()))
        );
        assert_eq!(drawer_options(&all, "RUST", true), (all.clone(), None));
        assert_eq!(drawer_options(&all, "go", false).1, None);
    }

    #[test]
    fn suggests_known_values() {
        let known = ["go", "Hugo", "golang", "rust"].map(str::to_string);
        assert_eq!(suggestions(&known, "", &["rust"]), ["go", "Hugo", "golang"]);
        assert_eq!(suggestions(&known, "GO", &[]), ["go", "golang", "Hugo"]);
        assert_eq!(suggestions(&known, "go", &[]), ["golang", "Hugo"]);
        assert_eq!(suggestions(&known, "new", &[]), [""; 0]);
    }

    #[test]
    fn toggles_tags() {
        let values = vec!["a".to_string(), "b".to_string()];
        assert_eq!(toggle_tag(&values, "a"), ["b"]);
        assert_eq!(toggle_tag(&values, "c"), ["a", "b", "c"]);
        assert_eq!(tag_labels(&options(&[("a", "A")]), &values), ["A", "b"]);
    }
}
