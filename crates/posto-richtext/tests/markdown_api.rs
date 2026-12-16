//! The markdown API around parse and serialize: managed imports, media
//! insertion (ported from `packages/editor/test/markdownMedia*.test.ts`) and
//! the round-trip loss report.

use posto_richtext::document::{body_component_names, LoadedBody, ManagedImports};
use posto_richtext::markdown::media::{
    media_html, media_kind, media_node, media_output_path, public_media_output_path, MediaKind,
    MediaPick,
};
use posto_richtext::markdown::{
    ensure_trailing_paragraph, round_trip, serialize, would_lose_content, MarkdownOptions,
};
use posto_richtext::model::{Attrs, Node, NodeKind};
use serde_json::json;
use std::sync::Arc;

fn pick(output_path: &str, label: &str, kind: MediaKind, alt: Option<&str>) -> MediaPick {
    MediaPick {
        output_path: output_path.into(),
        label: label.into(),
        kind,
        alt: alt.map(String::from),
    }
}

/// Inserts the pick into an empty markdown editor and serializes it.
fn render_pick(pick: &MediaPick) -> String {
    let node = media_node(pick).expect("node");
    let doc = if node.kind.is_inline() {
        let paragraph = Arc::new(Node::new(NodeKind::Paragraph, Attrs::new(), vec![node]));
        Arc::new(Node::new(NodeKind::Doc, Attrs::new(), vec![paragraph]))
    } else {
        Arc::new(Node::new(NodeKind::Doc, Attrs::new(), vec![node]))
    };
    serialize(&ensure_trailing_paragraph(&doc), MarkdownOptions::MARKDOWN)
}

#[test]
fn media_kinds_and_nodes() {
    assert_eq!(media_kind("photo.webp"), MediaKind::Image);
    assert_eq!(media_kind("scan.bmp"), MediaKind::Image);
    assert_eq!(media_kind("guide.pdf"), MediaKind::Link);
    assert_eq!(media_kind("font.woff2"), MediaKind::Link);
    assert_eq!(media_kind("theme.mp3"), MediaKind::Audio);
    assert_eq!(media_kind("trailer.mp4"), MediaKind::Video);

    let link = media_node(&pick("/guide.pdf", "guide.pdf", MediaKind::Link, None)).expect("link");
    let link = serde_json::to_value(link.as_ref()).expect("json");
    assert_eq!(link["text"], "guide.pdf");
    assert_eq!(link["marks"][0]["attrs"]["href"], "/guide.pdf");

    let image = media_node(&pick(
        "/photo.webp",
        "photo.webp",
        MediaKind::Image,
        Some("A photo"),
    ))
    .expect("image");
    let image = serde_json::to_value(image.as_ref()).expect("json");
    assert_eq!(image["type"], "image");
    assert_eq!(image["attrs"]["src"], "/photo.webp");
    assert_eq!(image["attrs"]["alt"], "A photo");

    let video = pick("/media/trailer.mp4", "trailer.mp4", MediaKind::Video, None);
    assert_eq!(
        media_html(&video).as_deref(),
        Some("<video controls src=\"/media/trailer.mp4\"></video>")
    );
    let audio = pick("/media/theme.mp3", "theme.mp3", MediaKind::Audio, None);
    assert_eq!(
        media_html(&audio).as_deref(),
        Some("<audio controls src=\"/media/theme.mp3\"></audio>")
    );
    let node = media_node(&video).expect("video");
    assert_eq!(
        serde_json::to_value(node.as_ref()).expect("json"),
        json!({"type": "htmlBlock", "attrs": {"source": "<video controls src=\"/media/trailer.mp4\"></video>"}})
    );
}

#[test]
fn media_markdown_output() {
    let image = pick(
        "/images/photo.jpg",
        "photo.jpg",
        MediaKind::Image,
        Some("Summer photo"),
    );
    assert_eq!(render_pick(&image), "![Summer photo](/images/photo.jpg)");
    let link = pick("/downloads/guide.pdf", "guide.pdf", MediaKind::Link, None);
    assert_eq!(render_pick(&link), "[guide.pdf](/downloads/guide.pdf)");
    let audio = pick("/media/theme.mp3", "theme.mp3", MediaKind::Audio, None);
    assert_eq!(
        render_pick(&audio),
        "<audio controls src=\"/media/theme.mp3\"></audio>\n\n"
    );
}

