//! Template syntax in Markdown: what Hugo, Eleventy and Jekyll read is kept
//! as it is, whether it's left alone, edited around, typed or pasted.

use posto_richtext::document::LoadedBody;
use posto_richtext::markdown::{parse, round_trip, serialize, BodySyntax};
use posto_richtext::model::{check, NodeKind};

const MARKDOWN: &BodySyntax = &BodySyntax::MARKDOWN;

/// Comes out as it went in, even when all of it is written anew.
#[track_caller]
fn keeps(markdown: &str) {
    let report = round_trip(markdown, MARKDOWN);
    assert_eq!(report.output.trim_end(), markdown);
    assert!(!report.loses_content, "{:?}", report.reasons);
    let doc = parse(markdown, MARKDOWN);
    check(&doc).unwrap();
}

#[test]
fn shortcodes() {
    keeps("{{< figure src=\"a.jpg\" >}}");
    keeps("{{< figure\n  src=\"my_photo_1.jpg\"\n  caption=\"a > b [c] *d*\"\n>}}");
    keeps("Text {{< ref \"a_b_c.md\" >}} and {{% param \"x\" %}} here.");
    keeps("{{% note %}}\n\nSome *text*.\n\n{{% /note %}}");
    keeps("{{< highlight go \"linenos=table\" >}}\nfunc a_b_c() {\n\n\tx := []int{1} // <b>\n}\n{{< /highlight >}}");
    keeps("{{</* not_a_shortcode */>}}");
    keeps("- {{< icon a_b >}} one\n- two {{< b >}}\n  {{< figure src=\"x\" >}}");
    keeps("1. one\n2. {{< b_c_d >}}");
    keeps("> {{< a_b_c >}}\n>\n> text");
    keeps("# {{< a_b_c >}} title");
}

#[test]
fn tags() {
    keeps("{% if a > 3 %}");
    keeps("{% set x = [1, 2] %}");
    keeps("a {% if user.is_admin and b_c %}*b*{% endif %}");
    keeps("{% highlight ruby %}\ndef a_b_c\n\n  [1, 2] # <b> *x*\nend\n{% endhighlight %}");
    keeps("{% raw %}{{ a_b_c }} [x] *y*{% endraw %}");
    keeps("Use {% raw %}`{{ a_b_c }}`{% endraw %} for it.");
    keeps("{%- comment -%}\nnot_shown_here\n\n[at] all\n{%- endcomment -%}");
    keeps("{% include figure.html src=\"a_b_c.jpg\" caption=\"%}\" %}");
    keeps("{# a *comment* _here_ {{ x }} #}");
}

#[test]
fn output() {
    keeps("Hello {{ user.first_name | default: \"a_b_\" }}, it's {{ now }}.");
    keeps("{{ content | safe }}");
    keeps("{{{ raw_html_here }}}");
    keeps("{{ {a: {b_c_d: 1}} | dump }} and {{ \"}}\" }} and {{/* a_b_c */}}");
    keeps("**Hello {{ name_a_b }}** and *{{ x }}* and [{{ t }}](/a)");
}

#[test]
fn destinations() {
    keeps("[x]({{< ref \"b.md\" >}})");
    keeps("[x]({{ url }}) and [y]({{ a_b }}/c_d \"Title\")");
    keeps("[x]({% post_url 2020-01-01-a_b_c %})");
    keeps("a ![x]({{ \"/a b.png\" | url }}) b");
    keeps("![x]({{ \"/a b.png\" | url }})");
    keeps("<a href=\"{{ url }}\">x</a> y");
    keeps("![x](<my photo.jpg>)");
    keeps("a ![x](<my photo.jpg> \"Title\") b [y](<a b.md>) [z](<a(b>)");
}

#[test]
fn other_constructs() {
    keeps("> [!NOTE]\n> Text");
    keeps("A [[wiki link]] and [[other|name]].");
    keeps(":::note[A title]\n\ntext\n\n:::");
    keeps("[TOC]");
    keeps("$a_1$ and $$x_{1} * y_{2}$$ and \\alpha");
    keeps("## Title {#id_x .class}");
    keeps("{: .a_b_c}");
    keeps("a < b, a > b, AT&T, 2 * 3 * 4, snake_case_name, ~5, C:\\dir");
}

