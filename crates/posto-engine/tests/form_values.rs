//! What the form writes for each kind of field, and what happens to a value
//! that can't be saved.

use posto_core::frontmatter::{parse_file, serialize_file, FrontmatterFormat, ParsedFile};
use posto_core::project::detect::ProjectType;
use posto_core::schema::filename::generate_filename;
use posto_core::{Collection, Field, FileEntry, FileGroup, PathSegment, SiteConfig};
use posto_engine::form::{Control, FieldRow, Form, FormContext};
use posto_engine::new_file::build_new_file;
use serde_json::{json, Map, Value};

const FILE: &str = "/site/posts/a.md";
const FORMATS: [FrontmatterFormat; 3] = [
    FrontmatterFormat::Yaml,
    FrontmatterFormat::Toml,
    FrontmatterFormat::Json,
];

fn collection(fields: Value) -> Collection {
    serde_json::from_value(json!({
        "name": "posts", "type": "collection", "path": "posts", "fields": fields
    }))
    .unwrap()
}

/// One field of each kind: required, optional, and with limits.
fn posts() -> Collection {
    collection(json!([
        {"name": "title", "type": "string", "required": true},
        {"name": "intro", "type": "string", "required": true, "options": {"minlength": 3}},
        {"name": "count", "type": "number", "required": true, "options": {"integer": true}},
        {"name": "note", "type": "string"},
        {"name": "price", "type": "number", "options": {"min": 0, "exclusiveMin": true}},
        {"name": "size", "type": "select", "options": {"values": [1, 2, "auto"]}},
        {"name": "day", "type": "date"},
        {"name": "at", "type": "date", "options": {"time": true, "quoted": true}},
        {"name": "subtitle", "type": "string", "options": {"emptyAsNull": true}},
        {"name": "rank", "type": "number", "options": {"emptyAsNull": true}},
        {"name": "tags", "type": "string", "list": true, "required": true},
        {"name": "days", "type": "date", "list": true},
        {"name": "scores", "type": "number", "list": {"min": 1}},
        {"name": "theme", "type": "string", "options": {"buildDefault": "dark"}},
        {"name": "status", "type": "select", "options": {"values": ["a", "b"], "buildDefault": "b"}},
        {"name": "topics", "type": "string", "list": true, "options": {"buildDefault": ["x"]}},
        {"name": "seo", "type": "object", "fields": [
            {"name": "title", "type": "string", "required": true},
            {"name": "weight", "type": "number", "required": true},
            {"name": "hidden", "type": "boolean"}
        ]},
        {"name": "links", "type": "object", "list": true, "fields": [
            {"name": "label", "type": "string", "required": true},
            {"name": "weight", "type": "number"},
            {"name": "blank", "type": "boolean"},
            {"name": "date", "type": "date"}
        ]}
    ]))
}

fn valid() -> Value {
    json!({"title": "T", "intro": "Intro", "count": 1, "subtitle": "S", "rank": 1, "tags": ["a", "b"]})
}

fn file(format: FrontmatterFormat, values: &Value, body: &str) -> String {
    let mut file = ParsedFile::with_format(format, body);
    for (key, value) in values.as_object().unwrap() {
        file.doc
            .set(&[key.as_str().into()], value, Default::default());
    }
    serialize_file(&file)
}

fn form(format: FrontmatterFormat, values: &Value) -> Form {
    Form::frontmatter(FILE, &file(format, values, "Body\n"), Some(posts()))
}

/// What the file says, read back from its text.
fn saved(form: &Form) -> Value {
    let parsed = parse_file(&form.content());
    assert_eq!(parsed.error, None, "{}", form.content());
    parsed.doc.to_value()
}

fn path(text: &str) -> Vec<PathSegment> {
    text.split('.')
        .map(|part| match part.parse::<usize>() {
            Ok(index) => index.into(),
            Err(_) => part.into(),
        })
        .collect()
}

