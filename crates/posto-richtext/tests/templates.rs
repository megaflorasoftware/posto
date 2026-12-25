//! Template syntax in Markdown: what Hugo, Eleventy and Jekyll read is kept
//! as it is, whether it's left alone, edited around, typed or pasted.

use posto_richtext::document::LoadedBody;
use posto_richtext::markdown::{parse, round_trip, serialize, BodySyntax};
use posto_richtext::model::{check, NodeKind};

const MARKDOWN: BodySyntax = BodySyntax::MARKDOWN;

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
    let doc = parse("a {{ b: 1 }} c", BodySyntax::MDX);
    assert_eq!(doc.content[0].content.len(), 1);
    assert_eq!(serialize(&doc, BodySyntax::MDX), "a {{ b: 1 }} c");
}

#[test]
fn loaded_bodies_have_them_too() {
    let mut body = LoadedBody::load("{{< a_b_c >}}\n", MARKDOWN);
    let doc = body.doc.clone();
    assert_eq!(body.compose(&doc).trim_end(), "{{< a_b_c >}}");
}
