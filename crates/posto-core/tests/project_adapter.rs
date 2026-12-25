//! Port of `packages/core/test/project-adapter.test.ts`.

mod project_support;

use posto_core::project::adapter::{
    invalidation_scopes_for_paths, invalidation_scopes_for_rules, routes_equal, ComponentRef,
    FileRoute, InvalidationRule, InvalidationScope, PathMatcher, ProjectAdapter,
};
use posto_core::project::astro::ASTRO_ADAPTER;
use posto_core::project::generic::{ELEVENTY_ADAPTER, GENERIC_ADAPTER};
use posto_core::SiteConfig;
use project_support::MemoryIo;
use serde_json::json;

fn route(route: &str, certain: bool) -> Option<FileRoute> {
    Some(FileRoute {
        route: route.into(),
        certain,
    })
}

#[test]
fn astro_routes_are_adapter_owned() {
    assert_eq!(
        ASTRO_ADAPTER.route_for_file("/site", "/site/src/pages/about.mdx", ""),
        route("/about", true)
    );
    assert_eq!(
        ASTRO_ADAPTER.route_for_file("/site", "/site/src/content/posts/hello.md", ""),
        route("/posts/hello", false)
    );
    assert_eq!(
        GENERIC_ADAPTER.route_for_file("/site", "/site/src/pages/about.mdx", ""),
        None
    );
}

#[test]
fn astro_content_routes_use_the_frontmatter_slug() {
    assert_eq!(
        ASTRO_ADAPTER.route_for_file(
            "/site",
            "/site/src/content/posts/hello.md",
            "---\nslug: welcome\n---"
        ),
        route("/posts/welcome", false)
    );
    assert_eq!(
        ASTRO_ADAPTER.route_for_file(
            "/site",
            "/site/src/content/posts/hello.md",
            "+++\nslug = 'welcome'\n+++\n"
        ),
        route("/posts/welcome", false)
    );
}

#[test]
fn preview_routes_ignore_a_trailing_slash() {
    assert!(routes_equal("/blog/first-post", "/blog/first-post/"));
    assert!(routes_equal("/", "/"));
    assert!(!routes_equal("/blog/first-post", "/blog/second-post/"));
}

#[test]
fn astro_owns_its_entry_id_behavior() {
    let ids = ASTRO_ADAPTER.capabilities().entry_ids.unwrap();
    assert_eq!(ids.derive("Hello World/index.md", None), "hello-world");
    assert_eq!(ids.derive("post.md", Some("custom-id")), "custom-id");
    assert!(GENERIC_ADAPTER.capabilities().entry_ids.is_none());
}

#[test]
fn eleventy_supplies_a_conservative_markdown_route() {
    assert_eq!(
        ELEVENTY_ADAPTER.route_for_file("/site", "/site/posts/hello.md", ""),
        route("/posts/hello/", false)
    );
    assert_eq!(
        ELEVENTY_ADAPTER
            .route_for_file("/site", "/site/index.md", "")
            .unwrap()
            .route,
        "/"
    );
    assert_eq!(
        ELEVENTY_ADAPTER
            .route_for_file("/site", "/site/posts/index.markdown", "")
            .unwrap()
            .route,
        "/posts/"
    );
    assert_eq!(
        ELEVENTY_ADAPTER.route_for_file("/site", "/other/post.md", ""),
        None
    );
}

#[test]
fn eleventy_proves_the_seam_without_framework_only_capabilities() {
    let capabilities = ELEVENTY_ADAPTER.capabilities();
    assert!(!capabilities.derives_collections);
    assert!(capabilities.entry_ids.is_none());
    assert_eq!(
        ELEVENTY_ADAPTER
            .load_derived_config("/site", &MemoryIo::default())
            .unwrap(),
        None
    );
}

