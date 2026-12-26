//! Ports of `packages/core/test/frontmatter-scalars.test.ts` and the
//! frontmatter half of `astro-date-fields.test.ts`, plus whole-file checks
//! against npm `yaml` recorded by scripts/golden/yaml.mjs.

use posto_core::document::EditableDoc;
use posto_core::frontmatter::{
    parse_file, scalar_frontmatter, serialize_file, DocumentFormat, FrontMatter, FrontmatterError,
    FrontmatterFormat, ParsedFile, SetOptions,
};
use posto_core::project::schemas::json_schema::schema_fields;
use posto_core::schema::plain_date_field;
use posto_core::PathSegment;
use serde_json::{json, Value};

const FIXTURE: &str = include_str!("../../../packages/core/test/fixtures/frontmatter-scalars.md");

fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

#[test]
fn scalar_frontmatter_normalizes_the_shared_fixture() {
    let expected = pairs(&[
        ("title", "A: colon"),
        ("slug", "hello:world"),
        ("leading_zero", "01"),
        ("integer", "12"),
        ("decimal", "1.5"),
        ("hexadecimal", "31"),
        ("hexadecimal_uppercase", "0X1F"),
        ("octal", "15"),
        ("octal_uppercase", "0O17"),
        ("enabled", "true"),
        ("disabled", "false"),
        ("legacy_boolean", "yes"),
        ("plain_with_comment", "visible"),
    ]);
    assert_eq!(scalar_frontmatter(FIXTURE), Some(expected));
}

#[test]
fn scalar_frontmatter_is_none_for_absent_or_invalid_frontmatter() {
    assert_eq!(scalar_frontmatter("# body only"), None);
    assert_eq!(scalar_frontmatter("---\nbroken: [\n---\n"), None);
}

const ISO_DATE_PATTERN: &str = r"^(?:\d{4}-(?:0[1-9]|1[0-2])-(?:0[1-9]|[12]\d|3[01]))$";

fn date_frontmatter(schema: Value, value: &str) -> String {
    let field = schema_fields(&schema.to_string(), false)
        .expect("schema parses")
        .remove(0);
    let mut doc = EditableDoc::empty(DocumentFormat::Yaml);
    let options = SetOptions {
        date_field: plain_date_field(Some(&field)),
    };
    doc.set(
        &[PathSegment::Key("publish_date".into())],
        &json!(value),
        options,
    );
    doc.source().trim().to_string()
}

fn object(properties: Value) -> Value {
    let required: Vec<String> = properties.as_object().unwrap().keys().cloned().collect();
    json!({ "type": "object", "properties": properties, "required": required })
}

#[test]
fn real_dates_are_written_plain() {
    let schema = object(json!({ "publish_date": { "type": "string", "format": "date-time" } }));
    assert_eq!(
        date_frontmatter(schema, "2026-08-06"),
        "publish_date: 2026-08-06"
    );
}

#[test]
fn string_dates_keep_their_quotes() {
    let schema = object(json!({
        "publish_date": { "type": "string", "format": "date", "pattern": ISO_DATE_PATTERN }
    }));
    assert_eq!(
        date_frontmatter(schema, "2026-08-06"),
        "publish_date: \"2026-08-06\""
    );
}

#[test]
fn iso_datetimes_keep_their_quotes() {
    let schema = object(json!({
        "publish_date": { "type": "string", "format": "date-time", "pattern": "^\\d{4}-" }
    }));
    assert_eq!(
        date_frontmatter(schema, "2026-08-06T10:30:00Z"),
        "publish_date: \"2026-08-06T10:30:00Z\""
    );
}

fn golden() -> Value {
    serde_json::from_str(include_str!("golden/yaml.json")).expect("golden/yaml.json parses")
}

