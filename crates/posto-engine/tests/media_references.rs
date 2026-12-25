//! Which files follow media that moves, and which the user is told about.

mod media_common;

use media_common::Site;
use posto_core::project::detect::detect_project;
use posto_core::project::registry::project_adapter;
use posto_core::{FileEntry, FileGroup, SiteConfig};
use posto_engine::media::image_library_references::{LeftBehind, MediaOutcome};
use posto_engine::media::media_manage::rename_file_media_item;
use posto_engine::media::media_moves::{prepare_file_media_move, FileMediaMoveInput};
use posto_engine::media::public_media_files::{drop_folder, import_media_files, MediaFolder};
use posto_engine::schemas::Schemas;

fn config(site: &Site) -> SiteConfig {
    let io = posto_backend::NativeIo;
    let project = detect_project(&site.root, &io).expect("project");
    let schemas = Schemas::load(&site.root, project_adapter(project.kind), &io, None);
    (*schemas.config).clone()
}

fn rename(site: &Site, from: &str, name: &str, left: LeftBehind) -> Result<MediaOutcome, String> {
    let config = config(site);
    let folder = config.layout.static_folders[0].path.clone();
    let folder = MediaFolder::Static(posto_core::project::layout::StaticFolder::at_top(&folder));
    rename_file_media_item(
        &site.root,
        &folder.root(&site.root),
        &config,
        &posto_backend::fs::list_files(site.root.clone()).expect("files"),
        &site.abs(from),
        name,
        left,
    )
}

/// Renames, and expects exactly these files to be asked about.
fn asks(site: &Site, from: &str, name: &str) -> Vec<String> {
    match rename(site, from, name, LeftBehind::Ask).expect("renamed") {
        MediaOutcome::Asks(files) => files,
        MediaOutcome::Done { .. } => Vec::new(),
    }
}

/// The address that a redirect leads from is what others have, so it stays.
#[test]
fn a_redirect_follows_the_file_it_leads_to() {
    let site = Site::new();
    site.write("astro.config.mjs", "export default {};\n");
    site.write("public/img/x.png", "x");
    let redirects = "/img/x.png /other.png\n/logo v=:v /img/x.png?a=1 301\n/a /img/x.png.bak\n";
    site.write("public/_redirects", redirects);
    let name = "y z.png";
    assert_eq!(asks(&site, "public/img/x.png", name), [""; 0]);
    let expected = redirects.replace("v=:v /img/x.png?", "v=:v /img/y%20z.png?");
    assert_eq!(site.read("public/_redirects"), expected);

    let unclear = [
        ("_redirects", "/img/n.png /img/y%20z.png\n"),
        ("_redirects", "/a https://example.org/img/y%20z.png\n"),
        ("_headers", "/img/y%20z.png\n  Cache-Control: no-store\n"),
    ];
    for (file, line) in unclear {
        let path = format!("public/{file}");
        site.write(&path, line);
        assert_eq!(asks(&site, "public/img/y z.png", "n.png"), [path.as_str()]);
        assert!(site.exists("public/img/y z.png"));
        std::fs::remove_file(site.path(&path)).expect("removed");
    }
}

#[test]
fn every_kind_of_file_follows() {
    let site = Site::new();
    site.write(
        "hugo.toml",
        "baseURL = 'https://x.dev/docs/'\n[params]\nlogo = 'img/x.png' # keep\n",
    );
    site.write("static/img/x.png", "x");
    let files = [
        (
            "content/a.markdown",
            "---\nimage: img/x.png\n---\n![](/docs/img/x.png)\n",
            "---\nimage: \"img/y.png\"\n---\n![](/docs/img/y.png)\n",
        ),
        (
            "content/b.html",
            "<img src=\"/img/x.png\">\n",
            "<img src=\"/img/y.png\">\n",
        ),
        (
            "layouts/baseof.html",
            "{{ \"img/x.png\" | absURL }}\n",
            "{{ \"img/y.png\" | absURL }}\n",
        ),
        (
            "static/site.css",
            "a { background: url(img/x.png) }\n",
            "a { background: url(img/y.png) }\n",
        ),
        (
            "assets/css/main.scss",
            "a { background: url(\"../img/x.png\") }\n",
            "a { background: url(\"../img/y.png\") }\n",
        ),
        (
            "data/team.yaml",
            "# team\n- photo: /img/x.png # keep\n",
            "# team\n- photo: \"/img/y.png\" # keep\n",
        ),
        (
            "data/team.json",
            "[{ \"photo\": \"/img/x.png\", \"n\": 1.0 }]\n",
            "[{ \"photo\": \"/img/y.png\", \"n\": 1.0 }]\n",
        ),
        // Neither the image, though it has the name in it.
        (
            "content/c.md",
            "![](/img/x.png.bak) ![](/media/img/x.png)\n",
            "![](/img/x.png.bak) ![](/media/img/x.png)\n",
        ),
        // Hugo's build, which the next one writes again.
        (
            "public/index.html",
            "<img src=\"/img/x.png\">\n",
            "<img src=\"/img/x.png\">\n",
        ),
    ];
    for (path, before, _) in &files {
        site.write(path, before);
    }
    assert_eq!(
        asks(&site, "static/img/x.png", "y.png"),
        Vec::<String>::new()
    );
    assert!(site.exists("static/img/y.png"));
    for (path, _, after) in &files {
        assert_eq!(site.read(path), *after, "{path}");
    }
    assert!(site
        .read("hugo.toml")
        .contains("logo = \"img/y.png\" # keep"));
}