#[test]
fn invalidations_return_only_affected_refresh_scopes() {
    use InvalidationScope::*;
    let scopes = |adapter: &dyn ProjectAdapter, path: &str| {
        invalidation_scopes_for_paths(adapter, "/site", &[path], None)
    };
    assert_eq!(
        scopes(&ASTRO_ADAPTER, "/site/src/content.config.ts"),
        [DerivedConfig, ComponentSchemas]
    );
    for path in ["src/types.ts", "src/lib/ui/types.ts", "tsconfig.json"] {
        let path = format!("/site/{path}");
        // Both the content config and components may import it.
        assert_eq!(
            scopes(&ASTRO_ADAPTER, &path),
            [DerivedConfig, ComponentSchemas],
            "{path}"
        );
    }
    assert_eq!(
        scopes(&ASTRO_ADAPTER, "/site/app/content.config.mjs"),
        [DerivedConfig]
    );
    assert_eq!(scopes(&ASTRO_ADAPTER, "/site/src/content/a.mdx"), []);
    assert_eq!(
        scopes(&GENERIC_ADAPTER, "/site/astro.config.mjs"),
        [ProjectType]
    );
    for path in ["/site/.astro", "/site/content", "/site/archetypes"] {
        assert_eq!(scopes(&GENERIC_ADAPTER, path), [ProjectType], "{path}");
    }
    assert!(scopes(&ASTRO_ADAPTER, "/site/components/callout.astro").contains(&ComponentSchemas));
    assert!(scopes(&GENERIC_ADAPTER, "/site/public/CNAME").contains(&SiteUrl));
    assert!(scopes(&ASTRO_ADAPTER, "/site/astro.config.mjs").contains(&SiteUrl));
}

#[test]
fn glob_invalidations_preserve_recursive_wildcard_semantics() {
    let rules = [InvalidationRule {
        paths: vec![PathMatcher::glob("/site/a/**/b/*.md")],
        refresh: InvalidationScope::DerivedConfig,
    }];
    assert_eq!(
        invalidation_scopes_for_rules(&rules, &["/site/a/nested/deep/b/post.md"]),
        [InvalidationScope::DerivedConfig]
    );
    assert_eq!(
        invalidation_scopes_for_rules(&rules, &["/site/a/nested/b/post.txt"]),
        []
    );
}

#[test]
fn astro_component_capabilities_provide_neutral_refs_fields_slots_and_imports() {
    let source = ASTRO_ADAPTER.capabilities().component_blocks.unwrap();
    let component_path = "/site/src/components/callout.astro";
    let island_path = "/site/components/counter.tsx";
    let io = MemoryIo::new([
        (
            component_path,
            "---\ninterface Props { title: string; count?: number; payload: Date }\n---\n<slot /><slot name=\"footer\" />",
        ),
        (island_path, "export default function Counter() {}"),
    ]);
    let refs = source.list_components("/site", &io).unwrap();
    assert_eq!(
        refs,
        [
            ComponentRef {
                name: "Callout".into(),
                path: component_path.into(),
                export: None,
            },
            ComponentRef {
                name: "Counter".into(),
                path: island_path.into(),
                export: None,
            },
        ]
    );
    let config = SiteConfig::default();
    let fields = source
        .component_fields(&refs[0], &io, Some(&config))
        .unwrap()
        .unwrap();
    let summary: Vec<_> = fields
        .fields
        .iter()
        .map(|field| {
            (
                field.name.clone(),
                field.kind.clone(),
                serde_json::to_value(&field.options).unwrap(),
            )
        })
        .collect();
    assert_eq!(
        summary,
        [
            (
                "title".into(),
                "string".into(),
                json!({ "mdxDeclaredType": "string" })
            ),
            (
                "count".into(),
                "number".into(),
                json!({ "mdxDeclaredType": "number" })
            ),
            (
                "payload".into(),
                "text".into(),
                json!({ "mdxRawType": "Date", "mdxDeclaredType": "Date" })
            ),
        ]
    );
    assert_eq!(fields.fields[0].required, Some(true));
    assert_eq!(fields.slots, Some(vec!["footer".to_string()]));
    assert_eq!(fields.has_default_slot, Some(true));
    assert_eq!(
        source
            .import_for(&refs[0], "/site/src/content/post.mdx", "Callout", &io)
            .unwrap(),
        "import Callout from '../components/callout.astro';"
    );
    assert_eq!(
        source
            .component_fields(&refs[1], &io, Some(&config))
            .unwrap(),
        None
    );

    let without_props = |script: &str| {
        let path = "/site/src/components/empty.astro";
        let file = format!("---\n{script}\n---\n<div>{{title}}</div>");
        let component = ComponentRef {
            name: "Empty".into(),
            path: path.into(),
            export: None,
        };
        source
            .component_fields(&component, &MemoryIo::new([(path, file.as_str())]), None)
            .unwrap()
            .unwrap()
    };
    // It takes none, so there's nothing to say.
    assert_eq!(without_props("const title = 'hello';").diagnostics, []);
    let without_props = without_props("const { title } = Astro.props;");
    assert_eq!(without_props.diagnostics.len(), 1);
    assert_eq!(
        without_props.diagnostics[0].code,
        "component-props-not-found"
    );
    assert_eq!(without_props.diagnostics[0].feature, "component-blocks");
}

