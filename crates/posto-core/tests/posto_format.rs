//! `.posto/` as a schema format: collections it defines, how it adjusts the
//! framework's, and what it says about mistakes.

use posto_core::frontmatter::FrontmatterFormat;
use posto_core::posto::check::{
    check_posto_collection, check_posto_index, COLLECTION_SCHEMA, INDEX_SCHEMA,
};
use posto_core::posto::config::{
    check_posto_names, merge_posto_config, parse_posto_collection, parse_posto_index,
    update_posto_collection_source, update_posto_field_template_source, update_posto_index_source,
    PostoCollectionSettings, PostoConfig, PostoFile, PostoIndex, POSTO_CONFIG_VERSION,
};
use posto_core::posto::site::SiteSettings;
use posto_core::project::detect::PROJECT_TYPES;
use posto_core::{
    Collection, DataFormat, Diagnostic, EntryLayout, EntryType, FieldTemplateSchema, Label,
    SiteConfig, TemplateEditBehavior,
};
use serde_json::{json, Value};

fn posto(collections: &[(&str, Value)]) -> PostoConfig {
    let mut config = PostoConfig::default();
    for (name, doc) in collections {
        let source = doc.to_string();
        config
            .diagnostics
            .extend(check_posto_collection(name, &source));
        let settings = parse_posto_collection(&source).unwrap_or_default();
        config.collections.insert(name.to_string(), settings);
    }
    config
}

fn merged(derived: Value, collections: &[(&str, Value)]) -> (SiteConfig, Vec<String>) {
    let derived: SiteConfig = serde_json::from_value(derived).unwrap();
    let posto = posto(collections);
    let mut config = merge_posto_config(&derived, Some(&posto));
    let mut found = posto.diagnostics.clone();
    found.extend(config.diagnostics.take().unwrap_or_default());
    found.extend(check_posto_names(&config, &posto));
    let messages = found.into_iter().map(|found| found.message).collect();
    (config, messages)
}

fn defined(doc: Value) -> Collection {
    let (mut config, problems) = merged(json!({}), &[("posts", doc)]);
    assert_eq!(problems, Vec::<String>::new());
    config.content.remove(0)
}

#[test]
fn a_file_with_a_path_defines_a_collection() {
    let posts = defined(json!({
        "$schema": "https://example.com/posto-collection.schema.json",
        "displayName": "Writing",
        "path": "./content/posts/",
        "include": ["**/*.md"],
        "exclude": ["**/_index.md"],
        "layout": "bundle",
        "fields": {
            "title": { "type": "string", "label": "Title", "required": true },
            "status": { "type": "select", "options": { "values": ["draft", { "value": "live", "label": "Live" }] } },
            "seo": { "type": "object", "fields": { "title": { "type": "string", "rows": 2 } } },
            "tags": { "type": "string", "list": { "max": 5 }, "default": [] },
            "slug": { "type": "string", "template": "{fields.title|slug}", "editBehavior": "manual" }
        }
    }));
    assert_eq!(posts.label.as_deref(), Some("Writing"));
    assert_eq!(posts.path, "content/posts");
    assert_eq!(posts.layout, Some(EntryLayout::Bundle));
    assert_eq!(posts.exclude, Some(vec!["**/_index.md".to_string()]));
    assert_eq!(posts.filename_fallback.as_deref(), Some("{primary}.md"));
    let names: Vec<_> = posts
        .fields
        .iter()
        .map(|field| field.name.as_str())
        .collect();
    assert_eq!(names, ["title", "status", "seo", "tags", "slug"]);
    assert_eq!(posts.fields[0].label, Some(Label::Text("Title".into())));
    assert_eq!(posts.fields[0].required, Some(true));
    assert_eq!(posts.fields[1].options.values.as_ref().unwrap().len(), 2);
    assert_eq!(posts.fields[3].default, Some(json!([])));
    // Fields in fields can have templates and rows too.
    let schemas = posts.field_schemas.unwrap();
    let schemas: Vec<_> = schemas.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(schemas, ["slug", "seo.title"]);
}

#[test]
fn new_files_get_a_type_the_collection_takes() {
    let posts = defined(json!({ "path": "posts", "include": ["**/*.mdx"] }));
    assert_eq!(posts.filename_fallback.as_deref(), Some("{primary}.mdx"));
    assert_eq!(posts.label.as_deref(), Some("Posts"));
    assert_eq!(defined(json!({ "path": "." })).path, "");
}

#[test]
fn a_collection_can_be_one_document_or_one_file() {
    let authors = defined(json!({ "dataFile": "data/authors.yml" }));
    assert_eq!(authors.kind, EntryType::Collection);
    assert_eq!(authors.data_file.unwrap().format, DataFormat::Yaml);

    let home = defined(json!({ "file": "content/_index.md" }));
    assert_eq!((home.kind, home.data_file), (EntryType::File, None));
    assert_eq!(home.path, "content/_index.md");

    let settings = defined(json!({ "file": "/data/site.toml" }));
    assert_eq!(settings.kind, EntryType::File);
    assert_eq!(settings.path, "data/site.toml");
    assert_eq!(settings.data_file.unwrap().format, DataFormat::Toml);
}

fn astro() -> Value {
    json!({
        "media": [{ "name": "default", "input": "public", "output": "/" }],
        "content": [{
            "name": "posts", "label": "Posts", "type": "collection", "path": "src/content/posts",
            "extension": "md", "subfolders": false, "filenameFallback": "{primary}.md",
            "fields": [
                { "name": "title", "type": "string", "required": true },
                { "name": "kind", "type": "select", "options": { "values": ["a", "b"] } },
                { "name": "cover", "type": "image" },
                { "name": "seo", "type": "object", "fields": [{ "name": "title", "type": "string" }] },
                { "name": "meta", "type": "unsupported", "required": true }
            ]
        }]
    })
}

#[test]
fn settings_change_how_a_frameworks_field_looks() {
    let (config, problems) = merged(
        astro(),
        &[(
            "posts",
            json!({ "fields": {
                "title": { "type": "string", "label": "Headline", "description": "Short", "required": true },
                "kind": { "hidden": true, "options": { "values": [{ "value": "b", "label": "Bee" }] } },
                "cover": { "options": { "media": "default" } },
                "seo": { "fields": {
                    "title": { "label": false, "description": "For search engines" },
                    "image": { "type": "image" } } },
                "meta": { "type": "object", "fields": { "a": { "type": "number" } } },
                "extra": { "type": "boolean", "default": true }
            } }),
        )],
    );
    assert_eq!(problems, Vec::<String>::new());
    let fields = serde_json::to_value(&config.content[0].fields).unwrap();
    assert_eq!(
        fields,
        json!([
            { "name": "title", "type": "string", "label": "Headline", "description": "Short", "required": true },
            { "name": "kind", "type": "select", "hidden": true,
              "options": { "values": ["a", { "value": "b", "label": "Bee" }] } },
            { "name": "cover", "type": "image", "options": { "media": "default" } },
            { "name": "seo", "type": "object", "fields": [
                { "name": "title", "type": "string", "label": false, "description": "For search engines" },
                { "name": "image", "type": "image" }] },
            { "name": "meta", "type": "object", "required": true,
              "fields": [{ "name": "a", "type": "number" }] },
            { "name": "extra", "type": "boolean", "default": true }
        ])
    );
}