#[test]
fn files_match_the_typescript() {
    let golden = golden();
    for case in golden["files"].as_array().unwrap() {
        let content = case["content"].as_str().unwrap();
        let parsed = parse_file(content);
        assert_eq!(
            parsed.had_frontmatter,
            case["had_frontmatter"].as_bool().unwrap(),
            "{content:?}"
        );
        assert_eq!(parsed.body, case["body"].as_str().unwrap(), "{content:?}");
        assert_eq!(
            parsed.error.is_some(),
            !case["error"].is_null(),
            "{content:?}"
        );
        if parsed.error.is_none() {
            assert_eq!(parsed.doc.to_value(), case["value"], "{content:?}");
        }
        let expected_scalars = case["scalars"].as_object().map(|map| {
            map.iter()
                .map(|(k, v)| (k.clone(), v.as_str().unwrap().to_string()))
                .collect::<Vec<_>>()
        });
        assert_eq!(scalar_frontmatter(content), expected_scalars, "{content:?}");

        // A no-op save keeps the file byte for byte. The TypeScript instead
        // re-formats (`01` becomes `1`, `[a, b]` becomes `[ a, b ]`), writes
        // LF fences in a CRLF file, drops a comment-only block and ends the
        // closing fence's line.
        assert_eq!(serialize_file(&parsed), content, "{content:?}");
        let npm_kept_bytes = case["serialized"].as_str() == Some(content);

        if let Some(expected) = case["edited_title"].as_str() {
            let mut edited = parse_file(content);
            edited.doc.set(
                &[PathSegment::Key("title".into())],
                &json!("Edited"),
                SetOptions::default(),
            );
            let actual = serialize_file(&edited);
            let reread = |text: &str| parse_file(text).doc.to_value();
            assert_eq!(reread(&actual), reread(expected), "{content:?}");
            if npm_kept_bytes {
                assert_eq!(actual, expected, "{content:?}");
            }
        }
    }
}

#[test]
fn editing_one_line_of_crlf_frontmatter_keeps_its_line_ending() {
    let mut parsed = parse_file("---\r\nhero: x\r\n---\r\nBody\r\n");
    let path = [PathSegment::Key("hero".to_string())];
    parsed.doc.set(&path, &json!("y"), SetOptions::default());
    assert_eq!(
        serialize_file(&parsed),
        "---\r\nhero: \"y\"\r\n---\r\nBody\r\n"
    );
}

/// Sets a top-level or nested value and returns the whole file.
fn edited(content: &str, path: &[&str], value: Value) -> String {
    let mut parsed = parse_file(content);
    assert_eq!(parsed.error, None, "{content:?}");
    let path: Vec<PathSegment> = path
        .iter()
        .map(|part| match part.parse::<usize>() {
            Ok(index) => index.into(),
            Err(_) => (*part).into(),
        })
        .collect();
    parsed.doc.set(&path, &value, SetOptions::default());
    assert_eq!(parsed.doc.get(&path), Some(value), "{content:?}");
    serialize_file(&parsed)
}

const HUGO: &str = "+++\n# The post\ntitle = 'Hello' # shown\ndate = 2024-02-01T10:00:00+02:00\nday = 2024-02-01\ndraft = false\nweight = 1_000\nparams.color = \"red\"\ntags = [\n  \"a\", # first\n  \"b\",\n]\nparams.size = 2\ninline = { x = 1, y = 'z' }\n\n# Search engines\n[seo]\ndescription = \"\"\"\nTwo\nlines\"\"\"\n\n[[gallery]]\nsrc = \"one.png\"\n[gallery.meta]\nalt = \"One\"\n\n# The second\n[[gallery]]\nsrc = \"two.png\"\n+++\n\nBody\n";

