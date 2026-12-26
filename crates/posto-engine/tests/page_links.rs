//! Links to a page that's renamed. What Hugo makes of its names was compared
//! with Hugo 0.173.

use posto_backend::paths::PathExt as _;
use posto_backend::NativeIo;
use posto_core::project::detect::detect_project;
use posto_core::project::routes::{RouteIndex, SiteFiles};
use posto_core::project::Project;
use posto_core::FileEntry;
use posto_engine::entry_files::rename_entries;
use posto_engine::file_groups::{load_data_groups, load_physical_groups};
use posto_engine::page_links::{broken_links_text, linked_from, plan_link_updates, LinkedSite};
use posto_engine::schemas::Schemas;

fn written(files: &[(&str, &str)]) -> (tempfile::TempDir, String) {
    let dir = tempfile::tempdir().expect("temp dir");
    for (path, content) in files {
        let path = dir.path().join(path);
        std::fs::create_dir_all(path.parent().expect("folder")).expect("folder");
        std::fs::write(path, content).expect("file");
    }
    let root = dir.path().canonicalize().expect("root").to_text();
    (dir, root)
}

/// Renames an entry of a site. The files whose links it changed, and those with
/// links that stayed.
fn rename_in(root: &str, from: &str, to: &str) -> (Vec<String>, Vec<String>) {
    let project = &Project::from(detect_project(root, &NativeIo).expect("project").kind);
    let config = Schemas::load(root, project, &NativeIo, None).config;
    let groups = load_physical_groups(root, &config).expect("listed");
    let routes = project.file_routes(&SiteFiles {
        root,
        config: &config,
        groups: &groups,
        io: &NativeIo,
    });
    let renames = [(format!("{root}/{from}"), format!("{root}/{to}"))];
    let plan = plan_link_updates(
        &LinkedSite {
            root,
            config: &config,
            project,
            groups: &groups,
            routes: &RouteIndex::new(routes, &[]),
            io: &NativeIo,
        },
        &renames,
    );
    let left_behind = plan.left_behind().to_vec();
    let changed = plan.changed().map(str::to_string).collect();
    rename_entries(&renames).0.expect("renamed");
    assert_eq!(plan.apply(root), Ok(Vec::new()));
    (changed, left_behind)
}

/// Renames an entry in a site of these files. The files as they are after it,
/// and those with links that stayed.
fn renamed(files: &[(&str, &str)], from: &str, to: &str) -> (Vec<(String, String)>, Vec<String>) {
    let (_dir, root) = written(files);
    let (_, left_behind) = rename_in(&root, from, to);
    let read = |path: String| {
        let text = std::fs::read_to_string(format!("{root}/{path}")).expect(&path);
        (path, text)
    };
    let (old, new) = posto_engine::entry_files::moves_with(from, to);
    let after = files.iter().map(|(path, _)| match path.strip_prefix(old) {
        Some(rest) => read(format!("{new}{rest}")),
        None => read(path.to_string()),
    });
    (after.collect(), left_behind)
}

const PAGE: &str = "---\ntitle: T\n---\n";

fn text(files: &[(String, String)], path: &str) -> String {
    let file = files.iter().find(|(known, _)| known == path).expect(path);
    file.1.strip_prefix(PAGE).unwrap_or(&file.1).to_string()
}

#[test]
fn hugo_finds_a_renamed_page_by_ref() {
    let links = format!(
        "{PAGE}{{{{< ref \"posts/first\" >}}}} {{{{% relref \"/posts/first.md#more\" %}}}} \
         {{{{< ref \"first\" >}}}} {{{{< ref path=\"first.md\" >}}}} [a](../posts/first.md)\n\
         {{{{< ref \"first-steps\" >}}}} {{{{< ref \"docs/one\" >}}}} the first post, posts/first\n"
    );
    let files = [
        ("hugo.toml", "baseURL = 'https://example.org/'\n"),
        ("content/posts/first.md", PAGE),
        ("content/posts/first-steps.md", PAGE),
        ("content/docs/one.md", &links),
        (
            "layouts/index.html",
            "{{ with site.GetPage \"/posts/first\" }}{{ end }}",
        ),
    ];
    let (after, left) = renamed(&files, "content/posts/first.md", "content/posts/second.md");
    assert_eq!(
        text(&after, "content/docs/one.md"),
        "{{< ref \"posts/second\" >}} {{% relref \"/posts/second.md#more\" %}} \
         {{< ref \"second\" >}} {{< ref path=\"second.md\" >}} [a](../posts/second.md)\n\
         {{< ref \"first-steps\" >}} {{< ref \"docs/one\" >}} the first post, posts/first\n"
    );
    let layout = text(&after, "layouts/index.html");
    assert_eq!(layout, "{{ with site.GetPage \"/posts/second\" }}{{ end }}");
    assert_eq!(left, Vec::<String>::new());
}