fn rows(form: &Form) -> Vec<FieldRow> {
    form.rows(&FormContext {
        config: &SiteConfig::default(),
        root: "/site",
        groups: &[],
        project: &ProjectType::Generic.into(),
        developer_mode: false,
        choices: None,
    })
}

fn row(form: &Form, name: &str) -> FieldRow {
    let mut rows = rows(form).into_iter();
    rows.find(|row| row.name == name).unwrap()
}

/// The texts of a list's rows.
fn items(form: &Form, name: &str) -> Vec<String> {
    let Control::List(list) = row(form, name).control else {
        panic!("{name} is a list")
    };
    let text = |row: Box<FieldRow>| match row.control {
        Control::Text { value, .. } => value,
        Control::Number { text, .. } => text,
        Control::Date { value, .. } => value,
        other => panic!("{other:?}"),
    };
    let items = list.items.into_iter();
    items.map(|item| text(item.row.unwrap())).collect()
}

fn unsaved(form: &Form) -> Vec<(String, String)> {
    let unsaved = form.unsaved().into_iter();
    unsaved.map(|field| (field.label, field.error)).collect()
}

fn with(mut values: Value, changes: Value) -> Value {
    for (key, value) in changes.as_object().unwrap() {
        values[key] = value.clone();
    }
    values
}

#[test]
fn an_untouched_field_is_never_written() {
    for format in FORMATS {
        let mut form = form(format, &valid());
        form.set_text(&path("note"), "n");
        form.edit_body("New\n");
        assert_eq!(saved(&form), with(valid(), json!({"note": "n"})));
        form.list_append(&path("links"));
        // Only what the item has to have.
        let links = json!([{"label": ""}]);
        assert_eq!(saved(&form)["links"], links, "{format:?}");
        form.set_bool(&path("links.0.blank"), true);
        let links = json!([{"label": "", "blank": true}]);
        assert_eq!(saved(&form)["links"], links, "{format:?}");
        assert!(form.is_valid(), "{:?}", form.errors());
    }
}

#[test]
fn an_empty_text_or_list_is_a_value() {
    for format in FORMATS {
        let values = with(valid(), json!({"title": "", "tags": []}));
        let mut form = form(format, &values);
        assert!(form.is_valid(), "{:?}", form.errors());
        let title = row(&form, "title");
        assert_eq!(title.error, None);
        assert_eq!(title.hint.as_deref(), Some("title is empty"));
        assert_eq!(row(&form, "note").hint, None);
        let change = form.edit_body("New\n").unwrap();
        assert!(change.content.ends_with("New\n"));
    }
}

#[test]
fn clearing_leaves_what_the_schema_takes() {
    for format in FORMATS {
        let toml = format == FrontmatterFormat::Toml;
        let values = with(valid(), json!({"note": "n", "price": 2}));
        let mut form = form(format, &values);
        for name in ["note", "subtitle", "title"] {
            form.set_text(&path(name), "");
        }
        form.set_number(&path("price"), None);
        form.set_number(&path("rank"), None);
        let mut expected = with(
            valid(),
            json!({"title": "", "subtitle": null, "rank": null}),
        );
        if toml {
            // It has no null: text can be empty, but a number can't.
            expected = with(expected, json!({"subtitle": "", "rank": 1}));
            assert_eq!(unsaved(&form), [("rank".into(), "rank is required".into())]);
        } else {
            assert_eq!(unsaved(&form), []);
        }
        assert_eq!(saved(&form), expected, "{format:?}");
    }
}