#[test]
fn untouched_files_are_written_back_byte_for_byte() {
    let files = [
        HUGO,
        &HUGO.replace('\n', "\r\n"),
        "",
        "Body",
        "\u{feff}Body\n",
        "\u{feff}---\ntitle: x\n---\nBody\n",
        "\u{feff}+++\r\ntitle = 'x'\r\n+++\r\nBody\r\n",
        "\n\n---\ntitle: x\n---\nBody\n",
        "---  \ntitle: x\n--- \t\nBody\n",
        "---\n\n---\nBody\n",
        "---\n---",
        "---\ntitle: x\n\n\n---",
        "---\ntitle: x\n...\nBody\n",
        "---\r\ntitle: x\n---\nmixed\r\n",
        "+++\n+++\n",
        "+++\ntitle = 'x'\n+++",
        "{\n  \"title\": \"x\",\n  \"big\": 12345678901234567890\n}\n\nBody\n",
        "{\"title\":\"x\"}",
        "{}\nBody",
        "---json\n{ \"title\": \"x\" }\n---\nBody\n",
        "--- json\n{ \"title\": \"x\" }\n---\nBody\n",
        "---yaml\ntitle: x\n---\nBody\n",
        "---toml\ntitle = 'x'\n---\nBody\n",
        // Kept, but not editable.
        "---js\n{ title: \"x\" }\n---\nBody\n",
        "--- not a rule\ntitle: x\n---\nBody\n",
        ";;;\n\"title\": \"x\"\n;;;\nBody\n",
        "---\ntitle: x\n",
        "+++\ntitle = 'x'\n",
        "+++\ntitle = \n+++\nBody\n",
        "{ \"title\": }\n\nBody\n",
        "{ \"title\": 1 } and text\nBody\n",
        "---\n- a list\n---\nBody",
        // Not frontmatter.
        "----\nBody\n---\n",
        "{{ template }}\n---\nBody\n",
        "{% tag %}\n",
        "{\"text\"}\n",
        "\n---\nA quote between rules\n---\n",
    ];
    for content in files {
        assert_eq!(serialize_file(&parse_file(content)), content, "{content:?}");
    }
}

#[test]
fn the_closing_fence_is_alone_on_its_line() {
    let content = "---\nsummary: wait---\nafter: 1\ntext: |\n  a\n  ---\n  b\n---\nBody\n";
    let parsed = parse_file(content);
    assert_eq!(parsed.error, None);
    assert_eq!(parsed.body, "Body\n");
    assert_eq!(
        parsed.doc.to_value(),
        json!({ "summary": "wait---", "after": 1, "text": "a\n---\nb\n" })
    );
    assert_eq!(
        edited(content, &["after"], json!(2)),
        content.replace("after: 1", "after: 2")
    );
}

#[test]
fn unreadable_blocks_say_why_and_are_never_rewritten() {
    let cases = [
        (
            "---js\nconst title = 1;\n---\nBody\n",
            "Posto can't read ---js frontmatter",
        ),
        ("---\ntitle: x\n", "The frontmatter's --- is never closed"),
        (
            "+++\ntitle = 'x'\n\nBody\n",
            "The frontmatter's +++ is never closed",
        ),
        ("---\n- a\n---\n", "The frontmatter isn't a list of fields"),
        (";;;\n\"a\": 1\n;;;\n", "Posto can't read ;;; frontmatter"),
    ];
    for (content, message) in cases {
        let mut parsed = parse_file(content);
        assert_eq!(parsed.error.as_ref().unwrap().to_string(), message);
        parsed
            .doc
            .set(&["title".into()], &json!("New"), SetOptions::default());
        assert_eq!(serialize_file(&parsed), content);
        assert_eq!(scalar_frontmatter(content), None);
    }
    let broken = |content| match parse_file(content).error {
        Some(FrontmatterError::Syntax { format, .. }) => format,
        other => panic!("{content:?}: {other:?}"),
    };
    assert_eq!(broken("---\na: [\n---\n"), DocumentFormat::Yaml);
    assert_eq!(broken("+++\na = \n+++\n"), DocumentFormat::Toml);
    assert_eq!(broken("{ \"a\": }\n"), DocumentFormat::Json);
    assert_eq!(broken("---json\n{ a: 1 }\n---\n"), DocumentFormat::Json);
}

#[test]
fn toml_edits_change_only_their_own_text() {
    let cases: &[(&[&str], Value, &str, &str)] = &[
        (&["title"], json!("It's"), "'Hello' #", "\"It's\" #"),
        (&["draft"], json!(true), "draft = false", "draft = true"),
        (&["params", "size"], json!(3), "size = 2", "size = 3"),
        (&["inline", "x"], json!(5), "x = 1", "x = 5"),
        (&["inline", "w"], json!(5), "'z' }", "'z', w = 5 }"),
        (&["tags", "1"], json!("c"), "\"b\",", "\"c\","),
        (
            &["gallery", "1", "src"],
            json!("three.png"),
            "two.png",
            "three.png",
        ),
        (
            &["gallery", "0", "meta", "alt"],
            json!("1"),
            "\"One\"",
            "\"1\"",
        ),
        (
            &["params", "weight"],
            json!("x"),
            "params.size = 2\n",
            "params.size = 2\nparams.weight = \"x\"\n",
        ),
        (
            &["subtitle"],
            json!("x"),
            "'z' }\n",
            "'z' }\nsubtitle = \"x\"\n",
        ),
        (
            &["seo", "title"],
            json!("x"),
            "lines\"\"\"\n",
            "lines\"\"\"\ntitle = \"x\"\n",
        ),
    ];
    for (path, value, from, to) in cases {
        for newline in ["\n", "\r\n"] {
            let lines = |text: &str| text.replace('\n', newline);
            assert_eq!(
                edited(&lines(HUGO), path, value.clone()),
                lines(&HUGO.replacen(from, to, 1)),
                "{path:?}"
            );
        }
    }
}

