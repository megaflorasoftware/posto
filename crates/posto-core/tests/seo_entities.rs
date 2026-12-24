//! Checks the character reference decoder against output recorded from the
//! npm `entities` package by scripts/golden/entities.mjs.

use posto_core::seo::head::{decode_html, decode_html_attribute};
use serde::Deserialize;

#[derive(Deserialize)]
struct Golden {
    version: String,
    cases: Vec<(String, String, String)>,
}

#[test]
fn decodes_like_the_entities_package() {
    let text = include_str!("golden/entities.json");
    let golden: Golden = serde_json::from_str(text).expect("golden/entities.json parses");
    assert_eq!(golden.version, "6.0.1");
    assert!(golden.cases.len() > 1000);
    let mut failures = Vec::new();
    for (input, html, attribute) in &golden.cases {
        let decoded = decode_html(input);
        if &decoded != html {
            failures.push(format!(
                "decode_html({input:?}) = {decoded:?}, want {html:?}"
            ));
        }
        let decoded = decode_html_attribute(input);
        if &decoded != attribute {
            failures.push(format!(
                "decode_html_attribute({input:?}) = {decoded:?}, want {attribute:?}"
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} cases differ:\n{}",
        failures.len(),
        golden.cases.len() * 2,
        failures.join("\n")
    );
}
