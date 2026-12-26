//! A site's own shortcodes, as components in its Markdown.

use posto_core::shortcodes::{Content, Shortcodes};
use posto_core::{BodySyntax, ComponentSyntax, TemplateSyntax};
use posto_richtext::document::LoadedBody;
use posto_richtext::markdown::{parse, round_trip, serialize};
use posto_richtext::model::{check, Attrs, Node, NodeKind};
use posto_richtext::state::{ComponentSlots, EditorConfig, EditorState};
use serde_json::{json, Value};
use std::sync::Arc;

fn syntax(templates: TemplateSyntax, shortcodes: &[(&str, Content)]) -> BodySyntax {
    let shortcodes = shortcodes
        .iter()
        .map(|(name, content)| (name.to_string(), *content));
    let shortcodes: Shortcodes = shortcodes.collect();
    BodySyntax {
        templates,
        components: ComponentSyntax::Shortcodes(Arc::new(shortcodes)),
        unknown: None,
    }
}

fn hugo() -> BodySyntax {
    let site = [
        ("figure", Content::None),
        ("note", Content::Markdown),
        ("mermaid", Content::Verbatim),
    ];
    syntax(TemplateSyntax::HUGO, &site)
}

fn eleventy() -> BodySyntax {
    let site = [("user", Content::None), ("callout", Content::Markdown)];
    syntax(TemplateSyntax::ELEVENTY, &site)
}

fn kinds(doc: &Node) -> Vec<NodeKind> {
    doc.content.iter().map(|node| node.kind).collect()
}

/// The document with its first component changed.
fn with(doc: &Arc<Node>, change: impl Fn(&mut Attrs)) -> Arc<Node> {
    let mut doc = Node::clone(doc);
    let index = kinds(&doc)
        .iter()
        .position(|kind| *kind == NodeKind::MdxComponent);
    let index = index.expect("a component");
    let mut node = Node::clone(&doc.content[index]);
    node.attrs.insert("raw".into(), Value::Null);
    change(&mut node.attrs);
    doc.content[index] = Arc::new(node);
    Arc::new(doc)
}

#[test]
fn blocks() {
    use NodeKind::{MdxComponent, Paragraph, RawBlock};
    let kinds = |markdown: &str| {
        let doc = parse(markdown, &hugo());
        check(&doc).unwrap();
        kinds(&doc)
    };
    assert_eq!(
        kinds("{{< figure src=\"a\" >}}\n\nb"),
        [MdxComponent, Paragraph]
    );
    assert_eq!(
        kinds("a\n{{< figure >}}\nb"),
        [Paragraph, MdxComponent, Paragraph]
    );
    assert_eq!(kinds("{{< note >}}a{{< /note >}}"), [MdxComponent]);
    assert_eq!(kinds("{{% note %}}\n\na\n\n{{% /note %}}"), [MdxComponent]);
    // Others stay as they are, and so do those the page wouldn't build with.
    assert_eq!(kinds("{{< other >}}"), [RawBlock]);
    assert_eq!(kinds("{{< note >}}"), [RawBlock]);
    assert_eq!(kinds("{{< figure >}} text"), [Paragraph]);
    // Values aren't templates in Hugo's content.
    let doc = parse("a {{ b }} {% c %}", &hugo());
    assert_eq!(doc.content[0].child_count(), 1);
}

#[test]
fn content() {
    let doc = parse("{{< note >}}\n* a\n\n{{< note />}}\n{{< /note >}}", &hugo());
    let slot = &doc.content[0].content[0];
    assert_eq!(slot.kind, NodeKind::MdxSlot);
    assert_eq!(kinds(slot), [NodeKind::BulletList, NodeKind::MdxComponent]);
    // Code isn't read as Markdown.
    let code = "{{< mermaid >}}\nA --> B_c\n\n[d](e)\n{{< /mermaid >}}";
    let doc = parse(code, &hugo());
    assert_eq!(doc.content[0].child_count(), 0);
    assert_eq!(doc.content[0].attrs["content"], "\nA --> B_c\n\n[d](e)\n");
}

#[test]
fn written_anew() {
    for markdown in [
        "{{< figure >}}",
        "{{< figure src=\"a_b.jpg\" width=300 >}}",
        "{{< figure \"a b\" 2 >}}",
        "{{< note />}}",
        "{{% note \"tip\" %}}\n\n*a* {{< figure >}}\n\n- b\n\n{{% /note %}}",
        "{{< mermaid >}}\nA --> B_c\n{{< /mermaid >}}",
        "- a\n\n  {{< note >}}\n  b\n  {{< /note >}}",
    ] {
        let doc = parse(markdown, &hugo());
        let doc = posto_richtext::markdown::clear_component_raw(&doc);
        assert_eq!(serialize(&doc, &hugo()), markdown);
        assert!(!round_trip(markdown, &hugo()).loses_content);
    }
    for markdown in [
        "{% user \"a\", page.author %}",
        "{% callout \"warn\" %}\n\n*a*\n\n{% endcallout %}",
    ] {
        let doc = parse(markdown, &eleventy());
        assert_eq!(doc.content[0].kind, NodeKind::MdxComponent);
        let doc = posto_richtext::markdown::clear_component_raw(&doc);
        assert_eq!(serialize(&doc, &eleventy()), markdown);
    }
}