#[test]
fn a_required_value_that_cant_be_empty_stays_in_the_file() {
    for format in FORMATS {
        let mut form = form(format, &valid());
        form.set_number(&path("count"), None);
        form.set_text(&path("intro"), "");
        assert_eq!(saved(&form), valid());
        assert_eq!(
            unsaved(&form),
            [
                ("count".into(), "count is required".into()),
                ("intro".into(), "intro is required".into())
            ]
        );
        let count = row(&form, "count");
        assert!(count.unsaved);
        assert!(matches!(count.control, Control::Number { value: None, .. }));
        form.set_number(&path("count"), Some(3.0));
        form.set_text(&path("intro"), "Again");
        assert!(form.unsaved().is_empty() && form.is_valid());
        assert_eq!(
            saved(&form),
            with(valid(), json!({"count": 3, "intro": "Again"}))
        );
    }
}

#[test]
fn a_rejected_value_is_kept_in_the_form_and_out_of_the_file() {
    for format in FORMATS {
        let mut form = form(format, &valid());
        form.set_number(&path("price"), Some(0.0));
        form.set_number(&path("count"), Some(1.5));
        assert_eq!(saved(&form), valid());
        assert_eq!(
            unsaved(&form),
            [
                ("count".into(), "Must be a whole number".into()),
                ("price".into(), "Must be more than 0".into())
            ]
        );
        // The rest is saved all the same.
        form.set_text(&path("title"), "New");
        let change = form.edit_body("New\n").unwrap();
        assert!(change.content.ends_with("New\n"));
        let expected = with(valid(), json!({"title": "New"}));
        assert_eq!(saved(&form), expected);
        // The file being saved and read back doesn't take the typing away.
        form.sync(&change.content);
        form.sync(&change.content.replace("New\n", "Outside\n"));
        assert_eq!(form.body(), Some("Outside\n"));
        assert_eq!(form.value(&path("price")), Some(json!(0)));
        form.set_number(&path("price"), Some(0.5));
        form.set_number(&path("count"), Some(2.0));
        let expected = with(expected, json!({"price": 0.5, "count": 2}));
        assert_eq!(saved(&form), expected);
        assert!(form.is_valid());
    }
}

#[test]
fn a_problem_the_file_already_had_is_shown_and_blocks_nothing() {
    for format in FORMATS {
        let mut values = with(valid(), json!({"price": -5, "size": "1", "scores": []}));
        values.as_object_mut().unwrap().remove("intro");
        let mut form = form(format, &values);
        let errors: Vec<_> = form
            .errors()
            .iter()
            .map(|(key, _)| key.to_string())
            .collect();
        assert_eq!(errors, ["intro", "price", "size", "scores"]);
        assert!(rows(&form).iter().all(|row| !row.unsaved));
        form.set_text(&path("title"), "New");
        assert_eq!(saved(&form), with(values, json!({"title": "New"})));
        assert!(form.unsaved().is_empty());
    }
}

#[test]
fn an_item_without_a_value_isnt_in_the_file() {
    for format in FORMATS {
        let mut form = form(format, &valid());
        let at = path("tags");
        form.list_append(&at);
        form.list_append(&at);
        assert_eq!(items(&form, "tags"), ["a", "b", "", ""]);
        assert_eq!(saved(&form), valid());
        assert!(form.unsaved().is_empty());
        form.set_text(&path("tags.3"), "d");
        assert_eq!(saved(&form)["tags"], json!(["a", "b", "d"]));
        // It goes where it is in the list, whatever moved around it.
        form.list_move(&at, 2, 0);
        assert_eq!(items(&form, "tags"), ["", "a", "b", "d"]);
        form.list_move(&at, 3, 1);
        assert_eq!(items(&form, "tags"), ["", "d", "a", "b"]);
        form.set_text(&path("tags.2"), "A");
        form.list_remove(&at, 3);
        form.set_text(&path("tags.0"), "z");
        assert_eq!(items(&form, "tags"), ["z", "d", "A"]);
        assert_eq!(saved(&form)["tags"], json!(["z", "d", "A"]));
        // Cleared, it keeps its row to type in again.
        form.set_text(&path("tags.1"), "");
        assert_eq!(items(&form, "tags"), ["z", "", "A"]);
        assert_eq!(saved(&form)["tags"], json!(["z", "A"]));
        form.set_text(&path("tags.1"), "D");
        assert_eq!(saved(&form)["tags"], json!(["z", "D", "A"]));
        form.set_text(&path("tags.1"), "");
        form.list_remove(&at, 1);
        assert_eq!(items(&form, "tags"), ["z", "A"]);
    }
}

