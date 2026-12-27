//! Checks parse and serialize against what the TypeScript editor does, as
//! recorded by `scripts/golden/richtext-{md,mdx}.test.ts`.

use posto_richtext::document::{LoadedBody, ManagedImports};
use posto_richtext::markdown::{
    clear_component_raw, ensure_trailing_paragraph, round_trip, serialize, sync_slots, BodySyntax,
    ComponentSchemas, SlotSchema,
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

/// Records the TypeScript editor damages. This port saves them as they were,
/// which is what's checked instead.
const KEPT: &[&str] = &[
    // Addresses in the text were written twice, as `[a](a)`.
    "autolink-bare-url",
    "autolink-bare-www",
    "autolink-bare-email",
    "autolink-bare-trailing-punct",
    "autolink-bare-in-parens",
    // Two images with nothing between them became one.
    "image-two-adjacent",
    // A linked image lost its link.
    "image-linked",
    // Tables disappeared.
    "table-basic",
    "table-aligned",
    "table-no-outer-pipes",
    "table-with-marks",
    "table-escaped-pipe",
    "table-header-only",
    "table-between-paras",
    // So did comments.
    "html-comment",
    "html-comment-multiline",
    "html-comment-inline",
    "html-comment-between-paras",
    "html-comment-unclosed",
    "mdx-html-comment",
    // What's nested under a number was indented too little.
    "ordered-nested",
    "ordered-nested-bullets",
    // Tasks lost their checkbox.
    "task-unchecked",
    "task-checked",
    "task-mixed",
    "task-nested",
    "task-ordered",
    // Footnotes and entities were escaped.
    "doc-footnote-syntax",
    "entity-copy",
    "entity-decimal",
    "entity-hex",
    "entity-nbsp",
    "entity-mixed",
    // Escapes were dropped, which made headings and lists of text.
    "atx-escaped-hash",
    "special-hash-space-escaped",
    "special-ordered-escaped",
    "special-ordered-paren-escaped",
    "special-dash-escaped",
    "special-plus-escaped",
    "special-equals-line",
    // A tag or brace after a paragraph's first letter broke it in two.
    "code-inline-with-html",
    "sub-sup-html",
    "raw-intraword-lbrace",
    // Lists from 0 started at 1.
    "ordered-start-0",
    // Items that start with something other than text broke the schema.
    "bullet-with-heading",
    "bullet-with-image",
    "image-in-list",
    "html-in-list-item",
    "mdx-component-in-list",
    // Code with a fence in it ended at that one, and so did code with a
    // backtick in it.
    "code-inline-double-backticks",
    "code-inline-padded",
    "code-inline-only-spaces",
    "fence-four-backticks",
    // HTML that isn't a whole element lost its tags, or was escaped.
    "html-unclosed-div",
    "html-unclosed-open",
    "html-close-only",
    "html-cdata",
    "html-inline-unclosed",
    "html-inline-close-only",
    "html-processing-instruction",
    "html-declaration",
    "html-indented",
    "mdx-component-props-unparseable",
    "mdx-component-unclosed",
    "mdx-component-mismatched-close",
    "mdx-component-close-only",
    // Characters that mean nothing where they are were escaped.
    "atx-trailing-hash-escaped",
    "intraword-underscore",
    "intraword-underscore-em-attempt",
    "em-unclosed",
    "strong-unclosed",
    "em-trailing-space-inside",
    "code-inline-unclosed",
    "task-empty",
    "task-no-space",
    "link-title-with-quote",
    "link-angle-destination",
    "link-ref-undefined",
    "link-nested-brackets",
    "image-angle-destination",
    "entity-invalid",
    "entity-bare-amp",
    "raw-mid-amp",
    "raw-start-amp",
    "raw-end-amp",
    "raw-intraword-amp",
    "raw-mid-star",
    "raw-end-star",
    "raw-intraword-star",
    "raw-mid-gt",
    "raw-end-gt",
    "raw-intraword-gt",
    "raw-mid-lbracket",
    "raw-start-lbracket",
    "raw-end-lbracket",
    "raw-intraword-lbracket",
    "raw-mid-backslash",
    "raw-start-backslash",
    "raw-intraword-backslash",
    "raw-mid-rbracket",
    "raw-start-rbracket",
    "raw-end-rbracket",
    "raw-intraword-rbracket",
    "raw-mid-underscore",
    "raw-start-underscore",
    "raw-end-underscore",
    "raw-intraword-underscore",
    "raw-mid-backtick",
    "raw-start-backtick",
    "raw-end-backtick",
    "raw-intraword-backtick",
    "raw-mid-tilde",
    "raw-start-tilde",
    "raw-end-tilde",
    "raw-intraword-tilde",
    "special-star-pair",
    "special-brackets",
    "special-brackets-paren",
    "special-backtick-single",
    "special-emphasis-chars-in-word",
];

/// Records that break in two in TypeScript for the same reason, but come out
/// escaped differently from how they went in.
///
/// `fence-indented` is code here, where TypeScript flattens it into text.
/// `task-checked-upper` and `task-loose` keep their checkboxes, written as `x`
/// and without the blank line. `special-amp-entity-like` has one entity and one
/// that lacks its `;`.
/// `ordered-with-code` is indented properly here, without the blank line it
/// had before the code.
const INTENTIONAL: &[&str] = &[
    // Lists beside each other became one.
    "bullet-mixed-markers",
    "bullet-changing-marker-splits",
    // Space at the start of a paragraph isn't part of it.
    "paragraph-leading-spaces",
    "image-leading-spaces",
    "mdx-component-inline-start",
    // Components and HTML can be up to three spaces in.
    "mdx-component-leading-indent",
    // An image between blocks is a block itself.
    "image-ref",
    "image-ref-collapsed",
    "image-ref-shortcut",
    "image-alt-with-brackets",
    // Only an underlined heading can have several lines.
    "setext-multiline",
    "raw-intraword-lt",
    "fence-indented",
    "ordered-with-code",
    "task-checked-upper",
    "task-loose",
    "special-amp-entity-like",
];

/// The same for records that differ only in MDX, where braces are code:
/// TypeScript drops the backslash before one, and takes the expression a
/// paragraph starts with for a block.
const KEPT_IN_MDX: &[&str] = &[
    "escape-lbrace",
    "escape-rbrace",
    "special-braces",
    "mdx-braces-escaped",
];

/// The same for what's special in MDX.
const KEPT_IN_MARKDOWN: &[&str] = &[
    "autolink-angle",
    "autolink-angle-email",
    "special-braces",
    "html-lt-not-tag",
    "html-lt-number",
    "raw-mid-lt",
    "raw-start-lt",
    "raw-end-lt",
    "mdx-import-default-and-named",
    "mdx-import-multiline",
    "mdx-import-namespace",
    "mdx-export-multiline",
    "mdx-export-function",
    "mdx-expression-block-multiline",
    "mdx-expression-comment",
    "mdx-expression-jsx-map",
    "mdx-doc-resume",
];

/// Records with other changes, or with escapes that weren't needed to begin
/// with. This port leaves escapes out, and the result reads the same.
const UNESCAPED: &[&str] = &[
    "em-spaces-inside",
    "link-ref-definition-only",
    "entity-amp",
    "entity-lt-gt",
    "entity-in-link",
    "escape-amp",
    "escape-star",
    "escape-lt",
    "escape-gt",
    "escape-lbracket",
    "escape-backslash",
    "escape-rbracket",
    "escape-underscore",
    "escape-backtick",
    "escape-tilde",
    "escape-backslash-non-punct",
    "escape-double-backslash",
    "special-underscore-words",
    "special-tilde-pair",
    "mdx-component-fragment",
    "html-lt-not-tag",
    "html-lt-number",
    "escape-all-punctuation",
];

/// Has `\{` among escapes that aren't needed.
const INTENTIONAL_IN_MDX: &[&str] = &[
    // MDX has no `<https://example.com>`.
    "autolink-angle",
    "autolink-angle-email",
    // Space at the start of a paragraph isn't part of it.
    "mdx-export-multiline",
    "escape-all-punctuation",
    // TypeScript keeps one of the line breaks as it was.
    "mdx-import-crlf",
];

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
        options: &BodySyntax,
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
        let options = &BodySyntax::for_path(&format!("a.{mode}"));
        let name = record["name"].as_str().unwrap_or("?");
        if INTENTIONAL.contains(&name) || options.is_mdx() && INTENTIONAL_IN_MDX.contains(&name) {
            continue;
        }
        let input = record["input"].as_str().unwrap_or("");
        let kept_here = match options.is_mdx() {
            true => KEPT_IN_MDX,
            false => KEPT_IN_MARKDOWN,
        };
        if UNESCAPED.contains(&name) {
            let ours = round_trip(input, options).output;
            let theirs = record["afterTransaction"]["markdown"].as_str();
            let theirs = theirs.or(record["markdown"].as_str()).unwrap_or("");
            let doc = |markdown| {
                let doc = LoadedBody::load(markdown, options).doc;
                serde_json::to_value(doc.as_ref()).expect("doc JSON")
            };
            checker.expect(name, "unescaped", &doc(&ours), &doc(theirs));
            assert!(ours.len() <= theirs.len(), "{name}: {ours}");
            continue;
        }
        if KEPT.contains(&name) || kept_here.contains(&name) {
            let report = round_trip(input, options);
            checker.expect(
                name,
                "kept",
                &Value::from(report.output.trim_end()),
                &Value::from(input),
            );
            checker.expect(
                name,
                "reasons",
                &serde_json::json!(report.reasons),
                &serde_json::json!([]),
            );
            continue;
        }
        let loaded = LoadedBody::load(input, options);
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
        let imports = &mut ManagedImports::new(&statements, &loaded.body, options);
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
#[ignore = "needs a file in POSTO_SITE_GOLDEN"]
fn site_copy() {
    let Ok(path) = std::env::var("POSTO_SITE_GOLDEN") else {
        return;
    };
    let records = read_records(&path);
    let mut unchanged = 0;
    let mut lossy = Vec::new();
    for record in &records {
        let mode = record["mode"].as_str().unwrap_or("md");
        let options = &BodySyntax::for_path(&format!("a.{mode}"));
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
