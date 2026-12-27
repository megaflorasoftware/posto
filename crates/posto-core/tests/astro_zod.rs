//! What is read from the source of zod schemas, compared with the schemas that
//! Astro 5, 6 and 7 really generate for the same content config.

mod project_support;

use posto_core::project::astro::config_source::load_content_config;
use posto_core::project::astro::{load_astro_derived_config, ASTRO_ADAPTER};
use posto_core::project::content_source::ContentSource as _;
use posto_core::project::schemas::content_config::ContentConfig;
use posto_core::project::schemas::json_schema::{entry_fields, schema_fields};
use posto_core::{Field, SiteConfig};
use project_support::{read_fixture, MemoryIo};
use std::collections::BTreeMap;

const VERSIONS: [&str; 3] = ["5", "6", "7"];

fn config_of(version: &str, files: &[(&str, &str)]) -> ContentConfig {
    let package = format!(r#"{{ "dependencies": {{ "astro": "^{version}.0.0" }} }}"#);
    let package = ("/site/package.json", package.as_str());
    let io = MemoryIo::new(files.iter().copied().chain([package]));
    load_content_config("/site", &io).unwrap()
}

/// Every field by its path, without those inside it.
fn flat(fields: &[Field], at: &str, found: &mut BTreeMap<String, String>) {
    for field in fields {
        let when = field.options.when.as_ref();
        let when = when.map_or(String::new(), |when| format!("?{:?}", when.values));
        let path = format!("{at}{}{when}", field.name);
        flat(
            field.fields.as_deref().unwrap_or_default(),
            &format!("{path}."),
            found,
        );
        let alone = Field {
            fields: field.fields.as_ref().map(|_| Vec::new()),
            ..field.clone()
        };
        found.insert(path, serde_json::to_string(&alone).unwrap());
    }
}

/// The differences between what the source says and what Astro generated, and
/// how many fields were compared.
fn differences(source: &[Field], generated: &[Field]) -> (Vec<String>, usize) {
    let (mut ours, mut theirs) = (BTreeMap::new(), BTreeMap::new());
    flat(source, "", &mut ours);
    flat(generated, "", &mut theirs);
    let paths: std::collections::BTreeSet<_> = ours.keys().chain(theirs.keys()).collect();
    let none = "nothing".to_string();
    let different = paths.iter().filter_map(|path| {
        let ours = ours.get(*path).unwrap_or(&none);
        let theirs = theirs.get(*path).unwrap_or(&none);
        (ours != theirs).then(|| format!("{path}\n  source:    {ours}\n  generated: {theirs}"))
    });
    (different.collect(), paths.len())
}

/// Compares every collection of a config with what Astro generated for it.
fn compare(config: &ContentConfig, version: &str, folder: &str) -> (Vec<String>, usize) {
    let (mut different, mut compared) = (Vec::new(), 0);
    for (name, collection) in &config.collections {
        let Some(schema) = &collection.schema else {
            continue;
        };
        let generated = read_fixture(&format!("{folder}/{version}/{name}.schema.json"));
        let ours = entry_fields(schema, false).unwrap();
        let theirs = schema_fields(&generated, collection.one_file).unwrap();
        let (found, count) = differences(&ours, &theirs);
        let found = found.iter();
        different.extend(found.map(|found| format!("Astro {version}, {name}.{found}")));
        compared += count;
    }
    (different, compared)
}

#[test]
fn the_source_says_what_astro_generates() {
    let source = read_fixture("astro-versions/content.config.ts");
    for version in VERSIONS {
        let config = config_of(version, &[("/site/src/content.config.ts", &source)]);
        let (different, compared) = compare(&config, version, "astro-versions");
        assert!(different.is_empty(), "{}", different.join("\n"));
        assert!(compared >= 70, "{compared}");
    }
}

#[test]
fn every_kind_of_schema_is_read_as_astro_generates_it() {
    let read = |name: &str| read_fixture(&format!("astro-zod/src/{name}"));
    let (common, shared) = (read("common.ts"), read("lib/shared.ts"));
    for version in VERSIONS {
        let zod = if version == "5" { "zod3" } else { "zod4" };
        let own = read(&format!("{zod}.ts"));
        let config = format!(
            "import {{ common }} from './common';\nimport {{ own }} from './{zod}';\nexport const collections = {{ ...common, ...own }};"
        );
        let own_path = format!("/site/src/{zod}.ts");
        let config = config_of(
            version,
            &[
                ("/site/src/content.config.ts", &config),
                ("/site/src/common.ts", &common),
                ("/site/src/lib/shared.ts", &shared),
                (&own_path, &own),
            ],
        );
        assert!(config.complete);
        assert_eq!(config.collections.len(), 12);
        let (different, compared) = compare(&config, version, "astro-zod");
        // A pattern the reader doesn't put together. It says that it can't.
        let known = "special.template";
        let others = different.iter().filter(|found| !found.contains(known));
        let others: Vec<_> = others.map(String::as_str).collect();
        assert!(others.is_empty(), "{}", others.join("\n"));
        assert!(compared > 270, "{compared}");
    }
}

/// What Posto makes of a site with this content config.
fn site(config: &str, others: &[(&str, &str)]) -> Option<SiteConfig> {
    let config = format!("{HEADER}{config}");
    let config = ("/site/src/content.config.ts", config.as_str());
    let package = (
        "/site/package.json",
        r#"{ "dependencies": { "astro": "^7.0.0" } }"#,
    );
    let io = MemoryIo::new([config, package].into_iter().chain(others.iter().copied()));
    let mut config = load_astro_derived_config("/site", &io).unwrap()?.config;
    ASTRO_ADAPTER.settle("/site", &mut config, &io);
    Some(config)
}

const HEADER: &str = "import { defineCollection, reference } from 'astro:content';
import { file, glob } from 'astro/loaders';
import { z } from 'astro/zod';
const md = (name) => glob({ base: `./src/${name}`, pattern: '**/*.md' });
";

fn fields<'a>(config: &'a SiteConfig, name: &str) -> &'a [Field] {
    let mut content = config.content.iter();
    &content.find(|entry| entry.name == name).unwrap().fields
}