#[test]
fn a_name_that_could_be_another_pages_is_left_and_told() {
    let links =
        format!("{PAGE}{{{{< ref \"trip\" >}}}} {{{{< ref \"/posts/trip/index.md\" >}}}}\n");
    let files = [
        ("hugo.toml", ""),
        ("content/posts/trip/index.md", PAGE),
        ("content/posts/trip/a.jpg", ""),
        ("content/docs/trip.md", PAGE),
        ("content/docs/new.md", PAGE),
        ("content/docs/one.md", &links),
        (
            "content/docs/two.md",
            "---\n---\n{{< ref \"../posts/trip\" >}}",
        ),
        (
            "content/docs/three.md",
            "---\n---\n[a](/posts/trip/) `/posts/trip/`",
        ),
    ];
    let to = "content/posts/new/index.md";
    let (after, left) = renamed(&files, "content/posts/trip/index.md", to);
    assert_eq!(
        text(&after, "content/docs/one.md"),
        "{{< ref \"trip\" >}} {{< ref \"/posts/new/index.md\" >}}\n"
    );
    // Until Hugo has listed its pages, nobody knows their addresses.
    let docs = ["one", "three", "two"].map(|name| format!("content/docs/{name}.md"));
    assert_eq!(left, docs);
    let told = broken_links_text(&left);
    assert!(
        told.contains("one.md, content/docs/three.md and content/docs/two.md"),
        "{told}"
    );
}

#[test]
fn jekyll_finds_a_renamed_post_by_its_tags() {
    let links = format!(
        "{PAGE}{{% post_url 2024-01-05-first %}} {{% link _posts/2024-01-05-first.md %}} \
         {{% post_url 2024-01-05-first-steps %}}\n"
    );
    let about = format!("{PAGE}[a](/old.html) <a href=\"{{{{ site.baseurl }}}}/old.html#x\"> /old.html [b](/older.html)\n");
    let nav = "- title: Old\n  url: /old.html\n";
    let files = [
        ("_config.yml", "title: Mine\n"),
        ("Gemfile", ""),
        ("_posts/2024-01-05-first.md", PAGE),
        ("_posts/2024-01-05-first-steps.md", PAGE),
        ("_data/nav.yml", nav),
        ("about.md", &about),
        ("index.md", &links),
        ("old.md", PAGE),
        ("older.md", PAGE),
    ];
    let to = "_posts/2024-01-05-second.md";
    let (after, left) = renamed(&files, "_posts/2024-01-05-first.md", to);
    assert_eq!(
        text(&after, "index.md"),
        "{% post_url 2024-01-05-second %} {% link _posts/2024-01-05-second.md %} \
         {% post_url 2024-01-05-first-steps %}\n"
    );
    assert_eq!(left, Vec::<String>::new());

    let (after, left) = renamed(&files, "old.md", "new.md");
    assert_eq!(
        text(&after, "about.md"),
        "[a](/new.html) <a href=\"{{ site.baseurl }}/new.html#x\"> /old.html [b](/older.html)\n"
    );
    assert_eq!(
        text(&after, "_data/nav.yml"),
        "- title: Old\n  url: /new.html\n"
    );
    assert_eq!(left, Vec::<String>::new());
}

#[test]
fn zola_finds_a_renamed_page_by_its_path() {
    let page = "+++\ntitle = \"T\"\n+++\n";
    let links = format!(
        "{page}[a](@/blog/first.md#x) [b](@/about.md) [c](/blog/first/) [d](../blog/first/)\n"
    );
    let files = [
        ("zola.toml", "base_url = \"https://example.org\"\n"),
        ("content/blog/first.md", page),
        ("content/about.md", page),
        ("content/links.md", &links),
    ];
    let (after, left) = renamed(&files, "content/blog/first.md", "content/blog/second.md");
    assert_eq!(
        text(&after, "content/links.md"),
        format!("{page}[a](@/blog/second.md#x) [b](@/about.md) [c](/blog/second/) [d](../blog/first/)\n")
    );
    assert_eq!(left, ["content/links.md"]);
    let (after, left) = renamed(&files, "content/about.md", "content/who.md");
    assert!(text(&after, "content/links.md").contains("[b](@/who.md)"));
    assert_eq!(left, Vec::<String>::new());
}

