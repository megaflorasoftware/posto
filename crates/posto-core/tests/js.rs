//! Checks posto_core::js against what Node and the npm packages do, as
//! recorded by scripts/golden/js.mjs.

use posto_core::js::{
    decode_uri_component, encode_uri_component, github_slug, glob_compiles, glob_match,
    glob_regex_source, locale_compare, locale_compare_with, number_string, scalar_string,
    CompareOptions, Sensitivity,
};
use serde_json::{json, Value};
use std::cmp::Ordering;

fn golden() -> Value {
    let text = include_str!("golden/js.json");
    serde_json::from_str(text).expect("golden/js.json parses")
}

fn str_of(value: &Value) -> &str {
    value.as_str().expect("a string")
}

#[test]
fn number_string_matches_node() {
    let golden = golden();
    let mut failures = Vec::new();
    for case in golden["numbers"].as_array().unwrap() {
        let bits = u64::from_str_radix(str_of(&case["bits"]), 16).unwrap();
        let value = f64::from_bits(bits);
        let expected = str_of(&case["text"]);
        let actual = number_string(value);
        if actual != expected {
            failures.push(format!("{value:e}: expected {expected}, got {actual}"));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn scalar_string_follows_string_conversion() {
    assert_eq!(scalar_string(&json!("text")), "text");
    assert_eq!(scalar_string(&json!(3)), "3");
    assert_eq!(scalar_string(&json!(-3)), "-3");
    assert_eq!(scalar_string(&json!(2.5)), "2.5");
    assert_eq!(scalar_string(&json!(1e21)), "1e+21");
    assert_eq!(scalar_string(&json!(u64::MAX)), "18446744073709552000");
    assert_eq!(scalar_string(&json!(true)), "true");
    assert_eq!(scalar_string(&json!(false)), "false");
    assert_eq!(scalar_string(&Value::Null), "");
    assert_eq!(scalar_string(&json!([1, 2])), "");
    assert_eq!(scalar_string(&json!({ "a": 1 })), "");
}

fn options_for(name: &str) -> CompareOptions {
    let (sensitivity, numeric) = match name {
        "default" => (Sensitivity::Variant, false),
        "base" => (Sensitivity::Base, false),
        "base_numeric" => (Sensitivity::Base, true),
        "accent" => (Sensitivity::Accent, false),
        "case" => (Sensitivity::Case, false),
        "variant_numeric" => (Sensitivity::Variant, true),
        other => panic!("unknown collation options {other}"),
    };
    CompareOptions {
        sensitivity,
        numeric,
    }
}

#[test]
fn locale_compare_matches_node() {
    let golden = golden();
    assert_eq!(
        golden["collator_locale"], "en-US",
        "goldens assume Node ran in en-US"
    );
    let strings: Vec<&str> = golden["collation_strings"]
        .as_array()
        .unwrap()
        .iter()
        .map(str_of)
        .collect();
    let mut failures = Vec::new();
    for set in golden["collation"].as_array().unwrap() {
        let name = str_of(&set["name"]);
        let options = options_for(name);
        for (i, row) in set["rows"].as_array().unwrap().iter().enumerate() {
            for (j, expected) in str_of(row).chars().enumerate() {
                let (a, b) = (strings[i], strings[j]);
                let actual = match locale_compare_with(a, b, options) {
                    Ordering::Less => '<',
                    Ordering::Equal => '=',
                    Ordering::Greater => '>',
                };
                if actual != expected {
                    failures.push(format!(
                        "{name}: {a:?} vs {b:?}: expected {expected}, got {actual}"
                    ));
                }
                if name == "default" {
                    assert_eq!(locale_compare(a, b), locale_compare_with(a, b, options));
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} mismatches: {failures:#?}",
        failures.len()
    );
}

#[test]
fn locale_compare_works_across_threads() {
    let handles: Vec<_> = (0..4)
        .map(|_| {
            std::thread::spawn(|| {
                locale_compare_with(
                    "a2",
                    "a10",
                    CompareOptions {
                        numeric: true,
                        ..Default::default()
                    },
                )
            })
        })
        .collect();
    for handle in handles {
        assert_eq!(handle.join().unwrap(), Ordering::Less);
    }
}

#[test]
fn uri_components_match_node() {
    let golden = golden();
    for case in golden["encode"].as_array().unwrap() {
        assert_eq!(
            encode_uri_component(str_of(&case["input"])),
            str_of(&case["output"]),
            "{case}"
        );
    }
    for case in golden["decode"].as_array().unwrap() {
        let expected = case["output"].as_str().map(str::to_owned);
        assert_eq!(
            decode_uri_component(str_of(&case["input"])),
            expected,
            "{case}"
        );
    }
}

#[test]
fn github_slug_matches_github_slugger() {
    let golden = golden();
    let mut failures = Vec::new();
    for case in golden["slugs"].as_array().unwrap() {
        let input = str_of(&case["input"]);
        let expected = str_of(&case["slug"]);
        let actual = github_slug(input);
        if actual != expected {
            failures.push(format!("{input:?}: expected {expected:?}, got {actual:?}"));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn glob_regex_source_matches_picomatch() {
    let golden = golden();
    let mut failures = Vec::new();
    for case in golden["globs"].as_array().unwrap() {
        if case["source_ill_formed"] == true {
            continue;
        }
        let pattern = str_of(&case["pattern"]);
        let expected = case["source"].as_str();
        let actual = glob_regex_source(pattern);
        if actual.as_deref() != expected {
            failures.push(format!(
                "{pattern:?}:\n  expected {expected:?}\n  got      {actual:?}"
            ));
        }
        let valid = case["valid"] == true;
        if glob_compiles(pattern) != valid {
            failures.push(format!(
                "{pattern:?}: JavaScript accepts the regex: {valid}, Rust: {}",
                !valid
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} mismatches:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn glob_match_matches_picomatch() {
    let golden = golden();
    let paths: Vec<&str> = golden["glob_paths"]
        .as_array()
        .unwrap()
        .iter()
        .map(str_of)
        .collect();
    let mut failures = Vec::new();
    for case in golden["globs"].as_array().unwrap() {
        let pattern = str_of(&case["pattern"]);
        let expected: Vec<&str> = case["matches"]
            .as_array()
            .unwrap()
            .iter()
            .map(str_of)
            .collect();
        for path in &paths {
            let should = expected.contains(path);
            if glob_match(pattern, path) != should {
                failures.push(format!("{pattern:?} vs {path:?}: expected {should}"));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} mismatches:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn glob_match_edge_cases() {
    // picomatch throws on an empty pattern and never matches an empty path.
    assert!(!glob_match("", "a.md"));
    assert!(!glob_match("*", ""));
    // An exact string match wins even when the pattern means something else.
    assert!(glob_match("!(drafts)/**", "!(drafts)/**"));
}
