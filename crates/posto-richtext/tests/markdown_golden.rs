//! Checks parse and serialize against what the TypeScript editor does, as
//! recorded by `scripts/golden/richtext-{md,mdx}.test.ts`.

use posto_richtext::document::{LoadedBody, ManagedImports};
use posto_richtext::markdown::{
    clear_component_raw, ensure_trailing_paragraph, round_trip, serialize, sync_slots,
    ComponentSchemas, MarkdownOptions, SlotSchema,
};
use posto_richtext::model::{check, Node};
use serde_json::Value;
use std::fmt::Write as _;
use std::sync::Arc;

/// Records whose later snapshots come from something this port doesn't
/// model. In `mdx-component-in-quote` the card's React node view rerenders
/// inside jsdom and ProseMirror's DOM observer reparses the quote, lifting
/// the card out of it; no transaction or plugin asks for that.
const VIEW_ARTIFACTS: &[(&str, &str)] = &[("mdx", "mdx-component-in-quote")];

/// Records this port reads differently on purpose. TypeScript takes two images
/// with nothing between them for one image whose path runs through both;
/// `images_side_by_side_stay_separate` covers what happens here.
const INTENTIONAL: &[&str] = &["image-two-adjacent"];

fn read_records(path: &str) -> Vec<Value> {
    let text = std::fs::read_to_string(path).expect("golden file");
    serde_json::from_str(&text).expect("golden JSON")
}