/// An address that doesn't follow from the file's name stays right.
#[test]
fn a_page_with_an_address_of_its_own_needs_no_changes() {
    let page = "+++\npath = \"start\"\n+++\n";
    let links = "+++\n+++\n[a](/start/) [b](./first.md)\n";
    let files = [
        ("zola.toml", "base_url = \"https://example.org\"\n"),
        ("content/first.md", page),
        ("content/links.md", links),
    ];
    let (after, left) = renamed(&files, "content/first.md", "content/second.md");
    let expected = "+++\n+++\n[a](/start/) [b](./second.md)\n";
    assert_eq!(text(&after, "content/links.md"), expected);
    assert_eq!(left, Vec::<String>::new());
}

#[test]
fn astro_and_eleventy_links_go_by_path_and_address() {
    let links = "---\n---\n[a](./first.md) [b](/first/) [c](/first/#more) `/first/`\n";
    let files = [
        ("astro.config.mjs", "export default {};"),
        ("src/pages/first.md", PAGE),
        ("src/pages/index.md", links),
        (
            "src/components/Nav.astro",
            "<a href=\"/first\">First</a> <a href=\"/first/more\">More</a>",
        ),
    ];
    let (after, left) = renamed(&files, "src/pages/first.md", "src/pages/second.md");
    assert_eq!(
        text(&after, "src/pages/index.md"),
        "---\n---\n[a](./second.md) [b](/second/) [c](/second/#more) `/first/`\n"
    );
    let nav = text(&after, "src/components/Nav.astro");
    assert_eq!(
        nav,
        "<a href=\"/second\">First</a> <a href=\"/first/more\">More</a>"
    );
    assert_eq!(left, Vec::<String>::new());

    // Its addresses aren't certain before the site has been built.
    let files = [
        ("eleventy.config.js", "export default () => {};"),
        ("first.md", PAGE),
        ("index.md", links),
    ];
    let (after, left) = renamed(&files, "first.md", "second.md");
    let expected = "---\n---\n[a](./second.md) [b](/first/) [c](/first/#more) `/first/`\n";
    assert_eq!(text(&after, "index.md"), expected);
    assert_eq!(left, ["index.md"]);
}

