//! Fields for a collection whose framework has no schemas, from what its
//! entries say. They're guesses: never required, and never a limit to what a
//! value may be. [`fields_in`] shows a file that differs as it is.

use crate::document::is_date_text;
use crate::frontmatter::FrontMatter;
use crate::types::{Field, ListOption, UNSUPPORTED};
use chrono::NaiveDate;
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::sync::Arc;

/// How many of a collection's entries to read for its fields. They're alike,
/// and one in a few hundred with a key of its own doesn't make a field.
const SAMPLE: usize = 300;

/// How many of those are the newest, which the next one will be like. That's
/// enough for a key that only they have to count.
const NEWEST: usize = 100;

/// Some of a collection's entries: the newest, by what `day` says of them, and
/// others from all over it. The same entries always give the same ones.
pub fn sample<T>(entries: &[T], day: impl Fn(&T) -> Option<NaiveDate>) -> Vec<&T> {
    if entries.len() <= SAMPLE {
        return entries.iter().collect();
    }
    let days = entries.iter().enumerate();
    let mut days: Vec<_> = days
        .filter_map(|(at, entry)| Some((day(entry)?, at)))
        .collect();
    days.sort_unstable_by(|a, b| b.cmp(a));
    days.truncate(NEWEST);
    let mut picked = vec![false; entries.len()];
    for (_, at) in &days {
        picked[*at] = true;
    }
    let others: Vec<usize> = (0..entries.len()).filter(|at| !picked[*at]).collect();
    // One from each of as many equal parts. A different place in each, as every
    // other entry can be a translation, or every twelfth a December.
    let parts = SAMPLE - days.len();
    for part in 0..parts {
        let start = part * others.len() / parts;
        let end = (part + 1) * others.len() / parts;
        // The golden ratio spreads multiples of it evenly.
        let place = (part as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 32;
        let place = (place * (end - start) as u64) >> 32;
        picked[others[start + place as usize]] = true;
    }
    let entries = entries.iter().zip(picked);
    entries
        .filter_map(|(entry, picked)| picked.then_some(entry))
        .collect()
}

/// The day that text starts with: `2024-02-03`, or `2024/2` for the first of
/// a month.
fn leading_day(text: &str) -> Option<NaiveDate> {
    let number = |text: &str, most: usize| {
        let digits = text.bytes().take(most).take_while(u8::is_ascii_digit);
        let digits = digits.count();
        Some((text[..digits].parse::<u32>().ok()?, digits))
    };
    let (year, 4) = number(text, 4)? else {
        return None;
    };
    let rest = text[4..].strip_prefix(['-', '/'])?;
    let (month, digits) = number(rest, 2)?;
    let day = rest[digits..].strip_prefix(['-', '/']);
    let day = day.and_then(|rest| number(rest, 2));
    NaiveDate::from_ymd_opt(year as i32, month, day.map_or(1, |(day, _)| day))
}

/// The day in a path, as in `2024-02-03-a.md` or `2024/02/a.md`.
fn day_in(path: &str) -> Option<NaiveDate> {
    let starts = path.match_indices('/').map(|(at, _)| at + 1);
    let mut starts = std::iter::once(0).chain(starts);
    starts.find_map(|start| leading_day(&path[start..]))
}

/// The day an entry is from: the one in its path, or else in what `front`
/// reads.
pub fn day_of(path: &str, front: impl FnOnce() -> Option<Arc<FrontMatter>>) -> Option<NaiveDate> {
    day_in(path).or_else(|| {
        let front = front()?;
        let is_date = |name: &str| {
            let names = ["date", "pubdate", "publishdate", "published"];
            names.iter().any(|known| known.eq_ignore_ascii_case(name))
        };
        let mut dates = front.values.iter().filter(|(name, _)| is_date(name));
        dates.find_map(|(_, value)| leading_day(value.as_str()?))
    })
}

/// The entries that [`sample`] has to read to know their day, for them to be
/// read at once.
pub fn read_for_days<'a>(paths: impl ExactSizeIterator<Item = &'a str>) -> Vec<&'a str> {
    match paths.len() > SAMPLE {
        true => paths.filter(|path| day_in(path).is_none()).collect(),
        false => Vec::new(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shape {
    Boolean,
    Number,
    Date,
    DateTime,
    Image,
    String,
    Text,
    Object,
    /// Nothing a form can edit, such as a list in a list.
    Other,
}

const SHAPES: usize = Shape::Other as usize + 1;

fn is_image(text: &str) -> bool {
    let path = text.split(['?', '#']).next().unwrap_or_default();
    let extension = path.rsplit_once('.').map(|(_, extension)| extension);
    extension.is_some_and(|extension| {
        ["jpg", "jpeg", "png", "gif", "webp", "avif", "svg"]
            .iter()
            .any(|known| known.eq_ignore_ascii_case(extension))
    })
}

/// `None` for a value that says nothing about its kind.
fn shape(value: &Value) -> Option<Shape> {
    Some(match value {
        Value::Null => return None,
        Value::String(text) if text.trim().is_empty() => return None,
        Value::Bool(_) => Shape::Boolean,
        Value::Number(_) => Shape::Number,
        Value::String(text) if text.trim_end().contains('\n') => Shape::Text,
        Value::String(text) if is_date_text(text) && text.contains(':') => Shape::DateTime,
        Value::String(text) if is_date_text(text) => Shape::Date,
        Value::String(text) if is_image(text) => Shape::Image,
        Value::String(_) => Shape::String,
        Value::Object(_) => Shape::Object,
        Value::Array(_) => Shape::Other,
    })
}

/// How often values had each shape.
#[derive(Clone, Copy, Debug, Default)]
struct Shapes([usize; SHAPES]);

impl Shapes {
    fn add(&mut self, value: &Value) {
        if let Some(shape) = shape(value) {
            self.0[shape as usize] += 1;
        }
    }

    fn of(&self, shape: Shape) -> usize {
        self.0[shape as usize]
    }

    /// The kind of field for most of them; `None` when there were none.
    fn kind(&self) -> Option<&'static str> {
        let text = self.of(Shape::String) + self.of(Shape::Text) + self.of(Shape::Image);
        let textual = if self.of(Shape::Image) * 10 > text * 9 {
            "image"
        } else if self.of(Shape::Text) * 4 > text {
            "text"
        } else {
            "string"
        };
        [
            (UNSUPPORTED, self.of(Shape::Other)),
            ("boolean", self.of(Shape::Boolean)),
            ("number", self.of(Shape::Number)),
            ("date", self.of(Shape::Date) + self.of(Shape::DateTime)),
            ("object", self.of(Shape::Object)),
            (textual, text),
        ]
        .into_iter()
        .filter(|(_, count)| *count > 0)
        .max_by_key(|(_, count)| *count)
        .map(|(kind, _)| kind)
    }
}

/// What entries have under one key.
#[derive(Clone, Debug, Default)]
struct KeyUsage {
    /// How the key is written, and how often.
    spellings: Vec<(String, usize)>,
    count: usize,
    /// A template for new entries has it.
    in_template: bool,
    single: Shapes,
    lists: usize,
    items: Shapes,
    /// What's in the objects here, or in a list of them.
    children: FieldUsage,
    /// The text entries have here, or in a list, and how often.
    texts: HashMap<String, usize>,
}

impl KeyUsage {
    fn add(&mut self, value: &Value, in_template: bool) {
        self.in_template |= in_template;
        if !in_template {
            self.count += 1;
            count_texts(value, &mut self.texts);
        }
        match value {
            Value::Array(items) => {
                self.lists += 1;
                for item in items {
                    self.items.add(item);
                    self.add_children(item, in_template);
                }
            }
            value => {
                self.single.add(value);
                self.add_children(value, in_template);
            }
        }
    }

    fn add_children(&mut self, value: &Value, in_template: bool) {
        if let Value::Object(children) = value {
            self.children.add_values(children, in_template);
        }
    }

    fn name(&self) -> String {
        let spellings = self.spellings.iter().rev();
        let most = spellings.max_by_key(|(_, count)| *count);
        most.map(|(name, _)| name.clone()).unwrap_or_default()
    }

    /// `known` is what the framework says of the key, and `inside` of those in
    /// its objects.
    fn field(&self, known: Option<Field>, inside: &dyn Fn(&str) -> Option<Field>) -> Field {
        let is_list = self.lists > self.single.0.iter().sum::<usize>();
        let shapes = if is_list { &self.items } else { &self.single };
        let kind = shapes.kind();
        let mut field = known.unwrap_or_default();
        field.name = self.name();
        // The entries know better, but `cover.jpg` is a title too.
        let textual = |kind: &str| matches!(kind, "string" | "text" | "image");
        let agrees = (field.is_list() == is_list || (!is_list && kind.is_none()))
            && kind
                .is_none_or(|kind| kind == field.kind || (textual(kind) && textual(&field.kind)));
        if field.kind.is_empty() || !agrees {
            field.kind = kind.unwrap_or("string").to_string();
            field.list = is_list.then_some(ListOption::Enabled(true));
            field.options.suggestions = None;
        }
        if field.kind == "date" && shapes.of(Shape::DateTime) > shapes.of(Shape::Date) {
            field.options.time = Some(true);
        }
        if field.kind == "object" {
            let known = field.fields.take().unwrap_or_default();
            let of_known = |name: &str| known.iter().find(|field| field.name == name).cloned();
            let mut children = self
                .children
                .fields(&|name| inside(name).or_else(|| of_known(name)));
            // Those that no entry has yet.
            for more in known {
                if !children.iter().any(|child| child.name == more.name) {
                    children.push(more);
                }
            }
            field.fields = Some(children);
        } else {
            field.fields = None;
        }
        field.options.inferred = Some(true);
        field
    }
}

/// The frontmatter that a collection's entries have.
#[derive(Clone, Debug, Default)]
pub struct FieldUsage {
    entries: usize,
    ignores_case: bool,
    keys: Vec<KeyUsage>,
    by_key: HashMap<String, usize>,
}

impl FieldUsage {
    /// For a framework to which `Title` and `title` are the same.
    pub fn ignoring_case() -> Self {
        Self {
            ignores_case: true,
            ..Self::default()
        }
    }

    /// An entry has these values.
    pub fn add(&mut self, values: &Map<String, Value>) {
        self.add_values(values, false);
    }

    /// New entries start with these. They're all fields, however rare, and
    /// come first when they're added first.
    pub fn add_template(&mut self, values: &Map<String, Value>) {
        self.add_values(values, true);
    }

    fn add_values(&mut self, values: &Map<String, Value>, in_template: bool) {
        self.entries += usize::from(!in_template);
        for (name, value) in values {
            let key = match self.ignores_case {
                true => name.to_lowercase(),
                false => name.clone(),
            };
            let keys = &mut self.keys;
            let index = *self.by_key.entry(key).or_insert_with(|| {
                keys.push(KeyUsage::default());
                keys.len() - 1
            });
            let usage = &mut keys[index];
            match usage.spellings.iter_mut().find(|(known, _)| known == name) {
                Some((_, count)) => *count += 1,
                None => usage.spellings.push((name.clone(), 1)),
            }
            usage.add(value, in_template);
        }
    }

    fn key(&self, name: &str) -> Option<&KeyUsage> {
        let index = match self.ignores_case {
            true => self.by_key.get(&name.to_lowercase()),
            false => self.by_key.get(name),
        };
        index.map(|index| &self.keys[*index])
    }

    /// The text that entries have under a key or a path of keys, or in a list
    /// there, the most used first. Made for [`FieldOptions::suggestions`].
    ///
    /// [`FieldOptions::suggestions`]: crate::types::FieldOptions::suggestions
    pub fn used_values(&self, name: &str) -> Vec<String> {
        if let Some(key) = self.key(name) {
            return most_used(&key.texts);
        }
        let inside = name.split_once('.').and_then(|(parent, rest)| {
            let parent = self.key(parent)?;
            Some(parent.children.used_values(rest))
        });
        inside.unwrap_or_default()
    }

    /// A field for each key that's in a template, known to the framework, or
    /// in more than one of ten entries. Those of a template come first, then
    /// the most common.
    ///
    /// `known` is what the framework says a key is for. Its label and
    /// description count, and its type unless most entries have another. It's
    /// also asked about keys in objects, by their path: `seo.title`.
    pub fn fields(&self, known: &dyn Fn(&str) -> Option<Field>) -> Vec<Field> {
        let common = self.keys.iter();
        let mut common: Vec<_> = common
            .map(|key| (key, known(&key.name())))
            .filter(|(key, known)| {
                key.in_template || known.is_some() || key.count * 10 > self.entries
            })
            .collect();
        common.sort_by_key(|(key, _)| (!key.in_template, usize::MAX - key.count));
        common
            .into_iter()
            .map(|(key, field)| {
                let name = key.name();
                key.field(field, &|child| known(&format!("{name}.{child}")))
            })
            .filter(|field| field.name != "body")
            .collect()
    }
}

fn count_texts(value: &Value, counts: &mut HashMap<String, usize>) {
    let mut count = |value: &Value| {
        let text = value.as_str().map(str::trim).unwrap_or_default();
        if !text.is_empty() {
            *counts.entry(text.to_string()).or_default() += 1;
        }
    };
    match value {
        Value::Array(items) => items.iter().for_each(count),
        value => count(value),
    }
}

fn most_used(counts: &HashMap<String, usize>) -> Vec<String> {
    let mut counts: Vec<_> = counts.iter().collect();
    counts.sort_by(|(a, a_count), (b, b_count)| b_count.cmp(a_count).then_with(|| a.cmp(b)));
    counts.into_iter().map(|(text, _)| text.clone()).collect()
}

fn is_guess(field: &Field) -> bool {
    field.options.inferred == Some(true)
}

/// Whether any of a collection's fields is a guess, so that its entries can
/// have others.
pub fn has_guesses(fields: &[Field]) -> bool {
    fields.iter().any(is_guess)
}

/// The fields of a file with these values, in a collection whose fields are
/// guesses. A value that isn't what others have gets a field of its own kind,
/// or an `unsupported` one, and so does a key that others don't have.
pub fn fields_in(fields: &[Field], values: &Map<String, Value>) -> Vec<Field> {
    let has_other_case = |name: &str| {
        let mut keys = values.keys();
        keys.any(|key| key != name && key.eq_ignore_ascii_case(name))
    };
    let mut found: Vec<Field> = fields
        .iter()
        .filter(|field| {
            // The file has it already, written differently.
            !is_guess(field) || values.contains_key(&field.name) || !has_other_case(&field.name)
        })
        .map(|field| match values.get(&field.name) {
            Some(value) if is_guess(field) => field_in(field, value),
            _ => field.clone(),
        })
        .collect();
    for (name, value) in values.iter().filter(|(name, _)| *name != "body") {
        if !fields.iter().any(|field| field.name == *name) {
            let alike = fields.iter().find(|field| {
                field.name.eq_ignore_ascii_case(name) && !values.contains_key(&field.name)
            });
            found.push(match alike {
                Some(field) => Field {
                    name: name.clone(),
                    ..field_in(field, value)
                },
                None => field_of(name, value),
            });
        }
    }
    found
}

fn field_in(field: &Field, value: &Value) -> Field {
    if !fits(field, value) {
        return Field {
            label: field.label.clone(),
            description: field.description.clone(),
            hidden: field.hidden,
            ..field_of(&field.name, value)
        };
    }
    let Some(children) = &field.fields else {
        return field.clone();
    };
    let fields = match value {
        Value::Object(values) => fields_in(children, values),
        Value::Array(items) => {
            let items = items.iter().filter_map(Value::as_object);
            items.fold(children.clone(), |fields, values| {
                let more = fields_in(&fields, values);
                // One item's own kinds can't be those of all.
                let more = more.into_iter().filter(|field| {
                    let mut known = fields.iter();
                    !known.any(|known| known.name == field.name)
                });
                let more: Vec<_> = more.collect();
                fields.into_iter().chain(more).collect()
            })
        }
        _ => children.clone(),
    };
    Field {
        fields: Some(fields),
        ..field.clone()
    }
}

/// The field for one value by itself.
fn field_of(name: &str, value: &Value) -> Field {
    let mut usage = KeyUsage {
        spellings: vec![(name.to_string(), 1)],
        ..KeyUsage::default()
    };
    usage.add(value, true);
    let field = usage.field(None, &|_| None);
    if fits(&field, value) {
        return field;
    }
    Field {
        kind: UNSUPPORTED.into(),
        list: None,
        fields: None,
        ..field
    }
}

/// Whether a field's control can show a value and write another in its place
/// without losing any of it.
fn fits(field: &Field, value: &Value) -> bool {
    if field.kind == UNSUPPORTED || value.is_null() {
        return true;
    }
    match value {
        Value::Array(items) if field.is_list() => {
            let mut items = items.iter();
            items.all(|item| !item.is_null() && fits_one(field, item) && fits_children(field, item))
        }
        // One value is as good as a list of it, which an object isn't: see
        // `list_items`.
        value if field.is_list() => field.kind != "object" && fits_one(field, value),
        value => fits_one(field, value),
    }
}

/// The items of a list share their fields, so each has to fit them.
fn fits_children(field: &Field, item: &Value) -> bool {
    let (Some(children), Value::Object(values)) = (&field.fields, item) else {
        return true;
    };
    children.iter().all(|child| {
        let value = values.get(&child.name);
        value.is_none_or(|value| {
            fits(child, value)
                && match value {
                    Value::Object(_) => fits_children(child, value),
                    _ => true,
                }
        })
    })
}

fn fits_one(field: &Field, value: &Value) -> bool {
    let blank = matches!(value, Value::String(text) if text.trim().is_empty());
    match field.kind.as_str() {
        "string" => match value {
            Value::String(text) => !text.trim_end().contains('\n'),
            value => value.is_number(),
        },
        "text" => value.is_string() || value.is_number(),
        "image" | "reference" => value.is_string(),
        "date" => blank || value.as_str().is_some_and(is_date_text),
        "number" => blank || value.is_number(),
        "boolean" => value.is_boolean(),
        "object" => value.is_object(),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn map(value: Value) -> Map<String, Value> {
        value.as_object().expect("an object").clone()
    }

    fn usage(entries: &[Value]) -> FieldUsage {
        let mut usage = FieldUsage::default();
        for entry in entries {
            usage.add(&map(entry.clone()));
        }
        usage
    }

    fn summary(fields: &[Field]) -> Vec<String> {
        let line = |field: &Field| {
            let list = if field.is_list() { "[]" } else { "" };
            let children = field.fields.as_deref().map(summary).unwrap_or_default();
            let children = match children.is_empty() {
                true => String::new(),
                false => format!("({})", children.join(" ")),
            };
            format!("{}:{}{list}{children}", field.name, field.kind)
        };
        fields.iter().map(line).collect()
    }

    #[test]
    fn fields_are_what_entries_have() {
        let entries = [
            json!({ "title": "A", "date": "2024-02-01", "tags": ["x"], "cover": "a.jpg",
                    "seo": { "title": "S" }, "links": [{ "url": "/" }], "about": "One\nTwo" }),
            json!({ "title": "B", "date": "2024-02-02T10:00:00Z", "tags": [], "cover": "/b.png",
                    "weight": 2, "draft": true, "matrix": [[1]], "about": null }),
        ];
        let fields = usage(&entries).fields(&|_| None);
        assert_eq!(
            summary(&fields),
            [
                "title:string",
                "date:date",
                "tags:string[]",
                "cover:image",
                "about:text",
                "seo:object(title:string)",
                "links:object[](url:string)",
                "weight:number",
                "draft:boolean",
                "matrix:unsupported[]"
            ]
        );
        assert!(fields.iter().all(|field| field.required.is_none()));
        assert!(has_guesses(&fields));
    }

    #[test]
    fn rare_keys_are_left_out_unless_new_entries_have_them() {
        let mut all = FieldUsage::ignoring_case();
        all.add_template(&map(json!({ "Title": "", "series": null })));
        for number in 0..20 {
            all.add(&map(match number {
                0 => json!({ "title": "A", "odd": 1 }),
                _ => json!({ "title": "A", "date": "2024-02-01" }),
            }));
        }
        assert_eq!(
            summary(&all.fields(&|_| None)),
            ["title:string", "series:string", "date:date"]
        );
        let known = |name: &str| (name == "odd").then(Field::default);
        let fields = all.fields(&known);
        assert_eq!(fields.last().map(|field| field.name.as_str()), Some("odd"));
    }

    #[test]
    fn what_the_framework_knows_gives_way_to_the_entries() {
        let known = |name: &str| {
            let (kind, list) = match name {
                "description" => ("text", false),
                "tags" => ("string", true),
                "date" => ("date", false),
                _ => return None,
            };
            Some(Field {
                kind: kind.into(),
                list: list.then_some(ListOption::Enabled(true)),
                description: Some(name.to_uppercase()),
                ..Field::default()
            })
        };
        let mut all = usage(&[json!({ "description": "a.jpg", "tags": "one", "date": "" })]);
        assert_eq!(
            summary(&all.fields(&known)),
            ["description:text", "tags:string", "date:date"]
        );
        for _ in 0..2 {
            all.add(&map(json!({ "tags": ["two"], "date": 2024 })));
        }
        let fields = all.fields(&known);
        assert_eq!(
            summary(&fields),
            ["tags:string[]", "date:number", "description:text"]
        );
        assert_eq!(fields[1].description.as_deref(), Some("DATE"));
    }

    /// Whatever a file has, it's shown as it is and never as an empty control.
    #[test]
    fn a_file_that_differs_gets_fields_of_its_own() {
        let common = json!({ "title": "A", "tags": ["x"], "date": "2024-02-01", "image": "a.jpg",
                             "seo": { "title": "S" }, "links": [{ "url": "/" }], "weight": 1 });
        let fields = usage(&[common]).fields(&|_| None);
        let own = json!({
            "title": ["not", "text"],
            "tags": "one",
            "date": "soon",
            "image": { "src": "a.jpg" },
            "seo": { "title": "S", "index": false },
            "links": [{ "url": "/" }, "/plain"],
            "Weight": 3,
            "mixed": [1, { "a": 1 }],
            "gaps": ["a", null],
        });
        assert_eq!(
            summary(&fields_in(&fields, &map(own))),
            [
                "title:string[]",
                "tags:string[]",
                "date:string",
                "image:object(src:image)",
                "seo:object(title:string index:boolean)",
                "links:unsupported",
                "Weight:number",
                "mixed:unsupported",
                "gaps:unsupported"
            ]
        );
        // Without a value, the guess stands.
        let empty = fields_in(&fields, &map(json!({ "title": "", "date": null })));
        assert_eq!(empty, fields);
    }

    #[test]
    fn a_rule_stays_one() {
        let rule = Field {
            name: "title".into(),
            kind: "string".into(),
            ..Field::default()
        };
        let shown = fields_in(
            std::slice::from_ref(&rule),
            &map(json!({ "title": ["a"], "more": 1 })),
        );
        assert_eq!(shown[0], rule);
        assert_eq!(summary(&shown[1..]), ["more:number"]);
    }

    #[test]
    fn says_which_values_entries_have() {
        let all = usage(&[
            json!({ "tags": ["b", "a", " "], "layout": "post", "draft": true }),
            json!({ "tags": "a", "layout": "post" }),
        ]);
        assert_eq!(all.used_values("tags"), ["a", "b"]);
        assert_eq!(all.used_values("missing"), [""; 0]);
    }

    #[test]
    fn a_framework_knows_fields_in_others() {
        let all = usage(&[
            json!({ "taxonomies": { "tags": ["b", "a"], "odd": 1 } }),
            json!({ "taxonomies": { "tags": ["a"] } }),
        ]);
        let text = |name: &str| Field {
            name: name.into(),
            kind: "string".into(),
            ..Field::default()
        };
        let known = |name: &str| match name {
            "taxonomies" => Some(Field {
                kind: "object".into(),
                fields: Some(vec![text("tags"), text("authors")]),
                ..Field::default()
            }),
            "taxonomies.tags" => {
                let mut tags = text("tags");
                tags.list = Some(ListOption::Enabled(true));
                tags.options.suggestions = Some(all.used_values(name));
                Some(tags)
            }
            _ => None,
        };
        let fields = all.fields(&known);
        assert_eq!(
            summary(&fields),
            ["taxonomies:object(tags:string[] odd:number authors:string)"]
        );
        let tags = &fields[0].fields.as_ref().unwrap()[0];
        let suggested = tags.options.suggestions.as_deref();
        assert_eq!(suggested, Some(&["a".to_string(), "b".to_string()][..]));
    }

    #[test]
    fn samples_entries_from_all_over() {
        let first = NaiveDate::from_ymd_opt(2000, 1, 1).unwrap();
        let undated = |_: &usize| None;
        for count in [301, 600, 1000, 1200, 7000] {
            // In no order of time.
            let day =
                |at: &usize| first.checked_add_days(chrono::Days::new((at * 7919 % count) as u64));
            let many: Vec<usize> = (0..count).collect();
            for (sampled, evenly) in [(sample(&many, day), 200), (sample(&many, undated), 300)] {
                assert_eq!(sampled.len(), 300);
                assert!(sampled.is_sorted());
                // None of what alternates is missed, or nearly.
                for every in [2, 3, 4, 7, 12] {
                    for rest in 0..every {
                        let found = sampled.iter().filter(|at| **at % every == rest).count();
                        assert!(found * every * 2 > evenly, "{found} of {every} in {count}");
                    }
                }
                // Nor any stretch of them.
                let gap = sampled.windows(2).map(|pair| pair[1] - pair[0]).max();
                assert!(
                    gap.unwrap() <= count.div_ceil(200) * 2,
                    "{gap:?} in {count}"
                );
            }
            let newest = many.iter().filter(|at| *at * 7919 % count >= count - 100);
            let sampled = sample(&many, day);
            assert!(
                newest.clone().count() == 100 && newest.clone().all(|at| sampled.contains(&at))
            );
            assert_eq!(sample(&many, day), sampled);
        }
        assert_eq!(sample(&[1, 2, 3], undated), [&1, &2, &3]);
    }

    #[test]
    fn entries_have_their_day_in_their_path_or_their_fields() {
        let day = |path: &str, source: &str| {
            let found = day_of(path, || FrontMatter::read(source).map(Arc::new));
            found.map(|day| day.to_string())
        };
        let dated = "---\ntitle: 2020-01-01\nPubDate: 2021-02-03T10:00:00Z\n---\n";
        assert_eq!(day("a/2024-1-5-b.md", dated).as_deref(), Some("2024-01-05"));
        assert_eq!(day("a/2024/12/b.md", dated).as_deref(), Some("2024-12-01"));
        assert_eq!(
            day("a/v2024-13-05.md", dated).as_deref(),
            Some("2021-02-03")
        );
        assert_eq!(day("a/b.md", "---\ntitle: A\n---\n"), None);
        assert_eq!(day("a/b.md", ""), None);
    }
}
