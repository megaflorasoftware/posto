//! Port of `packages/core/test/schema-diagnostics.test.ts`.

mod project_support;

use posto_core::astro::collections::{
    build_astro_config, parse_loader_config, LoaderKind, Loaders,
};
use posto_core::CollectionSchema;
use project_support::field;

#[test]
fn reports_guessed_exports_and_unclassified_loaders() {
    let parsed = parse_loader_config(
        r#"
      const posts = defineCollection({
        loader: makeLoader(),
        schema: z.object({ title: z.string() }),
      });
    "#,
    );
    assert_eq!(parsed.loaders["posts"].kind, LoaderKind::Custom);
    let codes: Vec<&str> = parsed
        .diagnostics
        .iter()
        .map(|diagnostic| diagnostic.code.as_str())
        .collect();
    assert_eq!(codes, ["custom-loader", "missing-collections-export"]);
}

#[test]
fn uses_exported_names_in_custom_loader_notices() {
    let parsed = parse_loader_config(
        r#"
      const postEntries = defineCollection({ loader: makeLoader() });
      export const collections = { posts: postEntries };
    "#,
    );
    assert_eq!(parsed.diagnostics[0].collection.as_deref(), Some("posts"));
    assert_eq!(parsed.diagnostics[0].code, "custom-loader");
}

#[test]
fn reports_schemas_with_no_matching_content_config_entry() {
    let config = build_astro_config(
        &[CollectionSchema {
            name: "orphaned".into(),
            fields: vec![field("title", "string")],
        }],
        &Loaders::new(),
        &[],
    );
    assert_eq!(config.content[0].path, "src/content/orphaned");
    let diagnostics = config.diagnostics.unwrap();
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0].feature, "derived-config");
    assert_eq!(diagnostics[0].collection.as_deref(), Some("orphaned"));
    assert_eq!(diagnostics[0].code, "missing-collection-config");
}
