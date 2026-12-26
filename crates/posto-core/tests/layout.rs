//! Where each framework keeps static files and images, from sites whose
//! builds were compared with it: Astro 7, Eleventy 3.2, Hugo 0.173 and
//! Jekyll 4.

mod project_support;

use posto_core::project::detect::ProjectType::{self, *};
use posto_core::project::layout::SiteLayout;
use posto_core::project::registry::project_adapter;
use project_support::MemoryIo;

fn layout(kind: ProjectType, files: &[(&str, &str)]) -> SiteLayout {
    let files: Vec<_> = files
        .iter()
        .map(|(path, text)| (format!("/site/{path}"), *text))
        .collect();
    let io = MemoryIo::new(files.iter().map(|(path, text)| (path.as_str(), *text)));
    project_adapter(kind).layout("/site", &io)
}

/// Each static folder and what its addresses start with.
fn folders(layout: &SiteLayout) -> Vec<(&str, &str)> {
    let folders = layout.static_folders.iter();
    folders
        .map(|folder| (folder.path.as_str(), folder.url.as_str()))
        .collect()
}

fn sources(layout: &SiteLayout) -> Vec<(&str, Option<&str>)> {
    let folders = layout.source_folders.iter();
    folders
        .map(|folder| (folder.path.as_str(), folder.url.as_deref()))
        .collect()
}

fn url(layout: &SiteLayout, path: &str) -> Option<String> {
    layout.url_of("/site", &format!("/site/{path}"))
}

#[test]
fn astro_has_public_and_src() {
    let usual = layout(Astro, &[]);
    assert_eq!(folders(&usual), [("public", "")]);
    assert_eq!(sources(&usual), [("src", None)]);
    let media = usual.media();
    let media: Vec<_> = media
        .iter()
        .map(|entry| (&*entry.name, &*entry.input))
        .collect();
    assert_eq!(media, [("src", "src"), ("default", "public")]);

    let config = "export default { publicDir: './files/', srcDir: './app', base: '/docs/' }";
    let moved = layout(Astro, &[("astro.config.mjs", config)]);
    assert_eq!(folders(&moved), [("files", "")]);
    assert_eq!(sources(&moved), [("app", None)]);
    assert_eq!(
        url(&moved, "files/a b.png").as_deref(),
        Some("/docs/a%20b.png")
    );
    assert_eq!(url(&moved, "public/a.png"), None);
}

#[test]
fn hugo_builds_into_public() {
    let usual = layout(Hugo, &[("hugo.toml", "title = 'x'")]);
    assert_eq!(folders(&usual), [("static", "")]);
    assert!(sources(&usual).is_empty());
    assert_eq!(url(&usual, "public/a.png"), None);
    // Even when the site asks for it.
    let odd = layout(Hugo, &[("hugo.toml", "staticDir = 'public'")]);
    assert_eq!(folders(&odd), [("static", "")]);

    let config = "baseURL = 'https://x.dev/docs/'\nstaticDir = ['static', 'more']";
    let files = [("hugo.toml", config), ("assets/img/logo.png", "")];
    let several = layout(Hugo, &files);
    assert_eq!(folders(&several), [("static", ""), ("more", "")]);
    assert_eq!(sources(&several), [("assets", Some(""))]);
    assert_eq!(url(&several, "more/a.png").as_deref(), Some("/docs/a.png"));
    // The last folder's file is the one served, and `assets` comes after.
    let found = [
        "/site/more/a.png",
        "/site/static/a.png",
        "/site/assets/a.png",
    ];
    assert_eq!(several.files_at("/site", "/a.png"), found);
    assert_eq!(several.files_at("/site", "/docs/a.png?v=1")[..3], found);
    assert_eq!(
        several.file_at("/site", "/a.png", |file| file == found[1]),
        Some(found[1].to_string())
    );
}

#[test]
fn hugo_mounts_replace_its_own_folders() {
    let mounts = "[[module.mounts]]\nsource = 'files'\ntarget = 'static/two'\n[[module.mounts]]\nsource = 'media'\ntarget = 'assets'";
    let site = layout(Hugo, &[("hugo.toml", mounts), ("media/a.png", "")]);
    assert_eq!(folders(&site), [("files", "/two")]);
    assert_eq!(sources(&site), [("media", Some(""))]);
    assert_eq!(url(&site, "files/a.png").as_deref(), Some("/two/a.png"));
    let own_file = "[[mounts]]\nsource = 'files'\ntarget = 'static'";
    let site = layout(Hugo, &[("config/_default/module.toml", own_file)]);
    assert_eq!(folders(&site), [("files", "")]);
}