/// An Astro site with a reference in every place that can have one. Astro 7.5
/// doesn't build one with a reference to an entry that isn't there.
fn astro() -> Vec<(&'static str, &'static str)> {
    const REFERENCE: &str = r#"{ "anyOf": [ { "type": "string" },
        { "type": "object", "properties": { "id": { "type": "string" }, "collection": { "type": "string" } }, "required": ["id", "collection"] },
        { "type": "object", "properties": { "slug": { "type": "string" }, "collection": { "type": "string" } }, "required": ["slug", "collection"] } ] }"#;
    let schema = |fields: &str| -> &'static str {
        let fields = fields.replace("REF", REFERENCE);
        String::leak(format!(
            r#"{{ "type": "object", "properties": {{ {fields} }} }}"#
        ))
    };
    vec![
        ("astro.config.mjs", "export default {};"),
        (
            "src/content.config.ts",
            "import { defineCollection, reference, z } from 'astro:content';\n\
             import { file, glob } from 'astro/loaders';\n\
             const at = (base, pattern) => glob({ pattern, base: `./src/content/${base}` });\n\
             const people = defineCollection({ loader: at('people', '**/*.md'), schema: z.object({ name: z.string(), boss: reference('people') }) });\n\
             const teams = defineCollection({ loader: at('teams', '**/*.json'), schema: z.object({ lead: reference('people'), name: z.string() }) });\n\
             const links = defineCollection({ loader: file('src/links.yaml'), schema: z.object({ by: reference('people'), label: z.string() }) });\n\
             const posts = defineCollection({ loader: at('posts', '**/*.{md,mdx}'), schema: z.object({ title: z.string(), editors: z.array(reference('people')),\n\
               credits: z.array(z.object({ who: reference('people'), role: z.string() })), link: reference('links') }) });\n\
             export const collections = { people, teams, links, posts };",
        ),
        (
            ".astro/collections/people.schema.json",
            schema(r#""name": { "type": "string" }, "boss": REF"#),
        ),
        (
            ".astro/collections/teams.schema.json",
            schema(r#""lead": REF, "name": { "type": "string" }"#),
        ),
        (
            ".astro/collections/links.schema.json",
            schema(r#""by": REF, "label": { "type": "string" }"#),
        ),
        (
            ".astro/collections/posts.schema.json",
            schema(
                r#""title": { "type": "string" }, "editors": { "type": "array", "items": REF },
                "credits": { "type": "array", "items": { "type": "object", "properties": { "who": REF, "role": { "type": "string" } } } },
                "link": REF"#,
            ),
        ),
        ("src/content/people/ada.md", "---\nname: Ada\n---\n"),
        ("src/content/people/ada-l.md", "---\nname: ada\nboss: ada # the boss\n---\n"),
        ("src/content/teams/core.json", "{ \"name\": \"ada\",  \"lead\": \"ada\" }\n"),
        ("src/links.yaml", "- id: one\n  label: ada\n  by: ada\n"),
        (
            "src/content/posts/one.md",
            "---\ntitle: ada\neditors: [ada-l, ada]\ncredits:\n  - role: ada\n    who: ada\nlink: one\n---\nada\n",
        ),
        (
            "src/content/posts/two.mdx",
            "---\ntitle: Two\n---\nimport Person from '../../components/Person.astro';\n\n\
             <Person id=\"ada\" note=\"ada\" others={['ada', 'ada-l']} />\n\n\
             A <Person note='id=\"ada\"' id={\"ada\"}/> and `<Person id=\"ada\"/>`.\n",
        ),
        (
            "src/components/Person.astro",
            "---\nimport { getEntry, type CollectionEntry } from 'astro:content';\n\
             interface Props { id: CollectionEntry<'people'>['id']; others?: CollectionEntry<'people'>['id'][]; note?: string }\n---\n",
        ),
        (
            "src/pages/index.astro",
            "---\nimport { getEntry } from 'astro:content';\nimport Person from '../components/Person.astro';\n\
             const ada = await getEntry('people', 'ada');\nconst one = await getEntry('links', 'ada');\n---\n\
             <Person id=\"ada\" note=\"ada\" />\n",
        ),
    ]
}

#[test]
fn references_follow_a_renamed_entry() {
    let files = astro();
    let (after, left) = renamed(
        &files,
        "src/content/people/ada.md",
        "src/content/people/Ada Lovelace.md",
    );
    assert_eq!(left, Vec::<String>::new());
    // Only what names the entry, by the ID that Astro makes of its name.
    for (path, expected) in [
        ("src/content/people/ada-l.md", "---\nname: ada\nboss: \"ada-lovelace\" # the boss\n---\n"),
        (
            "src/content/teams/core.json",
            "{ \"name\": \"ada\",  \"lead\": \"ada-lovelace\" }\n",
        ),
        ("src/links.yaml", "- id: one\n  label: ada\n  by: \"ada-lovelace\"\n"),
        (
            "src/content/posts/one.md",
            "---\ntitle: ada\neditors: [ada-l, \"ada-lovelace\"]\ncredits:\n  - role: ada\n    who: \"ada-lovelace\"\nlink: one\n---\nada\n",
        ),
        (
            "src/content/posts/two.mdx",
            "---\ntitle: Two\n---\nimport Person from '../../components/Person.astro';\n\n\
             <Person id=\"ada-lovelace\" note=\"ada\" others={['ada-lovelace', 'ada-l']} />\n\n\
             A <Person note='id=\"ada\"' id={\"ada-lovelace\"}/> and `<Person id=\"ada\"/>`.\n",
        ),
        (
            "src/pages/index.astro",
            "---\nimport { getEntry } from 'astro:content';\nimport Person from '../components/Person.astro';\n\
             const ada = await getEntry('people', 'ada-lovelace');\nconst one = await getEntry('links', 'ada');\n---\n\
             <Person id=\"ada-lovelace\" note=\"ada\" />\n",
        ),
    ] {
        assert_eq!(text(&after, path), expected, "{path}");
    }
}

/// An ID that the entry gives itself stays when its file is renamed.
#[test]
fn an_entry_with_an_id_of_its_own_keeps_it() {
    let mut files = astro();
    for (path, text) in &mut files {
        if *path == "src/content/people/ada.md" {
            *text = "---\nname: Ada\nslug: ada\n---\n";
        }
    }
    let to = "src/content/people/other.md";
    let (after, _) = renamed(&files, "src/content/people/ada.md", to);
    assert!(text(&after, "src/links.yaml").contains("by: ada\n"));
}

/// `.posto/` can have references in any framework. What Posto guesses are names.
#[test]
fn references_from_posto_follow_and_guesses_do_not() {
    let posts = r#"{ "path": "content/posts", "fields": { "title": { "type": "string" },
        "next": { "type": "reference", "options": { "collection": "posts" } },
        "maps": { "type": "reference", "list": true, "options": { "collection": "places", "value": "{filename}" } } } }"#;
    let files = [
        ("hugo.toml", ""),
        (".posto/collections/posts.json", posts),
        (".posto/collections/places.json", r#"{ "path": "places" }"#),
        ("content/posts/trip/index.md", PAGE),
        ("places/trip.md", PAGE),
        (
            "content/posts/one.md",
            "---\ntitle: trip\nnext: trip\nmaps: [trip]\ntags: [trip]\n---\n",
        ),
    ];
    let to = "content/posts/journey/index.md";
    let (after, _) = renamed(&files, "content/posts/trip/index.md", to);
    assert_eq!(
        text(&after, "content/posts/one.md"),
        "---\ntitle: trip\nnext: \"journey\"\nmaps: [trip]\ntags: [trip]\n---\n"
    );
    let (after, _) = renamed(&files, "places/trip.md", "places/town.md");
    assert_eq!(
        text(&after, "content/posts/one.md"),
        "---\ntitle: trip\nnext: trip\nmaps: [\"town\"]\ntags: [trip]\n---\n"
    );

    let post = "---\nauthor: ada\n---\n";
    let files = [
        ("_config.yml", "collections: [authors]\n"),
        ("Gemfile", ""),
        ("_authors/ada.md", PAGE),
        ("_posts/2024-01-05-a.md", post),
    ];
    let (after, _) = renamed(&files, "_authors/ada.md", "_authors/bob.md");
    assert_eq!(text(&after, "_posts/2024-01-05-a.md"), post);
}

/// The files that refer to an entry, which is what's asked about before it's
/// deleted.
fn linked(files: &[(&str, &str)], path: &str, folder: Option<&str>, id: Option<&str>) -> String {
    let (_dir, root) = written(files);
    let project = &Project::from(detect_project(&root, &NativeIo).expect("project").kind);
    let config = Schemas::load(&root, project, &NativeIo, None).config;
    let mut groups = load_physical_groups(&root, &config).expect("listed");
    groups.extend(load_data_groups(&root, Some(&config)));
    let mut all = groups.iter().flat_map(|group| &group.files);
    let file = all.find(|file| {
        let entry = file.data_entry.as_ref().map(|entry| entry.id.as_str());
        file.path == format!("{root}/{path}") && entry == id
    });
    let file = FileEntry {
        folder: folder.map(|folder| format!("{root}/{folder}")),
        ..file.expect(path).clone()
    };
    let routes = project.file_routes(&SiteFiles {
        root: &root,
        config: &config,
        groups: &groups,
        io: &NativeIo,
    });
    let site = LinkedSite {
        root: &root,
        config: &config,
        project,
        groups: &groups,
        routes: &RouteIndex::new(routes, &[]),
        io: &NativeIo,
    };
    linked_from(&site, &file).join(" ")
}

#[test]
fn says_who_refers_to_an_entry() {
    let files = astro();
    let everyone = "src/content/people/ada-l.md src/content/posts/one.md \
                    src/content/posts/two.mdx src/content/teams/core.json src/links.yaml \
                    src/pages/index.astro";
    assert_eq!(
        linked(&files, "src/content/people/ada.md", None, None),
        everyone
    );
    let link = linked(&files, "src/links.yaml", None, Some("one"));
    assert_eq!(link, "src/content/posts/one.md");
    assert_eq!(linked(&files, "src/content/posts/one.md", None, None), "");

    // Also by an ID or an address of its own, but not from its own folder.
    let files = [
        ("zola.toml", "base_url = \"https://example.org\"\n"),
        (
            "content/blog/trip/index.md",
            "+++\npath = \"start\"\n+++\n[me](/start/)",
        ),
        ("content/blog/trip/more.md", "+++\n+++\n[up](/start/)"),
        ("content/a.md", "+++\n+++\n[a](/start/)"),
        ("content/b.md", "+++\n+++\n[b](@/blog/trip/index.md)"),
        ("content/c.md", "+++\n+++\n![c](./blog/trip/a.jpg)"),
        ("content/d.md", "+++\n+++\n[d](/started/)"),
        ("content/blog/trip/a.jpg", ""),
    ];
    let trip = "content/blog/trip/index.md";
    let found = linked(&files, trip, Some("content/blog/trip"), None);
    assert_eq!(found, "content/a.md content/b.md content/c.md");
}

/// A redirect leads from the address that a page had, so only where it leads to
/// follows.
#[test]
fn redirects_still_lead_from_the_old_address() {
    let vercel = r#"{
  "redirects": [
    { "source": "/old", "destination": "/elsewhere" },
    { "destination": "/old/", "source": "/ancient", "permanent": true },
    { "source": "/old/", "has": [{ "type": "host", "value": "a.org" }], "destination": "/x" }
  ],
  "menu": [{ "label": "Old", "href": "/old" }]
}
"#;
    let netlify = "[[redirects]]\nfrom = \"/old\"\nto = \"/elsewhere\"\n\n\
                   [[redirects]]\n  from = '/ancient'\n  to = '/old' # /old\n";
    let config = "export default {\n  redirects: {\n    '/old': '/elsewhere',\n    \
                  '/ancient': '/old',\n    \"/old/\": { status: 301, destination: '/old' },\n  },\n};\n";
    let page = "---\ntitle: Two\naliases: [/old, '/old/']\nmore:\n  aliases:\n    # Moved.\n    \
                - /older\n    - \"/old\"\nlink: /old\n---\n[a](/old)\n";
    let files = [
        ("astro.config.mjs", config),
        ("vercel.json", vercel),
        ("netlify.toml", netlify),
        ("src/pages/old.md", PAGE),
        ("src/pages/two.md", page),
        (
            "src/data/labels.json",
            "{ \"/old\": \"Old\", \"/older\": \"Older\" }",
        ),
    ];
    let (after, left) = renamed(&files, "src/pages/old.md", "src/pages/new.md");
    let expected = [
        (
            "vercel.json",
            vercel
                .replace("\"destination\": \"/old/\"", "\"destination\": \"/new/\"")
                .replace("\"href\": \"/old\"", "\"href\": \"/new\""),
        ),
        (
            "netlify.toml",
            netlify.replace("to = '/old'", "to = '/new'"),
        ),
        (
            "astro.config.mjs",
            config
                .replace("'/ancient': '/old'", "'/ancient': '/new'")
                .replace("destination: '/old'", "destination: '/new'"),
        ),
        (
            "src/pages/two.md",
            page.replace("link: /old", "link: /new")
                .replace("(/old)", "(/new)"),
        ),
        // Not a redirect, though it's a key.
        (
            "src/data/labels.json",
            "{ \"/new\": \"Old\", \"/older\": \"Older\" }".to_string(),
        ),
    ];
    for (path, expected) in expected {
        assert_eq!(text(&after, path), expected, "{path}");
    }
    assert_eq!(left, Vec::<String>::new());
}