#[test]
fn toml_dates_stay_dates() {
    let set = |content: &str, path: &str, value: &str, date_field| {
        let mut parsed = parse_file(content);
        parsed
            .doc
            .set(&[path.into()], &json!(value), SetOptions { date_field });
        serialize_file(&parsed)
    };
    let line = |line: &str| format!("+++\n{line}\n+++\n");
    assert_eq!(
        set(&line("d = 2024-02-01"), "d", "2025-01-02", false),
        line("d = 2025-01-02")
    );
    assert_eq!(
        set(
            &line("d = 2024-02-01 10:00:00"),
            "d",
            "2025-01-02 11:30:00",
            false
        ),
        line("d = 2025-01-02 11:30:00")
    );
    // Quoted ones stay text, even where the schema has a date.
    assert_eq!(
        set(&line("d = '2024-02-01'"), "d", "2025-01-02", true),
        line("d = \"2025-01-02\"")
    );
    assert_eq!(
        set("+++\n+++\n", "d", "2025-01-02", true),
        line("d = 2025-01-02")
    );
    assert_eq!(
        set("+++\n+++\n", "d", "2025-01-02", false),
        line("d = \"2025-01-02\"")
    );
    // Most parsers want the seconds.
    assert_eq!(
        set("+++\n+++\n", "d", "2025-01-02T10:30+02:00", true),
        line("d = 2025-01-02T10:30:00+02:00")
    );
    assert_eq!(set("+++\n+++\n", "d", "soon", true), line("d = \"soon\""));
}

#[test]
fn yaml_dates_keep_their_quoting() {
    let set = |line: &str, value: &str, date_field| {
        let mut parsed = parse_file(&format!("---\n{line}\n---\n"));
        parsed
            .doc
            .set(&["d".into()], &json!(value), SetOptions { date_field });
        parsed.doc.source().trim_end().to_string()
    };
    assert_eq!(
        set("d: 2024-02-01 10:00:00", "2025-01-02 10:00:00", false),
        "d: 2025-01-02 10:00:00"
    );
    assert_eq!(
        set(
            "d: 2024-02-01 10:00:00 +0200",
            "2025-01-02 10:00:00 +0200",
            false
        ),
        "d: 2025-01-02 10:00:00 +0200"
    );
    assert_eq!(set("d: 2024-02-01", "2025-01-02", false), "d: 2025-01-02");
    assert_eq!(
        set("d: '2024-02-01'", "2025-01-02", true),
        "d: \"2025-01-02\""
    );
    assert_eq!(set("d: 2024-02-01", "next week", false), "d: \"next week\"");
    assert_eq!(set("e: 1", "2025-01-02", false), "e: 1\nd: \"2025-01-02\"");
}

