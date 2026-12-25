//! The markdown API around parse and serialize: managed imports, media
//! insertion (ported from `packages/editor/test/markdownMedia*.test.ts`) and
//! the round-trip loss report.

use posto_core::project::adapter::{ComponentRef, ProjectAdapter};
use posto_core::project::astro::ASTRO_ADAPTER;
use posto_core::{DirFile, PathKind, ProjectIo};
use posto_richtext::document::{used_names, LoadedBody, ManagedImports};
use posto_richtext::markdown::media::{
    media_html, media_kind, media_node, media_output_path, public_media_output_path, MediaKind,
    MediaPick,
};
use posto_richtext::markdown::{
    ensure_trailing_paragraph, round_trip, serialize, would_lose_content, MarkdownOptions,
};
use posto_richtext::model::{Attrs, Node, NodeKind};
use posto_richtext::state::{EditorConfig, EditorState, Selection};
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
    let mut plain = ManagedImports::new(&[], "", MarkdownOptions::MARKDOWN);
    assert_eq!(plain.compose("import x"), "import x");
    let names: Vec<String> = used_names("<A.B x/> <C> <d> <E\n").into_iter().collect();
    assert_eq!(names, ["A", "C", "E"]);
}

/// What saving gives once `body` is all that's left below `imports`.
fn compose_after(value: &str, body: &str) -> String {
    let mut loaded = LoadedBody::load(value, MarkdownOptions::MDX);
    loaded.imports.compose(body)
}

#[test]
fn an_import_stays_while_any_of_its_names_is_used() {
    let import = "import Chart, { rows } from \"../Chart.astro\";";
    let value = format!("{import}\n\n<Chart />\n\n{{rows.length}}");
    let kept = [
        "{rows.length}",
        "Text {rows.length} more",
        "<Other data={rows} />",
        "{list.map(() => <p>Don't {rows[0]}</p>)}",
        "{/* it's } */ rows}",
        "export const total = [\n  1,\n\n  ...rows,\n];",
        "<Chart.Legend />",
    ];
    for body in kept {
        assert_eq!(compose_after(&value, body), format!("{import}\n\n{body}"));
    }
    for body in ["Two rows", "\\{rows}", "import { rows } from './other';"] {
        assert_eq!(compose_after(&value, body), body);
    }

    let namespace = "import * as ui from '../ui';";
    let value = format!("{namespace}\n\n<ui.Button />");
    assert_eq!(compose_after(&value, "<ui.Button />"), value);
    assert_eq!(compose_after(&value, "Text"), "Text");
}

#[test]
fn import_statements_keep_their_lines_and_comments() {
    for imports in [
        "import Card\n  from '../Card.astro';",
        "import A from './a'; // {\nimport B from './b';\n// about b\n/* and\n more */",
        "import {\n  // one }\n  a,\n} from './a';",
    ] {
        let value = format!("{imports}\n\n<A /><B /><Card />{{a}}");
        let mut loaded = LoadedBody::load(&value, MarkdownOptions::MDX);
        assert_eq!(loaded.body, "<A /><B /><Card />{a}");
        let body = loaded.body.clone();
        assert_eq!(loaded.imports.compose(&body), value);
    }
}

#[test]
fn deleting_a_component_keeps_an_import_an_expression_uses() {
    let after = |used: &str| {
        let markdown = format!(
            "Text\n\nimport Chart, {{ rows }} from './Chart.astro';\n\n<Chart />\n\n{used}"
        );
        let doc = LoadedBody::load(&markdown, MarkdownOptions::MDX).doc;
        let mut chart = None;
        doc.descendants(|node, position, _, _| {
            if node.kind == NodeKind::MdxComponent {
                chart = Some((position, position + node.node_size()));
            }
            true
        });
        let (from, to) = chart.expect("a component");
        let config = EditorConfig {
            mdx: true,
            ..EditorConfig::default()
        };
        let state = EditorState::with_selection(doc, Selection::text_unchecked(1, 1), config);
        let mut tr = state.tr();
        tr.delete(from, to).expect("deletes");
        serialize(&state.apply(tr).doc, MarkdownOptions::MDX)
    };
    assert!(after("{rows.length}").contains("import Chart"));
    assert!(!after("rows").contains("import Chart"));
}

