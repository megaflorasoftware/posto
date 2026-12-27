//! Runs a corpus of real YAML through the document: parse (compared with
//! npm `yaml`), a no-op save (which must keep every byte), and a few edits
//! per document (which must never fall back to a rewrite and must read back
//! right).
//!
//! The corpus is a JSON list of `{ path, yaml, value, error }` recorded from
//! npm `yaml` over files that aren't in the repo (a site copy, the
//! yaml-test-suite), so this test is ignored by default:
//!
//!   YAML_CORPUS=/path/to/corpus.json cargo test -p posto-core --test yaml_corpus -- --ignored

use posto_core::yaml::{StringStyle, YamlDoc};
use posto_core::PathSegment;
use serde_json::{json, Value};

fn key(name: &str) -> Vec<PathSegment> {
    vec![PathSegment::Key(name.to_string())]
}

#[derive(Default)]
struct Report {
    failures: Vec<String>,
    /// Edits that wrote the document out whole: safe, but they lose the
    /// user's formatting, so only the yaml-test-suite's oddities may.
    fallbacks: Vec<String>,
}

fn check_edit(
    report: &mut Report,
    label: &str,
    source: &str,
    edit: impl FnOnce(&mut YamlDoc),
    expected: impl FnOnce(&mut Value),
) {
    let mut doc = YamlDoc::parse(source);
    let mut model = doc.to_value();
    edit(&mut doc);
    expected(&mut model);
    let mut model = posto_core::yaml::js_value(&model);
    if doc.fallback_count() > 0 {
        report
            .fallbacks
            .push(format!("{label}: fell back to a rewrite"));
    }
    // With aliases a plain-JSON model can't say what's right (an alias
    // follows its anchor's new value), so then the document only has to
    // read back as it says it is.
    if has_alias(source) {
        model = doc.to_value();
    } else if doc.to_value() != model {
        report
            .failures
            .push(format!("{label}: value {} != {}", doc.to_value(), model));
    }
    let reread = YamlDoc::parse(&doc.to_yaml());
    if reread.error().is_some()
        || (reread.to_value() != model && !model.as_object().is_some_and(|m| m.is_empty()))
    {
        report.failures.push(format!(
            "{label}: reads back as {:?} / {}\n{}",
            reread.error(),
            reread.to_value(),
            doc.to_yaml()
        ));
    }
}

/// Rough, but only ever too eager: `*name` after a space, `-`, `[`, `{` or `,`.
fn has_alias(source: &str) -> bool {
    source.match_indices('*').any(|(at, _)| {
        at == 0
            || matches!(
                source.as_bytes()[at - 1],
                b' ' | b'\t' | b'\n' | b'[' | b'{' | b',' | b'-' | b':'
            )
    })
}