/// Only what's edited changes, however the rest of it is written.
#[test]
fn edits() {
    let markdown = "{{<figure src=`a b.jpg`   width = 300\n  alt=\"A \\\"b\\\"\" >}}\n\nText\n";
    let mut body = LoadedBody::load(markdown, &hugo());
    let doc = body.doc.clone();
    assert_eq!(body.compose(&doc), markdown);
    let doc = with(&doc, |attrs| attrs["props"][1]["value"] = json!("400"));
    assert_eq!(body.compose(&doc), markdown.replace("300", "400"));

    let markdown = "{{% note  \"tip\" %}}\n\n* a\n\n* b\n\n{{%/note%}}\n";
    let body = LoadedBody::load(markdown, &hugo());
    let config = EditorConfig {
        syntax: hugo(),
        ..EditorConfig::default()
    };
    let state = EditorState::new(body.doc.clone(), config);
    let mut place = None;
    body.doc.descendants(|node, at, _, _| {
        if node.text.as_deref() == Some("b") {
            place = Some(at);
        }
        true
    });
    let place = place.unwrap();
    let mut tr = state.tr();
    tr.insert_text("new ", Some((place, place))).unwrap();
    let state = state.apply(tr);
    assert_eq!(state.doc.content[0].attrs["raw"], Value::Null);
    assert_eq!(
        body.original.write(&state.doc),
        markdown.replace("* b", "* new b")
    );
}

#[test]
fn sections_follow_the_shortcode() {
    let config = EditorConfig {
        syntax: hugo(),
        ..EditorConfig::default()
    };
    let doc = parse("{{< note />}}\n\n{{< figure >}}", &hugo());
    let state = EditorState::new(doc, config);
    let slots = |has_default_slot| ComponentSlots {
        slots: Vec::new(),
        has_default_slot,
    };
    let schemas = [("note", slots(true)), ("figure", slots(false))];
    let schemas = schemas.map(|(name, slots)| (name.to_string(), slots));
    let mut tr = state.tr();
    tr.meta.mdx_schemas = Some(Arc::new(schemas.into_iter().collect()));
    let state = state.apply(tr);
    assert_eq!(state.doc.content[0].child_count(), 1);
    assert_eq!(state.doc.content[1].child_count(), 0);
}

#[test]
fn copies() {
    use posto_richtext::clipboard::{copy, paste, PasteInput};
    use posto_richtext::state::Selection;
    let open = |markdown: &str, syntax: BodySyntax| {
        let doc = parse(markdown, &syntax);
        let config = EditorConfig {
            syntax,
            ..EditorConfig::default()
        };
        EditorState::new(doc, config)
    };
    let markdown = "{{< note \"a b\" >}}\n*c*\n{{< /note >}}";
    let state = open(markdown, hugo());
    let selection = Selection::node(&state.doc, 0).unwrap();
    let state = EditorState::with_selection(state.doc.clone(), selection, (*state.config).clone());
    let copied = copy(&state).unwrap();
    let input = PasteInput {
        text: Some(copied.text),
        html: Some(copied.html),
        plain: false,
    };
    let pasted = |syntax: BodySyntax| {
        let state = open("", syntax.clone());
        let state = state.apply(paste(&state, &input).1.unwrap());
        serialize(&state.doc, &syntax).trim_end().to_string()
    };
    assert_eq!(pasted(hugo()), markdown);
    // Where there are no shortcodes, what's in it is left.
    assert_eq!(pasted(BodySyntax::MARKDOWN), "*c*");
}

/// Eleventy runs templates before Markdown, which has to see that what's between
/// the tags isn't part of the HTML around it.
#[test]
fn an_eleventy_file_keeps_its_own_spacing_around_content() {
    for (space, end) in [("\n", "{%"), ("\n\n", "{%"), ("", "{%"), ("\n", "{%-")] {
        let markdown = format!("{{% callout 'a' %}}{space}Text{space}{end} endcallout %}}\n");
        let body = LoadedBody::load(&markdown, &eleventy());
        let config = EditorConfig {
            syntax: eleventy(),
            ..EditorConfig::default()
        };
        let state = EditorState::new(body.doc.clone(), config);
        let mut end = None;
        body.doc.descendants(|node, at, _, _| {
            if node.text.is_some() {
                end = Some(at + node.node_size());
            }
            true
        });
        let mut tr = state.tr();
        tr.insert_text("Q", end.map(|end| (end, end))).unwrap();
        let doc = state.apply(tr).doc;
        let mut body = body;
        assert_eq!(body.compose(&doc), markdown.replace("Text", "TextQ"));
    }
}