#[test]
fn new_items_of_other_kinds_wait_for_their_value() {
    for format in FORMATS {
        let mut form = form(format, &valid());
        form.list_append(&path("days"));
        form.list_append(&path("scores"));
        assert_eq!(saved(&form), valid());
        form.set_date(&path("days.0"), "2025-01-02");
        form.set_number(&path("scores.0"), Some(4.0));
        let expected = with(valid(), json!({"days": ["2025-01-02"], "scores": [4]}));
        assert_eq!(saved(&form), expected);
        let date = match format {
            FrontmatterFormat::Yaml => "\n  - 2025-01-02\n",
            FrontmatterFormat::Toml => "days = [2025-01-02]",
            _ => "\"2025-01-02\"",
        };
        assert!(form.content().contains(date), "{}", form.content());
    }
}

#[test]
fn values_keep_their_kind() {
    for format in FORMATS {
        let mut form = form(format, &valid());
        form.set_choice(&path("size"), Some("2"));
        assert_eq!(saved(&form)["size"], json!(2));
        form.set_choice(&path("size"), Some("auto"));
        form.set_number(&path("count"), Some(7.0));
        form.set_date(&path("at"), "2025-01-02T10:30:00");
        let saved = saved(&form);
        assert_eq!(saved["size"], json!("auto"));
        assert_eq!(saved["count"], json!(7));
        assert_eq!(saved["at"], json!("2025-01-02T10:30:00Z"));
        form.set_choice(&path("size"), None);
        assert!(self::saved(&form).get("size").is_none());
    }
}

#[test]
fn an_optional_object_comes_and_goes_as_a_whole() {
    for format in FORMATS {
        let mut form = form(format, &valid());
        form.set_bool(&path("seo.hidden"), true);
        // Its required text is there; the number is for the user to give.
        assert_eq!(saved(&form)["seo"], json!({"title": "", "hidden": true}));
        assert_eq!(form.errors().get("seo.weight"), Some("weight is required"));
        form.edit(&path("seo.hidden"), None);
        assert_eq!(saved(&form), valid());
        assert!(form.is_valid());

        form.set_text(&path("seo.title"), "S");
        form.set_number(&path("seo.weight"), Some(1.0));
        form.set_number(&path("seo.weight"), None);
        assert_eq!(saved(&form)["seo"], json!({"title": "S", "weight": 1}));
        assert!(row(&form, "seo").error.is_none());
        assert_eq!(unsaved(&form).len(), 1);
        form.set_number(&path("seo.weight"), Some(1.0));
        form.set_text(&path("seo.title"), "");
        // With nothing else in it, clearing the last value is enough.
        form.set_number(&path("seo.weight"), None);
        assert_eq!(saved(&form), valid());
        assert!(form.is_valid() && form.unsaved().is_empty());
        // Clearing what isn't there does nothing.
        form.set_text(&path("seo.title"), "");
        assert_eq!(saved(&form), valid());
    }
}

#[test]
fn build_defaults_are_shown_until_theyre_changed() {
    for format in FORMATS {
        let mut form = form(format, &valid());
        assert_eq!(row(&form, "theme").placeholder.as_deref(), Some("dark"));
        assert!(matches!(
            row(&form, "status").control,
            Control::Select { value: Some(value), .. } if value == "b"
        ));
        assert_eq!(items(&form, "topics"), ["x"]);
        form.list_append(&path("topics"));
        assert_eq!(items(&form, "topics"), ["x", ""]);
        assert_eq!(saved(&form), valid());
        form.set_text(&path("topics.1"), "y");
        assert_eq!(saved(&form), with(valid(), json!({"topics": ["x", "y"]})));
    }
}