/// What Netlify and Cloudflare Pages read.
#[test]
fn a_line_of_redirects_follows_where_it_leads() {
    let redirects = "# /ancient /old\n/old /elsewhere\n/ancient   /old  301!\n\
                     /a id=:id path=/old\t/old/#more 302 Country=nl # /old\n\
                     /b /old.html\r\n/c /older\n/d /old/more 200\n/old\n/old 404\n\
                     /blog/* /old/:splat\n  /e /old?x=1\n/old/* /old 301";
    let expected = "# /ancient /old\n/old /elsewhere\n/ancient   /new  301!\n\
                    /a id=:id path=/old\t/new/#more 302 Country=nl # /old\n\
                    /b /new.html\r\n/c /older\n/d /old/more 200\n/old\n/old 404\n\
                    /blog/* /old/:splat\n  /e /new?x=1\n/old/* /new 301";
    let files = [
        ("astro.config.mjs", "export default {};"),
        ("src/pages/old.md", PAGE),
        ("public/_redirects", redirects),
    ];
    let (after, left) = renamed(&files, "src/pages/old.md", "src/pages/new.md");
    assert_eq!(text(&after, "public/_redirects"), expected);
    assert_eq!(left, Vec::<String>::new());
}

#[test]
fn a_line_of_redirects_that_is_not_certain_is_told() {
    for (path, line) in [
        // It would lead to itself.
        ("_redirects", "/new /old 301\n"),
        ("_redirects", "/new/ /old\n"),
        // That may be this site.
        ("_redirects", "/a https://example.org/old/ 301\n"),
        ("_headers", "/old\n  X-Robots-Tag: noindex\n"),
        ("_headers", "/a\n  A: b\nhttps://example.org/old/\n  C: d\n"),
    ] {
        let path = format!("public/{path}");
        let files = [
            ("astro.config.mjs", "export default {};"),
            ("src/pages/old.md", PAGE),
            (path.as_str(), line),
        ];
        let (after, left) = renamed(&files, "src/pages/old.md", "src/pages/new.md");
        assert_eq!(text(&after, &path), line);
        assert_eq!(left, [path.as_str()], "{line}");
    }
    let headers = "/older\n  Link: </old>\n# /old\n/old/*\n  A: /old\n";
    let files = [
        ("astro.config.mjs", "export default {};"),
        ("src/pages/old.md", PAGE),
        ("public/_headers", headers),
        ("public/_redirects", "/old /a\n/a https://other.org/older\n"),
    ];
    let (_, left) = renamed(&files, "src/pages/old.md", "src/pages/new.md");
    assert_eq!(left, Vec::<String>::new());

    // Whose new address is only known once the site is built.
    let files = [
        ("hugo.toml", ""),
        ("content/old.md", PAGE),
        ("static/_redirects", "/a /old/\n"),
    ];
    let (_, left) = renamed(&files, "content/old.md", "content/new.md");
    assert_eq!(left, ["static/_redirects"]);
}

