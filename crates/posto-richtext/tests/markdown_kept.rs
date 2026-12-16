//! Markdown that the TypeScript editor damages on save and this one keeps.

use posto_richtext::document::LoadedBody;
use posto_richtext::markdown::{normalize, round_trip, serialize, MarkdownOptions};
use posto_richtext::model::{check, MarkKind, NodeKind};

const MARKDOWN: MarkdownOptions = MarkdownOptions::MARKDOWN;

#[track_caller]
fn keeps(markdown: &str) {
    for options in [MARKDOWN, MarkdownOptions::MDX] {
        let report = round_trip(markdown, options);
        assert_eq!(report.output.trim_end(), markdown);
        assert!(!report.loses_content, "{:?}", report.reasons);
    }
}

/// Saves as `expected`, which then stays as it is.
#[track_caller]
fn becomes(markdown: &str, expected: &str) {
    assert_eq!(normalize(markdown, MARKDOWN).trim_end(), expected);
    assert_eq!(normalize(expected, MARKDOWN).trim_end(), expected);
}

#[test]
fn tables() {
    keeps("Before\n\n| a | b |\n| - | :-: |\n| 1 | `x` \\| **y** |\n\nAfter");
    keeps("> | a |\n> | - |\n> | 1 |");
    keeps("- item\n\n  | a |\n  | - |\n  | 1 |\n\n  after\n- next");
    keeps("1. item\n\n   | a |\n   | - |\n   | 1 |\n2. next");
    let doc = LoadedBody::load("| a |\n| - |\n| 1 |", MARKDOWN).doc;
    assert_eq!(doc.content[0].kind, NodeKind::Table);
    check(&doc).unwrap();
}

#[test]
fn comments() {
    keeps("<!-- above -->\n\nText <!-- inside --> goes on\n\n- item <!-- here -->");
}

#[test]
fn linked_images() {
    keeps("[![alt](i.png)](https://example.com \"Title\")");
    keeps("See [![alt](i.png) and *text*](/a), [![b](b.png)](/b)[![c](c.png)](/c) and [d](/d).");
    keeps("[![alt](i.png \"Image\")](/a) **bold**\n\n- [![alt](i.png)](/a)");
    keeps("[<img src=\"i.svg\" height=\"20\">](/a)");
    let doc = LoadedBody::load("[![alt](i.png)](/a)", MARKDOWN).doc;
    let image = &doc.content[0].content[0];
    assert_eq!(image.kind, NodeKind::Image);
    assert_eq!(image.marks[0].kind, MarkKind::Link);
    check(&doc).unwrap();
}

#[test]
fn nested_under_numbers() {
    keeps("1. a\n   - b\n     - c\n   - d\n2. e\n   1. f\n      1. g");
    keeps("9. a\n   - b\n10. c\n    - d\n\n    text");
    keeps("- a\n  1. b\n     - c\n       ```\n       1. d\n          e\n       ```");
    keeps("> 1. a\n>    - b");
    // A nested list starting elsewhere would otherwise continue the text.
    keeps("1. a\n\n   5. b\n2. c");
}

#[test]
fn code_under_numbers_is_left_alone() {
    keeps("1. a\n   ```js\n   if (b) {\n     c\n\n   \td\n   }\n   ```\n2. e");
    keeps("1. a\n   ```\n   1. not an item\n   # or a heading\n   ```\n2. b");
    keeps("1. ```\n   1. code\n     b\n   ```\n2. c");
    // Further in than it needs to be.
    becomes(
        "1. a\n\n    ```\n    b\n      c\n    ```",
        "1. a\n   ```\n   b\n     c\n   ```",
    );
}

#[test]
fn blocks_inside_an_item_stay_apart() {
    // Formatting after the first block was escaped.
    keeps("- a\n  ## b\n\n  **c** and [d](/d)\n- e");
    keeps("1. a\n   > b\n\n   > c\n2. d");
    keeps("- a\n\n  <div>b</div>\n\n  - c");
    keeps("- a\n\n  ---\n\n  b");
    becomes("  ```\n  a\n    b\n  ```", "```\na\n  b\n```");
}

/// The TypeScript editor saved these two spaces in, which other readers take
/// for separate lists. Here they're still nested, and saved properly.
#[test]
fn files_the_typescript_editor_saved() {
    becomes(
        "1. a\n  - b\n    - c\n  1. d\n2. e\n  ```\n  f\n    g\n  ```",
        "1. a\n   - b\n     - c\n   1. d\n2. e\n   ```\n   f\n     g\n   ```",
    );
}

#[test]
fn what_ends_a_numbered_list() {
    becomes("1. a\n- b", "1. a\n\n- b");
    becomes("1. a\n```\nb\n```\n2. c", "1. a\n\n```\nb\n```\n\n2. c");
    becomes("1. a\n# b", "1. a\n\n# b");
    becomes(
        "1. a\n   - b\nstill b\n2. c",
        "1. a\n   - b\n   still b\n2. c",
    );
}

#[test]
fn words_that_look_like_letters_of_a_list() {
    keeps("Mr. Smith and\nDr. Jones");
    keeps("a. first\nb. second");
}

#[test]
fn tags_after_the_first_letter() {
    keeps("H<sub>2</sub>O");
    assert_eq!(
        serialize(&LoadedBody::load("a<b", MARKDOWN).doc, MARKDOWN),
        "a&lt;b"
    );
}