#[test]
fn a_schema_change_saves_what_it_now_takes() {
    let mut form = form(FrontmatterFormat::Yaml, &valid());
    form.set_number(&path("price"), Some(-1.0));
    form.set_number(&path("count"), Some(1.5));
    assert_eq!(form.retry_unsaved(), None);
    let mut looser = posts();
    looser.fields[4].options = Default::default();
    form.set_entry(Some(looser));
    let change = form.retry_unsaved().unwrap();
    assert!(change.content.contains("price: -1\n"), "{}", change.content);
    assert_eq!(unsaved(&form).len(), 1);
}

#[test]
fn an_outside_change_to_a_list_drops_what_was_held_in_it() {
    let mut form = form(FrontmatterFormat::Yaml, &valid());
    form.list_append(&path("tags"));
    form.set_number(&path("price"), Some(-1.0));
    form.sync(&form.content().replace("Body", "Outside"));
    assert_eq!(items(&form, "tags"), ["a", "b", ""]);
    form.sync(&form.content().replace("- \"a\"\n", ""));
    assert_eq!(items(&form, "tags"), ["b"]);
    assert_eq!(unsaved(&form).len(), 1);
}

#[test]
fn a_value_with_no_place_in_the_file_is_refused() {
    let entry = collection(
        json!([{"name": "a", "type": "object", "fields": [{"name": "b", "type": "string"}]}]),
    );
    let content = "+++\na = 1\n+++\n";
    let mut form = Form::frontmatter(FILE, content, Some(entry));
    assert_eq!(form.set_text(&path("a.b"), "x"), None);
    assert_eq!(form.content(), content);
    assert!(form.needs_raw());
}

#[test]
fn a_librarys_entry_saves_what_it_can() {
    let fields: Vec<Field> = posts().fields;
    let values: Map<String, Value> = valid().as_object().unwrap().clone();
    let mut form = Form::record("/site/a.yaml", fields, &values);
    form.set_text(&path("title"), "New");
    form.set_number(&path("price"), Some(-1.0));
    form.list_append(&path("tags"));
    let expected = with(valid(), json!({"title": "New"}));
    assert_eq!(Value::Object(form.draft_values()), expected);
    assert_eq!(unsaved(&form).len(), 1);
    // The values come back once they're saved.
    form.set_values(form.draft_values());
    assert_eq!(items(&form, "tags"), ["a", "b", ""]);
    assert_eq!(unsaved(&form).len(), 1);
}

#[test]
fn new_files_start_with_values_of_the_right_kind() {
    let group = FileGroup {
        path: "/site/posts".into(),
        files: vec![FileEntry::default()],
        ..FileGroup::default()
    };
    let created = |fields: Value, format| {
        let config = SiteConfig {
            content: vec![collection(fields)],
            ..SiteConfig::default()
        };
        let site = posto_engine::new_file::NewFileSite {
            root: "/site",
            config: &config,
            project: &ProjectType::Astro.into(),
            io: &posto_backend::NativeIo,
        };
        let file = build_new_file(site, &group, format).expect("built");
        (file.path, parse_file(&file.content).doc.to_value())
    };
    // The day in the filename, wherever this runs.
    let today = generate_filename("{year}-{month}-{day}", &posts(), &Map::new(), None);
    for format in FORMATS {
        for (kind, start) in [
            ("boolean", Some(json!(false))),
            ("number", None),
            ("select", None),
            ("image", None),
            ("reference", None),
            ("date", Some(json!(today))),
        ] {
            let field = json!([{"name": "first", "type": kind, "required": true}]);
            let (path, values) = created(field, format);
            let expected = start.map_or(json!({}), |start| json!({"first": start}));
            assert_eq!(values, expected, "{kind}");
            assert!(!path.contains("-.md"), "{path}");
        }
        let (_, values) = created(
            json!([
                {"name": "draft", "type": "boolean", "options": {"buildDefault": true}},
                {"name": "name", "type": "string", "required": true},
                {"name": "description", "type": "string", "required": true},
                {"name": "code", "type": "string", "required": true, "options": {"minlength": 2}},
                {"name": "tags", "type": "string", "list": true, "required": true},
                {"name": "layout", "type": "string", "default": "post"},
                {"name": "kind", "type": "select", "required": true, "options": {"values": ["post"]}},
                {"name": "seo", "type": "object", "required": true, "fields": [
                    {"name": "title", "type": "string", "required": true},
                    {"name": "note", "type": "string"}
                ]},
                {"name": "note", "type": "string"}
            ]),
            format,
        );
        assert_eq!(
            values,
            json!({
                "name": "Untitled", "description": "", "tags": [], "layout": "post",
                "kind": "post", "seo": {"title": ""}
            }),
            "{format:?}"
        );
    }
}

