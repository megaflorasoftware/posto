//! Port of `packages/core/test/project-adapter.test.ts`.

mod project_support;

use posto_core::project::adapter::{
    invalidation_scopes_for_paths, invalidation_scopes_for_rules, ComponentRef, InvalidationRule,
    InvalidationScope,
};
use posto_core::project::astro::ASTRO_ADAPTER;
use posto_core::project::content_source::ContentSource as _;
use posto_core::project::detect::ProjectType;
use posto_core::project::entry_ids::EntryFile;
use posto_core::project::registry::project_adapter;
use posto_core::project::{Project, SiteView};
use posto_core::SiteConfig;
use project_support::MemoryIo;
use serde_json::json;

#[test]
fn astro_owns_its_entry_id_behavior() {
    let ids = ASTRO_ADAPTER.capabilities().entry_ids.unwrap();
    let entry = EntryFile::at("Hello World/index.md");
    assert_eq!(ids.derive(&entry), "hello-world");
    let fields = [("slug".to_string(), "custom-id".to_string())].into();
    let entry = EntryFile {
        fields: Some(&fields),
        ..EntryFile::at("post.md")
    };
    assert_eq!(ids.derive(&entry), "custom-id");
    assert!(!Project::from(ProjectType::Generic).has_entry_ids());
}

#[test]
fn invalidations_return_only_affected_refresh_scopes() {
    use posto_core::project::detect::ProjectType as Kind;
    use InvalidationScope::*;
    let scopes = |kind: Kind, path: &str| {
        invalidation_scopes_for_paths(&kind.into(), "/site", &[path], None)
    };
    assert_eq!(
        scopes(Kind::Astro, "/site/src/content.config.ts"),
        [DerivedConfig, ComponentSchemas, SiteUrl, Routes]
    );
    // Any script can have a constant that the config uses, or a function that
    // a page's paths come from.
    for path in [
        "app/content.config.mjs",
        "src/lib/ui/types.ts",
        "tsconfig.json",
    ] {
        let path = format!("/site/{path}");
        let expected = [DerivedConfig, ComponentSchemas, SiteUrl, Routes];
        assert_eq!(scopes(Kind::Astro, &path), expected, "{path}");
    }
    assert!(scopes(Kind::Astro, "/site/app/pages/a/[id].astro").contains(&Routes));
    assert!(scopes(Kind::Astro, "/site/app/components/a.astro").contains(&ComponentSchemas));
    let adapters = [
        (Kind::Eleventy, "eleventy.config.js", "src/posts/list.njk"),
        (
            Kind::Hugo,
            "config/_default/hugo.toml",
            "layouts/single.html",
        ),
        (Kind::Jekyll, "_config.yml", "about.html"),
    ];
    for (kind, settings, template) in adapters {
        let of = |path: &str| scopes(kind, &format!("/site/{path}"));
        assert!(of(settings).contains(&SiteUrl) && of(settings).contains(&Routes));
        assert_eq!(of(template), [Routes], "{template}");
        // Hugo's fields come from its pages.
        let content = match settings.starts_with("config/") {
            true => vec![DerivedConfig],
            false => Vec::new(),
        };
        assert_eq!(of("content/a.md"), content, "{settings}");
    }
    // A folder's data says what its entries inherit.
    let data = "/site/src/posts/posts.json";
    assert_eq!(scopes(Kind::Eleventy, data), [Routes, DerivedConfig]);
    assert_eq!(scopes(Kind::Jekyll, "/site/_data/nav.yml"), [DerivedConfig]);
    assert_eq!(scopes(Kind::Astro, "/site/src/content/a.mdx"), []);
    assert_eq!(
        scopes(Kind::Generic, "/site/astro.config.mjs"),
        [ProjectType]
    );
    for path in ["/site/.astro", "/site/content", "/site/archetypes"] {
        assert_eq!(scopes(Kind::Generic, path), [ProjectType], "{path}");
    }
    assert!(scopes(Kind::Astro, "/site/components/callout.astro").contains(&ComponentSchemas));
    assert!(scopes(Kind::Generic, "/site/public/CNAME").contains(&SiteUrl));
    assert!(scopes(Kind::Astro, "/site/astro.config.mjs").contains(&SiteUrl));
}

#[test]
fn glob_invalidations_preserve_recursive_wildcard_semantics() {
    let rules = [InvalidationRule::new(
        InvalidationScope::DerivedConfig,
        ["a/**/b/*.md"],
    )];
    assert_eq!(
        invalidation_scopes_for_rules(&rules, &["a/nested/deep/b/post.md"]),
        [InvalidationScope::DerivedConfig]
    );
    assert_eq!(
        invalidation_scopes_for_rules(&rules, &["a/nested/b/post.txt"]),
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
    let own = project_adapter(ProjectType::Hugo).content().unwrap();
    let source = own.capabilities().component_blocks.unwrap();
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

    let config = SiteConfig::default();
    let view = SiteView {
        root: "/site",
        config: &config,
        io: &io,
    };
    let syntax = |kind, path| {
        let project = Project::from(kind);
        project.body_syntax(&view, path, &project.components(&view))
    };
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
    use posto_core::shortcodes::{Content, TagForm};
    use posto_core::Label;
    let load = |files: &[(&str, &str)]| {
        let io = MemoryIo::new(files.iter().copied());
        let own = project_adapter(ProjectType::Eleventy).content().unwrap();
        let source = own.capabilities().component_blocks;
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
  if (process.env.X) config.addShortcode("sometimes", (when) => when);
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
    assert_eq!(labels(&site, "sometimes"), [row("when", "string")]);
    assert_eq!(site.fields.len(), 8);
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

    let site = load(&[
        (
            "/site/.eleventy.js",
            "const { g } = require('./functions');\n\
         module.exports = function (c) { require('./more.js')(c); c.addShortcode('a', inner);\n\
         c.addShortcode('g', g); function inner(b) { return b; } };",
        ),
        (
            "/site/more.js",
            "module.exports = (c) => c.addPairedShortcode('d', (e, f) => e);",
        ),
        ("/site/functions.js", "module.exports = { g: (h) => h };"),
    ]);
    assert_eq!(labels(&site, "a"), [row("b", "string")]);
    assert_eq!(labels(&site, "d"), [row("f", "string")]);
    assert_eq!(labels(&site, "g"), [row("h", "string")]);
}

/// A pull can change thousands of files, and every glob was compiled for each.
#[test]
fn many_changed_paths_are_matched_quickly() {
    let paths: Vec<_> = (0..5000)
        .map(|n| format!("/site/src/content/posts/{n}.md"))
        .collect();
    let started = std::time::Instant::now();
    for kind in [ProjectType::Astro, ProjectType::Eleventy] {
        assert_eq!(
            invalidation_scopes_for_paths(&kind.into(), "/site", &paths, None),
            []
        );
    }
    // It took minutes.
    assert!(started.elapsed().as_secs() < 5, "{:?}", started.elapsed());
}