#[test]
fn toml_tables_can_be_added_moved_and_removed() {
    let mut parsed = parse_file(HUGO);
    let gallery = ["gallery".into()];
    parsed.doc.push(
        &gallery,
        &json!({ "src": "3.png", "meta": { "alt": "Three" } }),
    );
    assert_eq!(
        serialize_file(&parsed),
        HUGO.replace(
            "src = \"two.png\"\n",
            "src = \"two.png\"\n\n[[gallery]]\nsrc = \"3.png\"\n\n[gallery.meta]\nalt = \"Three\"\n"
        )
    );
    parsed.doc.remove_item(&gallery, 2);
    assert_eq!(serialize_file(&parsed), HUGO);

    parsed.doc.move_item(&gallery, 0, 1);
    let one = "[[gallery]]\nsrc = \"one.png\"\n[gallery.meta]\nalt = \"One\"\n";
    let two = "# The second\n[[gallery]]\nsrc = \"two.png\"\n";
    assert_eq!(
        serialize_file(&parsed),
        HUGO.replace(&format!("{one}\n{two}"), &format!("{two}\n{one}"))
    );
    parsed.doc.move_item(&gallery, 1, 0);
    assert_eq!(serialize_file(&parsed), HUGO);

    parsed.doc.remove_item(&gallery, 0);
    assert_eq!(
        serialize_file(&parsed),
        HUGO.replace(&format!("{one}\n"), "")
    );
    parsed.doc.remove_item(&gallery, 0);
    assert_eq!(parsed.doc.get(&gallery), Some(json!([])));
    parsed.doc.push(&gallery, &json!({ "src": "new.png" }));
    assert!(serialize_file(&parsed).contains("\n[[gallery]]\nsrc = \"new.png\"\n+++"));
    parsed.doc.delete(&["seo".into()]);
    parsed.doc.delete(&["params".into()]);
    let left = serialize_file(&parsed);
    assert!(!left.contains("seo") && !left.contains("params"), "{left}");
    assert!(left.contains("\"a\", # first\n"), "{left}");
}

#[test]
fn list_edits_keep_comments_with_their_items() {
    let mut parsed = parse_file(HUGO);
    let tags = ["tags".into()];
    parsed.doc.push(&tags, &json!("c"));
    assert_eq!(
        serialize_file(&parsed),
        HUGO.replace("  \"b\",\n", "  \"b\",\n  \"c\",\n")
    );
    parsed.doc.move_item(&tags, 0, 2);
    assert_eq!(
        serialize_file(&parsed),
        HUGO.replace(
            "  \"a\", # first\n  \"b\",\n",
            "  \"b\",\n  \"c\",\n  \"a\", # first\n"
        )
    );
    parsed.doc.remove_item(&tags, 1);
    assert_eq!(parsed.doc.get(&tags), Some(json!(["b", "a"])));
}

#[test]
fn json_edits_keep_order_formatting_and_digits() {
    let content = "{\n    \"10\": 1.50,\n    \"title\" : \"x\",\n    \"id\": 12345678901234567890,\n    \"tags\": [\"a\", \"b\"],\n    \"seo\": {}\n}\n\nBody\n";
    assert_eq!(
        edited(content, &["title"], json!("y")),
        content.replace("\"x\"", "\"y\"")
    );
    assert_eq!(
        edited(content, &["tags", "2"], json!("c")),
        content.replace("\"b\"]", "\"b\", \"c\"]")
    );
    assert_eq!(
        edited(content, &["seo", "alt"], json!(["é"])),
        content.replace(
            "{}",
            "{\n        \"alt\": [\n            \"é\"\n        ]\n    }"
        )
    );
    assert_eq!(
        edited("{\"a\":1}\nBody", &["b"], json!({ "c": [1, 2] })),
        "{\"a\":1, \"b\":{\"c\": [1, 2]}}\nBody"
    );
    let fenced = "---json\r\n{\r\n  \"a\": 1\r\n}\r\n---\r\nBody";
    assert_eq!(
        edited(fenced, &["b"], json!(2)),
        fenced.replace("1\r\n", "1,\r\n  \"b\": 2\r\n")
    );
}

#[test]
fn new_blocks_go_above_the_body_in_each_format() {
    let write = |format, body: &str| {
        let mut file = ParsedFile::with_format(format, body);
        file.doc
            .set(&["title".into()], &json!("Hi"), SetOptions::default());
        let text = serialize_file(&file);
        assert_eq!(FrontmatterFormat::of_opening(&text), Some(format));
        assert_eq!(parse_file(&text).body, body);
        text
    };
    assert_eq!(
        write(FrontmatterFormat::Yaml, "B\n"),
        "---\ntitle: \"Hi\"\n---\nB\n"
    );
    assert_eq!(
        write(FrontmatterFormat::Toml, "B\n"),
        "+++\ntitle = \"Hi\"\n+++\nB\n"
    );
    assert_eq!(
        write(FrontmatterFormat::Json, "B\n"),
        "{\n  \"title\": \"Hi\"\n}\nB\n"
    );
    assert_eq!(
        write(FrontmatterFormat::FencedJson, ""),
        "---json\n{\n  \"title\": \"Hi\"\n}\n---\n"
    );
    // In the body's line endings, below its byte order mark.
    assert_eq!(
        edited("\u{feff}Body\r\n", &["title"], json!("Hi")),
        "\u{feff}---\r\ntitle: \"Hi\"\r\n---\r\nBody\r\n"
    );
}