/// `z.any()`, which has no control but has to be there.
#[test]
fn a_required_value_of_any_kind_is_null_where_the_format_has_it() {
    let extra = json!({"name": "extra", "type": "unsupported", "options": {"emptyAsNull": true}});
    let entry = collection(json!([
        {"name": "title", "type": "string"},
        extra,
        {"name": "rows", "type": "object", "list": true, "fields": [extra]}
    ]));
    for format in FORMATS {
        let content = file(format, &json!({"title": "T"}), "Body\n");
        let mut form = Form::frontmatter(FILE, &content, Some(entry.clone()));
        form.list_append(&path("rows"));
        let expected = match format {
            FrontmatterFormat::Toml => json!({"title": "T", "rows": [{}]}),
            _ => json!({"title": "T", "extra": null, "rows": [{"extra": null}]}),
        };
        assert_eq!(saved(&form), expected, "{format:?}");
    }
}

struct Lcg(u64);

impl Lcg {
    fn next(&mut self, below: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        (self.0 >> 33) as usize % below
    }
}

/// Random edits to a list of objects that have lists of their own, against a
/// plain model of it where `None` is an item without a value: the form shows
/// all of it, and the file has the rest.
#[test]
fn whatever_happens_to_a_list_the_file_has_the_items_with_values() {
    let entry = || {
        collection(
            json!([{"name": "rows", "type": "object", "list": true, "fields": [
                {"name": "nums", "type": "number", "list": true, "options": {"min": 0}}
            ]}]),
        )
    };
    for seed in 0..150 {
        let mut rng = Lcg(seed);
        let format = FORMATS[rng.next(3)];
        let content = file(format, &json!({"title": "T"}), "Body\n");
        let mut form = Form::frontmatter(FILE, &content, Some(entry()));
        let mut model: Vec<Vec<Option<i64>>> = Vec::new();
        for step in 0..60 {
            let row = rng.next(model.len().max(1));
            let nums = path(&format!("rows.{row}.nums"));
            let len = model.get(row).map_or(0, Vec::len);
            let index = rng.next(len.max(1));
            let to = rng.next(len.max(1));
            let item = path(&format!("rows.{row}.nums.{index}"));
            match rng.next(9) {
                0 => {
                    form.list_append(&path("rows"));
                    model.push(Vec::new());
                }
                1 if model.len() > 1 => {
                    let to = rng.next(model.len());
                    form.list_move(&path("rows"), row, to);
                    let moved = model.remove(row);
                    model.insert(to, moved);
                }
                2 if model.len() > 3 => {
                    form.list_remove(&path("rows"), row);
                    model.remove(row);
                }
                3 | 4 if !model.is_empty() => {
                    form.list_append(&nums);
                    model[row].push(None);
                }
                5 if len > 0 => {
                    let value = rng.next(100) as i64;
                    form.set_number(&item, Some(value as f64));
                    model[row][index] = Some(value);
                }
                6 if len > 0 => {
                    form.set_number(&item, None);
                    model[row][index] = None;
                }
                7 if len > 0 => {
                    form.list_move(&nums, index, to);
                    let moved = model[row].remove(index);
                    model[row].insert(to, moved);
                }
                8 if len > 2 => {
                    form.list_remove(&nums, index);
                    model[row].remove(index);
                }
                _ => {}
            }
            let context = format!("seed {seed}, step {step}, {format:?}:\n{}", form.content());
            let shown = form.value(&path("rows"));
            let nums = |row: &Value| row["nums"].as_array().cloned().unwrap_or_default();
            let rows = |value: Option<&Value>| -> Vec<Vec<Value>> {
                let rows = value.and_then(Value::as_array).into_iter().flatten();
                rows.map(nums).collect()
            };
            assert_eq!(json!(rows(shown.as_ref())), json!(model), "{context}");
            let filled: Vec<Vec<i64>> = model
                .iter()
                .map(|row| row.iter().flatten().copied().collect())
                .collect();
            let saved = saved(&form);
            assert_eq!(json!(rows(saved.get("rows"))), json!(filled), "{context}");
            assert!(form.unsaved().is_empty(), "{context}");
        }
    }
}