#[test]
fn the_former_addresses_of_a_page_stay_with_it() {
    // What Jekyll's jekyll-redirect-from reads.
    let own = "---\nredirect_from:\n  - /old.html\n  - /ancient/\n---\n";
    let other = "---\nredirect_from: /old.html\nredirect_to: /old.html\n---\n";
    let files = [
        ("_config.yml", "title: Mine\n"),
        ("Gemfile", ""),
        ("old.md", own),
        ("other.md", other),
    ];
    let (after, left) = renamed(&files, "old.md", "new.md");
    assert_eq!(text(&after, "new.md"), own);
    let expected = "---\nredirect_from: /old.html\nredirect_to: /new.html\n---\n";
    assert_eq!(text(&after, "other.md"), expected);
    assert_eq!(left, Vec::<String>::new());

    let page = "+++\naliases = [\n  \"/old/\", # /old/\n  \"/ancient/\",\n]\n[extra]\nnext = \"/old/\"\n+++\n";
    let files = [
        ("zola.toml", "base_url = \"https://example.org\"\n"),
        ("content/old.md", "+++\n+++\n"),
        ("content/other.md", page),
    ];
    let (after, left) = renamed(&files, "content/old.md", "content/new.md");
    let expected = page.replace("next = \"/old/\"", "next = \"/new/\"");
    assert_eq!(text(&after, "content/other.md"), expected);
    assert_eq!(left, Vec::<String>::new());

    // Whose new address is only known once the site is built.
    let files = [
        ("hugo.toml", ""),
        ("content/old.md", "---\naliases: [/old/]\n---\n"),
        ("content/other.md", "---\naliases:\n- /old/\n---\n"),
    ];
    let (_, left) = renamed(&files, "content/old.md", "content/new.md");
    assert_eq!(left, Vec::<String>::new());
}

