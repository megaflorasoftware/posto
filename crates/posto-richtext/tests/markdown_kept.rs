//! Markdown that the TypeScript editor damages on save and this one keeps.

use posto_richtext::document::LoadedBody;
use posto_richtext::markdown::{normalize, round_trip, serialize, BodySyntax};
use posto_richtext::model::{check, MarkKind, NodeKind};

const MARKDOWN: &BodySyntax = &BodySyntax::MARKDOWN;

#[track_caller]
fn keeps(markdown: &str) {
    for options in [MARKDOWN, &BodySyntax::MDX] {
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
    assert_eq!(doc.content[0].kind, NodeKind::MarkdownBlock);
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
    keeps("A. Smith wrote this.\n\ni. e. that");
    let doc = LoadedBody::load("A. Smith\n\n1. a\n2) b", MARKDOWN).doc;
    let kinds: Vec<_> = doc.content.iter().map(|node| node.kind).collect();
    use NodeKind::{OrderedList, Paragraph};
    assert_eq!(kinds, [Paragraph, OrderedList, OrderedList]);
}

#[test]
fn tags_after_the_first_letter() {
    keeps("H<sub>2</sub>O");
    assert_eq!(
        serialize(&LoadedBody::load("a<b", MARKDOWN).doc, MARKDOWN),
        "a&lt;b"
    );
}

#[test]
fn tasks() {
    keeps("- [ ] a\n  - [x] b\n- [x] **c**\n- d");
    keeps("1. [ ] a\n   - [x] b\n2. [x] c");
    keeps("- [x] a\n\n  ---\n\n  b");
    becomes("* [X] a\n\n* [ ] b", "- [x] a\n- [ ] b");
    let doc = LoadedBody::load("- [x] a\n- b", MARKDOWN).doc;
    check(&doc).unwrap();
    let items = &doc.content[0].content;
    assert_eq!(items[0].attrs["checked"], true);
    assert!(items[1].attrs.is_empty());
}

#[test]
fn footnotes() {
    keeps("Text[^1] and **more**[^long_name*].\n\n[^1]: One\n[^long_name*]: Two *words*.");
    keeps("Text[^1].\n\n[^1]: https\n\nAfter");
    // More than a paragraph.
    keeps("Text[^1].\n\n[^1]: One\n\n    Two\n\n        code\n\n[^2]: Three\n\nAfter");
    keeps("Text[^1].\n\n[^1]: One\n    - a\n    - b\n\nAfter");
    // Files where the TypeScript editor escaped them work again.
    becomes("Text\\[^1\\].\n\n\\[^1\\]: One", "Text[^1].\n\n[^1]: One");
    // Other brackets are escaped where they'd make a link.
    becomes(
        "\\[a\\] and \\[^\\] and \\[^a\\](/b)",
        "[a] and [^] and \\[^a\\](/b)",
    );
}

#[test]
fn entities() {
    let markdown = "&copy; 2024&nbsp;Me &mdash; **a&nbsp;b** &#8364;5 `&copy;`";
    keeps(markdown);
    let doc = LoadedBody::load(markdown, MARKDOWN).doc;
    let text = doc.text_between(0, doc.content_size(), None, None);
    assert_eq!(text, "© 2024\u{a0}Me — a\u{a0}b €5 &copy;");
    // Characters the file also has as themselves are written that way.
    becomes("&copy; and ©", "© and ©");
    // Braces are code in MDX.
    keeps("&#123;a&#125; &lbrace;");
    keeps("&amp;copy; is how to write &copy;");
    becomes("&quot;a&quot; &#39;b&#39;", "\"a\" 'b'");
    becomes("&#42;a&#42; &notit;", "\\*a\\* &notit;");
}

#[test]
fn text_that_looks_like_other_blocks() {
    keeps("\\# a\n\\- b\n1\\. c\n\\+ d");
    keeps("1986\\. A year\n1986. Another");
    keeps("a\n\\---");
    keeps("1. a\n   - b\n\n     c\n     1986. d");
    keeps("- \\# a\n- \\- b");
    keeps("- a\n\n  > 9. b\n- c\n\n  - 9. d");
    keeps("- 1. a\n  2. b\n- 1986\\. c");
    becomes("&#35; a", "\\# a");
    // Nothing else is escaped.
    keeps("#a -b 1.c +d\n-e 2) f\n\n[![i](i.png)](/a) - b");
    keeps("**a** - b\n\n1. - a\n   - b\n2. # c");
}

#[test]
fn bare_addresses() {
    keeps_in_markdown("See <https://a.b/c_d>, **<https://e.f>** and <me@a.b>.");
    keeps("See https://a.b/c_d and www.a.b/c_d_e, or me_too@a.b.");
    keeps("[https://a.b](https://c.d) and [a](https://a.b)");
    // MDX takes the brackets for a component.
    let mdx = round_trip("See https://a.b/c_d.", &BodySyntax::MDX);
    assert_eq!(mdx.output, "See https://a.b/c_d.");
}

#[test]
fn imports_of_several_lines() {
    keeps_mdx("a\n\nimport Card\n  from '../Card.astro'\n\nb");
    keeps_mdx("a\n\nimport {\n  A,\n  B\n} from '../Card.astro'\n\nimport C from 'c'\n\nb");
    let markdown = "a\n\nimport Card\n  from '../Card.astro'\n\nb";
    let doc = LoadedBody::load(markdown, &BodySyntax::MDX).doc;
    assert_eq!(doc.content[1].kind, NodeKind::MdxImport);
    assert_eq!(doc.content.len(), 3);
}

#[track_caller]
fn keeps_in_markdown(markdown: &str) {
    let report = round_trip(markdown, MARKDOWN);
    assert_eq!(report.output.trim_end(), markdown);
    assert!(!report.loses_content, "{:?}", report.reasons);
}

#[test]
fn headings_of_several_lines() {
    becomes("a\nb\n===", "# a b");
}

#[track_caller]
fn keeps_mdx(markdown: &str) {
    let report = round_trip(markdown, &BodySyntax::MDX);
    assert_eq!(report.output.trim_end(), markdown);
    assert!(!report.loses_content, "{:?}", report.reasons);
}

#[test]
fn escaped_braces() {
    keeps_mdx("\\{a\\} b \\{ c **\\{d\\}** [\\{e\\}](/u) `\\{`");
    keeps_mdx("# \\{a\\}\n\n- \\{b\\}\n\n> \\{c\\}");
    // An escaped backslash, and then an expression.
    keeps_mdx("a \\\\{b_c} \\\\\\{d\\}");
    // Only MDX has expressions.
    becomes("\\{a\\}", "{a}");
    becomes("\\\\{a}", "\\\\{a}");
}

#[test]
fn expressions() {
    keeps_mdx("A {/* note */} and {a_b}, {x < 3 && y > 2} and {a*b*c}.");
    keeps_mdx("{name} is here\n\nHello\n{name} is here\n\n{a}{b_c}");
    keeps_mdx("# {a_b}\n\n**{a_b}** *{c * d}* [{e_f}](/u) `{` *a}*");
    keeps_mdx("- {a_b}\n- {c_d} e\n  - {/* f */}\n\n1. {g_h}\n2. [x] {i_j}");
    keeps_mdx("{\"}\"} {'_}'} {`}_${`{_${a_b}`}_`} {/* don't_ } */} {a && <b>don't_x</b>}");
    keeps_mdx("&copy; {\"&copy; _\"}");
    // Lines of an expression have to be indented like their item.
    keeps_mdx("- a {b +\n  c_d} e\n- f\n\n> {a +\n>   b_c} d");
    keeps_mdx("[^1]: a\n\n    b {a +\n  c_d} e\n\nf");
    keeps_mdx("{/* block */}\n\n{\n  a_b\n}\n\nafter");
    // Markdown has text there.
    keeps("Use {a_b} and {c}.");
    // Braces that don't close are text, for the page being typed in.
    assert_eq!(normalize("a { b_c", &BodySyntax::MDX), "a { b_c");

    let doc = LoadedBody::load("- {a}\n\n1. {b}", &BodySyntax::MDX).doc;
    check(&doc).unwrap();
}

/// `<https://x.com/>` isn't an element that closes itself.
#[test]
fn addresses_in_brackets_are_links() {
    for markdown in [
        "<https://x.com/>",
        "a <https://x.com/a/> b",
        "1. At [https://x.com/][r] with\n\n[r]: https://x.com/",
        "[https://x.com/](https://x.com/)",
    ] {
        let body = LoadedBody::load(markdown, &BodySyntax::MARKDOWN);
        assert_eq!(body.loss(), None, "{markdown}");
        let mut links = 0;
        body.doc.descendants(|node, _, _, _| {
            links += usize::from(node.marks.iter().any(|mark| mark.kind == MarkKind::Link));
            true
        });
        assert_eq!(links, 1, "{markdown}");
    }
}