#[test]
fn kinds() {
    let kinds = |markdown| -> Vec<NodeKind> {
        let doc = parse(markdown, MARKDOWN);
        doc.content.iter().map(|node| node.kind).collect()
    };
    use NodeKind::{CodeBlock, Paragraph, RawBlock};
    assert_eq!(kinds("{{< a >}}\n\nb"), [RawBlock, Paragraph]);
    assert_eq!(kinds("b\n{% a %}\nc"), [Paragraph, RawBlock, Paragraph]);
    // Tags aren't part of the quote or list above them.
    assert_eq!(kinds("> b\n{% a %}"), [NodeKind::Blockquote, RawBlock]);
    assert_eq!(kinds("- b\n{% a %}"), [NodeKind::BulletList, RawBlock]);
    assert_eq!(kinds("1. b\n{% a %}"), [NodeKind::OrderedList, RawBlock]);
    assert_eq!(kinds("{{ a }}"), [RawBlock]);
    // A value among text is part of it.
    assert_eq!(kinds("b\n{{ a }}\nc"), [Paragraph]);
    assert_eq!(kinds("```\n{{ a }}\n```"), [CodeBlock]);
}

/// Braces in prose that only look like a template at first.
#[test]
fn prose() {
    let text = |markdown| {
        let doc = parse(markdown, MARKDOWN);
        assert!(doc.content[0]
            .content
            .iter()
            .all(|node| node.kind == NodeKind::Text));
        keeps(markdown);
    };
    text("Templates start with {{ and tags with {%.");
    text("Use `{{` to open and `}}` to close, or `{% raw %}`.");
    text("An empty {{}} pair, a {single} one, a {#heading-id} and 50{% off");
    text("In TeX \\frac{a}{b_c} is a {fraction}.");
}

#[test]
fn mdx_has_its_own_braces() {
    let doc = parse("a {{ b: 1 }} c", &BodySyntax::MDX);
    assert_eq!(doc.content[0].content.len(), 1);
    assert_eq!(serialize(&doc, &BodySyntax::MDX), "a {{ b: 1 }} c");
}

#[test]
fn loaded_bodies_have_them_too() {
    let mut body = LoadedBody::load("{{< a_b_c >}}\n", MARKDOWN);
    let doc = body.doc.clone();
    assert_eq!(body.compose(&doc).trim_end(), "{{< a_b_c >}}");
}

mod editing {
    use super::*;
    use posto_richtext::clipboard::{copy, cut, paste, PasteInput};
    use posto_richtext::input_rules::handle_text_input;
    use posto_richtext::state::{EditorConfig, EditorState, Selection};

    fn open(markdown: &str) -> EditorState {
        EditorState::new(parse(markdown, MARKDOWN), EditorConfig::default())
    }

    fn type_text(state: &EditorState, text: &str) -> EditorState {
        let mut state = state.clone();
        for ch in text.chars() {
            let (from, to) = (state.selection.from(), state.selection.to());
            let ch = ch.to_string();
            let tr = handle_text_input(&state, from, to, &ch).unwrap_or_else(|| {
                let mut tr = state.tr();
                tr.insert_text(&ch, Some((from, to))).unwrap();
                tr
            });
            state = state.apply(tr);
        }
        state
    }

    fn pasted(state: &EditorState, text: Option<&str>, html: Option<&str>) -> EditorState {
        let input = PasteInput {
            text: text.map(String::from),
            html: html.map(String::from),
            plain: false,
        };
        state.apply(paste(state, &input).1.unwrap())
    }

    fn saved(state: &EditorState) -> String {
        check(&state.doc).unwrap();
        serialize(&state.doc, MARKDOWN).trim_end().to_string()
    }

    #[test]
    fn typing() {
        for text in [
            "{{< figure src=\"a_b_c.jpg\" title=\"*x* [y]\" >}}",
            "See {{< ref \"a_b_c.md\" >}} and {{ user_name_here | default: \"_a_\" }}!",
            "{% set x = [1, 2] %} then {# a *note* #} and {{{ raw }}}",
            "{% if a > 3 and b < 4 %}text{% endif %}",
            "A {{< youtube https://example.com/a_b_c >}} b",
            "Not {{ closed",
        ] {
            assert_eq!(saved(&type_text(&open(""), text)), text);
        }
        let state = type_text(&open(""), "a {{ b }}");
        assert_eq!(state.doc.content[0].content[1].kind, NodeKind::RawInline);
        // In code it's text.
        let state = type_text(&open("```\n```"), "{{ a }}");
        assert_eq!(state.doc.content[0].content[0].kind, NodeKind::Text);
    }