fn kinds(fields: &[Field]) -> Vec<(&str, &str)> {
    let kinds = fields.iter();
    kinds
        .map(|field| (field.name.as_str(), field.kind.as_str()))
        .collect()
}

fn notices(config: &SiteConfig) -> Vec<(&str, &str)> {
    let notices = config.diagnostics.iter().flatten();
    notices
        .map(|notice| (notice.code.as_str(), notice.message.as_str()))
        .collect()
}

#[test]
fn a_site_that_never_ran_has_its_collections_and_fields() {
    let config = site(
        "const posts = defineCollection({
  loader: md('posts'),
  schema: ({ image, ...rest }) => z.object({ title: z.string(), cover: image(), by: reference('people') }),
});
const people = defineCollection({ loader: file('src/people.json'), schema: z.object({ name: z.string() }) });
const plain = defineCollection({ loader: md('plain') });
export const collections = { posts, people, plain };",
        &[],
    )
    .unwrap();
    let places: Vec<_> = config
        .content
        .iter()
        .map(|entry| (entry.name.as_str(), entry.path.as_str()))
        .collect();
    assert_eq!(
        places,
        [
            ("people", "src/people.json"),
            ("plain", "src/plain"),
            ("posts", "src/posts")
        ]
    );
    let posts = fields(&config, "posts");
    assert_eq!(
        kinds(posts),
        [("title", "string"), ("cover", "image"), ("by", "reference")]
    );
    assert_eq!(posts[2].options.collection.as_deref(), Some("people"));
    assert_eq!(kinds(fields(&config, "people")), [("name", "string")]);
    assert_eq!(notices(&config), []);
}

#[test]
fn a_site_without_a_content_config_has_nothing_to_say() {
    let io = MemoryIo::new([("/site/astro.config.mjs", "export default {}")]);
    assert_eq!(
        load_astro_derived_config("/site", &io).unwrap().map(|_| ()),
        None
    );
    assert_eq!(site("export const collections = {};", &[]), None);
}