#[test]
#[ignore = "needs a file in YAML_CORPUS"]
fn corpus() {
    let Ok(path) = std::env::var("YAML_CORPUS") else {
        eprintln!("YAML_CORPUS is not set");
        return;
    };
    let corpus: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let mut failures = Vec::new();
    let mut suite_notes = Vec::new();
    let mut edits = 0;
    for entry in &corpus {
        let name = entry["path"].as_str().unwrap();
        let source = entry["yaml"].as_str().unwrap();
        let suite = name.starts_with("yts:");
        let doc = YamlDoc::parse(source);
        let notes = if suite {
            &mut suite_notes
        } else {
            &mut failures
        };
        match (&entry["error"], doc.error()) {
            (Value::Null, Some(error)) => {
                notes.push(format!("{name}: npm reads it, we fail: {error}\n{source}"));
                continue;
            }
            (Value::String(npm), None) => {
                notes.push(format!(
                    "{name}: npm fails ({}), we read {}",
                    npm.lines().next().unwrap_or(""),
                    doc.to_value()
                ));
                continue;
            }
            (Value::String(_), Some(_)) => continue,
            (Value::Null, None) => {}
            _ => unreachable!(),
        }
        if doc.to_value() != entry["value"] {
            notes.push(format!(
                "{name}: value {} != npm {}",
                doc.to_value(),
                entry["value"]
            ));
        }
        let mut expected_text = source.to_string();
        if !expected_text.is_empty() && !expected_text.ends_with('\n') {
            expected_text.push('\n');
        }
        if !source.trim().is_empty() && doc.to_yaml() != expected_text {
            failures.push(format!("{name}: no-op save changed the text"));
        }
        // Edits always run, the suite included: they must never corrupt.
        let mut report = Report::default();
        let value = doc.to_value();
        match &value {
            Value::Object(map) => {
                for (name_key, item) in map {
                    let label = format!("{name} [{name_key}]");
                    let p = key(name_key);
                    check_edit(
                        &mut report,
                        &format!("{label} set"),
                        source,
                        |d| d.set(&p, &json!("edited value"), StringStyle::DoubleQuoted),
                        |m| {
                            m[name_key] = json!("edited value");
                        },
                    );
                    check_edit(
                        &mut report,
                        &format!("{label} set map"),
                        source,
                        |d| d.set(&p, &json!({ "a": [1, "two"] }), StringStyle::DoubleQuoted),
                        |m| {
                            m[name_key] = json!({ "a": [1, "two"] });
                        },
                    );
                    check_edit(
                        &mut report,
                        &format!("{label} delete"),
                        source,
                        |d| d.delete(&p),
                        |m| {
                            m.as_object_mut().unwrap().shift_remove(name_key);
                        },
                    );
                    if let Value::Array(items) = item {
                        let len = items.len();
                        check_edit(
                            &mut report,
                            &format!("{label} push"),
                            source,
                            |d| d.push(&p, &json!("pushed"), StringStyle::DoubleQuoted),
                            |m| {
                                m[name_key].as_array_mut().unwrap().push(json!("pushed"));
                            },
                        );
                        if len > 1 {
                            check_edit(
                                &mut report,
                                &format!("{label} move"),
                                source,
                                |d| d.move_item(&p, 0, len - 1),
                                |m| {
                                    let list = m[name_key].as_array_mut().unwrap();
                                    let first = list.remove(0);
                                    list.push(first);
                                },
                            );
                        }
                        if len > 0 {
                            check_edit(
                                &mut report,
                                &format!("{label} remove"),
                                source,
                                |d| d.remove_item(&p, 0),
                                |m| {
                                    m[name_key].as_array_mut().unwrap().remove(0);
                                },
                            );
                        }
                    }
                    if let Value::Object(inner) = item {
                        let mut child = p.clone();
                        child.push(PathSegment::Key("posto_added".into()));
                        check_edit(
                            &mut report,
                            &format!("{label} add child"),
                            source,
                            |d| d.set(&child, &json!("x"), StringStyle::DoubleQuoted),
                            |m| {
                                m[name_key]["posto_added"] = json!("x");
                            },
                        );
                        let _ = inner;
                    }
                    edits += 1;
                }
                check_edit(
                    &mut report,
                    &format!("{name} add key"),
                    source,
                    |d| d.set(&key("posto_new"), &json!(["a"]), StringStyle::DoubleQuoted),
                    |m| {
                        m["posto_new"] = json!(["a"]);
                    },
                );
            }
            Value::Array(items) if !items.is_empty() => {
                check_edit(
                    &mut report,
                    &format!("{name} push"),
                    source,
                    |d| d.push(&[], &json!({ "id": "x" }), StringStyle::DoubleQuoted),
                    |m| {
                        m.as_array_mut().unwrap().push(json!({ "id": "x" }));
                    },
                );
                check_edit(
                    &mut report,
                    &format!("{name} remove"),
                    source,
                    |d| d.remove_item(&[], 0),
                    |m| {
                        m.as_array_mut().unwrap().remove(0);
                    },
                );
            }
            _ => {}
        }
        failures.extend(report.failures);
        if suite {
            suite_notes.extend(report.fallbacks);
        } else {
            failures.extend(report.fallbacks);
        }
    }
    eprintln!("{} documents, {edits} keys edited", corpus.len());
    eprintln!(
        "yaml-test-suite differences ({}):\n{}",
        suite_notes.len(),
        suite_notes.join("\n")
    );
    assert!(
        failures.is_empty(),
        "{} failures:\n{}",
        failures.len(),
        failures.join("\n\n")
    );
}