#[test]
fn media_paths() {
    assert_eq!(
        public_media_output_path("/site", "/site/public/files/Guide (final) #1.pdf").as_deref(),
        Some("/files/Guide%20%28final%29%20%231.pdf")
    );
    assert_eq!(
        public_media_output_path("/site", "/outside/guide.pdf"),
        None
    );
    assert_eq!(
        public_media_output_path(
            "C:\\Projects\\Site",
            "C:\\Projects\\Site\\public\\files\\Guide (final) #1.pdf"
        )
        .as_deref(),
        Some("/files/Guide%20%28final%29%20%231.pdf")
    );
    assert_eq!(
        public_media_output_path("C:\\Projects\\Site", "D:\\outside\\guide.pdf"),
        None
    );
    assert_eq!(
        public_media_output_path("C:\\Projects\\Site", "c:\\projects\\site\\public\\hero.png")
            .as_deref(),
        Some("/hero.png")
    );
    assert_eq!(
        media_output_path(
            "/site",
            "/site/src/content/posts/hello.mdx",
            "/site/public/images/hero.png"
        ),
        "/images/hero.png"
    );
    assert_eq!(
        media_output_path(
            "/site",
            "/site/src/content/posts/hello.mdx",
            "/site/src/assets/hero.png"
        ),
        "../../assets/hero.png"
    );
}

#[test]
fn managed_imports() {
    let value = "import Card from \"../Card.astro\";\nimport Unused from \"../Unused.astro\";\nimport \"../global.css\";\n\n<Card />\n";
    let mut loaded = LoadedBody::load(value, MarkdownOptions::MDX);
    assert_eq!(loaded.body, "<Card />\n");
    assert_eq!(loaded.imports.list().len(), 3);
    // Unused imports stay pinned; used ones and side-effect ones are kept.
    let doc = loaded.doc.clone();
    assert_eq!(
        loaded.compose(&doc),
        "import Card from \"../Card.astro\";\nimport Unused from \"../Unused.astro\";\nimport \"../global.css\";\n\n<Card />"
    );
    // Once the body stops using Card, its import goes for good.
    assert_eq!(
        loaded.imports.compose("text"),
        "import Unused from \"../Unused.astro\";\nimport \"../global.css\";\n\ntext"
    );
    assert_eq!(
        loaded.imports.compose("<Card />"),
        "import Unused from \"../Unused.astro\";\nimport \"../global.css\";\n\n<Card />"
    );
    loaded
        .imports
        .add("import Card from \"../Card.astro\";", "Card");
    assert!(loaded.imports.imports("Card"));

    let mut plain = ManagedImports::new(&[], "", MarkdownOptions::MARKDOWN);
    assert_eq!(plain.compose("import x"), "import x");
    let names: Vec<String> = body_component_names("<A.B x/> <C> <d> <E\n")
        .into_iter()
        .collect();
    assert_eq!(names, ["A", "C", "E"]);
}

#[test]
fn round_trip_report() {
    let options = MarkdownOptions::MARKDOWN;
    let clean = round_trip("# Title\n\nSome *text* and [a link](/x).", options);
    assert!(clean.unchanged && !clean.loses_content);

    // Harmless rewrites: bullets, reference links.
    let rewritten = round_trip("* one\n* two\n\n[ref][r]\n\n[r]: /url", options);
    assert!(!rewritten.unchanged);
    assert!(!rewritten.loses_content, "{:?}", rewritten.reasons);

    // Tables, entities, task lists and comments don't survive.
    assert!(would_lose_content(
        "| a | b |\n| - | - |\n| 1 | 2 |",
        options
    ));
    assert!(would_lose_content("&copy; 2024", options));
    assert!(would_lose_content("- [ ] todo", options));
    assert!(would_lose_content("a\n\n<!-- note -->\n\nb", options));
    // An escape that the editor drops turns text into a heading.
    assert!(would_lose_content("\\# not a heading", options));
    // A document the schema rejects.
    assert!(would_lose_content("**`code` in bold**", options));

    // MDX cards come back verbatim.
    let mdx = round_trip(
        "<Card title=\"x\">\n\nHello\n\n</Card>",
        MarkdownOptions::MDX,
    );
    assert!(!mdx.loses_content, "{:?}", mdx.reasons);
}

#[test]
fn images_side_by_side_stay_separate() {
    let options = MarkdownOptions::for_path("post.mdx");
    let markdown = "![b](b.png)![a](a.png)\n\nText";
    let doc = LoadedBody::load(markdown, options).doc;
    let kinds: Vec<_> = doc.content[0]
        .content
        .iter()
        .map(|node| node.kind)
        .collect();
    assert_eq!(kinds, [NodeKind::Image, NodeKind::Image]);
    assert_eq!(serialize(&doc, options), markdown);
}