#[test]
fn a_list_of_collections_that_cannot_be_read_is_reported() {
    let config = site("export const collections = await load();", &[]).unwrap();
    assert!(config.content.is_empty());
    let [(code, message)] = notices(&config)[..] else {
        panic!("{:?}", notices(&config));
    };
    assert_eq!(code, "unread-collections");
    assert!(message.contains(".posto/collections"), "{message}");
}

#[test]
fn what_the_source_does_not_tell_is_unsupported_and_named() {
    let config = site(
        "import { money, seo } from 'some-package';
const posts = defineCollection({
  loader: md('posts'),
  schema: z.object({
    title: z.string(),
    price: money(),
    prices: z.array(money()),
    either: process.env.X ? z.string() : z.number(),
    same: process.env.X ? z.string() : z.string(),
    mixed: z.union([z.string(), money()]),
    odd: z.string().somethingNew(),
    seo: z.object({ title: z.string(), image: seo.image }),
    limited: z.string().max(LIMIT),
    known: z.record(z.string(), z.string()),
  }),
});
export const collections = { posts };",
        &[],
    )
    .unwrap();
    let posts = fields(&config, "posts");
    assert_eq!(
        kinds(posts),
        [
            ("title", "string"),
            ("price", "unsupported"),
            ("prices", "unsupported"),
            ("either", "unsupported"),
            ("same", "string"),
            ("mixed", "unsupported"),
            ("odd", "unsupported"),
            ("seo", "object"),
            ("limited", "string"),
            ("known", "unsupported"),
        ]
    );
    // Nothing is claimed of them, so nothing is asked for either.
    assert_eq!(posts[1].required, None);
    let found = notices(&config);
    let codes: Vec<_> = found.iter().map(|(code, _)| *code).collect();
    assert_eq!(codes, ["unread-rules", "unread-fields"]);
    assert!(found[0].1.contains("default of limited in posts"));
    let unread = found[1].1;
    assert!(
        unread.contains("price, prices, either, mixed, odd and 1 more in posts"),
        "{unread}"
    );
    assert!(unread.contains(".posto/collections/posts.json"), "{unread}");
    assert!(!unread.contains("known"), "{unread}");
}

#[test]
fn a_spread_that_cannot_be_read_may_replace_what_is_before_it() {
    let config = site(
        "import { shared } from 'some-package';
const posts = defineCollection({
  loader: md('posts'),
  schema: z.object({
    before: z.string(),
    ...shared,
    after: z.string(),
    ...(process.env.X && { maybe: z.string() }),
  }),
});
const extended = defineCollection({
  loader: md('extended'),
  schema: shared.schema.extend({ own: z.number() }),
});
const whole = defineCollection({ loader: md('whole'), schema: shared.schema });
export const collections = { posts, extended, whole };",
        &[],
    )
    .unwrap();
    assert_eq!(
        kinds(fields(&config, "posts")),
        [
            ("before", "unsupported"),
            ("after", "string"),
            ("maybe", "unsupported")
        ]
    );
    assert_eq!(kinds(fields(&config, "extended")), [("own", "number")]);
    assert_eq!(fields(&config, "whole"), []);
    let found = notices(&config);
    let codes: Vec<_> = found.iter().map(|(code, _)| *code).collect();
    assert_eq!(
        codes,
        [
            "unread-schema",
            "unread-schema",
            "unread-schema",
            "unread-fields"
        ]
    );
    assert!(found[2].1.contains("shows what each file has"));
}

const TITLE: &str = r#"{"type":"object","properties":{"title":{"type":"string"},"seo":{"type":"object","properties":{"old":{"type":"string"}}},"$schema":{"type":"string"}}}"#;
const GENERATED: &str = "/site/.astro/collections/posts.schema.json";