#[test]
fn hugo_shortcodes_come_from_the_site_its_theme_and_hugo() {
    use posto_core::project::adapter::SiteComponents;
    use posto_core::project::detect::ProjectType;
    use posto_core::project::registry::project_adapter;
    use posto_core::shortcodes::{Content, TagForm};
    use posto_core::ComponentSyntax;
    let io = MemoryIo::new([
        ("/site/hugo.toml", "theme = [\"b\", \"a\"]"),
        (
            "/site/layouts/shortcodes/note.html",
            "{{ .Inner | markdownify }}{{ .Get 0 }}",
        ),
        (
            "/site/layouts/_shortcodes/ui/card.html",
            "{{ .Get \"title\" }}",
        ),
        (
            "/site/layouts/_shortcodes/figure.html",
            "{{ .Get \"file\" }}",
        ),
        (
            "/site/themes/a/layouts/shortcodes/note.html",
            "{{ .Get \"not-this\" }}",
        ),
        (
            "/site/themes/a/layouts/shortcodes/code.en.html",
            "{{ .Inner }}",
        ),
        ("/site/themes/unused/layouts/shortcodes/other.html", ""),
        ("/site/_vendor/modules.txt", "# example.org/m v1.0.0"),
        (
            "/site/_vendor/example.org/m/layouts/_shortcodes/mod.html",
            "",
        ),
    ]);
    let adapter = project_adapter(ProjectType::Hugo);
    let source = adapter.capabilities().component_blocks.unwrap();
    assert_eq!(source.form(), TagForm::Angle);
    let site = SiteComponents::load(Some(source), "/site", &SiteConfig::default(), &io);
    let names = |name: &str| -> Vec<&str> {
        let fields = site.fields[name].fields.iter();
        fields.map(|field| field.name.as_str()).collect()
    };
    assert_eq!(names("note"), ["0"]);
    assert_eq!(names("ui/card"), ["title"]);
    assert_eq!(names("figure"), ["file"]);
    assert!(names("youtube").contains(&"id"));
    assert!(site.fields.contains_key("mod") && !site.fields.contains_key("other"));

    let content = |source: &str| site.shortcodes.scan(source).map(|tag| tag.content);
    assert_eq!(
        content("{{< note >}}a{{< /note >}}"),
        Some(Content::Markdown)
    );
    assert_eq!(
        content("{{< code >}}a{{< /code >}}"),
        Some(Content::Verbatim)
    );
    assert_eq!(content("{{< figure >}}"), Some(Content::None));

    let syntax = |kind, path| project_adapter(kind).body_syntax(path, &site.shortcodes);
    let hugo = syntax(ProjectType::Hugo, "/site/content/a.md");
    assert!(matches!(hugo.components, ComponentSyntax::Shortcodes(_)));
    assert!(!hugo.templates.output && hugo.templates.shortcodes);
    let astro = syntax(ProjectType::Astro, "/site/a.md");
    assert!(astro.templates.is_none() && !astro.has_components());
    assert!(syntax(ProjectType::Astro, "/site/a.mdx").is_mdx());
    assert!(syntax(ProjectType::Jekyll, "/site/a.md").templates.tags);
}