/// What could be a redirect's source or a link is left alone, and told.
#[test]
fn addresses_that_may_be_a_redirects_are_told() {
    for unclear in [
        "export const start = { from: '/old' };\n",
        "export const pages = { '/old': '/images/a.png' };\n",
        "export const redirects = [['/old', '/elsewhere']];\n",
    ] {
        let files = [
            ("astro.config.mjs", "export default {};"),
            ("src/pages/old.md", PAGE),
            ("src/start.ts", unclear),
        ];
        let (after, left) = renamed(&files, "src/pages/old.md", "src/pages/new.md");
        assert_eq!(text(&after, "src/start.ts"), unclear);
        assert_eq!(left, ["src/start.ts"], "{unclear}");
    }
}

/// An entry that stays has the same ID as the one that's renamed, so nobody
/// knows which of them a reference is to.
#[test]
fn references_to_an_entry_that_stays_are_left_and_told() {
    for twin in [
        ("src/content/people/ada/index.md", "---\nname: Ada\n---\n"),
        (
            "src/content/people/x/bob.md",
            "---\nname: Bob\nslug: ada\n---\n",
        ),
    ] {
        let mut files = astro();
        files.push(twin);
        let to = "src/content/people/eve.md";
        let (after, left) = renamed(&files, "src/content/people/ada.md", to);
        for (path, before) in &files {
            if *path != "src/content/people/ada.md" {
                assert_eq!(
                    text(&after, path),
                    text(&[(path.to_string(), before.to_string())], path)
                );
            }
        }
        let everyone = [
            "src/content/people/ada-l.md",
            "src/content/posts/one.md",
            "src/content/posts/two.mdx",
            "src/content/teams/core.json",
            "src/links.yaml",
            "src/pages/index.astro",
        ];
        assert_eq!(left, everyone, "{}", twin.0);
    }
}

