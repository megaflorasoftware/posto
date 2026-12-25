//! Links to a page that's renamed. What Hugo makes of its names was compared
//! with Hugo 0.173.

use posto_backend::paths::PathExt as _;
use posto_backend::NativeIo;
use posto_core::project::detect::detect_project;
use posto_core::project::registry::project_adapter;
use posto_core::project::routes::{RouteIndex, SiteFiles};
use posto_engine::entry_files::rename_entries;
use posto_engine::file_groups::load_physical_groups;
use posto_engine::page_links::{broken_links_text, plan_link_updates, PageRename};
use posto_engine::schemas::Schemas;

/// Renames an entry of a site. The files whose links it changed, and those with
/// links that stayed.
fn rename_in(root: &str, from: &str, to: &str) -> (Vec<String>, Vec<String>) {
    let adapter = project_adapter(detect_project(root, &NativeIo).expect("project").kind);
    let config = Schemas::load(root, adapter, &NativeIo, None).config;
    let groups = load_physical_groups(root).expect("listed");
    let routes = adapter.file_routes(&SiteFiles {
        root,
        config: &config,
        groups: &groups,
        io: &NativeIo,
    });
    let renames = [(format!("{root}/{from}"), format!("{root}/{to}"))];
    let plan = plan_link_updates(&PageRename {
        root,
        config: &config,
        adapter,
        groups: &groups,
        routes: &RouteIndex::new(routes, &[]),
        io: &NativeIo,
        renames: &renames,
    });
    let left_behind = plan.left_behind().to_vec();
    let changed = plan.changed().map(str::to_string).collect();
    rename_entries(&renames).0.expect("renamed");
    assert_eq!(plan.apply(root), Ok(Vec::new()));
    (changed, left_behind)
}

/// Renames an entry in a site of these files. The files as they are after it,
/// and those with links that stayed.
fn renamed(files: &[(&str, &str)], from: &str, to: &str) -> (Vec<(String, String)>, Vec<String>) {
    let dir = tempfile::tempdir().expect("temp dir");
    for (path, content) in files {
        let path = dir.path().join(path);
        std::fs::create_dir_all(path.parent().expect("folder")).expect("folder");
        std::fs::write(path, content).expect("file");
    }
    let root = dir.path().canonicalize().expect("root").to_text();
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