#[test]
fn eleventy_shortcodes_come_from_the_config_and_what_it_imports() {
    use posto_core::project::adapter::SiteComponents;
    use posto_core::project::detect::ProjectType;
    use posto_core::project::registry::project_adapter;
    use posto_core::shortcodes::{Content, TagForm};
    use posto_core::Label;
    let load = |files: &[(&str, &str)]| {
        let io = MemoryIo::new(files.iter().copied());
        let source = project_adapter(ProjectType::Eleventy)
            .capabilities()
            .component_blocks;
        SiteComponents::load(source, "/site", &SiteConfig::default(), &io)
    };
    let labels = |site: &SiteComponents, name: &str| -> Vec<(String, String)> {
        let fields = site.fields[name].fields.iter().map(|field| {
            let Some(Label::Text(label)) = &field.label else {
                panic!("no label");
            };
            (label.clone(), field.kind.clone())
        });
        fields.collect()
    };
    let row = |label: &str, kind: &str| (label.to_string(), kind.to_string());
    let site = load(&[
        (
            "/site/eleventy.config.js",
            r#"
import { avatar } from "./config/shortcodes.js";
import * as all from "./config/shortcodes.js";
import tabs from "./config/tabs.js";
import plugin from "@11ty/something";
export default function (config) {
  const local = (a) => a;
  config.addPlugin(plugin);
  config.addPlugin(tabs);
  config.addShortcode("user", function (name, wide = false, size = 3) {});
  config.addShortcode("avatar", avatar);
  config.addAsyncShortcode("other", all.other);
  config.addShortcode("local", local);
  config.addPairedShortcode("callout", (content, level = "info", { a }) => content);
  config.addPairedShortcode("highlight", (code, language) => code);
  config.addFilter("notThis", (a) => a);
  config.addShortcode(name, (a) => a);
}
"#,
        ),
        (
            "/site/config/shortcodes.js",
            "export function avatar(slug) {}\nexport const other = async (x, y) => {};",
        ),
        (
            "/site/config/tabs.js",
            "export default (config) => { config.addPairedShortcode(\"tabs\", (content, id) => {}) }",
        ),
    ]);
    assert_eq!(
        labels(&site, "user"),
        [
            row("name", "string"),
            row("wide", "boolean"),
            row("size", "number")
        ]
    );
    assert_eq!(labels(&site, "avatar"), [row("slug", "string")]);
    assert_eq!(
        labels(&site, "other"),
        [row("x", "string"), row("y", "string")]
    );
    assert_eq!(labels(&site, "local"), [row("a", "string")]);
    assert_eq!(
        labels(&site, "callout"),
        [row("level", "string"), row("Parameter 2", "string")]
    );
    assert_eq!(labels(&site, "tabs"), [row("id", "string")]);
    assert_eq!(site.fields.len(), 7);
    let content = |source: &str| {
        let tag = site.shortcodes.scan(source)?;
        Some((tag.form, tag.content))
    };
    let callout = "{% callout %}a{% endcallout %}";
    assert_eq!(content(callout), Some((TagForm::Tag, Content::Markdown)));
    let code = "{% highlight \"js\" %}a{% endhighlight %}";
    assert_eq!(content(code), Some((TagForm::Tag, Content::Verbatim)));
    for source in [
        "{% if user %}",
        "{% for a in b %}",
        "{% endcallout %}",
        "{% user | x %}",
    ] {
        let read = site.shortcodes.scan(source);
        assert!(read.is_none() || source.contains('|'), "{source}");
    }

    let site = load(&[(
        "/site/.eleventy.js",
        "module.exports = function (c) { require('./more.js')(c); c.addShortcode('a', (b) => b); };",
    ), (
        "/site/more.js",
        "module.exports = (c) => c.addPairedShortcode('d', (e, f) => e);",
    )]);
    assert_eq!(labels(&site, "a"), [row("b", "string")]);
    assert_eq!(labels(&site, "d"), [row("f", "string")]);
}