    /// Its content is text while it's typed, and then part of it.
    #[test]
    fn typing_verbatim_content() {
        let text = "a {% raw %}{{ b_c }} [x](y) *z*{% endraw %} d";
        let state = type_text(&open(""), text);
        assert_eq!(saved(&state), text);
        assert_eq!(state.doc.content[0].child_count(), 3);

        let mut state = open("");
        for (index, line) in [
            "{% highlight js %}",
            "a_b(\"[c](d)\"); // *e*",
            "<b>",
            "{% endhighlight %}",
        ]
        .into_iter()
        .enumerate()
        {
            if index > 0 {
                let end = state.doc.content_size() - 1;
                let mut tr = state.tr();
                tr.split(end, 1, &[]).unwrap();
                state = state.apply(tr);
                state.selection = Selection::at_end(&state.doc);
            }
            state = type_text(&state, line);
        }
        assert_eq!(
            saved(&state),
            "{% highlight js %}\na_b(\"[c](d)\"); // *e*\n<b>\n{% endhighlight %}"
        );
        assert_eq!(state.doc.content[0].kind, NodeKind::RawBlock);
        // Without the first tag, the last one is only a tag.
        assert_eq!(
            saved(&type_text(&open(""), "a {% endraw %}")),
            "a {% endraw %}"
        );
    }

    #[test]
    fn pasting_text() {
        let shortcode = "{{< figure\n  src=\"a_b_c.jpg\"\n>}}";
        let code = "{% highlight js %}\nconst a_b = [1]; // *x*\n\n<b>\n{% endhighlight %}";
        for text in [
            "{{< figure src=\"a_b_c.jpg\" >}}".to_string(),
            "a {% if b_c > d_e %} f".to_string(),
            shortcode.to_string(),
            code.to_string(),
            format!("before\n\n{code}\n\nafter"),
        ] {
            assert_eq!(saved(&pasted(&open(""), Some(&text), None)), text);
        }
        let state = pasted(&open(""), Some(&format!("a\n{shortcode}\nb")), None);
        assert_eq!(saved(&state), format!("a\n\n{shortcode}\n\nb"));
    }

    #[test]
    fn pasting_html() {
        let html = "<p>See <b>{{&lt; ref \"a_b_c\" &gt;}}</b> and <i>{{ a</i>_b }}.</p>";
        let state = pasted(&open(""), None, Some(html));
        assert_eq!(
            saved(&state),
            "See **{{< ref \"a_b_c\" >}}** and *{{ a_b }}*."
        );
    }

    #[test]
    fn copying_and_moving() {
        for markdown in [
            "{{< a_b_c >}}\n\nx",
            "{{< a\n  b=\"_c_\" >}}\n\nx",
            "{{ a_b }} x",
        ] {
            let state = open(markdown);
            let at = usize::from(state.doc.content[0].kind == NodeKind::Paragraph);
            let node = Selection::node(&state.doc, at).unwrap();
            let state =
                EditorState::with_selection(state.doc.clone(), node, EditorConfig::default());
            let source = markdown
                .split("\n\n")
                .next()
                .unwrap()
                .trim_end_matches(" x");
            assert_eq!(copy(&state).unwrap().text, source);
            let (data, tr) = cut(&state).unwrap();
            let state = state.apply(tr);
            assert!(!saved(&state).contains("{{"));
            // Into the empty paragraph that is always at the end.
            let state = pasted(&open(""), None, Some(&data.html));
            assert_eq!(saved(&state), source);
        }
    }
}

/// Templates are filled in first, so the address can have spaces.
#[test]
fn definitions_with_a_template_in_their_address() {
    let markdown = "See [our\nforum][3], [bugs][2] and [docs][1].\n\n\
                    [1]: /docs\n[2]: {{ site.repository }}/issues 'All'\n[3]: https://x.com/\n\nend\n";
    let mut body = LoadedBody::load(markdown, &BodySyntax::MARKDOWN);
    assert_eq!(body.loss(), None);
    let doc = body.doc.clone();
    assert_eq!(doc.child_count(), 2);
    assert_eq!(body.compose(&doc), markdown);
    let link = |text: &str| {
        let node = doc.content[0].content.iter();
        let mut node = node.filter(|node| node.text.as_deref() == Some(text));
        node.next().expect("text").marks[0].attrs.clone()
    };
    assert_eq!(link("bugs")["href"], "{{ site.repository }}/issues");
    assert_eq!(link("bugs")["title"], "All");
    assert_eq!(link("our\nforum")["href"], "https://x.com/");
}
