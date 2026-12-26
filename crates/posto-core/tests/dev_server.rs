//! How a site is served, and what its builds write.

mod project_support;

use posto_core::project::adapter::IgnoreRule;
use posto_core::project::detect::{detect_project, ProjectType};
use posto_core::project::dev_server::{dev_server, DevServer, ServerFailure};
use posto_core::project::folders::{is_unwatched, unpublished, watch_ignores};
use posto_core::project::registry::project_adapter;
use project_support::MemoryIo;

type Files<'a> = &'a [(&'a str, &'a str)];

fn site(files: Files) -> (ProjectType, MemoryIo) {
    let files: Vec<_> = files
        .iter()
        .map(|(path, source)| (format!("/site/{path}"), *source))
        .collect();
    let io = MemoryIo::new(files.iter().map(|(path, source)| (&**path, *source)));
    (detect_project("/site", &io).unwrap().kind, io)
}

fn serve(files: Files) -> Result<DevServer, String> {
    let (kind, io) = site(files);
    dev_server("/site", project_adapter(kind), &io)
}

/// The command, whether it needs Node, and the program it needs.
fn needs(files: Files) -> (String, bool, Option<&'static str>) {
    let server = serve(files).unwrap();
    let tool = server.tool.map(|tool| tool.program);
    (server.command(4000, 4001).unwrap(), server.needs_node, tool)
}

const HUGO: &str = "hugo server --port 4000 --renderToMemory --buildDrafts --buildFuture";

#[test]
fn each_framework_has_its_own_command() {
    let astro = needs(&[("astro.config.mjs", ""), ("package.json", "{}")]);
    assert_eq!(
        astro,
        ("npx astro dev --ignore-lock --port 4000".into(), true, None)
    );
    let eleventy = needs(&[("eleventy.config.js", "")]);
    let command = "npx @11ty/eleventy --serve --port 4000";
    assert_eq!(eleventy, (command.into(), true, None));
    // Nothing to do with Node.
    assert_eq!(
        needs(&[("hugo.toml", "")]),
        (HUGO.into(), false, Some("hugo"))
    );
    let jekyll = "jekyll serve --port 4000 --livereload --livereload-port 4001 --drafts --future";
    assert_eq!(
        needs(&[("_config.yml", "")]),
        (jekyll.into(), false, Some("jekyll"))
    );
    assert_eq!(
        needs(&[("_config.yml", ""), ("Gemfile", "")]),
        (format!("bundle exec {jekyll}"), false, Some("bundle"))
    );
}