#[test]
fn a_generated_schema_that_is_plainly_stale_stands_but_is_reported() {
    let posts = |schema: &str| {
        let config = format!(
            "import {{ shared }} from 'some-package';
const posts = defineCollection({{ loader: md('posts'), schema: {schema} }});
export const collections = {{ posts }};"
        );
        site(&config, &[(GENERATED, TITLE)]).unwrap()
    };
    let config = posts("z.object({ title: z.number(), sub: z.string(), seo: z.object({}) })");
    // The generated one stands, also where the source has another type.
    assert_eq!(
        kinds(fields(&config, "posts")),
        [("title", "string"), ("seo", "object")]
    );
    let [(code, message)] = notices(&config)[..] else {
        panic!("{:?}", notices(&config));
    };
    assert_eq!(code, "stale-schema");
    assert!(message.contains("doesn't have sub."), "{message}");

    let config = posts("z.object({ title: z.string(), seo: z.object({ now: z.string() }) })");
    let (_, message) = notices(&config)[0];
    assert!(
        message.contains("doesn't have seo.now and still has seo.old."),
        "{message}"
    );
    for fine in [
        "z.object({ title: z.string(), seo: z.object({ old: z.string() }) })",
        // What can't be read may well be what's different.
        "z.object({ title: z.string(), ...shared })",
        "z.object({ title: z.string(), seo: shared.seo })",
        "z.object({ title: z.string(), seo: shared.seo, ...(process.env.X && { extra: z.string() }) })",
        "shared.schema",
        "shared.schema.extend({ title: z.string() })",
    ] {
        assert_eq!(notices(&posts(fine)), [], "{fine}");
    }
}

