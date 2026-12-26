//! Sites of frameworks for apps, which Posto knows how to serve and nothing of
//! whose content.

mod project_support;

use posto_core::project::detect::{detect_project, ProjectType, PROJECT_TYPES};
use posto_core::project::dev_server::dev_server;
use posto_core::project::folders::watch_ignores;
use posto_core::project::routes::SiteFiles;
use posto_core::project::workspace::{scan_workspace, ProjectInventory};
use posto_core::project::Project;
use posto_core::{FileEntry, FileGroup, SiteConfig};
use project_support::MemoryIo;
use ProjectType::*;

const APPS: [ProjectType; 7] = [
    Next,
    Nuxt,
    SvelteKit,
    TanStackStart,
    ReactRouter,
    SolidStart,
    Vite,
];

/// A `package.json` with these dependencies and a script.
fn package_run_by(script: &str, names: &[&str]) -> String {
    let names = names.iter().map(|name| format!("\"{name}\": \"1\""));
    let names = names.collect::<Vec<_>>().join(", ");
    format!("{{\"scripts\": {{\"dev\": \"{script}\"}}, \"devDependencies\": {{{names}}}}}")
}

fn package(names: &[&str]) -> String {
    package_run_by(
        "env A=1 next dev && nuxt dev; vite dev & npx react-router dev",
        names,
    )
}

fn detected(files: &[(&str, &str)]) -> ProjectType {
    let info = detect_project("/site", &MemoryIo::new(files.iter().copied())).unwrap();
    info.kind
}

fn with_packages(names: &[&str]) -> ProjectType {
    detected(&[("/site/package.json", &package(names))])
}

#[test]
fn each_is_known_by_its_config_or_package() {
    for (kind, name) in [
        (Next, "next"),
        (Nuxt, "nuxt"),
        (SvelteKit, "@sveltejs/kit"),
        (TanStackStart, "@tanstack/react-start"),
        (TanStackStart, "@tanstack/solid-start"),
        (ReactRouter, "@react-router/dev"),
        (SolidStart, "@solidjs/start"),
    ] {
        // Most need Vite, and have its config.
        assert_eq!(with_packages(&["vite", name]), kind, "{name}");
        let package = package(&["vite", name]);
        let files = [
            ("/site/vite.config.ts", ""),
            ("/site/package.json", package.as_str()),
        ];
        assert_eq!(detected(&files), kind, "{name}");
    }
    assert_eq!(detected(&[("/site/next.config.mjs", "")]), Next);
    assert_eq!(detected(&[("/site/nuxt.config.ts", "")]), Nuxt);
    assert_eq!(
        detected(&[("/site/react-router.config.ts", "")]),
        ReactRouter
    );
    assert_eq!(detected(&[("/site/vite.config.ts", "")]), Vite);
    // Libraries that any app can have.
    let apps = ["react-router", "@tanstack/react-router", "svelte"];
    assert_eq!(with_packages(&apps), Generic);
}

/// The packages of a repository with an app can depend on its framework too.
#[test]
fn a_library_for_a_framework_is_no_site() {
    for (name, own, others) in [
        ("next", "next dev", "tsc --noEmit"),
        ("nuxt", "nuxt dev", "vitest run"),
        ("@sveltejs/kit", "vite dev", "eslint ."),
        ("@react-router/dev", "react-router dev", "tsc -p next"),
        ("vite", "vite build", "vitest"),
    ] {
        let detected = |script: &str| {
            let package = package_run_by(script, &[name]);
            detected(&[("/site/package.json", &package)])
        };
        assert_ne!(detected(own), Generic, "{name}");
        assert_eq!(detected(others), Generic, "{name}");
    }
}

/// What was detected before there were these stays the same.
#[test]
fn frameworks_with_content_go_first() {
    let all = package(&["vite", "next", "nuxt", "@sveltejs/kit"]);
    let app = [
        ("/site/package.json", all.as_str()),
        ("/site/vite.config.ts", ""),
        ("/site/next.config.js", ""),
    ];
    for (kind, own) in [
        (Astro, &[("/site/astro.config.mjs", "")][..]),
        // Even what says the least of them.
        (Astro, &[("/site/.astro/types.d.ts", "")]),
        (Eleventy, &[("/site/.eleventy.js", "")]),
        (
            Hugo,
            &[("/site/config.toml", ""), ("/site/content/a.md", "")],
        ),
        (Jekyll, &[("/site/_config.yml", "")]),
        (Zola, &[("/site/config.toml", "base_url = \"/\"")]),
    ] {
        assert_eq!(detected(own), kind);
        assert_eq!(detected(&[&app[..], own].concat()), kind);
    }
    assert_eq!(with_packages(&["vite", "astro"]), Astro);
}

#[test]
fn they_have_no_content_of_their_own() {
    for kind in APPS {
        assert_eq!(ProjectType::parse(kind.as_str()), Some(kind));
        let project = Project::from(kind);
        assert_eq!(project.source_names().count(), 0, "{kind:?}");
        assert!(!project.derives_collections() && !project.has_entry_ids());
        let io = MemoryIo::new([]);
        let derived = project.derive("/site", &io, None, &mut Vec::new());
        assert!(derived.config.is_none() && derived.complete);
        let files = ["content/a.md", "app/page.mdx", "docs/b.html"].map(|path| FileEntry {
            path: format!("/site/{path}"),
            ..FileEntry::default()
        });
        let routes = project.file_routes(&SiteFiles {
            root: "/site",
            config: &SiteConfig::default(),
            groups: &[FileGroup {
                files: files.to_vec(),
                ..FileGroup::default()
            }],
            io: &io,
        });
        // HTML files are Vite's own pages. The dev server has to have them.
        let pages: Vec<_> = routes
            .iter()
            .map(|page| (&*page.route, page.certain))
            .collect();
        let expected = [("/docs/b.html", false)];
        assert_eq!(pages, expected[..usize::from(kind == Vite)]);
    }
    let apps = PROJECT_TYPES.iter().filter(|kind| APPS.contains(kind));
    assert_eq!(apps.count(), APPS.len());
}