#[test]
fn eleventy_copies_what_it_is_told_to() {
    let config = r#"
        import { HtmlBasePlugin } from "@11ty/eleventy";
        const extra = "src/downloads";
        export default function (c) {
            c.addPlugin(HtmlBasePlugin);
            c.addPassthroughCopy("src/css").addPassthroughCopy({ "./public/": "/" });
            c.addPassthroughCopy("src/photos/**/*.jpg");
            c.addPassthroughCopy({ "src/raw": "pics/", "src/flat/**/*": "flat" });
            c.addPassthroughCopy(extra);
            c.addPassthroughCopy("src/robots.txt");
            c.addPassthroughCopy({ "node_modules/x/dist": "x" });
            c.addPassthroughCopy("img", { mode: "copy" });
            return { dir: { input: "src" }, pathPrefix: "/docs/" };
        }"#;
    let site = layout(Eleventy, &[("eleventy.config.js", config)]);
    assert_eq!(
        folders(&site),
        [
            ("public", ""),
            ("src/photos", "/photos"),
            ("src/raw", "/pics"),
            ("src/downloads", "/downloads"),
            ("img", "/img"),
            ("src/css", "/css"),
        ]
    );
    // That plugin adds the base path to every address.
    assert_eq!(url(&site, "src/raw/a.png").as_deref(), Some("/pics/a.png"));

    let plain = "module.exports = (c) => { c.addPassthroughCopy('img'); c.setInputDirectory('.'); return { pathPrefix: '/docs/' } }";
    let site = layout(Eleventy, &[(".eleventy.js", plain)]);
    assert_eq!(url(&site, "img/a.png").as_deref(), Some("/docs/img/a.png"));
}