#[test]
fn bodies_that_start_with_a_rule_dont_become_frontmatter() {
    let mut parsed = parse_file("Text\n");
    parsed.body = "---\n\nText\n\n---\n".into();
    let content = serialize_file(&parsed);
    assert_eq!(parse_file(&content).body, parsed.body);
    assert_eq!(parse_file(&content).error, None);
}

#[test]
fn a_body_added_after_an_unended_fence_starts_on_its_own_line() {
    let mut parsed = parse_file("---\r\ntitle: x\r\n---");
    parsed.body = "Body".into();
    assert_eq!(serialize_file(&parsed), "---\r\ntitle: x\r\n---\r\nBody");
}

#[test]
fn scalars_read_the_same_from_every_format() {
    let expected = pairs(&[
        ("title", "Hi"),
        ("n", "2"),
        ("on", "true"),
        ("d", "2024-02-01"),
    ]);
    for content in [
        "---\ntitle: Hi\nn: 2\non: true\nd: 2024-02-01\nl: [1]\n---\n",
        "+++\ntitle = 'Hi'\nn = 2\non = true\nd = 2024-02-01\nl = [1]\n+++\n",
        "{\"title\": \"Hi\", \"n\": 2, \"on\": true, \"d\": \"2024-02-01\", \"l\": [1]}\n",
    ] {
        assert_eq!(scalar_frontmatter(content), Some(expected.clone()));
    }
}

/// Eleventy evaluates an object in `---js`. One that's written as JSON means
/// the same to both, so it can be edited.
#[test]
fn javascript_front_matter_is_only_edited_where_it_is_json() {
    let source = "---js\r\n{\r\n  \"title\": \"A\",\r\n  \"n\": 1.50\r\n}\r\n---\r\nBody";
    let mut parsed = parse_file(source);
    assert_eq!(parsed.error, None);
    assert_eq!(serialize_file(&parsed), source);
    let title = ["title".into()];
    parsed.doc.set(&title, &json!("B"), SetOptions::default());
    let changed = source.replace("\"A\"", "\"B\"");
    assert_eq!(serialize_file(&parsed), changed);

    for code in [
        "{ title: \"x\" }",
        "{ \"title\": \"x\", }",
        "{ \"title\": \"x\" } // note",
        "{ \"__proto__\": { \"title\": \"x\" } }",
        "const title = \"x\";",
        "[1]",
        "",
    ] {
        let source = format!("---javascript\n{code}\n---\nBody\n");
        let mut parsed = parse_file(&source);
        let error = parsed.error.clone().expect(code);
        assert!(error.summary().contains("JavaScript"), "{code}");
        parsed.doc.set(&title, &json!("B"), SetOptions::default());
        parsed.body = "New\n".into();
        let expected = source.replace("Body", "New");
        assert_eq!(serialize_file(&parsed), expected, "{code}");
    }
}

/// Lists and addresses go by what front matter says, also where it can't be
/// edited.
#[test]
fn javascript_front_matter_is_read_as_far_as_it_is_plain() {
    let read = |code: &str| {
        let source = format!("---js\n{code}\n---\nBody\n");
        let found = FrontMatter::read(&source).unwrap();
        (json!(found.values), found.unread)
    };
    let object = "{\n  // The page\n  title: 'It\\'s', tags: ['a',], permalink: false,\n}";
    let values = json!({ "title": "It's", "tags": ["a"], "permalink": false });
    assert_eq!(read(object), (values, false));
    for code in ["{ title: name() }", "const title = 'x';", "{ title: "] {
        assert_eq!(read(code), (json!({}), true), "{code}");
    }
    let broken = FrontMatter::read("---\na: [\n---\n").unwrap();
    assert!(broken.unread);
    assert_eq!(
        scalar_frontmatter("---js\n{ title: 'One' }\n---\n"),
        Some(vec![("title".into(), "One".into())])
    );
}