#[test]
fn static_files_and_the_path_of_a_site_come_from_the_config() {
    let layout = |kind: ProjectType, files: &[(&str, &str)]| {
        let io = MemoryIo::new(files.iter().copied());
        let layout = Project::from(kind).layout("/site", &io);
        let server = Project::from(kind).dev_server("/site", &io).unwrap();
        assert_eq!(server.base_path, layout.base);
        (layout.static_folders[0].path.clone(), layout.base)
    };
    for kind in APPS {
        let folder = if kind == SvelteKit {
            "static"
        } else {
            "public"
        };
        assert_eq!(layout(kind, &[]), (folder.into(), String::new()));
    }
    let of = |folder: &str, base: &str| (folder.to_string(), base.to_string());
    let next = "const config = { basePath: '/docs' };\nexport default config;";
    let next = [("/site/next.config.ts", next)];
    assert_eq!(layout(Next, &next), of("public", "/docs"));
    let nuxt =
        "export default defineNuxtConfig({ app: { baseURL: '/docs/' }, dir: { public: 'files' } })";
    let nuxt = [("/site/nuxt.config.ts", nuxt)];
    assert_eq!(layout(Nuxt, &nuxt), of("files", "/docs"));
    let kit = "export default { kit: { paths: { base: '/docs' }, files: { assets: 'files' } } };";
    let kit = [("/site/svelte.config.js", kit)];
    assert_eq!(layout(SvelteKit, &kit), of("files", "/docs"));
    let vite = "import { defineConfig } from 'vite';\nexport default defineConfig({ publicDir: 'files', base: './' });";
    let vite = [("/site/vite.config.js", vite)];
    for kind in [Vite, ReactRouter, TanStackStart, SolidStart] {
        assert_eq!(layout(kind, &vite), of("files", ""));
    }
    // What isn't written out isn't guessed.
    let next = [(
        "/site/next.config.js",
        "module.exports = { basePath: process.env.BASE };",
    )];
    assert_eq!(layout(Next, &next), of("public", ""));
}

#[test]
fn a_site_without_a_script_gets_the_frameworks_command() {
    let command = |kind: ProjectType, scripts: &str| {
        let source = format!("{{\"dependencies\": {{\"a\": \"1\"}}, \"scripts\": {scripts}}}");
        let io = MemoryIo::new([("/site/package.json", source.as_str())]);
        let server = dev_server("/site", &Project::from(kind), &io).unwrap();
        assert!(server.needs_node);
        server.command(4000, 4001).unwrap()
    };
    assert_eq!(command(Next, "{}"), "npx next dev --port 4000");
    assert_eq!(command(Nuxt, "{}"), "npx nuxt dev --port 4000");
    assert_eq!(command(SvelteKit, "{}"), "npx vite dev --port 4000");
    assert_eq!(
        command(ReactRouter, "{}"),
        "npx react-router dev --port 4000"
    );
    let own = r#"{"dev": "next dev --turbopack"}"#;
    assert_eq!(command(Next, own), "next dev --turbopack --port 4000");
}

#[test]
fn what_they_write_is_left_alone() {
    let io = MemoryIo::new([]);
    for (kind, written) in [
        (Next, &[".next", "out"][..]),
        (Nuxt, &[".nuxt", ".output", ".data", "dist"]),
        (SvelteKit, &[".svelte-kit", "build"]),
        (TanStackStart, &[".output", "dist", ".tanstack"]),
        (ReactRouter, &["build", ".react-router"]),
        (SolidStart, &[".output", "dist", ".vinxi"]),
        (Vite, &["dist"]),
    ] {
        let ignored = watch_ignores(&Project::from(kind), "/site", &io);
        for path in written {
            assert!(
                ignored.iter().any(|rule| rule.path == *path),
                "{kind:?} {path}"
            );
        }
    }
}

#[test]
fn a_repository_offers_apps_but_not_every_package() {
    let project = |dir: &str, kind: Option<ProjectType>, has_posto: bool| ProjectInventory {
        dir: dir.into(),
        signals: kind.map(|kind| (kind, "a".into())).into_iter().collect(),
        has_package: true,
        has_posto,
        ..ProjectInventory::default()
    };
    let library = ProjectInventory {
        sources: vec!["library".into()],
        ..project("/repo/notes", None, false)
    };
    let scan = scan_workspace(
        "/repo",
        &[
            project("/repo", None, false),
            project("/repo/apps/web", Some(Next), false),
            project("/repo/packages/ui", Some(Vite), false),
            project("/repo/apps/demo", Some(Vite), true),
            project("/repo/packages/a", None, false),
            library,
        ],
    );
    let dirs: Vec<_> = scan
        .candidates
        .iter()
        .map(|found| found.dir.as_str())
        .collect();
    assert_eq!(dirs, ["/repo/apps/demo", "/repo/apps/web", "/repo/notes"]);
}