#[test]
fn other_frameworks_templates_follow() {
    for (marker, config, folder, template) in [
        ("eleventy.config.js", "export default (c) => { c.addPassthroughCopy({ 'src/static': '/' }); return { dir: { input: 'src', output: 'public' } } }", "src/static", "src/_includes/base.njk"),
        ("_config.yml", "baseurl: /docs", "assets", "_includes/nav.html"),
        ("astro.config.mjs", "export default {}", "public", "src/components/Hero.astro"),
    ] {
        let site = Site::new();
        site.write(marker, config);
        site.write(&format!("{folder}/x.png"), "x");
        let at = if folder == "assets" { "/assets" } else { "" };
        let text = |name: &str| format!("<img src=\"{at}/{name}\">\n");
        site.write(template, &text("x.png"));
        assert_eq!(asks(&site, &format!("{folder}/x.png"), "y.png"), Vec::<String>::new());
        assert_eq!(site.read(template), text("y.png"), "{marker}");
    }
}

#[test]
fn says_which_files_would_be_left_behind_before_changing_anything() {
    let site = Site::new();
    site.write("hugo.toml", "");
    site.write("static/img/x.png", "x");
    site.write("content/good.md", "![](/img/x.png)\n");
    // A template puts the folder before it.
    site.write("content/bare.md", "---\nimage: x.png\n---\n");
    site.write("layouts/list.html", "<img src=\"{{ $folder }}/x.png\">\n");
    // These can't be parsed.
    site.write("content/broken.md", "+++\ncover = /img/x.png\n+++\n");
    site.write("data/broken.json", "[{ \"photo\": \"/img/x.png\", ");
    // Another repository, where a change wouldn't be published.
    site.write("themes/plain/.git", "gitdir: elsewhere\n");
    site.write(
        "themes/plain/layouts/logo.html",
        "<img src=\"/img/x.png\">\n",
    );
    // Not about it: unreadable, and broken without a mention.
    std::fs::write(site.path("content/latin.md"), b"caf\xe9\n").unwrap();
    site.write("archetypes/default.md", "+++\ndate = {{ .Date }}\n+++\n");

    let left = asks(&site, "static/img/x.png", "y.png");
    assert_eq!(
        left,
        [
            "content/bare.md",
            "content/broken.md",
            "data/broken.json",
            "layouts/list.html",
            "themes/plain/layouts/logo.html"
        ]
    );
    assert!(site.exists("static/img/x.png"));
    assert_eq!(site.read("content/good.md"), "![](/img/x.png)\n");

    rename(&site, "static/img/x.png", "y.png", LeftBehind::Leave).unwrap();
    assert!(site.exists("static/img/y.png"));
    assert_eq!(site.read("content/good.md"), "![](/img/y.png)\n");
    assert_eq!(
        site.read("themes/plain/layouts/logo.html"),
        "<img src=\"/img/x.png\">\n"
    );
    assert_eq!(
        site.read("content/broken.md"),
        "+++\ncover = /img/x.png\n+++\n"
    );
}

#[test]
fn documents_in_a_folder_that_moves_are_written_where_they_go() {
    let site = Site::new();
    site.write("package.json", "{}");
    site.write("public/demo/a.png", "x");
    site.write(
        "public/demo/demo.css",
        "a { background: url(a.png) }\nb { background: url(/demo/a.png) }\n",
    );
    site.write("public/old/.keep", "");
    let config = config(&site);
    let folder = MediaFolder::Static(config.layout.static_folders[0].clone());
    let listed = folder.list(&site.root).unwrap();
    prepare_file_media_move(FileMediaMoveInput {
        root: site.root.clone(),
        media_root: folder.root(&site.root),
        config,
        groups: Vec::new(),
        directories: listed.directories,
        files: listed.files,
        moving_files: Vec::new(),
        moving_directories: vec![site.abs("public/demo")],
        destination_directory: site.abs("public/old"),
    })
    .unwrap()
    .execute(LeftBehind::Ask)
    .unwrap();
    assert!(!site.exists("public/demo"));
    assert_eq!(
        site.read("public/old/demo/demo.css"),
        "a { background: url(a.png) }\nb { background: url(/old/demo/a.png) }\n"
    );
}