#[test]
fn settings_cannot_change_what_a_frameworks_field_takes() {
    let derived: SiteConfig = serde_json::from_value(astro()).unwrap();
    let (config, problems) = merged(
        astro(),
        &[(
            "posts",
            json!({ "fields": {
                "title": { "type": "number", "required": false, "options": { "maxlength": 5 } },
                "kind": { "options": { "values": ["c"] } },
                "tilte": { "label": "Typo" },
                "sumary": { "template": "{fields.title}" }
            } }),
        )],
    );
    assert_eq!(config.content[0].fields, derived.content[0].fields);
    let file = ".posto/collections/posts.json";
    let follows = "is set by the site's own schema, which Posto follows";
    assert_eq!(
        problems,
        [
            format!("{file}: fields.title.options.maxlength has no effect on a number field"),
            format!("{file}: fields.title.type {follows}"),
            format!("{file}: fields.title.required {follows}"),
            format!("{file}: fields.title.options.maxlength {follows}"),
            format!("{file}: fields.kind.options.values has \"c\", which the site's own schema doesn't allow"),
            format!("{file}: fields.tilte isn't a field of this collection. Give it a type to add it"),
            format!("{file}: fields.sumary isn't a field of this collection. Give it a type to add it"),
        ]
    );
}

#[test]
fn settings_can_move_a_frameworks_collection() {
    let place = json!({ "path": "content/news", "include": ["**/*.mdx"] });
    let (config, problems) = merged(astro(), &[("posts", place)]);
    assert_eq!(problems, Vec::<String>::new());
    let posts = &config.content[0];
    assert_eq!(posts.path, "content/news");
    assert_eq!((posts.subfolders, &posts.extension), (None, &None));
    assert_eq!(posts.filename_fallback.as_deref(), Some("{primary}.mdx"));
    assert_eq!(posts.fields.len(), 5);

    let mut lost = astro();
    lost["content"][0]["path"] = json!("");
    lost["content"][0]["unresolved"] = json!(true);
    lost["diagnostics"] = json!([{ "feature": "derived-config", "collection": "posts",
        "code": "unresolved-collection", "message": "Where is it?" }]);
    let (_, problems) = merged(lost.clone(), &[("posts", json!({ "layout": "file" }))]);
    assert_eq!(problems, ["Where is it?"]);
    let (config, problems) = merged(lost, &[("posts", json!({ "path": "content/news" }))]);
    assert_eq!(problems, Vec::<String>::new());
    assert_eq!(config.content[0].unresolved, None);
}

/// A folder's entries are named as they were, whatever the collection is
/// called now.
#[test]
fn describing_a_place_keeps_how_its_files_are_named() {
    let derived = json!({ "content": [
        { "name": "posts", "path": "writing", "guessed": true, "fields": [],
          "filenameFallback": "{year}-{month}-{day}-{primary}.markdown" },
        { "name": "trips", "path": "trips", "guessed": true, "fields": [],
          "layout": "mixed", "filenameFallback": "{primary}/index.md" },
    ] });
    let named = |name: &str, doc: Value| {
        let (config, problems) = merged(derived.clone(), &[(name, doc)]);
        assert_eq!(problems, Vec::<String>::new());
        let mut content = config.content.into_iter();
        let found = content.find(|entry| entry.name == name).expect(name);
        (found.filename_fallback.expect("a name"), found.layout)
    };
    let dated = "{year}-{month}-{day}-{primary}";
    for name in ["posts", "articles"] {
        let (filename, _) = named(name, json!({ "path": "writing" }));
        assert_eq!(filename, format!("{dated}.markdown"));
    }
    let mdx = json!({ "path": "writing", "include": ["**/*.mdx"] });
    assert_eq!(named("posts", mdx).0, format!("{dated}.mdx"));
    let elsewhere = json!({ "path": "other" });
    assert_eq!(named("posts", elsewhere).0, "{primary}.md");
    let (filename, layout) = named("journeys", json!({ "path": "trips" }));
    assert_eq!(
        (filename.as_str(), layout),
        ("{primary}/index.md", Some(EntryLayout::Mixed))
    );
    let files = json!({ "path": "trips", "layout": "file" });
    assert_eq!(named("trips", files).0, "{primary}.md");
}

#[test]
fn a_collection_for_some_folders_leaves_the_others_theirs() {
    let guess = |name: &str, path: &str| json!({ "name": name, "path": path, "guessed": true, "fields": [] });
    let derived = json!({ "content": [
        guess("posts", "src/content/posts"),
        guess("guides", "src/content/guides"),
        guess("content", "src/content"),
    ] });
    let left = |doc: Value| {
        let (config, _) = merged(derived.clone(), &[("mine", doc)]);
        let names = config.content.into_iter().map(|entry| entry.name);
        names.filter(|name| name != "mine").collect::<Vec<_>>()
    };
    let narrow = json!({ "path": "src/content", "include": ["guides/**/*.md"] });
    assert_eq!(left(narrow), ["posts", "content"]);
    let typed = json!({ "path": "src/content", "include": ["**/*.md"] });
    assert_eq!(left(typed), Vec::<String>::new());
    let whole = json!({ "path": "src/content" });
    assert_eq!(left(whole), Vec::<String>::new());
}

#[test]
fn a_document_takes_no_globs() {
    let derived = json!({ "content": [{ "name": "authors", "path": "a.json",
        "dataFile": { "format": "json", "path": "a.json" }, "fields": [] }] });
    let (_, problems) = merged(derived, &[("authors", json!({ "exclude": ["a"] }))]);
    let expected = "exclude isn't used: the collection is a single file";
    assert_eq!(
        problems,
        [format!(".posto/collections/authors.json: {expected}")]
    );
}

fn only_message(found: &[Diagnostic], context: &Value) -> String {
    let messages: Vec<_> = found.iter().map(|found| &found.message).collect();
    assert_eq!(found.len(), 1, "{context}: {messages:?}");
    messages[0].clone()
}