/// `z.union([z.string(), z.number()])` and others like it.
#[test]
fn a_value_keeps_its_kind_until_the_text_is_another() {
    let fields = json!([
        {"name": "either", "type": "string", "options": {"types": ["string", "number"]}},
        {"name": "size", "type": "string", "options": {"types": ["number", "boolean"], "min": 1}},
        {"name": "width", "type": "string", "options": {"types": ["string", "number"]},
         "pattern": {"regex": "^(?:auto)$", "message": "Must be a number or auto"}},
        {"name": "all", "type": "string", "list": true,
         "options": {"types": ["string", "number", "boolean"]}}
    ]);
    for format in FORMATS {
        let values = json!({"either": 5, "size": 2, "width": "auto", "all": [1, "1", true]});
        let content = file(format, &values, "Body\n");
        let mut form = Form::frontmatter(FILE, &content, Some(collection(fields.clone())));
        let mut typed = |at: &str, steps: &[&str]| {
            for step in steps {
                if let Some(change) = form.set_text(&path(at), step) {
                    form.sync(&change.content);
                }
            }
            (saved(&form), unsaved(&form).len())
        };
        // A number on the way to another one isn't text.
        let (now, _) = typed("either", &["5.", "5.2"]);
        assert_eq!(now["either"], json!(5.2), "{format:?}");
        assert_eq!(typed("either", &["", "6"]).0["either"], json!(6));
        assert_eq!(typed("either", &["6 km"]).0["either"], json!("6 km"));
        // Another field in between: it's text now, and stays that.
        typed("size", &["3"]);
        assert_eq!(typed("either", &["7"]).0["either"], json!("7"));

        assert_eq!(typed("size", &["true"]).0["size"], json!(true));
        let (now, held) = typed("size", &["wide"]);
        assert_eq!((now["size"].clone(), held), (json!(true), 1));
        // A number that's too low isn't something else instead.
        let (now, held) = typed("size", &["12", "0"]);
        assert_eq!((now["size"].clone(), held), (json!(12), 1));
        assert_eq!(typed("size", &["1"]).1, 0);

        assert_eq!(typed("width", &["80"]).0["width"], json!(80));
        assert_eq!(typed("width", &["auto"]).0["width"], json!("auto"));

        let (now, _) = typed("all.0", &["2"]);
        assert_eq!(now["all"], json!([2, "1", true]));
        assert_eq!(typed("all.1", &["2"]).0["all"], json!([2, "2", true]));
        assert_eq!(typed("all.2", &["false"]).0["all"], json!([2, "2", false]));
    }
}