#[test]
fn a_page_has_the_images_beside_it() {
    let site = Site::new();
    site.write("hugo.toml", "");
    site.write("content/_index.md", "");
    site.write("content/top.png", "x");
    site.write("content/trip/index.md", "");
    site.write("content/trip/a.png", "x");
    site.write("content/trip/sea/b.png", "x");
    let config = config(&site);
    let media = |document: &str| {
        let page = MediaFolder::of_page(&site.root, &config, &site.abs(document)).expect("a page");
        let listed = page.list(&site.root).expect("list");
        let names = listed.files.into_iter().map(|file| file.name);
        names.collect::<Vec<_>>()
    };
    assert_eq!(media("content/trip/index.md"), ["a.png", "b.png"]);
    // What's in another page's folder is that one's.
    assert_eq!(media("content/_index.md"), ["top.png"]);
}

#[test]
fn files_never_land_in_what_the_build_writes() {
    let site = Site::new();
    site.write("hugo.toml", "");
    site.write("static/images/.keep", "");
    site.write("public/index.html", "");
    site.write("content/trip/index.md", "");
    let from = Site::new();
    from.write("new.png", "x");
    let app = Site::new();
    let dirs = posto_backend::AppDirs::in_root(std::path::Path::new(&app.root));
    let backend = posto_backend::Backend::new(dirs);
    let config = config(&site);
    let import = |folder: &MediaFolder, directory: &str| {
        let files = [from.abs("new.png")];
        import_media_files(&backend, &site.root, folder, directory, &files, &mut |_| {})
    };
    let (folder, directory) = drop_folder(&site.root, &config, &site.abs("content/a.md"));
    import(&folder, &directory).unwrap();
    assert!(site.exists("static/images/new.png"));
    let (folder, directory) = drop_folder(&site.root, &config, &site.abs("content/trip/index.md"));
    import(&folder, &directory).unwrap();
    assert!(site.exists("content/trip/new.png"));

    let output = posto_core::project::layout::StaticFolder::at_top("public");
    let error = import(&MediaFolder::Static(output), "").unwrap_err();
    assert!(error.contains("written by the site's build"), "{error}");
    assert!(!site.exists("public/new.png"));
    // The mobile apps' import doesn't say where to.
    let imported = posto_backend::fs::import_public_media_file(
        &backend,
        posto_backend::fs::PublicMediaImportRequest {
            repository_root: site.root.clone(),
            source_file_path: from.abs("new.png"),
            directory: String::new(),
        },
    );
    assert_eq!(imported.unwrap(), site.abs("static/new.png"));
}

#[test]
fn groups_of_folders_that_are_links_follow_too() {
    // The sidebar lists what a link to a folder leads to.
    let site = Site::new();
    let vault = Site::new();
    vault.write("note.md", "![](/x.png)\n");
    site.write("public/x.png", "x");
    let groups = [FileGroup {
        files: vec![FileEntry {
            path: vault.abs("note.md"),
            ..FileEntry::default()
        }],
        ..FileGroup::default()
    }];
    rename_file_media_item(
        &site.root,
        &site.abs("public"),
        &config(&site),
        &groups,
        &site.abs("public/x.png"),
        "y.png",
        LeftBehind::Ask,
    )
    .unwrap();
    assert_eq!(vault.read("note.md"), "![](/y.png)\n");
}

/// macOS can keep `é` as an `e` and an accent, which is another text.
#[test]
fn accents_are_the_same_however_they_are_written() {
    const COMPOSED: &str = "caf\u{e9}";
    const DECOMPOSED: &str = "cafe\u{301}";
    for (on_disk, in_page) in [(DECOMPOSED, COMPOSED), (COMPOSED, DECOMPOSED)] {
        let site = Site::new();
        site.write("hugo.toml", "");
        site.write(&format!("static/{on_disk}/{on_disk}.png"), "x");
        let escaped = posto_core::project::layout::encode_path(in_page);
        site.write(
            "content/a.md",
            &format!(
                "---\nimage: /{in_page}/{in_page}.png\n---\n![](/{in_page}/{in_page}.png)\n![](/{escaped}/{escaped}.png)\n"
            ),
        );
        let from = format!("static/{on_disk}/{on_disk}.png");
        let asked = asks(&site, &from, "bar.png");
        assert_eq!(asked, [""; 0]);
        assert_eq!(
            site.read("content/a.md"),
            format!(
                "---\nimage: \"/{COMPOSED}/bar.png\"\n---\n![](/{COMPOSED}/bar.png)\n![](/caf%C3%A9/bar.png)\n"
            )
        );
    }
}