#[test]
fn mistakes_name_the_file_and_the_key() {
    let field = |field: Value| json!({ "path": "posts", "fields": { "x": field } });
    let block =
        |fields: Value| field(json!({ "type": "block", "blocks": { "a": { "fields": fields } } }));
    let cases = [
        (json!({ "dispayName": "Posts" }), "dispayName isn't a setting Posto knows"),
        (json!({ "displayName": 5 }), "displayName must be text"),
        (json!({ "sort": { "by": "title", "direction": "up" } }), "sort.direction must be one of asc, desc"),
        (json!({ "sort": {} }), "sort needs \"by\""),
        (json!({ "path": "../posts" }), "path must be a path in the site"),
        (json!({ "path": "posts", "dataFile": "a.json" }), "dataFile isn't used beside path: a collection is in one place"),
        (json!({ "file": "a.md", "dataFile": "a.json" }), "file isn't used beside dataFile: a collection is in one place"),
        (json!({ "dataFile": "a.json", "include": ["*"] }), "include isn't used: dataFile is a single file"),
        (json!({ "dataFile": "a.md" }), "dataFile must be a JSON, YAML or TOML file"),
        (json!({ "file": "a.png" }), "file must be a Markdown, JSON, YAML or TOML file"),
        (json!({ "path": "posts", "layout": "folder" }), "layout must be one of file, bundle, mixed"),
        (json!({ "path": "posts", "indexName": "+page.md" }), "indexName must be a file's name without its extension, such as +page"),
        (json!({ "file": "a.md", "indexName": "page" }), "indexName isn't used: file is a single file"),
        (json!({ "path": "posts", "include": [] }), "include is empty"),
        (json!({ "path": "posts", "include": "**/*.md" }), "include must be a list"),
        (json!({ "path": "posts", "include": ["*.md", "/a.md"] }), "include[1] must be relative to path, and in it"),
        (json!({ "path": "posts", "include": ["*.md", "!a.md"] }), "include[1] can't start with !. Use \"exclude\""),
        (json!({ "path": "posts", "include": ["**/*.json"] }), "include[0] matches nothing: an entry is a Markdown or other text file. For a file that holds many, use \"dataFile\""),
        (json!({ "path": "posts", "fields": [] }), "fields must be an object"),
        (field(json!("string")), "fields.x must be an object or null"),
        (field(json!({ "type": "strnig" })), "fields.x.type must be one of string, text, number, boolean, date, select, image, reference, object, block"),
        (field(json!({ "type": "string", "lable": "X" })), "fields.x.lable isn't a setting Posto knows"),
        (field(json!({ "type": "string", "label": true })), "fields.x.label must be text or false"),
        (field(json!({ "type": "string", "rows": 0 })), "fields.x.rows must be at least 1"),
        (field(json!({ "type": "string", "list": { "min": "1" } })), "fields.x.list.min must be a number"),
        (field(json!({ "type": "select" })), "fields.x needs options.values to choose from"),
        (field(json!({ "type": "reference" })), "fields.x needs options.collection to pick from"),
        (field(json!({ "type": "object" })), "fields.x needs fields of its own, being an object"),
        (field(json!({ "type": "number", "options": { "time": true } })), "fields.x.options.time has no effect on a number field"),
        (field(json!({ "type": "object", "fields": { "y": { "type": "nope" } } })), "fields.x.fields.y.type must be one of string, text, number, boolean, date, select, image, reference, object, block"),
        (field(json!({ "type": "block" })), "fields.x needs \"blocks\" to choose from"),
        (field(json!({ "type": "block", "blocks": {} })), "fields.x needs \"blocks\" to choose from"),
        (field(json!({ "type": "block", "blocks": [] })), "fields.x.blocks must be an object"),
        (field(json!({ "type": "block", "blocks": { "a": {} }, "blockKey": "" })), "fields.x.blockKey is empty"),
        (field(json!({ "type": "block", "blocks": { "a": {} }, "fields": {} })), "fields.x has fields, which each of its blocks has instead"),
        (field(json!({ "type": "block", "blocks": { "a": { "name": "A" } } })), "fields.x.blocks.a.name isn't a setting Posto knows"),
        (block(json!({ "type": { "type": "string" } })), "fields.x.blocks.a.type isn't used: that key says which block it is"),
        (block(json!({ "y": { "type": "select" } })), "fields.x.blocks.a.y needs options.values to choose from"),
        (block(json!({ "y": { "type": "string", "rows": 2 } })), "fields.x.blocks.a.y.rows isn't used: fields of blocks have no templates or rows"),
        (field(json!({ "type": "object", "fields": {}, "blockKey": "kind" })), "fields.x.blockKey isn't used: it's for a \"type\" of \"block\""),
        (json!({ "path": "posts", "fields": { "body": { "type": "text" } } }), "fields.body isn't used: the body is what follows the frontmatter"),
        (json!([]), "the file must be an object"),
    ];
    for (doc, expected) in cases {
        let found = check_posto_collection("posts", &doc.to_string());
        let message = only_message(&found, &doc);
        assert_eq!(
            message,
            format!(".posto/collections/posts.json: {expected}")
        );
        assert_eq!(found[0].collection.as_deref(), Some("posts"));
        // What was wrong is left out, and the rest still counts.
        parse_posto_collection(&doc.to_string());
    }
    let found = check_posto_collection("posts", "{ \"path\": ");
    assert!(found[0]
        .message
        .contains("posts.json: the file isn't valid JSON"));

    let folder = |folder: Value| json!({ "media": { "folders": [folder] } });
    let source = |source: Value| json!({ "media": { "sources": [source] } });
    let cases = [
        (
            json!({ "projet": "hugo" }),
            "projet isn't a setting Posto knows",
        ),
        (
            json!({ "project": "gatsby" }),
            "project must be one of astro, eleventy, hugo, jekyll, zola, next, nuxt, \
             sveltekit, tanstack-start, react-router, solid-start, vite, generic",
        ),
        (
            json!({ "frontmatter": "ini" }),
            "frontmatter must be one of yaml, toml, json, fenced-json",
        ),
        (
            json!({ "collections": { "order": ["a", 1] } }),
            "collections.order[1] must be text",
        ),
        (
            folder(json!({ "name": "a" })),
            "media.folders[0] needs \"input\"",
        ),
        (
            folder(json!({ "name": "a", "input": "static" })),
            "media.folders[0] needs \"output\", unless it's \"relative\"",
        ),
        (
            folder(json!({ "name": "a", "input": "../x", "output": "/" })),
            "media.folders[0].input must be a folder in the site",
        ),
        (
            source(json!({ "name": "a", "provider": "bunny", "bucket": "b" })),
            "media.sources[0] needs \"publicUrl\"",
        ),
    ];
    for (doc, expected) in cases {
        let found = check_posto_index(&doc.to_string());
        let message = only_message(&found, &doc);
        assert_eq!(message, format!(".posto/index.json: {expected}"));
        parse_posto_index(&doc.to_string());
    }
    let insecure =
        json!({ "name": "a", "provider": "bunny", "bucket": "b", "publicUrl": "http://a.com" });
    let found = check_posto_index(&source(insecure).to_string());
    assert!(only_message(&found, &json!(null)).contains("media.sources[0] isn't used"));
}

#[test]
fn names_the_site_does_not_have_are_reported() {
    let mut posto = posto(&[
        (
            "posts",
            json!({ "path": "posts", "fields": {
            "author": { "type": "reference", "options": { "collection": "people" } },
            "cover": { "type": "image", "options": { "media": "photos" } } } }),
        ),
        ("pots", json!({ "displayName": "Typo" })),
        ("photos", json!({ "displayName": "Photos" })),
    ]);
    posto.collection_order = Some(vec!["posts".into(), "photos".into(), "gone".into()]);
    let derived: SiteConfig = serde_json::from_value(
        json!({ "collectionSchemas": [{ "name": "photos", "fields": [] }] }),
    )
    .unwrap();
    let config = merge_posto_config(&derived, Some(&posto));
    let messages: Vec<_> = check_posto_names(&config, &posto)
        .into_iter()
        .map(|found| found.message)
        .collect();
    assert_eq!(
        messages,
        [
            ".posto/index.json: collections.order names \"gone\", which isn't a collection of this site",
            ".posto/collections/photos.json: the file has no effect: this collection's entries can't be edited in Posto",
            ".posto/collections/posts.json: fields.author.options.collection names \"people\", which isn't a collection of this site",
            ".posto/collections/posts.json: fields.cover.options.media names \"photos\", which isn't in media.folders of .posto/index.json",
            ".posto/collections/pots.json: the file has no effect: the site has no collection of that name. Give it a \"path\" to define one",
        ]
    );
}

