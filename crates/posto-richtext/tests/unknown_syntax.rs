//! Syntax that Posto doesn't know is kept as it is, and can't be edited as if it
//! were text. MDC's is the example.

use posto_core::project::nuxt_content::MDC;
use posto_core::TemplateSyntax;
use posto_richtext::document::LoadedBody;
use posto_richtext::markdown::{serialize, BodySyntax};
use posto_richtext::model::{Node, NodeKind};

fn mdc() -> BodySyntax {
    BodySyntax {
        unknown: Some(&MDC),
        ..BodySyntax::for_markdown("a.md", TemplateSyntax::NONE, None)
    }
}

fn raw(node: &Node, kind: NodeKind, found: &mut Vec<String>) {
    if node.kind == kind {
        found.push(node.attrs["source"].as_str().expect("source").to_string());
    }
    for child in &node.content {
        raw(child, kind, found);
    }
}

fn sources(markdown: &str, kind: NodeKind) -> Vec<String> {
    let mut body = LoadedBody::load(markdown, &mdc());
    assert_eq!(body.loss(), None, "{markdown}");
    let doc = body.doc.clone();
    assert_eq!(body.compose(&doc), markdown);
    let mut found = Vec::new();
    raw(&doc, kind, &mut found);
    // Without the original to go by, too.
    let written = serialize(&doc, &mdc());
    assert!(
        found.iter().all(|source| written.contains(source)),
        "{written}"
    );
    found
}

#[test]
fn blocks_go_on_to_the_line_that_ends_them() {
    let card = "::card{title=\"A *b*\" :to='{\"a\": 1}'}\n---\nicon: a_b_c\n---\n\n#title\nSome __text__\n\n  :::button\n  :::\n::";
    let found = sources(&format!("Before\n\n{card}\n\nAfter\n"), NodeKind::RawBlock);
    assert_eq!(found, [card]);
    // The end of code isn't the block's.
    let code = "::code-group\n```md\n::\n```\n::";
    assert_eq!(
        sources(&format!("{code}\n\nText\n"), NodeKind::RawBlock),
        [code]
    );
    // It ends the text above it, as in Markdown for others.
    let found = sources("Text\n::card\n::\n", NodeKind::RawBlock);
    assert_eq!(found.len(), 1);
}

/// As MDC's own parser has it.
#[test]
fn a_block_can_have_others_in_it() {
    for block in [
        "::a\n::b\nText\n::\nMore\n::",
        "::a\n  ::b{x=\"1\"}\n  ::\n::",
        ":::a\n::b\n::\n:::",
        "::a[Label]{b='}'}\nText\n  ::",
        "  ::a\n  ---\n  b: c\n  ---\n  ::",
    ] {
        let found = sources(&format!("{block}\n\n*After*\n"), NodeKind::RawBlock);
        assert_eq!(found, [block]);
    }
}

#[test]
fn attributes_stay_beside_what_they_are_for() {
    let text = "A [span]{.a_b} and **bold**{#x_y .c}, [link](/a){target=\"_blank\"}, \
                ![](/a.png){:width=\"5\"}, `code`{lang=\"ts\"} and {braces}.";
    let found = sources(&format!("{text}\n"), NodeKind::RawInline);
    assert_eq!(
        found,
        [
            "[span]{.a_b}",
            "{#x_y .c}",
            "{target=\"_blank\"}",
            "{:width=\"5\"}",
            "{lang=\"ts\"}"
        ]
    );
}

#[test]
fn a_block_that_does_not_end_takes_the_rest() {
    let open = "::card\n\nSome *text*\n\n- a";
    assert_eq!(
        sources(&format!("Text\n\n{open}\n"), NodeKind::RawBlock).len(),
        1
    );
}

#[test]
fn what_is_among_text_stays_in_it() {
    let found = sources(
        "An :icon{name=\"a_b_c\"} and :badge[New *thing*]{color=red} at 12:30, note: this.\n",
        NodeKind::RawInline,
    );
    assert_eq!(
        found,
        [":icon{name=\"a_b_c\"}", ":badge[New *thing*]{color=red}"]
    );
}

#[test]
fn it_is_only_text_elsewhere() {
    let body = LoadedBody::load("::card\n::\n", &BodySyntax::MARKDOWN);
    let mut found = Vec::new();
    raw(&body.doc, NodeKind::RawBlock, &mut found);
    assert!(found.is_empty());
}
