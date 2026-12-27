//! Reads what a component says from its props, by their names and values, for
//! the editor to show it without a form.

use crate::rich_text::components::Facts;
use gpui_kit::{App, SharedString};
use posto_engine::form::{Control, FieldRow};
use serde_json::{Map, Value};

const TITLES: [&str; 5] = ["title", "name", "heading", "headline", "label"];
const SUBTITLES: [&str; 6] = ["subtitle", "tagline", "date", "period", "role", "author"];

pub fn read_facts(name: &str, rows: &[FieldRow], values: &Map<String, Value>, cx: &App) -> Facts {
    let mut facts = Facts {
        name: name.to_string().into(),
        ..Facts::default()
    };
    let texts: Vec<_> = rows.iter().filter_map(text).collect();
    let find = |names: &[&str]| {
        let named = |wanted: &str| texts.iter().find(|(name, _)| *name == wanted).copied();
        names.iter().find_map(|wanted| named(wanted))
    };
    let title = find(&TITLES);
    let subtitle = find(&SUBTITLES);
    facts.title = title.map(|(_, text)| shown(text));
    facts.subtitle = subtitle.map(|(_, text)| shown(text));
    for (name, text) in &texts {
        if [title, subtitle].contains(&Some((*name, *text))) {
            continue;
        }
        if let Some(icon) = icon(name, text, cx) {
            facts.icon.get_or_insert(icon);
        } else if is_address(text) {
            facts.links.push((link_label(name), shown(text)));
        } else if text.chars().count() <= 40 {
            facts.others.push((shown(name), shown(text)));
        }
    }
    for row in rows {
        if let (Control::List(list), Some(Value::Array(items))) =
            (&row.control, values.get(&row.name))
        {
            if list.objects {
                facts.entries.extend(items.iter().filter_map(entry));
            }
        }
    }
    facts
}

fn shown(text: &str) -> SharedString {
    text.to_string().into()
}

fn text(row: &FieldRow) -> Option<(&str, &str)> {
    let value = match &row.control {
        Control::Text { value, .. } | Control::LongText { value } => value,
        Control::Date { value, .. } => value,
        Control::Number { text, .. } => text,
        Control::Select { value, .. } | Control::Reference { value, .. } => value.as_ref()?,
        _ => return None,
    };
    let value = value.trim();
    (!value.is_empty()).then_some((row.name.as_str(), value))
}

/// Lucide's icons are in the app, for a prop that names one.
fn icon(name: &str, value: &str, cx: &App) -> Option<SharedString> {
    let icon = match value.strip_prefix("lucide:") {
        Some(icon) => icon,
        None if name == "icon" => value,
        None => return None,
    };
    let path = format!("icons/{icon}.svg");
    let found = cx.asset_source().load(&path).ok().flatten().is_some();
    found.then(|| path.into())
}

fn is_address(value: &str) -> bool {
    let known = ["https://", "http://", "mailto:", "/", "#"];
    known.iter().any(|start| value.starts_with(start)) && !value.contains(char::is_whitespace)
}

/// "Site" for `siteUrl`.
fn link_label(name: &str) -> SharedString {
    let short = ["Url", "URL", "Href", "Link"]
        .iter()
        .find_map(|end| name.strip_suffix(end))
        .filter(|short| !short.is_empty())
        .unwrap_or(name);
    let mut chars = short.chars();
    let first = chars.next().map(|first| first.to_uppercase().to_string());
    format!("{}{}", first.unwrap_or_default(), chars.as_str()).into()
}

/// An object in a list as its title and its other texts.
fn entry(item: &Value) -> Option<(SharedString, SharedString)> {
    let item = item.as_object()?;
    let text = |name: &str| item.get(name).and_then(Value::as_str);
    let title = TITLES.iter().find(|name| text(name).is_some());
    let rest = item
        .iter()
        .filter(|(name, _)| Some(&name.as_str()) != title);
    let rest: Vec<_> = rest.filter_map(|(_, value)| value.as_str()).collect();
    let title = title.and_then(|name| text(name)).unwrap_or_default();
    Some((shown(title), rest.join(" · ").into()))
}

#[cfg(test)]
mod tests {
    use super::{entry, is_address, link_label};
    use serde_json::json;

    #[test]
    fn reads_an_item_by_its_title() {
        let role = json!({"title": "Fellow", "subtitle": "Oct 2020"});
        let (title, rest) = entry(&role).unwrap();
        assert_eq!((&*title, &*rest), ("Fellow", "Oct 2020"));
    }

    #[test]
    fn names_links() {
        assert_eq!(&*link_label("siteUrl"), "Site");
        assert_eq!(&*link_label("url"), "Url");
        assert!(is_address("/resume/beacons") && is_address("https://a.b"));
        assert!(!is_address("3.5 years") && !is_address("/ a b"));
    }
}