#[test]
fn patterns_that_are_no_regex_are_reported() {
    let doc = json!({ "path": "posts", "fields": {
        "a": { "type": "string", "pattern": "[a-z" },
        "b": { "type": "string", "pattern": { "regex": "(", "message": "No" } },
        "c": { "type": "object", "fields": { "d": { "type": "string", "pattern": "^(?!x)[a-z]+$" } } }
    } });
    let found = check_posto_collection("posts", &doc.to_string());
    let keys: Vec<_> = found
        .iter()
        .map(|found| found.message.split(' ').nth(1).unwrap())
        .collect();
    assert_eq!(keys, ["fields.a.pattern", "fields.b.pattern.regex"]);
    assert!(found[0]
        .message
        .contains("isn't a valid regular expression"));
}

/// The problems of a file for `posts`, without its name in front.
fn problems(derived: Value, doc: Value) -> Vec<String> {
    let (_, problems) = merged(derived, &[("posts", doc)]);
    let file = ".posto/collections/posts.json: ";
    let problems = problems.into_iter();
    problems
        .map(|problem| problem.strip_prefix(file).expect("the file").to_string())
        .collect()
}

#[test]
fn defaults_have_to_fit_their_field() {
    let doc = |field: Value| json!({ "path": "posts", "fields": { "x": field } });
    let select = |default: Value| json!({ "type": "select", "options": { "values": ["a", 1] }, "default": default });
    let list = |default: Value| json!({ "type": "number", "list": true, "default": default });
    for (field, expected) in [
        (json!({ "type": "string", "default": 5 }), "must be text"),
        (
            json!({ "type": "number", "default": "5" }),
            "must be a number",
        ),
        (
            json!({ "type": "boolean", "default": "yes" }),
            "must be true or false",
        ),
        (json!({ "type": "date", "default": true }), "must be text"),
        (json!({ "type": "image", "default": {} }), "must be text"),
        (select(json!("b")), "must be one of options.values"),
        (select(json!("1")), "must be one of options.values"),
        (list(json!(5)), "must be a list, as the field is one"),
        (list(json!([1, "2"])), "has an item that must be a number"),
        (
            json!({ "type": "string", "default": ["a"] }),
            "must be text",
        ),
    ] {
        let found = problems(json!({}), doc(field.clone()));
        assert_eq!(found, [format!("fields.x.default {expected}")], "{field}");
    }
    for field in [
        json!({ "type": "string", "default": "" }),
        json!({ "type": "date", "default": "2024-01-01" }),
        json!({ "type": "string", "default": null }),
        json!({ "type": "object", "fields": {}, "default": {} }),
        select(json!(1)),
        list(json!([])),
    ] {
        assert_eq!(problems(json!({}), doc(field)), Vec::<String>::new());
    }
    // One in an object, and one for a field whose type Posto worked out.
    let inside =
        json!({ "type": "object", "fields": { "y": { "type": "number", "default": "a" } } });
    let found = problems(json!({}), doc(inside));
    assert_eq!(found, ["fields.x.y.default must be a number"]);
    let guessed = json!({ "content": [{ "name": "posts", "path": "posts", "guessed": true, "fields": [
        { "name": "draft", "type": "boolean", "options": { "inferred": true } }
    ] }] });
    let found = problems(
        guessed,
        json!({ "fields": { "draft": { "default": "no" } } }),
    );
    assert_eq!(found, ["fields.draft.default must be true or false"]);
}

#[test]
fn templates_have_to_name_fields_that_are_there() {
    let fields = json!({
        "title": { "type": "string" },
        "seo": { "type": "object", "fields": { "title": { "type": "string", "template": "{fields.titel}" } } },
        "path": { "type": "string", "template": "{fields.seo.title|slug}-{fields.id}-{lang}" },
        "filename": { "template": "{year}-{primary}-{fields.nmae|slug}.md" }
    });
    let doc = json!({ "path": "posts", "entryName": "{title}: {fields.sumary}", "fields": fields });
    assert_eq!(
        problems(json!({}), doc),
        [
            "entryName names \"sumary\", which isn't a field of this collection",
            "fields.path.template names \"lang\", which isn't a field of this collection",
            "fields.filename.template names \"nmae\", which isn't a field of this collection",
            "fields.seo.title.template names \"titel\", which isn't a field of this collection",
        ]
    );
    let legacy = json!({ "path": "posts", "filename": "{fields.a}.md", "fields": { "b": { "type": "string" } } });
    assert_eq!(problems(json!({}), legacy).len(), 1);
    // Without a schema, any may be there.
    let unknown = json!({ "path": "posts", "entryName": "{fields.anything}" });
    assert_eq!(problems(json!({}), unknown), Vec::<String>::new());
}

/// A dot in a key is part of the field's name. Files from before could name a
/// field in an object that way, which is said now.
#[test]
fn a_dot_in_a_key_is_part_of_the_name() {
    let says = |field: &str| {
        format!(
            "fields.seo.{field} is a field with a dot in its name, not \"{field}\" in \"seo\". \
             For that, write \"seo\": {{ \"fields\": {{ \"{field}\": {{ … }} }} }}"
        )
    };
    for settings in [
        json!({ "label": "SEO" }),
        json!({ "template": "{fields.title}" }),
        // Said once for the field, not for each of its keys.
        json!({ "label": "SEO", "template": "{fields.title}", "rows": 2 }),
    ] {
        let doc = json!({ "fields": { "seo.title": settings } });
        assert_eq!(problems(astro(), doc.clone()), [says("title")]);
        let (config, _) = merged(astro(), &[("posts", doc.clone())]);
        let before: SiteConfig = serde_json::from_value(astro()).unwrap();
        assert_eq!(config.content[0].fields, before.content[0].fields);

        let mut defined = doc;
        defined["path"] = json!("posts");
        defined["fields"]["title"] = json!({ "type": "string" });
        defined["fields"]["seo"] =
            json!({ "type": "object", "fields": { "title": { "type": "string" } } });
        assert_eq!(problems(json!({}), defined), [says("title")]);
    }

    // With a type it's a field of its own, also where it was one in an object.
    let doc = json!({ "fields": { "seo.image": { "type": "image" }, "a.b": { "type": "text" } } });
    assert_eq!(problems(astro(), doc.clone()), [says("image")]);
    let (config, _) = merged(astro(), &[("posts", doc)]);
    let names = config.content[0].fields.iter().map(|field| &*field.name);
    assert_eq!(names.skip(5).collect::<Vec<_>>(), ["seo.image", "a.b"]);

    // Where no object could have it, it's as any other that isn't there.
    let doc = json!({ "fields": { "title.x": { "label": "X" }, "og.title": { "rows": 2 } } });
    let unknown = "isn't a field of this collection. Give it a type to add it";
    let expected = ["title.x", "og.title"].map(|name| format!("fields.{name} {unknown}"));
    assert_eq!(problems(astro(), doc), expected);

    let doc = json!({ "fields": { "seo.title": { "rows": 2 },
        "seo": { "fields": { "title": { "rows": 3 } } } } });
    let settings = parse_posto_collection(&doc.to_string()).unwrap();
    let fields = settings.fields.unwrap().into_iter();
    let rows: Vec<_> = fields
        .map(|(key, schema)| (key, schema.unwrap().rows.unwrap()))
        .collect();
    assert_eq!(rows, [(r"seo\.title".into(), 2), ("seo.title".into(), 3)]);
}