fn schemas(value: &Value) -> ComponentSchemas {
    value
        .as_object()
        .map(|map| {
            map.iter()
                .map(|(name, schema)| {
                    let slots = schema["slots"]
                        .as_array()
                        .map(|s| {
                            s.iter()
                                .filter_map(|v| v.as_str().map(String::from))
                                .collect()
                        })
                        .unwrap_or_default();
                    let has_default_slot = schema["hasDefaultSlot"].as_bool().unwrap_or(false);
                    (
                        name.clone(),
                        SlotSchema {
                            slots,
                            has_default_slot,
                        },
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

struct Checker {
    failures: Vec<String>,
    checks: usize,
}

impl Checker {
    fn expect(&mut self, name: &str, what: &str, actual: &Value, expected: &Value) {
        self.checks += 1;
        if actual != expected {
            let mut message = format!("{name}: {what}\n");
            let _ = writeln!(message, "  expected: {}", expected);
            let _ = writeln!(message, "  actual:   {}", actual);
            self.failures.push(message);
        }
    }

    fn snapshot(
        &mut self,
        name: &str,
        what: &str,
        doc: &Arc<Node>,
        imports: &mut ManagedImports,
        options: MarkdownOptions,
        expected: &Value,
    ) {
        let json = serde_json::to_value(doc.as_ref()).expect("doc JSON");
        self.expect(name, &format!("{what} doc"), &json, &expected["doc"]);
        let markdown = serialize(doc, options);
        self.expect(
            name,
            &format!("{what} markdown"),
            &Value::from(markdown.as_str()),
            &expected["markdown"],
        );
        let composed = imports.compose(&markdown);
        self.expect(
            name,
            &format!("{what} composed"),
            &Value::from(composed),
            &expected["composed"],
        );
    }
}

fn run(label: &str, records: &[Value]) {
    let mut checker = Checker {
        failures: Vec::new(),
        checks: 0,
    };
    for record in records {
        let mode = record["mode"].as_str().unwrap_or("md");
        let options = MarkdownOptions { mdx: mode == "mdx" };
        let name = record["name"].as_str().unwrap_or("?");
        if INTENTIONAL.contains(&name) {
            continue;
        }
        let input = record["input"].as_str().unwrap_or("");
        let mut loaded = LoadedBody::load(input, options);
        checker.expect(
            name,
            "body",
            &Value::from(loaded.body.as_str()),
            &record["body"],
        );
        let statements: Vec<String> = loaded
            .imports
            .list()
            .iter()
            .map(|imp| imp.statement.clone())
            .collect();
        checker.expect(
            name,
            "imports",
            &serde_json::json!(statements),
            &record["imports"],
        );

        let doc = loaded.doc.clone();
        let json = serde_json::to_value(doc.as_ref()).expect("doc JSON");
        checker.expect(name, "doc", &json, &record["doc"]);
        let markdown = serialize(&doc, options);
        checker.expect(
            name,
            "markdown",
            &Value::from(markdown.as_str()),
            &record["markdown"],
        );
        let mut fresh = ManagedImports::new(&statements, &loaded.body, options);
        checker.expect(
            name,
            "composed",
            &Value::from(fresh.compose(&markdown)),
            &record["composed"],
        );
        checker.expect(
            name,
            "checkError",
            &Value::from(check(&doc).is_err()),
            &Value::from(record.get("checkError").is_some()),
        );

        let phase = record.get("errorPhase").and_then(Value::as_str);
        if phase == Some("transaction") || VIEW_ARTIFACTS.contains(&(mode, name)) {
            // TipTap throws inserting the trailing paragraph into an invalid
            // document; nothing after that is recorded.
            continue;
        }
        let imports = &mut loaded.imports;
        let mut current = ensure_trailing_paragraph(&doc);
        if let Some(expected) = record.get("afterTransaction") {
            checker.snapshot(
                name,
                "afterTransaction",
                &current,
                imports,
                options,
                expected,
            );
        }
        if let (Some(expected), Some(schema)) = (record.get("afterSchemas"), record.get("schemas"))
        {
            current = sync_slots(&current, &schemas(schema));
            checker.snapshot(name, "afterSchemas", &current, imports, options, expected);
        }
        if let Some(expected) = record.get("afterRawCleared") {
            current = clear_component_raw(&current);
            checker.snapshot(
                name,
                "afterRawCleared",
                &current,
                imports,
                options,
                expected,
            );
        }
    }
    let failed_cases: std::collections::BTreeSet<&str> = checker
        .failures
        .iter()
        .filter_map(|f| f.split(": ").next())
        .collect();
    eprintln!(
        "{label}: {} records, {} checks, {} failed checks in {} records",
        records.len(),
        checker.checks,
        checker.failures.len(),
        failed_cases.len()
    );
    if let Ok(dump) = std::env::var("GOLDEN_DUMP") {
        let _ = std::fs::write(format!("{dump}-{label}.txt"), checker.failures.join("\n"));
    }
    assert!(
        checker.failures.is_empty(),
        "{}",
        checker
            .failures
            .iter()
            .take(15)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}

fn fixture(mode: &str) -> Vec<Value> {
    read_records(&format!(
        "{}/tests/golden/markdown-{mode}.json",
        env!("CARGO_MANIFEST_DIR")
    ))
}

#[test]
fn markdown_mode() {
    run("md", &fixture("md"));
}

#[test]
fn mdx_mode() {
    run("mdx", &fixture("mdx"));
}

/// A site check from `richtext-site*.test.ts` (outside the repo, since it
/// holds a real site's content): `POSTO_SITE_GOLDEN=/path/site-golden.json`.
/// Also prints how many bodies save unchanged and how many lose content.
#[test]
fn site_copy() {
    let Ok(path) = std::env::var("POSTO_SITE_GOLDEN") else {
        return;
    };
    let records = read_records(&path);
    let mut unchanged = 0;
    let mut lossy = Vec::new();
    for record in &records {
        let mode = record["mode"].as_str().unwrap_or("md");
        let options = MarkdownOptions { mdx: mode == "mdx" };
        let body = record["body"].as_str().unwrap_or("");
        let report = round_trip(body, options);
        if report.unchanged {
            unchanged += 1;
        }
        if report.loses_content {
            lossy.push(format!(
                "{}: {}",
                record["name"].as_str().unwrap_or("?"),
                report.reasons.join("; ")
            ));
        }
    }
    eprintln!(
        "site: {} bodies, {unchanged} save unchanged (ignoring trailing white space), {} lose content",
        records.len(),
        lossy.len()
    );
    for line in &lossy {
        eprintln!("  {line}");
    }
    run("site", &records);
}