#[test]
fn a_collection_from_a_package_says_what_to_write() {
    let config = site(
        "import { blog, docs } from '@acme/content';
import { notionLoader } from 'notion-loader';
export const collections = {
  blog: blog({ folder: 'x' }),
  docs,
  pages: defineCollection({ loader: notionLoader({ id: 1 }) }),
};",
        &[],
    )
    .unwrap();
    let found = notices(&config);
    for (index, (name, why)) in [
        ("blog", "made by blog from the package @acme/content"),
        ("docs", "made by docs from the package @acme/content"),
        (
            "pages",
            "loader is notionLoader from the package notion-loader",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let (code, message) = found[index];
        assert_eq!(code, "unresolved-collection");
        assert!(message.contains(why), "{message}");
        let place = format!("\"path\" to it in .posto/collections/{name}.json");
        assert!(message.contains(&place), "{message}");
    }
}

#[test]
fn a_file_with_a_parser_is_known_but_its_entries_are_not() {
    let config = site(
        "const schema = z.object({ name: z.string() });
export const collections = {
  pets: defineCollection({ loader: file('src/pets.csv', { parser: (text) => parse(text) }), schema }),
  dogs: defineCollection({ loader: file('src/dogs.json', {}), schema }),
};",
        // For a whole file, as Astro writes it for `file()`.
        &[(
            "/site/.astro/collections/pets.schema.json",
            r#"{"type":"object","additionalProperties":{"type":"object","properties":{"name":{"type":"string"}}}}"#,
        )],
    )
    .unwrap();
    assert_eq!(kinds(fields(&config, "pets")), [("name", "string")]);
    let [(code, message)] = notices(&config)[..] else {
        panic!("{:?}", notices(&config));
    };
    assert_eq!(code, "unresolved-collection");
    assert!(
        message.contains("the site reads src/pets.csv with a parser of its own"),
        "{message}"
    );
    assert!(message.contains("\"dataFile\""), "{message}");
}

#[test]
fn functions_take_objects_apart_with_a_rest() {
    let config = site(
        "const base = ({ image, extra }) => z.object({ cover: image(), extra });
const section = ({ dir, ...options }) => defineCollection({ loader: md(dir), ...options });
const { dir, ...only } = { dir: 'x', schema: z.object({ only: z.string() }) };
const all = (first, ...others) => z.object({ first, others });
export const collections = {
  posts: section({
    dir: 'posts',
    schema: ({ image, ...rest }) => base({ image, ...rest, extra: z.string() }),
  }),
  pages: defineCollection({ loader: md('pages'), ...only }),
  odd: defineCollection({ loader: md('odd'), schema: all(z.string(), z.string()) }),
};",
        &[],
    )
    .unwrap();
    let paths: Vec<_> = config.content.iter().map(|entry| &*entry.path).collect();
    assert_eq!(paths, ["src/odd", "src/pages", "src/posts"]);
    assert_eq!(
        kinds(fields(&config, "posts")),
        [("cover", "image"), ("extra", "string")]
    );
    assert_eq!(kinds(fields(&config, "pages")), [("only", "string")]);
    assert_eq!(
        kinds(fields(&config, "odd")),
        [("first", "string"), ("others", "unsupported")]
    );
}

#[test]
fn choices_can_come_from_a_json_file() {
    let config = site(
        "import authors from './authors.json' with { type: 'json' };
import tags from './tags.json';
export const collections = {
  posts: defineCollection({
    loader: md('posts'),
    schema: z.object({
      by: z.enum(Object.keys(authors)),
      tag: z.enum(tags.map((tag) => tag.id)),
      kind: z.enum(tags),
    }),
  }),
  live: defineCollection({ loader: async () => fetch('https://example.com') }),
};",
        &[
            ("/site/src/authors.json", r#"{ "ada": {}, "bob": {} }"#),
            ("/site/src/tags.json", r#"[{ "id": "a" }, { "id": "b" }]"#),
        ],
    )
    .unwrap();
    let posts = fields(&config, "posts");
    let values = |index: usize| serde_json::to_string(&posts[index].options.values).unwrap();
    assert_eq!(values(0), r#"["ada","bob"]"#);
    assert_eq!(values(1), r#"["a","b"]"#);
    assert_eq!(posts[2].kind, "unsupported");
    let (_, message) = notices(&config)[0];
    assert!(
        message.contains("come from the site's own code"),
        "{message}"
    );
}

#[test]
fn the_version_of_zod_comes_from_the_packages() {
    let needs = |package: &str, installed: Option<&str>, import: &str| {
        let source = format!(
            "import {{ z }} from '{import}';\nexport const collections = {{ a: defineCollection({{ schema: z.object({{ any: z.any() }}) }}) }};"
        );
        let mut files = vec![
            ("/site/package.json", package),
            ("/site/src/content.config.ts", source.as_str()),
        ];
        files.extend(installed.map(|file| ("/site/node_modules/astro/package.json", file)));
        let config = load_content_config("/site", &MemoryIo::new(files)).unwrap();
        let schema = config.collections["a"].schema.clone().unwrap();
        // Only zod 4 needs the key of a `z.any()`.
        schema.get("required").is_some()
    };
    let astro = |range: &str| format!(r#"{{ "dependencies": {{ "astro": "{range}" }} }}"#);
    assert!(!needs(&astro("^5.2.0"), None, "astro/zod"));
    assert!(!needs(&astro("4"), None, "astro:content"));
    assert!(needs(&astro("~6.0.1"), None, "zod"));
    assert!(needs(&astro("latest"), None, "astro/zod"));
    assert!(!needs(
        &astro("latest"),
        Some(r#"{"version":"5.1.0"}"#),
        "astro/zod"
    ));
    assert!(!needs(&astro("^7.0.0"), None, "zod/v3"));
    assert!(needs(&astro("^5.0.0"), None, "zod/v4"));
    let both = r#"{ "dependencies": { "astro": "^7.0.0", "zod": "^3.23.0" } }"#;
    assert!(!needs(both, None, "zod"));
    assert!(needs(both, None, "astro/zod"));
}

#[test]
fn schemas_that_go_on_forever_come_to_an_end() {
    let config = site(
        "const tree = (n) => z.object({ name: z.string(), left: tree(n + 1), right: tree(n + 1) });
const block = z.lazy(() => z.union([z.object({ a: block }), z.object({ b: z.array(block) }), z.object({ c: block, d: block })]));
const loop = loop.extend({ a: loop });
export const collections = {
  trees: defineCollection({ loader: md('trees'), schema: tree(0) }),
  blocks: defineCollection({ loader: md('blocks'), schema: z.object({ title: z.string(), block }) }),
  loops: defineCollection({ loader: md('loops'), schema: loop }),
};",
        &[],
    )
    .unwrap();
    assert_eq!(kinds(fields(&config, "trees"))[0], ("name", "string"));
    assert_eq!(kinds(fields(&config, "blocks"))[0], ("title", "string"));
}