#[test]
fn a_template_goes_where_its_field_is() {
    let schema = template();
    let write = |source: Value, names: &[&str]| {
        let text = source.to_string();
        let file = PostoFile::collection("posts", Some(&text), None);
        let written = update_posto_field_template_source(&file, names, Some(&schema)).unwrap();
        serde_json::from_str::<Value>(&written).unwrap()
    };
    let saved = json!({ "template": "{fields.title}", "editBehavior": "controlled" });
    let in_seo = json!({ "seo": { "fields": { "title": saved } } });
    for source in [json!({}), json!({ "fields": { "seo": null } })] {
        let written = write(source, &["seo", "title"]);
        assert_eq!(written, json!({ "fields": in_seo }));
    }
    let deep = json!({ "a": { "fields": { "b": { "fields": { "c": saved } } } } });
    assert_eq!(write(json!({}), &["a", "b", "c"])["fields"], deep);

    // A key with a dot is another field.
    let dotted = json!({ "fields": { "seo.title": { "label": "Old" }, "x": { "future": 1 } } });
    let mut expected = dotted.clone();
    expected["fields"]["seo"] = in_seo["seo"].clone();
    assert_eq!(write(dotted.clone(), &["seo", "title"]), expected);
    let written = write(dotted, &["seo.title"]);
    assert_eq!(written["fields"]["seo.title"]["label"], "Old");
    assert_eq!(written["fields"]["seo.title"]["template"], "{fields.title}");
    assert_eq!(written["fields"].get("seo"), None);

    // It's read as the same field, and says nothing of the object around it.
    let doc = json!({ "fields": in_seo });
    let settings = parse_posto_collection(&doc.to_string()).unwrap();
    assert_eq!(
        settings.fields,
        Some(vec![("seo.title".into(), Some(template()))])
    );
    assert_eq!(settings.definition.fields, []);
    let guessed = json!({ "content": [{ "name": "posts", "path": "posts", "fields": [] }] });
    assert_eq!(problems(guessed, doc), Vec::<String>::new());
}

#[test]
fn a_collection_names_the_files_of_its_folders() {
    let fallback = |collection: &Collection| {
        let pattern = collection.filename_fallback.clone().unwrap();
        (collection.index_name.clone(), pattern)
    };
    let page = |pattern: &str| (Some("+page".to_string()), pattern.to_string());
    let blog =
        defined(json!({ "path": "src/routes/blog", "layout": "bundle", "indexName": "+page" }));
    assert_eq!(fallback(&blog), page("{primary}/+page.md"));
    let only = json!({ "path": "app", "include": ["**/page.mdx"], "layout": "bundle", "indexName": "page" });
    let expected = (Some("page".to_string()), "{primary}/page.mdx".to_string());
    assert_eq!(fallback(&defined(only)), expected);
    // Single files are entries here too, and a new one is.
    let mixed = json!({ "path": "blog", "layout": "mixed", "indexName": "+page" });
    assert_eq!(fallback(&defined(mixed)), page("{primary}.md"));
    // `index` needs no saying, and changes nothing that's written today.
    let usual = defined(json!({ "path": "blog", "layout": "bundle" }));
    assert_eq!(fallback(&usual), (None, "{primary}.md".into()));

    let derived = json!({ "content": [{ "name": "trips", "path": "trips", "guessed": true, "fields": [],
        "layout": "mixed", "filenameFallback": "{year}-{primary}/index.mdx" }] });
    let named = |doc: Value| {
        let (config, found) = merged(derived.clone(), &[("trips", doc)]);
        assert_eq!(found, Vec::<String>::new());
        fallback(&config.content[0])
    };
    let expected = page("{year}-{primary}/+page.mdx");
    assert_eq!(named(json!({ "indexName": "+page" })), expected);
    assert_eq!(
        named(json!({ "path": "trips", "indexName": "+page" })),
        expected
    );

    let files = json!({ "path": "blog", "indexName": "+page" });
    let reason = "indexName is for entries that are folders, and here each is a file. Set \
                  \"layout\" to \"bundle\" or \"mixed\"";
    assert_eq!(problems(json!({}), files), [reason]);
    let wrong = json!({ "path": "blog", "layout": "bundle", "indexName": "a/b" });
    let (config, found) = merged(json!({}), &[("posts", wrong)]);
    assert_eq!((config.content[0].index(), found.len()), ("index", 1));
}

/// The first key that says where a collection is counts, even with a mistake.
#[test]
fn a_collection_is_in_one_place() {
    let both = json!({ "path": "posts", "dataFile": "a.json", "file": "b.md" });
    let (config, found) = merged(json!({}), &[("posts", both)]);
    assert_eq!(config.content[0].path, "posts");
    assert_eq!(config.content[0].data_file, None);
    assert_eq!(found.len(), 2, "{found:?}");
    let wrong = json!({ "path": "../posts", "dataFile": "a.json" });
    let (config, found) = merged(json!({}), &[("posts", wrong)]);
    assert_eq!(config.content, []);
    let unused = "dataFile isn't used beside path: a collection is in one place";
    assert!(found[0].ends_with(unused), "{found:?}");
}

