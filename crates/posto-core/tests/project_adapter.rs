//! Port of `packages/core/test/project-adapter.test.ts`.

mod project_support;

use posto_core::project::adapter::{
    invalidation_scopes_for_paths, invalidation_scopes_for_rules, ComponentRef, InvalidationRule,
    InvalidationScope, PathMatcher, ProjectAdapter,
};
use posto_core::project::astro::ASTRO_ADAPTER;
use posto_core::project::eleventy::ELEVENTY_ADAPTER;
use posto_core::project::generic::{GENERIC_ADAPTER, HUGO_ADAPTER};
use posto_core::project::jekyll::JEKYLL_ADAPTER;
use posto_core::SiteConfig;
use project_support::MemoryIo;
use serde_json::json;

#[test]
fn astro_owns_its_entry_id_behavior() {
    let ids = ASTRO_ADAPTER.capabilities().entry_ids.unwrap();
    assert_eq!(ids.derive("Hello World/index.md", None), "hello-world");
    assert_eq!(ids.derive("post.md", Some("custom-id")), "custom-id");
    assert!(GENERIC_ADAPTER.capabilities().entry_ids.is_none());
}

#[test]
fn invalidations_return_only_affected_refresh_scopes() {
    use InvalidationScope::*;
    let scopes = |adapter: &dyn ProjectAdapter, path: &str| {
        invalidation_scopes_for_paths(adapter, "/site", &[path], None)
    };
    assert_eq!(
        scopes(&ASTRO_ADAPTER, "/site/src/content.config.ts"),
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
        assert_eq!(scopes(&ASTRO_ADAPTER, &path), expected, "{path}");
    }
    assert!(scopes(&ASTRO_ADAPTER, "/site/app/pages/a/[id].astro").contains(&Routes));
    assert!(scopes(&ASTRO_ADAPTER, "/site/app/components/a.astro").contains(&ComponentSchemas));
    let adapters: [(&dyn ProjectAdapter, _, _); 3] = [
        (
            &ELEVENTY_ADAPTER,
            "eleventy.config.js",
            "src/posts/list.njk",
        ),
        (
            &HUGO_ADAPTER,
            "config/_default/hugo.toml",
            "layouts/single.html",
        ),
        (&JEKYLL_ADAPTER, "_config.yml", "about.html"),
    ];
    for (adapter, settings, template) in adapters {
        let of = |path: &str| scopes(adapter, &format!("/site/{path}"));
        assert!(of(settings).contains(&SiteUrl) && of(settings).contains(&Routes));
        assert_eq!(of(template), [Routes], "{template}");
        assert_eq!(of("content/a.md"), [], "{settings}");
    }
    // A folder's data says what its entries inherit.
    let data = "/site/src/posts/posts.json";
    assert_eq!(scopes(&ELEVENTY_ADAPTER, data), [Routes, DerivedConfig]);
    assert_eq!(
        scopes(&JEKYLL_ADAPTER, "/site/_data/nav.yml"),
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
        source.import_for(&refs[0], "/site/src/content/post.mdx", "Callout", &io),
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

/// A pull can change thousands of files, and every glob was compiled for each.
#[test]
fn many_changed_paths_are_matched_quickly() {
    let paths: Vec<_> = (0..5000)
        .map(|n| format!("/site/src/content/posts/{n}.md"))
        .collect();
    let started = std::time::Instant::now();
    for adapter in [&ASTRO_ADAPTER as &dyn ProjectAdapter, &ELEVENTY_ADAPTER] {
        assert_eq!(
            invalidation_scopes_for_paths(adapter, "/site", &paths, None),
            []
        );
    }
    // It took minutes.
    assert!(started.elapsed().as_secs() < 5, "{:?}", started.elapsed());
}
