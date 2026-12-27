//! Reads what a component says from its props, for the editor to show it
//! without a form. It goes by the types a component declares and never by what
//! its props are called, so it's as good for one component as for another.

use crate::form::FieldForm;
use crate::rich_text::components::Facts;
use gpui_kit::SharedString;
use posto_core::project::adapter::ComponentFields;
use posto_core::Field;
use posto_engine::form::{Control, FieldRow, ListControl};

/// The most of a value to show, in characters.
const LONGEST: usize = 80;

pub fn read_facts(name: &str, schema: Option<&ComponentFields>, form: &FieldForm) -> Facts {
    let rows = form.rows();
    let label = schema.and_then(|schema| label(&schema.fields, &rows));
    let values = rows
        .iter()
        .filter(|row| Some(&row.name) != label.map(|row| &row.name));
    let values = values.filter_map(|row| {
        // A switch shows its default too, which isn't something it's given.
        let value = match &row.control {
            Control::Boolean { checked } if form.is_given(&row.name) => {
                if *checked { "on" } else { "off" }.into()
            }
            Control::Boolean { .. } => return None,
            control => value(control)?,
        };
        Some((shown(&row.name), value))
    });
    Facts {
        name: name.to_string().into(),
        label: label.and_then(|row| value(&row.control)),
        values: values.collect(),
        ..Facts::default()
    }
}

/// The first text a component can't do without, with words before addresses.
/// Optional text could be anything, such as an ID, so it's shown by its name.
fn label<'a>(fields: &[Field], rows: &'a [FieldRow]) -> Option<&'a FieldRow> {
    let texts = fields.iter().filter(|field| is_required_text(field));
    let given = texts.filter_map(|field| {
        let row = rows.iter().find(|row| row.name == field.name)?;
        match &row.control {
            Control::Text { value, .. } if !value.trim().is_empty() => Some((row, value)),
            _ => None,
        }
    });
    let best = given.min_by_key(|(_, value)| is_address(value));
    best.map(|(row, _)| row)
}

/// Declared as a string and nothing narrower, such as one of a few.
fn is_required_text(field: &Field) -> bool {
    let required = field.required == Some(true);
    required && field.kind == "string" && !field.is_list() && field.options.mdx_raw_type.is_none()
}

fn is_address(value: &str) -> bool {
    !value.contains(char::is_whitespace) && value.contains('/')
}

fn shown(text: &str) -> SharedString {
    let words: Vec<_> = text.split_whitespace().collect();
    let line = words.join(" ");
    match line.char_indices().nth(LONGEST) {
        Some((end, _)) => format!("{}…", &line[..end]).into(),
        None => line.into(),
    }
}

/// A prop's value on one line, or `None` when it isn't given.
fn value(control: &Control) -> Option<SharedString> {
    let text = match control {
        Control::Text { value, .. }
        | Control::LongText { value }
        | Control::Date { value, .. }
        | Control::Unsupported { value } => value.clone(),
        Control::Number { text, .. } => text.clone(),
        Control::Boolean { checked } => if *checked { "on" } else { "" }.to_string(),
        Control::Select { value, options, .. } | Control::Reference { value, options, .. } => {
            let value = value.as_ref()?;
            let option = options.iter().find(|option| option.value == *value);
            option.map_or(value, |option| &option.label).clone()
        }
        Control::Image(image) => image.value.clone(),
        Control::ImageLibraryReference { value, .. } => value.as_ref()?.as_str()?.to_string(),
        Control::Object { children } => {
            let given = children.iter().filter_map(|row| value(&row.control));
            given.collect::<Vec<_>>().join(", ")
        }
        Control::List(list) => items(list),
    };
    (!text.trim().is_empty()).then(|| shown(&text))
}

/// "First, Second, +3"
fn items(list: &ListControl) -> String {
    const NAMED: usize = 2;
    let named = list.items.iter().take(NAMED);
    let mut names: Vec<_> = named
        .filter_map(|item| match &item.row {
            Some(row) => value(&row.control).map(|value| value.to_string()),
            None => Some(item.summary.clone()).filter(|summary| !summary.is_empty()),
        })
        .collect();
    let rest = list.items.len() - names.len();
    match rest {
        0 => {}
        rest if names.is_empty() => names.push(format!("{rest} items")),
        rest => names.push(format!("+{rest}")),
    }
    names.join(", ")
}

#[cfg(test)]
mod tests {
    use super::{is_address, label, value};
    use posto_core::Field;
    use posto_engine::form::{Control, FieldRow};

    fn field(name: &str, kind: &str, required: bool) -> Field {
        Field {
            name: name.into(),
            kind: kind.into(),
            required: Some(required),
            ..Field::default()
        }
    }

    fn row(name: &str, value: &str) -> FieldRow {
        FieldRow {
            path: Vec::new(),
            key: name.into(),
            name: name.into(),
            kind: "string".into(),
            label: None,
            required: false,
            description: None,
            inherited: None,
            error: None,
            unsaved: false,
            hint: None,
            placeholder: None,
            locked: false,
            actions: Vec::new(),
            control: Control::Text {
                value: value.into(),
                rows: 1,
                disabled: false,
                regenerate: None,
                suggestions: Vec::new(),
            },
        }
    }

    #[test]
    fn a_label_goes_by_type_whatever_the_name() {
        let label =
            |fields: &[Field], rows: &[FieldRow]| label(fields, rows).map(|row| row.name.clone());
        let fields = [
            field("variant", "select", true),
            field("zzz", "string", false),
            field("qux", "string", true),
        ];
        let rows = [
            row("variant", "warning"),
            row("zzz", "Optional"),
            row("qux", "Required"),
        ];
        assert_eq!(label(&fields, &rows).as_deref(), Some("qux"));
        // An optional one may be an ID or a class.
        assert_eq!(label(&fields, &rows[..2]), None);
        // Words before an address.
        let image = [field("src", "string", true), field("alt", "string", true)];
        let rows = [row("src", "/a/b.jpg"), row("alt", "A cat")];
        assert_eq!(label(&image, &rows).as_deref(), Some("alt"));
        // What isn't declared says nothing of itself.
        assert_eq!(label(&[], &rows), None);
        assert!(is_address("https://a.b") && !is_address("and/or not"));
    }

    #[test]
    fn values_are_shown_as_they_are() {
        assert_eq!(value(&Control::Boolean { checked: false }), None);
        assert_eq!(value(&row("a", " ").control), None);
        assert_eq!(
            value(&row("a", "3.5\n years").control).unwrap(),
            "3.5 years"
        );
    }
}