struct Files(Vec<(&'static str, &'static str)>);

impl ProjectIo for Files {
    fn path_exists(&self, path: &str, _: Option<PathKind>) -> Result<bool, String> {
        Ok(self.0.iter().any(|(known, _)| *known == path))
    }
    fn read_text_file_optional(&self, path: &str) -> Result<Option<String>, String> {
        let found = self.0.iter().find(|(known, _)| *known == path);
        Ok(found.map(|(_, text)| text.to_string()))
    }
    fn list_dir_files_optional(&self, _: &str, _: &[&str]) -> Result<Option<Vec<DirFile>>, String> {
        Ok(None)
    }
}

#[test]
fn inserted_components_get_a_name_of_their_own() {
    let io = Files(vec![
        (
            "/site/tsconfig.json",
            r#"{"compilerOptions": {"paths": {"@/*": ["./src/*"]}}}"#,
        ),
        ("/site/src/components/blog/Card.astro", ""),
        ("/site/src/components/home/Card.astro", ""),
        (
            "/site/src/components/index.ts",
            "export { default as Promo } from './blog/Card.astro';",
        ),
        ("/site/src/components/ui.tsx", "export function Button() {}"),
    ]);
    let source = ASTRO_ADAPTER
        .capabilities()
        .component_blocks
        .expect("blocks");
    let component = |name: &str, file: &str, export: Option<&str>| ComponentRef {
        name: name.into(),
        path: format!("/site/src/components/{file}"),
        export: export.map(str::to_string),
    };
    let insert = |value: &str, component: &ComponentRef| {
        let mut loaded = LoadedBody::load(value, MarkdownOptions::MDX);
        let doc = loaded.doc.clone();
        let path = "/site/src/pages/a.mdx";
        let name = loaded
            .imports
            .add_component(component, source, path, &doc, &io);
        let statements = loaded.imports.list().iter();
        let last = statements.last().map(|import| import.statement.clone());
        (name, last.unwrap_or_default())
    };
    let blog = component("Card", "blog/Card.astro", None);
    let home = component("Card", "home/Card.astro", None);
    let written = |name: &str, statement: &str| (name.to_string(), statement.to_string());

    let blog_import = "import Card from '../components/blog/Card.astro';";
    assert_eq!(insert("", &blog), written("Card", blog_import));
    let value = format!("{blog_import}\n\n<Card />");
    assert_eq!(insert(&value, &blog), written("Card", blog_import));
    assert_eq!(
        insert(&value, &home),
        written(
            "Card2",
            "import Card2 from '../components/home/Card.astro';"
        )
    );
    // The same component by another name, an alias or an index file.
    let aliased = "import Post from '@/components/blog/Card.astro';";
    assert_eq!(insert(aliased, &blog), written("Post", aliased));
    let promo = "import { Promo } from '../components';";
    assert_eq!(insert(promo, &blog), written("Promo", promo));
    // Names an export or a later import has, or that MDX uses itself.
    let value = "Text\n\nexport const Card = 1;\n\nText\n\nimport Card2 from './x.astro';";
    assert_eq!(insert(value, &home).0, "Card3");
    assert_eq!(
        insert("", &component("Content", "Content.astro", None)).0,
        "Content2"
    );
    let button = component("Button", "ui.tsx", Some("Button"));
    assert_eq!(
        insert("", &button),
        written("Button", "import { Button } from '../components/ui.tsx';")
    );
    assert_eq!(
        insert("import Button from './b.astro';", &button),
        written(
            "Button2",
            "import { Button as Button2 } from '../components/ui.tsx';"
        )
    );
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