#[test]
fn a_sites_own_script_wins_over_its_framework() {
    let script = |package| needs(&[("hugo.toml", ""), ("package.json", package)]);
    assert_eq!(
        script(r#"{"scripts":{"start":"vite","dev":"HUGO_ENV=dev hugo server -D"}}"#),
        (
            "HUGO_ENV=dev hugo server -D --port 4000".into(),
            true,
            Some("hugo")
        )
    );
    // Comes with the site's packages.
    let packaged = r#"{"scripts":{"start":"hugo server"},"devDependencies":{"hugo-bin":"1"}}"#;
    assert_eq!(
        script(packaged),
        ("hugo server --port 4000".into(), true, None)
    );
    // No script, but Hugo runs PostCSS from the site's packages.
    let postcss = r#"{"scripts":{"build":"hugo"},"devDependencies":{"postcss":"8"}}"#;
    assert_eq!(script(postcss), (HUGO.into(), true, Some("hugo")));
    assert_eq!(script("{}"), (HUGO.into(), false, Some("hugo")));
}

#[test]
fn astro_runs_beside_a_server_the_user_started() {
    let command = |script: &str| {
        let package = serde_json::json!({ "scripts": { "dev": script } }).to_string();
        needs(&[("astro.config.mjs", ""), ("package.json", &package)]).0
    };
    for (script, expected) in [
        ("astro dev", "astro dev --ignore-lock --port 4000"),
        (
            "node sync.js && bunx --bun astro dev --host",
            "node sync.js && bunx --bun astro dev --host --ignore-lock --port 4000",
        ),
        // It would stop the other server.
        (
            "./node_modules/.bin/astro dev --force --open",
            "./node_modules/.bin/astro dev --open --ignore-lock --port 4000",
        ),
        // Another program would get the argument.
        ("astro dev & vite", "astro dev & vite --port 4000"),
        ("vite", "vite --port 4000"),
    ] {
        assert_eq!(command(script), expected);
    }
}

#[test]
fn a_refused_server_says_where_the_other_one_is() {
    let single = serve(&[("astro.config.mjs", "")]).unwrap().single.unwrap();
    let lines = |text: &str| text.lines().map(str::to_string).collect::<Vec<_>>();
    // As Astro 7.0.0 prints it.
    let refusal =
        "Another astro dev server is already running.\n\n  URL:  http://localhost:4321\n  \
                   PID:  93168\n\nRun `astro dev stop` to stop it.";
    let told = single.refused(&lines(refusal)).unwrap();
    assert!(
        told.starts_with("Astro is already serving this site at http://localhost:4321. Stop it"),
        "{told}"
    );
    assert_eq!(single.refused(&lines("SyntaxError: URL: x")), None);
}

#[test]
fn missing_gems_are_told_from_other_failures() {
    let tool = serve(&[("_config.yml", ""), ("Gemfile", "")]).unwrap().tool;
    let told = |printed: &str| {
        let lines: Vec<_> = printed.lines().map(str::to_string).collect();
        tool.unwrap().lacks_packages(&lines)
    };
    // Without any gems, and without one of them.
    for printed in [
        "bundler: command not found: jekyll\nInstall missing gem executables with `bundle install`",
        "Could not find gem 'jekyll' in locally installed gems.\n\
         Run `bundle install` to install missing gems.",
        "bundler: failed to load command: jekyll (/usr/local/bin/jekyll)\n\
         resolver.rb:375: Could not find gem 'jekyll' in locally installed gems. (Bundler::GemNotFound)",
    ] {
        assert!(told(printed).unwrap().contains("Run \"bundle install\""));
    }
    assert_eq!(told("Liquid Exception: Liquid syntax error"), None);
}

/// Without a script to preview with, the others still say how the site is made.
#[test]
fn eleventy_keeps_what_the_sites_scripts_give_it() {
    let served = |package: &str| {
        let server = serve(&[("eleventy.config.js", ""), ("package.json", package)]).unwrap();
        let command = server.command(4000, 4001).unwrap();
        (command, server.base_path)
    };
    let with = |options: &str| format!("npx @11ty/eleventy --serve --port 4000{options}");
    assert_eq!(
        served(
            r#"{"scripts":{"css":"sass a","build":"eleventy --quiet --config=eleventy.config.ts --input='my site' --formats=md,njk --output=dist --pathprefix=/repo/"}}"#
        ),
        (
            with(" --config=eleventy.config.ts --input='my site' --formats=md,njk --output=dist"),
            // Where a build is published says nothing of the preview.
            String::new()
        )
    );
    assert_eq!(
        served(
            r#"{"scripts":{"build":"eleventy --config=b.js","serve":"eleventy --serve --config a.js --pathprefix=/x"}}"#
        ),
        (with(" --config a.js --pathprefix=/x"), "/x".to_string())
    );
    let own = r#"{"scripts":{"dev":"eleventy --serve --config=a.js --pathprefix=x","build":"eleventy --config=b.js"}}"#;
    let expected = "eleventy --serve --config=a.js --pathprefix=x --port 4000";
    assert_eq!(served(own), (expected.to_string(), "/x".to_string()));
}

#[test]
fn a_configured_command_wins_over_everything() {
    let index = r#"{"dev":{"command":"make preview PORT={port}"}}"#;
    let command = "make preview PORT=4000".to_string();
    let files = [
        (".posto/index.json", index),
        ("package.json", r#"{"scripts":{"dev":"vite"}}"#),
        ("hugo.toml", ""),
    ];
    assert_eq!(needs(&files), (command.clone(), false, None));
    assert_eq!(needs(&files[..1]), (command, false, None));
    let bun = r#"{"dev":{"command":"bunx --bun vite --port {port}"}}"#;
    assert!(needs(&[(".posto/index.json", bun)]).1);
}

#[test]
fn plain_html_is_served_as_it_is() {
    let plain = |files| serve(files).unwrap();
    let server = plain(&[("index.html", "")]);
    assert_eq!((server.command(1, 2), server.needs_node), (None, false));
    // Only for formatting, say.
    let tools = r#"{"devDependencies":{"prettier":"3"}}"#;
    let server = plain(&[("index.html", ""), ("package.json", tools)]);
    assert_eq!((server.command(1, 2), server.needs_node), (None, false));
    // Vite's sites have one too.
    let vite = r#"{"scripts":{"dev":"vite"}}"#;
    let (command, ..) = needs(&[("index.html", ""), ("package.json", vite)]);
    assert_eq!(command, "vite --port 4000");
}

#[test]
fn an_unknown_site_says_what_to_add() {
    let error = serve(&[("about.html", "")]).unwrap_err();
    assert!(error.contains(".posto/index.json"), "{error}");
    let error = serve(&[("package.json", "{"), ("astro.config.mjs", "")]).unwrap_err();
    assert!(error.starts_with("Invalid package.json"), "{error}");
}

#[test]
fn pages_can_be_under_a_path() {
    let base = |path, source| serve(&[(path, source)]).unwrap().base_path;
    for (path, source, expected) in [
        (
            "astro.config.mjs",
            "export default { base: '/docs/' }",
            "/docs",
        ),
        (
            "astro.config.ts",
            "export default defineConfig({\n  base: \"docs\",\n})",
            "/docs",
        ),
        (
            "astro.config.mjs",
            "export default defineConfig({\n  // base: '/docs',\n})",
            "",
        ),
        (
            "astro.config.mjs",
            "export default defineConfig({ base: process.env.BASE })",
            "",
        ),
        (
            "astro.config.mjs",
            "export default defineConfig({ database: '/docs' })",
            "",
        ),
        (
            "eleventy.config.js",
            "module.exports = () => { return { pathPrefix: \"/repo/\" } }",
            "/repo",
        ),
        (
            "hugo.toml",
            "baseURL = 'https://example.org/blog/'",
            "/blog",
        ),
        ("hugo.yaml", "baseurl: https://example.org/", ""),
        ("hugo.yml", "baseURL: //example.org/a/b", "/a/b"),
        ("config/_default/hugo.toml", "baseURL = '/blog'", "/blog"),
        ("_config.yml", "baseurl: /docs", "/docs"),
        ("_config.yml", "baseurl: \"\"", ""),
        ("_config.yml", "baseurl: [", ""),
    ] {
        assert_eq!(base(path, source), expected, "{path}: {source}");
    }
}

#[test]
fn builds_write_where_the_config_says() {
    let first = |path, source| {
        let (kind, io) = site(&[(path, source)]);
        project_adapter(kind).output_paths("/site", &io)[0].clone()
    };
    let folders = "export default () => { return { dir: { input: 'src', output: 'public' } } }";
    for (path, source, expected) in [
        ("astro.config.mjs", "", "dist"),
        (
            "astro.config.mjs",
            "export default { outDir: './www/' }",
            "www",
        ),
        ("eleventy.config.js", "", "_site"),
        ("eleventy.config.js", folders, "public"),
        ("eleventy.config.js", "c.setOutputDirectory('www')", "www"),
        ("eleventy.config.js", "plugin({ output: 'src' })", "_site"),
        ("hugo.toml", "", "public"),
        ("hugo.toml", "publishDir = 'docs'", "docs"),
        ("_config.yml", "destination: ../elsewhere", "_site"),
        ("_config.yml", "destination: ./", "_site"),
        ("_config.yml", "destination: /var/www", "_site"),
    ] {
        assert_eq!(first(path, source), expected, "{path}: {source}");
    }
}

#[test]
fn only_its_own_frameworks_output_is_not_watched() {
    let rules = |files| {
        let (kind, io) = site(files);
        watch_ignores(project_adapter(kind), "/site", &io)
    };
    let (astro, hugo) = (
        rules(&[("astro.config.mjs", "")]),
        rules(&[("hugo.toml", "")]),
    );
    let jekyll = rules(&[("_config.yml", "")]);
    let ignored = |path: &str, rules: &[IgnoreRule]| is_unwatched(path, rules);

    assert!(ignored("public/index.html", &hugo) && !ignored("public/logo.png", &astro));
    assert!(!ignored("content/public/post.md", &hugo) && !ignored("public-talks/a.md", &hugo));
    assert!(ignored("resources/_gen/a.jpg", &hugo) && ignored(".hugo_build.lock", &hugo));
    assert!(ignored(".jekyll-cache/Jekyll/Cache/a", &jekyll));
    assert!(ignored(".astro/types.d.ts", &astro));
    assert!(!ignored(".astro/collections/blog.schema.json", &astro));
    // Jekyll has pages there.
    assert!(ignored("dist/index.html", &astro) && ignored("dist/index.html", &hugo));
    assert!(!ignored("dist/index.html", &jekyll));
    assert!(ignored("cache/a", &astro) && ignored("cache/a", &hugo));
    for rules in [&astro, &hugo, &jekyll] {
        assert!(ignored("node_modules/a/index.js", rules));
        assert!(ignored("a/node_modules/b/index.js", rules));
        for path in [
            "content/post.md",
            "content/docs/build/a.md",
            "content/cache/a.md",
        ] {
            assert!(!ignored(path, rules), "{path}");
        }
    }
}

#[test]
fn a_page_in_a_folder_called_build_is_watched_and_published() {
    let (kind, io) = site(&[("eleventy.config.js", ""), ("build/a.md", "# A")]);
    let adapter = project_adapter(kind);
    let rules = watch_ignores(adapter, "/site", &io);
    assert!(!is_unwatched("build/a.md", &rules) && is_unwatched("_site/a.html", &rules));
    let rules = unpublished(adapter, "/site", &io);
    assert!(!rules.iter().any(|rule| rule.path == "build"));
}

#[test]
fn a_site_does_not_publish_what_its_tools_write() {
    let paths = |files| {
        let (kind, io) = site(files);
        unpublished(project_adapter(kind), "/site", &io)
    };
    let has = |rules: &[IgnoreRule], path: &str| rules.iter().any(|rule| rule.path == path);
    let hugo = paths(&[("hugo.toml", "publishDir = 'docs'")]);
    assert!(has(&hugo, "docs") && has(&hugo, "resources") && has(&hugo, ".hugo_build.lock"));
    assert!(has(&hugo, "node_modules") && !has(&hugo, "public"));
    let astro = paths(&[("astro.config.mjs", "")]);
    let state = astro.iter().find(|rule| rule.path == ".astro").unwrap();
    assert_eq!(state.except, [".astro/collections"]);
    assert!(!has(&astro, "public"));
    let dist = astro.iter().filter(|rule| rule.path == "dist");
    assert_eq!(dist.count(), 1);
}

/// The last lines that Hugo 0.173, Jekyll 4.4 and Astro 7 print.
#[test]
fn the_last_error_says_which_file_is_wrong() {
    let find = |lines: &[&str]| {
        let lines: Vec<_> = lines.iter().map(|line| line.to_string()).collect();
        let found = ServerFailure::find("/my site", &lines)?;
        Some((found.message, found.file.unwrap_or_default()))
    };
    let says = |message: &str, file: &str| Some((message.to_string(), file.to_string()));
    assert_eq!(
        find(&[
            "Built in 3 ms",
            "ERROR error building site: assemble: failed to create page from pageMetaSource /posts/script: \"/my site/content/posts/script.md:2:1\": [1:1] unexpected key name",
            ">  1 | :: bad",
            "       ^",
        ]),
        says(
            "content/posts/script.md:2:1: [1:1] unexpected key name",
            "content/posts/script.md"
        )
    );
    assert_eq!(
        find(&[
            "ERROR an older one",
            "ERROR error building site: render: failed to render pages: render of \"/my site/content/a.md\" failed: \"/my site/layouts/single.html:1:3\": execute of template failed: can't evaluate field Nope",
        ]),
        says(
            "layouts/single.html:1:3: execute of template failed: can't evaluate field Nope",
            "layouts/single.html"
        )
    );
    assert_eq!(
        find(&["\u{1b}[31m  Liquid Exception: Liquid syntax error (line 4): Unknown tag 'nope' in /my site/index.md\u{1b}[0m"]),
        says(
            "Liquid syntax error (line 4): Unknown tag 'nope' in index.md",
            "index.md"
        )
    );
    assert_eq!(
        find(&[
            "jekyll 4.4.1 | Error:  could not read the config",
            "    at x (y.js:1:2)"
        ]),
        says("could not read the config", "")
    );
    assert_eq!(
        find(&["[ERROR] [vite] x", "  at /my site/src/a.ts"]),
        says("[vite] x", "")
    );
    assert_eq!(find(&["Built in 3 ms", "0 errors: fine"]), None);
}