#[test]
fn eleventy_never_gets_its_output_folder() {
    assert_eq!(folders(&layout(Eleventy, &[])), [("public", "")]);
    let config = "export default () => ({ dir: { output: 'public' } })";
    let site = layout(Eleventy, &[("eleventy.config.js", config)]);
    assert_eq!(folders(&site), [("static", "")]);
    // A guess, so importing into it says what's missing.
    let notice = site.static_folders[0].unserved.as_deref().unwrap();
    assert!(
        notice.contains(r#"addPassthroughCopy({ "static": "/" })"#),
        "{notice}"
    );
    let config = "export default (c) => { c.addPassthroughCopy('img'); }";
    let site = layout(Eleventy, &[("eleventy.config.js", config)]);
    assert_eq!(site.static_folders[0].unserved, None);
}

#[test]
fn jekyll_serves_the_site_itself() {
    let config = "baseurl: /docs\nexclude: [drafts/, notes.pdf]";
    let site = layout(Jekyll, &[("_config.yml", config)]);
    assert_eq!(folders(&site), [("", "")]);
    assert_eq!(
        url(&site, "assets/logo.png").as_deref(),
        Some("/docs/assets/logo.png")
    );
    for unserved in [
        "_site/assets/logo.png",
        "_posts/a.png",
        "assets/_raw/a.png",
        ".git/a.png",
        "vendor/bundle/a.png",
        "drafts/a.png",
        "notes.pdf",
    ] {
        assert_eq!(url(&site, unserved), None, "{unserved}");
    }
    assert_eq!(
        site.files_at("/site", "/docs/assets/logo.png")[0],
        "/site/assets/logo.png"
    );
}

#[test]
fn unknown_frameworks_are_guessed_by_their_folders() {
    let guess = |files: &[(&str, &str)]| {
        let site = layout(Generic, files);
        site.static_folders[0].path.clone()
    };
    assert_eq!(guess(&[]), "public");
    assert_eq!(
        guess(&[("index.html", ""), ("package.json", "{}")]),
        "public"
    );
    assert_eq!(guess(&[("index.html", "")]), "");
    assert_eq!(guess(&[("index.html", ""), ("public/a.png", "")]), "public");
    // As in Zola and Gatsby, whose builds write `public`.
    assert_eq!(
        guess(&[("static/a.png", ""), ("public/a.png", "")]),
        "static"
    );
}

#[test]
fn addresses_never_lead_out_of_a_folder() {
    let site = SiteLayout::default();
    assert!(site.files_at("/site", "/../secret.png").is_empty());
    assert!(site.files_at("/site", "a.png").is_empty());
    assert_eq!(
        site.files_at("/site", "/a%20b.png"),
        ["/site/public/a b.png"]
    );
    // One that isn't escaped may have a `#` in its name.
    assert_eq!(
        site.files_at("/site", "/a#1.png"),
        ["/site/public/a", "/site/public/a#1.png"]
    );
}

#[test]
fn text_refers_to_a_file_by_address_or_by_path() {
    let site = SiteLayout::default();
    let post = "/site/src/content/posts/hello.mdx";
    let reference = |file: &str| site.reference("/site", post, file);
    assert_eq!(
        reference("/site/public/files/Guide (final) #1.pdf"),
        "/files/Guide%20%28final%29%20%231.pdf"
    );
    assert_eq!(
        reference("/site/src/assets/hero.png"),
        "../../assets/hero.png"
    );
    assert_eq!(
        reference("/site/src/assets/a (1).png"),
        "../../assets/a%20%281%29.png"
    );
    assert_eq!(site.url_of("/site", "/outside/guide.pdf"), None);

    let windows = |file: &str| site.url_of("C:\\Projects\\Site", file);
    assert_eq!(
        windows("C:\\Projects\\Site\\public\\files\\a b.pdf").as_deref(),
        Some("/files/a%20b.pdf")
    );
    assert_eq!(
        windows("c:\\projects\\site\\Public\\hero.png").as_deref(),
        Some("/hero.png")
    );
    assert_eq!(windows("D:\\outside\\guide.pdf"), None);
}

#[test]
fn a_page_with_a_folder_refers_to_what_is_beside_it() {
    let hugo = layout(Hugo, &[("hugo.toml", ""), ("assets/a.png", "")]);
    let trip = "/site/content/posts/trip/index.fr.md";
    let reference = |document: &str, file: &str| hugo.reference("/site", document, file);
    assert_eq!(
        reference(trip, "/site/content/posts/trip/sea/a b.png"),
        "sea/a%20b.png"
    );
    assert_eq!(reference(trip, "/site/static/a.png"), "/a.png");
    assert_eq!(
        reference(trip, "/site/assets/img/a b.png"),
        "/img/a%20b.png"
    );

    let folder = |site: &SiteLayout, document: &str| site.page_folder("/site", document);
    assert_eq!(folder(&hugo, trip).as_deref(), Some("content/posts/trip"));
    assert_eq!(
        folder(&hugo, "/site/content/_index.md").as_deref(),
        Some("content")
    );
    assert_eq!(folder(&hugo, "/site/content/posts/trip.md"), None);
    assert_eq!(folder(&hugo, "/site/index.md"), None);
    let page = "/site/content/posts/trip/+page.md";
    assert_eq!(folder(&hugo, page), None);
    let routes = SiteLayout {
        index_names: vec!["+page".into()],
        ..hugo.clone()
    };
    assert_eq!(folder(&routes, page).as_deref(), Some("content/posts/trip"));

    // Eleventy only copies what it's told to, and Jekyll all that's served.
    let trip = "/site/trips/index.md";
    assert_eq!(folder(&layout(Eleventy, &[]), trip), None);
    let jekyll = layout(Jekyll, &[("_config.yml", "")]);
    assert_eq!(folder(&jekyll, trip).as_deref(), Some("trips"));
    assert_eq!(
        jekyll.reference("/site", trip, "/site/trips/a.png"),
        "a.png"
    );
    assert_eq!(
        jekyll.reference("/site", trip, "/site/assets/a.png"),
        "/assets/a.png"
    );
}

/// Eleventy 3.2 only looks for JavaScript configs by itself.
#[test]
fn eleventy_configs_can_be_named_by_the_sites_scripts() {
    let config = "import type { UserConfig } from '@11ty/eleventy';\n\
                  export default function (c: UserConfig) { c.addPassthroughCopy('src/pics' as string);\n\
                  return { dir: { input: 'src' } } satisfies object; }";
    let copied = |script: &str, path: &str| {
        let package = format!(r#"{{"scripts":{{{script}}}}}"#);
        let site = layout(Eleventy, &[("package.json", &package), (path, config)]);
        let folder = &site.static_folders[0];
        (folder.path.clone(), folder.unserved.clone())
    };
    for (script, path) in [
        (
            r#""dev":"eleventy --serve --config=eleventy.config.ts""#,
            "eleventy.config.ts",
        ),
        (
            r#""start":"npx @11ty/eleventy --config ./conf/site.mts --serve""#,
            "conf/site.mts",
        ),
        (
            r#""dev":"npm-run-all -p dev:*","dev:css":"sass","dev:11ty":"tsx node_modules/@11ty/eleventy/cmd.cjs --config='eleventy.config.ts' --watch""#,
            "eleventy.config.ts",
        ),
        (
            r#""build":"rm -rf x && NODE_ENV=a eleventy --config=a.ts&&b""#,
            "a.ts",
        ),
        (
            r#""x":"cd eleventy --config=no.ts","y":"npx @11ty/eleventy@3.1 --config=a.cts""#,
            "a.cts",
        ),
    ] {
        assert_eq!(copied(script, path), ("src/pics".into(), None), "{script}");
    }
    let (folder, why) = copied(r#""dev":"eleventy --serve""#, "eleventy.config.ts");
    assert_eq!(folder, "public");
    let why = why.unwrap();
    assert!(why.contains("found no Eleventy config"), "{why}");
}

#[test]
fn eleventy_takes_folders_from_the_command_line_first() {
    let config = "export default (c) => { c.addPassthroughCopy('src/pics'); c.addPassthroughCopy('site/art');\n\
                  return { dir: { input: 'src', output: 'site' }, pathPrefix: '/a' } }";
    let package = r#"{"scripts":{"start":"eleventy --input=site --output www --pathprefix=/b/"}}"#;
    let site = layout(
        Eleventy,
        &[("eleventy.config.js", config), ("package.json", package)],
    );
    assert_eq!(
        folders(&site),
        [("src/pics", "/src/pics"), ("site/art", "/art")]
    );
    assert_eq!(
        url(&site, "site/art/a.png").as_deref(),
        Some("/b/art/a.png")
    );
}