#[test]
fn a_reference_that_yaml_merges_in_follows_too() {
    let mut files = astro();
    let links = "- &one\n  id: one\n  label: ada\n  by: ada\n- <<: *one\n  id: two\n\
                 - <<: [*one]\n  id: three\n  by: ada-l\n";
    let post = "---\ntitle: T\nshared: &who\n  role: ada\n  who: ada\ncredits:\n  - <<: *who\n    \
                role: Editor\n---\n";
    for (path, text) in &mut files {
        match *path {
            "src/links.yaml" => *text = links,
            "src/content/posts/one.md" => *text = post,
            _ => {}
        }
    }
    let to = "src/content/people/eve.md";
    let (after, left) = renamed(&files, "src/content/people/ada.md", to);
    let who = |path: &str, at: fn(&serde_json::Value) -> &serde_json::Value| {
        let source = text(&after, path);
        let source = source.trim_start_matches("---\n");
        let source = source.trim_end_matches("---\n");
        let parsed = posto_core::yaml::parse_value(source).expect("yaml");
        at(&parsed).as_str().map(str::to_string)
    };
    let links_after = text(&after, "src/links.yaml");
    assert_eq!(
        who("src/links.yaml", |v| &v[0]["by"]).as_deref(),
        Some("eve")
    );
    assert_eq!(
        who("src/links.yaml", |v| &v[1]["<<"]["by"]).as_deref(),
        Some("eve"),
        "{links_after}"
    );
    assert_eq!(
        who("src/links.yaml", |v| &v[1]["<<"]["label"]).as_deref(),
        Some("ada")
    );
    assert_eq!(
        who("src/links.yaml", |v| &v[2]["by"]).as_deref(),
        Some("ada-l")
    );
    assert_eq!(
        who("src/content/posts/one.md", |v| &v["credits"][0]["<<"]
            ["who"])
        .as_deref(),
        Some("eve")
    );
    assert_eq!(left, Vec::<String>::new());
}

/// Renames the entry `POSTO_FROM` of a copy of a real site to `POSTO_TO`, for
/// its framework to build:
///
/// ```sh
/// POSTO_SITE=/tmp/a POSTO_FROM=content/a.md POSTO_TO=content/b.md \
///     cargo test -p posto-engine --test page_links -- --ignored --nocapture
/// ```
#[test]
#[ignore = "changes the site in POSTO_SITE"]
fn renames_an_entry_of_a_real_site() {
    let [root, from, to] =
        ["SITE", "FROM", "TO"].map(|name| std::env::var(format!("POSTO_{name}")).expect(name));
    let started = std::time::Instant::now();
    let (changed, left) = rename_in(&root, &from, &to);
    println!(
        "{:?}, changed {changed:#?}, left {left:#?}",
        started.elapsed()
    );
}

/// A route from `.posto/` says where a page goes, also where the framework says
/// nothing, and a redirect that leads there follows.
#[test]
fn links_follow_a_route_that_posto_was_told() {
    let posts = |route: &str| format!(r#"{{ "path": "posts", "route": "{route}" }}"#);
    let links = format!("{PAGE}[a](/blog/first/) [b](/blog/first/more)\n");
    let files = |settings: &'static str| {
        [
            (".posto/collections/posts.json", settings),
            ("posts/first.md", PAGE),
            ("posts/2024/other.md", PAGE),
            ("_redirects", "/old /blog/first 301\n/blog/first /x 301\n"),
        ]
    };
    let rename = |route: &str, to: &str| {
        let settings: &'static str = posts(route).leak();
        let files = [&files(settings)[..], &[("about.md", links.as_str())]].concat();
        renamed(&files, "posts/first.md", to)
    };
    let (after, left) = rename("/blog/{path}/", "posts/second.md");
    let moved = "[a](/blog/second/) [b](/blog/first/more)\n";
    assert_eq!(text(&after, "about.md"), moved);
    let redirects = "/old /blog/second 301\n/blog/first /x 301\n";
    assert_eq!(text(&after, "_redirects"), redirects);
    assert_eq!(left, Vec::<String>::new());

    // Another entry has that address already, or nobody knows the new one.
    let (after, left) = rename("/blog/{name}/", "posts/other.md");
    assert_eq!(format!("{PAGE}{}", text(&after, "about.md")), links);
    assert_eq!(left, ["_redirects", "about.md"]);
    // The address isn't made of the name.
    let (after, left) = rename("/blog/{fields.title}/", "posts/second.md");
    assert_eq!(format!("{PAGE}{}", text(&after, "about.md")), links);
    assert_eq!(left, Vec::<String>::new());
}