#[test]
fn files_without_a_version_are_of_the_first() {
    for version in [
        "",
        r#""version": 0,"#,
        r#""version": 0.5,"#,
        r#""version": 1,"#,
    ] {
        let source = format!(r#"{{ {version} "project": "hugo", "dev": {{ "command": "a" }} }}"#);
        assert_eq!(check_posto_index(&source), []);
        assert!(!parse_posto_index(&source).newer);
        let index = PostoFile::index(Some(&source));
        let written = update_posto_index_source(&index, &["posts".into()]).unwrap();
        let written: Value = serde_json::from_str(&written).unwrap();
        let expected = json!({ "version": 1, "project": "hugo", "dev": { "command": "a" },
            "collections": { "order": ["posts"] } });
        assert_eq!(written, expected);
        // A collection's file needs none.
        let file = PostoFile::collection("posts", Some("{}"), Some(&source));
        let written = update_posto_field_template_source(&file, &["a"], Some(&template()));
        assert!(!written.unwrap().contains("version"));
    }
}

#[test]
fn media_folders_join_the_frameworks() {
    let index = parse_posto_index(
        &json!({ "frontmatter": "toml", "media": { "folders": [
            { "name": "default", "input": "static", "output": "/" },
            { "name": "photos", "input": "./static/photos/", "output": "/photos" },
            { "name": "beside", "input": "content", "relative": true }
        ] } })
        .to_string(),
    );
    assert_eq!(index.frontmatter, Some(FrontmatterFormat::Toml));
    let posto = PostoConfig {
        media_folders: index.media_folders,
        ..PostoConfig::default()
    };
    let derived: SiteConfig = serde_json::from_value(astro()).unwrap();
    let media = merge_posto_config(&derived, Some(&posto)).media;
    let inputs: Vec<_> = media.iter().map(|media| media.input.as_str()).collect();
    assert_eq!(inputs, ["static", "static/photos", "content"]);
}

#[test]
fn writers_keep_what_a_file_defines() {
    let source = json!({
        "path": "posts", "include": ["**/*.md"],
        "fields": {
            "slug": { "type": "string", "label": "Slug", "template": "{fields.a}", "editBehavior": "manual" },
            "seo": { "type": "object", "fields": { "title": { "type": "string" } } }
        }
    });
    let text = source.to_string();
    let parsed = |text: &str| serde_json::from_str::<Value>(text).unwrap();
    let schema = FieldTemplateSchema {
        template: Some("{fields.title}".into()),
        edit_behavior: TemplateEditBehavior::Controlled,
        rows: None,
    };
    let file = PostoFile::collection("posts", Some(&text), None);
    let write = |names: &[&str], schema| {
        parsed(&update_posto_field_template_source(&file, names, schema).unwrap())
    };

    let written = write(&["slug"], Some(&schema));
    assert_eq!(
        written["fields"]["slug"],
        json!({ "type": "string", "label": "Slug", "template": "{fields.title}", "editBehavior": "controlled" })
    );
    assert_eq!(written["fields"]["seo"], source["fields"]["seo"]);
    let written = write(&["slug"], None);
    assert_eq!(
        written["fields"]["slug"],
        json!({ "type": "string", "label": "Slug" })
    );
    let written = write(&["seo", "title"], Some(&schema));
    assert_eq!(
        written["fields"]["seo"]["fields"]["title"]["type"],
        "string"
    );
    assert_eq!(written["fields"].get("seo.title"), None);
    let read = parse_posto_collection(&written.to_string()).unwrap();
    assert!(read
        .fields
        .unwrap()
        .contains(&("seo.title".into(), Some(schema))));

    let settings = PostoCollectionSettings {
        display_name: Some("Writing".into()),
        ..PostoCollectionSettings::default()
    };
    let mut expected = source.clone();
    expected["displayName"] = json!("Writing");
    assert_eq!(
        parsed(&update_posto_collection_source(&file, &settings).unwrap()),
        expected
    );

    let index = json!({ "version": POSTO_CONFIG_VERSION, "frontmatter": "toml",
        "media": { "folders": [{ "name": "a", "input": "static", "output": "/" }] } });
    let mut expected = index.clone();
    expected["collections"] = json!({ "order": ["posts"] });
    let index = index.to_string();
    let written = update_posto_index_source(&PostoFile::index(Some(&index)), &["posts".into()]);
    assert_eq!(parsed(&written.unwrap()), expected);
}

fn template() -> FieldTemplateSchema {
    FieldTemplateSchema {
        template: Some("{fields.title}".into()),
        edit_behavior: TemplateEditBehavior::Controlled,
        rows: None,
    }
}

/// What each writer makes of a file.
fn written(source: &str) -> [Result<String, String>; 3] {
    let index = PostoFile::index(Some(source));
    let posts = PostoFile::collection("posts", Some(source), None);
    [
        update_posto_index_source(&index, &["posts".into()]),
        update_posto_collection_source(&posts, &PostoCollectionSettings::default()),
        update_posto_field_template_source(&posts, &["slug"], Some(&template())),
    ]
}

#[test]
fn a_file_that_cannot_be_given_back_is_not_written() {
    for source in [
        r#"{ "project": "hugo", }"#,
        "{ \"project\": \"hugo\"",
        "// Settings\n{}",
        r#"["posts"]"#,
        "null",
        // Only the last one would be left.
        r#"{ "project": "hugo", "project": "astro" }"#,
        r#"{ "fields": { "a": { "type": "text" }, "a": {} } }"#,
        r#"{ "future": 12345678901234567890 }"#,
        r#"{ "version": "2" }"#,
    ] {
        for written in written(source) {
            let error = written.expect_err(source);
            assert!(error.contains("Fix it first"), "{source}: {error}");
        }
    }
    for source in ["", " \n", "{}"] {
        assert!(written(source).iter().all(Result::is_ok), "{source:?}");
    }
}

#[test]
fn a_newer_version_is_read_and_not_written() {
    let newer = POSTO_CONFIG_VERSION + 1;
    let doc = json!({ "version": newer, "project": "hugo", "displayName": "Writing", "new": {} });
    let source = doc.to_string();
    for written in written(&source) {
        let error = written.expect_err("newer");
        assert!(error.contains("Update Posto"), "{error}");
    }
    assert_eq!(parse_posto_index(&source).project.as_deref(), Some("hugo"));
    let settings = parse_posto_collection(&source).unwrap();
    assert_eq!(settings.display_name.as_deref(), Some("Writing"));

    // Its keys aren't mistakes, and the version is all there is to say.
    let found = check_posto_index(&source);
    let message = only_message(&found, &doc);
    let start = format!(".posto/index.json: version is {newer}, and this Posto only knows");
    assert!(message.starts_with(&start), "{message}");
    let found = check_posto_collection("posts", &source);
    let message = only_message(&found, &doc);
    assert!(message.starts_with(".posto/collections/posts.json: version is"));

    // The index has the version of all files. One with a mistake may be newer.
    for index in [source.as_str(), "{"] {
        let posts = PostoFile::collection("posts", Some("{}"), Some(index));
        let settings = PostoCollectionSettings::default();
        assert!(update_posto_collection_source(&posts, &settings).is_err());
        assert!(update_posto_field_template_source(&posts, &["a"], Some(&template())).is_err());
    }
    let known = json!({ "version": POSTO_CONFIG_VERSION }).to_string();
    assert!(written(&known).iter().all(Result::is_ok));
}

/// A form shows nothing for a value it can't read, which doesn't mean that the
/// user cleared it.
#[test]
fn writers_keep_the_mistakes_they_are_not_asked_about() {
    let template_in = |source: &str, names: &[&str]| {
        let file = PostoFile::collection("posts", Some(source), None);
        update_posto_field_template_source(&file, names, Some(&template()))
    };
    let seo = ["seo", "title"];
    for (source, names, key) in [
        (
            r#"{"fields":[{"name":"title"}]}"#,
            &["slug"][..],
            "fields must be",
        ),
        (
            r#"{"fields":{"slug":"string"}}"#,
            &["slug"],
            "fields.slug must be",
        ),
        (
            r#"{"fields":{"seo":{"fields":{"title":["a"]}}}}"#,
            &seo,
            "fields.seo.title must be",
        ),
        (r#"{"fields":{"seo":"object"}}"#, &seo, "fields.seo must be"),
        (
            r#"{"fields":{"seo":{"fields":[]}}}"#,
            &seo,
            "fields.seo.fields must be",
        ),
    ] {
        let error = template_in(source, names).expect_err(source);
        assert!(error.contains(key), "{error}");
    }
    // Another field's is none of its business.
    let beside = template_in(r#"{"fields":{"title":"string"}}"#, &["slug"]).unwrap();
    assert!(beside.contains("\"title\": \"string\""));

    let order = PostoFile::index(Some(r#"{"collections":["posts"]}"#));
    let error = update_posto_index_source(&order, &["posts".into()]).expect_err("a list");
    assert!(error.contains("collections must be an object"), "{error}");

    let source = json!({ "displayName": 5, "sort": "date", "pinned": [1], "entryName": "a" });
    let text = source.to_string();
    let file = PostoFile::collection("posts", Some(&text), None);
    let written = update_posto_collection_source(&file, &PostoCollectionSettings::default());
    let written: Value = serde_json::from_str(&written.unwrap()).unwrap();
    assert_eq!(
        written,
        json!({ "displayName": 5, "sort": "date", "pinned": [1] })
    );

    let text = json!({ "sort": { "by": "a", "direction": "asc", "nulls": "last" } }).to_string();
    let file = PostoFile::collection("posts", Some(&text), None);
    let settings = PostoCollectionSettings {
        sort: Some(serde_json::from_value(json!({ "by": "b", "direction": "desc" })).unwrap()),
        ..PostoCollectionSettings::default()
    };
    let written = update_posto_collection_source(&file, &settings).unwrap();
    let written: Value = serde_json::from_str(&written).unwrap();
    assert_eq!(
        written["sort"],
        json!({ "by": "b", "direction": "desc", "nulls": "last" })
    );
}

fn keys<'a>(schema: &'a Value, pointer: &str) -> Vec<&'a str> {
    let object = schema.pointer(pointer).and_then(Value::as_object).unwrap();
    object.keys().map(String::as_str).collect()
}

/// Every key the published schemas offer has to do something: each is given
/// alone, must pass the check, and must change what's read.
#[test]
fn the_parser_reads_every_key_the_schemas_offer() {
    let index: Value = serde_json::from_str(INDEX_SCHEMA).unwrap();
    let collection: Value = serde_json::from_str(COLLECTION_SCHEMA).unwrap();

    let samples = json!({
        "displayName": "a", "entryName": "a", "filename": "a.md", "sort": { "by": "a" },
        "pinned": ["a"], "path": "a", "dataFile": "a.json", "file": "a.md", "include": ["*.md"],
        "exclude": ["a.md"], "layout": "bundle", "indexName": "+page", "fields": { "a": { "type": "string" } },
        "route": "/a/{path}"
    });
    let elsewhere = ["$schema", "version"];
    for key in keys(&collection, "/properties") {
        if elsewhere.contains(&key) {
            continue;
        }
        let doc = json!({ key: samples[key] }).to_string();
        assert_eq!(check_posto_collection("a", &doc), [], "{key}");
        assert!(parse_posto_collection(&doc).is_some(), "{key}");
    }

    let field = |field: Value| {
        let doc = json!({ "path": "a", "fields": { "a": field } }).to_string();
        assert_eq!(check_posto_collection("a", &doc), [], "{doc}");
        parse_posto_collection(&doc).unwrap()
    };
    let samples = json!({
        "type": "text", "label": "a", "description": "a", "required": true, "hidden": true,
        "default": null, "list": true, "pattern": "a", "options": { "maxlength": 5 },
        "template": "a", "editBehavior": "controlled", "rows": 2
    });
    for key in keys(&collection, "/$defs/field/properties") {
        // An edit behavior is for a template.
        let base = json!({ "type": "string", "template": "b" });
        let mut changed = base.clone();
        changed[key] = samples[key].clone();
        if key == "fields" {
            changed = json!({ "type": "object", "fields": { "b": { "type": "string" } } });
        }
        if key == "blocks" || key == "blockKey" {
            let blocks = json!({ "a": {} });
            let base = json!({ "type": "block", "blocks": blocks });
            changed = base.clone();
            changed[key] = match key {
                "blocks" => json!({ "b": {} }),
                _ => json!("kind"),
            };
            assert_ne!(field(base), field(changed), "{key}");
            continue;
        }
        assert_ne!(field(base), field(changed), "{key}");
    }
    for key in keys(&collection, "/$defs/block/properties") {
        let sample = match key {
            "label" => json!("A"),
            _ => json!({ "b": { "type": "string" } }),
        };
        let block = |block: Value| field(json!({ "type": "block", "blocks": { "a": block } }));
        assert_ne!(block(json!({})), block(json!({ key: sample })), "{key}");
    }
    for option in keys(&collection, "/$defs/options/properties") {
        let (kind, value) = match option {
            "values" => ("select", json!(["a"])),
            "collection" => ("reference", json!("a")),
            "value" | "label" => ("reference", json!("{name}")),
            "media" | "mediaSource" => ("image", json!("a")),
            "time" | "quoted" => ("date", json!(true)),
            "min" | "max" => ("number", json!(1)),
            _ => ("string", json!(1)),
        };
        let mut options = json!({ option: value });
        if kind == "reference" {
            options["collection"] = json!("a");
        }
        let read = field(json!({ "type": kind, "options": options }));
        let read = serde_json::to_value(&read.definition.fields[0].options).unwrap();
        assert_eq!(read, options, "{option}");
    }
    for kind in collection["$defs"]["field"]["properties"]["type"]["enum"]
        .as_array()
        .unwrap()
    {
        let options = match kind.as_str().unwrap() {
            "select" => json!({ "values": [1] }),
            "reference" => json!({ "collection": "a" }),
            _ => json!({}),
        };
        let mut doc = json!({ "type": kind, "options": options });
        if kind == "object" {
            doc["fields"] = json!({});
        }
        let mut read = kind.as_str().unwrap();
        if read == "block" {
            // The form has it as an object, whose kinds are those of a union.
            doc["blocks"] = json!({ "a": {} });
            read = "object";
        }
        assert_eq!(field(doc).definition.fields[0].kind, read);
    }

    let samples = json!({ "dev": { "command": "make serve" },
        "site": { "base": "/docs" }, "languages": [{ "code": "en" }],
        "project": "hugo", "collections": { "order": ["a"] }, "frontmatter": "json",
        "media": { "folders": [{ "name": "a", "input": "a", "output": "/" }] }
    });
    for key in keys(&index, "/properties") {
        if elsewhere.contains(&key) {
            continue;
        }
        let doc = json!({ key: samples[key] }).to_string();
        assert_eq!(check_posto_index(&doc), [], "{key}");
        assert_ne!(parse_posto_index(&doc), PostoIndex::default(), "{key}");
    }
    let projects: Vec<_> = PROJECT_TYPES
        .iter()
        .map(|kind| json!(kind.as_str()))
        .collect();
    assert_eq!(index["properties"]["project"]["enum"], json!(projects));
    let formats = index["properties"]["frontmatter"]["enum"].clone();
    let read: Vec<FrontmatterFormat> = serde_json::from_value(formats).unwrap();
    assert_eq!(read.len(), 4);

    let source = json!({
        "name": "a", "label": "a", "provider": "s3", "bucket": "a", "region": "a", "prefix": "a",
        "publicUrl": "https://a.com", "endpoint": "https://b.com", "pathStyle": true,
        "images": { "widths": [100], "format": "jpeg", "quality": 70 }
    });
    let doc = json!({ "media": { "sources": [source] } }).to_string();
    assert_eq!(check_posto_index(&doc), []);
    let read = parse_posto_index(&doc).media_sources.unwrap().remove(0);
    assert_eq!(serde_json::to_value(read).unwrap(), source);
    let mut offered = keys(&index, "/$defs/source/properties");
    offered.sort_unstable();
    let mut given: Vec<_> = source.as_object().unwrap().keys().collect();
    given.sort_unstable();
    assert_eq!(offered, given);

    let settings = |doc: Value| {
        let doc = doc.to_string();
        assert_eq!(check_posto_index(&doc), [], "{doc}");
        parse_posto_index(&doc).site
    };
    let samples = json!({
        "static": [{ "path": "a" }], "output": ["a"], "base": "/a", "address": "https://a.com"
    });
    for key in keys(&index, "/properties/site/properties") {
        let read = settings(json!({ "site": { key: samples[key] } }));
        assert_ne!(read, SiteSettings::default(), "{key}");
    }
    assert_eq!(keys(&index, "/$defs/static/properties"), ["path", "url"]);
    let folder = json!({ "path": "a", "url": "/b" });
    let read = settings(json!({ "site": { "static": [folder] } }));
    let read = read.static_folders.unwrap().remove(0);
    assert_eq!(serde_json::to_value(read).unwrap(), folder);
    assert_eq!(
        keys(&index, "/$defs/language/properties"),
        ["code", "folder"]
    );
    let language = json!({ "code": "a", "folder": "b" });
    let read = settings(json!({ "languages": [language] }));
    let read = read.languages.unwrap().remove(0);
    assert_eq!(serde_json::to_value(read).unwrap(), language);

    let folder =
        json!({ "name": "a", "label": "a", "input": "a", "output": "/a", "relative": false });
    let doc = json!({ "media": { "folders": [folder] } }).to_string();
    let read = parse_posto_index(&doc).media_folders.remove(0);
    assert_eq!(serde_json::to_value(read).unwrap(), folder);
    assert_eq!(
        keys(&index, "/$defs/folder/properties").len(),
        folder.as_object().unwrap().len()
    );
}

/// The documentation's examples, as someone would paste them.
#[test]
fn the_documented_examples_are_right() {
    let page = "../../apps/docs/src/content/docs/frameworks/describing-collections.md";
    let page = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(page);
    let text = std::fs::read_to_string(page).unwrap();
    let examples: Vec<_> = text
        .split("```json\n")
        .skip(1)
        .map(|rest| rest.split("```").next().unwrap())
        .collect();
    assert_eq!(examples.len(), 11);
    for example in examples {
        let found = if example.contains("\"version\"") {
            check_posto_index(example)
        } else {
            check_posto_collection("posts", example)
        };
        assert_eq!(found, [], "{example}");
    }
}

/// A page's sections, whose kinds share a name for different things.
fn sections() -> Value {
    json!({
        "type": "block", "list": true, "label": "Sections",
        "blocks": {
            "hero": { "label": "Hero", "fields": {
                "title": { "type": "string", "required": true },
                "image": { "type": "image" } } },
            "quote": { "fields": {
                "body": { "type": "text" },
                "title": { "type": "number" },
                "style": { "label": "No type" } } }
        }
    })
}

#[test]
fn blocks_are_what_a_union_is() {
    let doc = json!({ "path": "pages", "fields": { "sections": sections() } });
    let (config, found) = merged(json!({}), &[("posts", doc)]);
    let untyped = "fields.sections.blocks.quote.style needs a \"type\" to be a field";
    assert!(found.len() == 1 && found[0].ends_with(untyped), "{found:?}");
    let when = |kind: &str| json!({ "when": { "field": "type", "values": [kind] } });
    assert_eq!(
        serde_json::to_value(&config.content[0].fields).unwrap(),
        json!([{
            "name": "sections", "type": "object", "list": true, "label": "Sections",
            "options": { "blockKey": "type" },
            "fields": [
                { "name": "type", "type": "select", "required": true, "default": "hero",
                  "options": { "values": [{ "value": "hero", "label": "Hero" }, "quote"] } },
                { "name": "title", "type": "string", "required": true, "options": when("hero") },
                { "name": "image", "type": "image", "options": when("hero") },
                { "name": "body", "type": "text", "options": when("quote") },
                { "name": "title", "type": "number", "options": when("quote") }
            ]
        }])
    );

    // One without a list, and a key of its own.
    let banner = json!({ "type": "block", "blockKey": "_type", "blocks": { "note": {} } });
    let banner = defined(json!({ "path": "pages", "fields": { "banner": banner } }));
    let banner = &banner.fields[0];
    assert_eq!(
        (banner.is_list(), banner.options.block_key.as_deref()),
        (false, Some("_type"))
    );
    assert_eq!(banner.fields.as_ref().unwrap()[0].name, "_type");

    // Without kinds, nothing is known of what's there, so it's only shown.
    let doc = json!({ "path": "pages", "fields": { "a": { "type": "block", "blocks": {} } } });
    let (config, _) = merged(json!({}), &[("posts", doc)]);
    assert_eq!(config.content[0].fields[0].kind, "unsupported");
}

#[test]
fn problems_in_blocks_name_the_block() {
    let doc = json!({ "path": "pages", "fields": { "sections": {
        "type": "block", "list": true, "default": [{ "type": "a" }], "blocks": {
            "a": { "fields": { "x": { "type": "number", "default": "1" } } },
            "b": { "fields": {
                "x": { "type": "string", "default": "1" },
                "to": { "type": "reference", "options": { "collection": "gone" } } } }
        } } } });
    assert_eq!(
        problems(json!({}), doc),
        [
            "fields.sections.blocks.b.to.options.collection names \"gone\", which isn't a collection of this site",
            "fields.sections.blocks.a.x.default must be a number",
        ]
    );
}

/// A field that the framework types can't become one for blocks, and any other
/// can.
#[test]
fn blocks_replace_only_what_nothing_is_known_of() {
    let derived = |field: Value| json!({ "content": [{ "name": "posts", "path": "posts", "fields": [field] }] });
    let of = |field: Value| {
        let doc = json!({ "fields": { "sections": sections() } });
        let (config, found) = merged(derived(field), &[("posts", doc)]);
        let fields = &config.content[0].fields;
        assert_eq!(fields.len(), 1);
        (fields[0].clone(), found.len())
    };
    let union = json!({ "name": "sections", "type": "object", "list": true, "fields": [
        { "name": "type", "type": "select", "options": { "values": ["hero"] } }] });
    let (field, found) = of(union.clone());
    assert_eq!(found, 1, "the type is the framework's");
    assert_eq!(field.label, Some(Label::Text("Sections".into())));
    assert_eq!(field.options.block_key, None);
    assert_eq!(field.fields.unwrap().len(), 1);

    let mut guessed = union;
    guessed["options"] = json!({ "inferred": true });
    guessed["fields"][0]["options"]["inferred"] = json!(true);
    let unsupported = json!({ "name": "sections", "type": "unsupported" });
    for known in [guessed, unsupported] {
        let (field, _) = of(known);
        assert_eq!(field.options.block_key.as_deref(), Some("type"));
        assert!(field.is_list() && field.options.inferred.is_none());
        assert_eq!(field.fields.unwrap().len(), 5);
    }
}

#[test]
fn a_field_in_a_block_gets_no_template() {
    let doc = json!({ "path": "pages", "fields": { "sections": sections() } }).to_string();
    let file = PostoFile::collection("posts", Some(&doc), None);
    let names = ["sections", "title"];
    let error = update_posto_field_template_source(&file, &names, Some(&template()));
    assert!(error.unwrap_err().contains("fields.sections"));
    // The field itself is one like others, and writers keep all that it says.
    let written = update_posto_field_template_source(&file, &["slug"], Some(&template())).unwrap();
    let written: Value = serde_json::from_str(&written).unwrap();
    assert_eq!(written["fields"]["sections"], sections());
}
