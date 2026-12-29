use super::programs::{eslint_output, run};
use super::*;
use crate::save::formatted;
use crate::AppDirs;
use std::path::PathBuf;

/// A site of its own, with settings of its own.
struct Fixture {
    _dir: tempfile::TempDir,
    backend: Backend,
    root: String,
}

fn site(files: &[(&str, &str)]) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("site");
    git2::Repository::init(&root).unwrap();
    let site = Fixture {
        backend: Backend::new(AppDirs::in_root(&dir.path().join("app"))),
        root: root.to_text(),
        _dir: dir,
    };
    trust_of::trust(&site.backend, &site.root, &site.root).unwrap();
    for (path, content) in files {
        site.write(path, content);
    }
    site
}

impl Fixture {
    fn path(&self, path: &str) -> String {
        format!("{}/{path}", self.root)
    }

    fn write(&self, path: &str, content: &str) {
        let path = PathBuf::from(self.path(path));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    #[cfg(unix)]
    fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.path(path)).unwrap()
    }

    /// Installs a program for the site that runs `script`.
    #[cfg(unix)]
    fn install(&self, name: &str, script: &str) {
        use std::os::unix::fs::PermissionsExt as _;
        let path = format!("node_modules/.bin/{name}");
        self.write(&path, &format!("#!/bin/sh\n{script}\n"));
        let mode = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(self.path(&path), mode).unwrap();
    }
}

const PRE_COMMIT: &str = "repos:
  - repo: https://github.com/pre-commit/pre-commit-hooks
    rev: v5.0.0
    hooks:
      - id: trailing-whitespace
  - repo: https://github.com/hukkin/mdformat
    rev: 1.0.0
    hooks:
      - id: mdformat
        additional_dependencies: [mdformat-hugo==0.3.7]
";

#[test]
fn only_the_first_of_several_documents_is_known() {
    let format = |_: &str| Ok("a: 1\n---\nb: |\n  c\n".to_string());
    let text = "a:   1\n---\nb: |\n  c  \n";
    assert!(format_with(&format, "a.yml", text).is_err());
}

#[test]
fn a_site_says_which_formatter_it_uses() {
    let check = |files: &[(&str, &str)], expected: &[Formatter]| {
        assert_eq!(configured(&site(files).root), expected, "{files:?}");
    };
    check(&[("package.json", "{}")], &[]);
    check(&[(".prettierrc", "{}")], &[Formatter::Prettier]);
    check(
        &[("package.json", r#"{"prettier": "@acme/config"}"#)],
        &[Formatter::Prettier],
    );
    check(
        &[("package.json", r#"{"devDependencies": {"oxfmt": "1"}}"#)],
        &[Formatter::Oxfmt],
    );
    check(
        &[("package.json", r#"{"devDependencies": {"vite-plus": "1"}}"#)],
        &[Formatter::VitePlus],
    );
    check(&[("biome.jsonc", "{}")], &[Formatter::Biome]);
    check(&[("dprint.json", "{}")], &[Formatter::Dprint]);
    // With two of them it's the one that's run, or else the one with a file.
    let both = |scripts: &str| {
        format!(r#"{{"scripts": {scripts}, "devDependencies": {{"prettier": "3"}}}}"#)
    };
    check(
        &[("biome.json", "{}"), ("package.json", &both("{}"))],
        &[Formatter::Biome, Formatter::Prettier],
    );
    check(
        &[
            ("biome.json", "{}"),
            ("package.json", &both(r#"{"format": "prettier . --write"}"#)),
        ],
        &[Formatter::Prettier, Formatter::Biome],
    );
    // Of these, having them isn't enough.
    check(&[("deno.json", r#"{"tasks": {"dev": "vite"}}"#)], &[]);
    check(
        &[("deno.json", r#"{"tasks": {"fmt": "prettier -w ."}}"#)],
        &[],
    );
    check(
        &[("deno.jsonc", "{\"fmt\": {} /* a */}")],
        &[Formatter::Deno],
    );
    let eslint = |name: &str| format!(r#"{{"devDependencies": {{"eslint": "9", "{name}": "1"}}}}"#);
    check(&[("package.json", &eslint("eslint-plugin-vue"))], &[]);
    check(
        &[("package.json", &eslint("@antfu/eslint-config"))],
        &[Formatter::Eslint],
    );
    // As sites without Node.js have them.
    check(
        &[("pyproject.toml", "[tool.rumdl]\n"), (".taplo.toml", "")],
        &[Formatter::Rumdl, Formatter::Taplo],
    );
    check(
        &[(".pre-commit-config.yaml", PRE_COMMIT)],
        &[Formatter::Mdformat],
    );
}

#[test]
fn a_project_uses_what_its_repository_does() {
    let repository = site(&[
        (".prettierrc", "{}"),
        ("apps/docs/package.json", "{}"),
        ("apps/blog/biome.json", "{}"),
    ]);
    let root = |path: &str| repository.path(path);
    assert_eq!(configured(&root("apps/docs")), [Formatter::Prettier]);
    assert_eq!(
        configured(&root("apps/blog")),
        [Formatter::Biome, Formatter::Prettier]
    );
    let setup = Setup::find(&root("apps/docs"), Formatter::Prettier);
    assert_eq!(setup.folder.to_text(), repository.root);
    assert_eq!(
        usable(&root("apps/blog")),
        [Formatter::Prettier, Formatter::Biome]
    );
}

#[test]
fn fields_have_to_say_the_same() {
    let page = "---\ntitle: 'A'\ntags: [a,b]\n---\n\n*Hi*\n";
    let formatted = "---\ntitle: \"A\"\ntags: [a, b]\n---\n\n_Hi_\n";
    assert!(says_the_same("a.md", page, formatted));
    let noted = page.replace("title: 'A'", "title: 'A' # Note");
    assert!(!says_the_same("a.md", &noted, formatted));
    // What Biome 2.6 makes of it.
    let heading = "---\n\n## title: 'A'\n\n*Hi*\n";
    assert!(!says_the_same("a.md", page, heading));
    assert!(!says_the_same("a.md", page, &page.replace("'A'", "B")));
    assert!(says_the_same("a.json", "{\"a\":1}", "{ \"a\": 1 }\n"));
    assert!(!says_the_same("a.json", "{\"a\":1}", "{ \"a\": 2 }\n"));
    assert!(!says_the_same("a.yml", "a: 1\n# b\n", "a: 1\n"));
}

#[test]
fn each_file_has_a_formatter_that_takes_it() {
    let first = |path: &str| {
        let mut all = [Formatter::Biome, Formatter::Taplo, Formatter::Prettier].into_iter();
        all.find(|formatter| formatter.takes(path))
    };
    assert_eq!(first("/a/b.md"), Some(Formatter::Biome));
    assert_eq!(first("/a/b.mdx"), Some(Formatter::Prettier));
    assert_eq!(first("/a/data/b.toml"), Some(Formatter::Taplo));
}

#[test]
fn files_that_a_site_leaves_out_stay_as_they_are() {
    let takes = |files: &[(&str, &str)], formatter: Formatter, path: &str| {
        let site = site(files);
        Setup::find(&site.root, formatter).takes(&site.path(path))
    };
    let deno = r#"{ // Ours
        "fmt": {"include": ["docs/"], "exclude": ["docs/gen", "**/*.min.md"]}}"#;
    let deno = |path: &str| takes(&[("deno.jsonc", deno)], Formatter::Deno, path);
    assert!(deno("docs/a.md"));
    assert!(!deno("docs/gen/a.md") && !deno("docs/a.min.md") && !deno("a.md"));
    let toml = "exclude = [\"vendor/**\"]\n";
    let mdformat = |path: &str| takes(&[(".mdformat.toml", toml)], Formatter::Mdformat, path);
    assert!(mdformat("a.md") && !mdformat("vendor/a.md"));
    let hook = "exclude: ^themes/\nrepos:\n  - repo: b\n    rev: v1.0.0\n    hooks:\n      \
                - {id: mdformat, files: '^content/', exclude: 'old\\.md$', args: [--number, --check, -w, --write=true, content, --wrap, 80, other]}\n";
    let hooks = &[(".pre-commit-config.yaml", hook)];
    let hook = |path: &str| takes(hooks, Formatter::Mdformat, path);
    assert!(hook("content/a.md"));
    assert!(!hook("content/old.md") && !hook("a.md") && !hook("themes/a.md"));
    let setup = Setup::find(&site(hooks).root, Formatter::Mdformat);
    assert_eq!(
        setup.arguments("a.md").unwrap(),
        ["--number", "--wrap", "80", "-"]
    );
    let dprint = r#"{"plugins": ["https://plugins.dprint.dev/typescript-0.9.wasm"]}"#;
    assert!(!takes(
        &[("dprint.json", dprint)],
        Formatter::Dprint,
        "a.md"
    ));
}

#[test]
fn only_plain_packages_are_installed() {
    let requirements = |revision: &str, package: &str| {
        let hook = format!(
            "repos:\n  - repo: a\n    rev: {revision}\n    hooks:\n      \
             - {{id: mdformat, additional_dependencies: ['{package}']}}\n"
        );
        let site = site(&[(".pre-commit-config.yaml", &hook)]);
        Setup::find(&site.root, Formatter::Mdformat).requirements()
    };
    assert_eq!(
        requirements("v1.0.0", "mdformat-gfm==1.0"),
        Some(vec!["mdformat==1.0.0".into(), "mdformat-gfm==1.0".into()])
    );
    for package in [
        "./own",
        "a @ https://b.example/c.zip",
        "git+https://b.example",
        "--index=c",
    ] {
        assert_eq!(requirements("1.0.0", package), None, "{package}");
    }
    assert_eq!(requirements("4c5a1b2", "mdformat-gfm"), None);
}

#[test]
fn harm_is_undone_or_refused() {
    let page = "---\ntitle: A\n---\n\n{{% tip %}}\n* a\n{{% /tip %}}\n";
    // Takes frontmatter and tags for Markdown.
    let careless = |text: &str| {
        let text = text.replace("---\ntitle: A\n---", "## title: A");
        Ok(text.replace("* a\n{{", "- a\n  {{").replace("* a", "- a"))
    };
    let expected = "---\ntitle: A\n---\n\n{{% tip %}}\n- a\n{{% /tip %}}\n";
    assert_eq!(
        format_with(&careless, "a.md", page),
        Ok(expected.to_string())
    );
    let hopeless = |_: &str| Ok("# Nothing\n".to_string());
    assert!(format_with(&hopeless, "a.md", page).is_err());
    assert!(format_with(&hopeless, "a.json", "{\"a\": 1}").is_err());
}

#[test]
fn eslint_reports_and_formats() {
    let output = |json: &str| eslint_output(json.as_bytes(), "was");
    assert_eq!(output(r#"[{"output": "is"}]"#), Some("is".into()));
    assert_eq!(output(r#"[{"messages": []}]"#), Some("was".into()));
    assert_eq!(output("Oops"), None);
}

/// npm makes a `.cmd` file for each program there.
#[cfg(windows)]
#[test]
fn programs_of_npm_run_on_windows() {
    let site = site(&[
        ("my site/.prettierrc", "{}"),
        (
            "my site/node_modules/prettier.js",
            "let text = '';
            process.stdin.on('data', (part) => (text += part)).on('end', () => {
                const isRight = process.argv[3].endsWith('/my site/a b.md');
                process.stdout.write(isRight ? text.replaceAll('*', '_') : process.argv[3]);
            });",
        ),
        (
            "my site/node_modules/.bin/prettier.cmd",
            "@node \"%~dp0..\\prettier.js\" %*\r\n",
        ),
    ]);
    let root = site.path("my site");
    let setup = Setup::find(&root, Formatter::Prettier);
    let path = format!("{root}/a b.md");
    let result = run(
        &site.backend,
        &setup,
        &path,
        "*é*\n",
        Instant::now() + Duration::from_secs(60),
    );
    assert_eq!(result, Ok("_é_\n".into()));
}

/// Stand-ins for the formatters, as sites have their own.
#[cfg(unix)]
mod running {
    use super::*;
    use crate::save::{save_formatted, Base, SaveOutcome};

    const ITALICS: &str = "sed 's/\\*\\([A-Za-z]*\\)\\*/_\\1_/g'";

    fn ready(script: &str) -> Fixture {
        let site = site(&[(".prettierrc", "{}"), ("a.md", "Hi\n")]);
        site.install("prettier", script);
        use_in(&site.backend, &site.root);
        site
    }

    #[test]
    fn nothing_is_formatted_before_the_site_is_trusted() {
        let site = ready(&format!("touch \"$(dirname $0)/../../ran\"; {ITALICS}"));
        let app = tempfile::tempdir().unwrap();
        let other = Backend::new(AppDirs::in_root(app.path()));
        use_in(&other, &site.root);
        let page = site.path("a.md");
        assert_eq!(formatted(&page, "*a*\n".into()), "*a*\n");
        assert_eq!(check(&other, &site.root), Ok(()));
        assert!(!Path::new(&site.path("ran")).exists());
        trust_of::trust(&other, &site.root, &site.root).unwrap();
        assert_eq!(formatted(&page, "*a*\n".into()), "_a_\n");
    }

    #[test]
    fn what_is_saved_is_formatted() {
        let site = ready(ITALICS);
        let saved = save_formatted(&site.path("a.md"), &"Hi\n".into(), "Hi *you*\n");
        assert_eq!(saved, Ok(SaveOutcome::Formatted("Hi _you_\n".into())));
        assert_eq!(site.read("a.md"), "Hi _you_\n");
        // The next save starts from there.
        let saved = save_formatted(&site.path("a.md"), &"Hi _you_\n".into(), "Hi *all*\n");
        assert_eq!(saved, Ok(SaveOutcome::Formatted("Hi _all_\n".into())));
        // With a change from elsewhere.
        site.write("a.md", "New\n\nHi _all_\n");
        let base = Base::from("Hi _all_\n");
        let saved = save_formatted(&site.path("a.md"), &base, "Hi _all_\n\n*Bye*\n");
        let merged = SaveOutcome::Merged {
            text: "New\n\nHi _all_\n\n_Bye_\n".into(),
            ours: "Hi _all_\n\n_Bye_\n".into(),
            theirs: "New\n\nHi _all_\n".into(),
        };
        assert_eq!(saved, Ok(merged));
    }

    #[test]
    fn several_files_keep_their_order() {
        let site = ready(ITALICS);
        let files = (0..20).map(|n| (site.path(&format!("{n}.md")), format!("*a* {n}\n")));
        let expected: Vec<_> = (0..20).map(|n| format!("_a_ {n}\n")).collect();
        assert_eq!(format_all(files.collect()), expected);
    }

    #[test]
    fn settings_count() {
        let site = ready(ITALICS);
        site.install("biome", "cat; echo");
        let text = || formatted(&site.path("a.md"), "*a*\n".into());
        assert_eq!(text(), "_a_\n");
        settings::set_formatter(&site.backend, &site.root, Some(Formatter::Biome)).unwrap();
        assert_eq!(text(), "*a*\n\n");
        settings::set_formatter(&site.backend, &site.root, None).unwrap();
        assert_eq!(text(), "_a_\n");
        settings::set_format_on_save(&site.backend, false).unwrap();
        assert_eq!(text(), "*a*\n");
    }

    #[test]
    fn a_file_is_saved_whatever_the_formatter_does() {
        for script in [
            "echo broken >&2; exit 2",
            "exit 0",
            "echo ---; echo; echo '## title: A'",
            "exec missing-program",
        ] {
            let site = ready(script);
            let page = "---\ntitle: A\n---\n\n*Hi*\n";
            let saved = save_formatted(&site.path("a.md"), &"Hi\n".into(), page);
            assert_eq!(saved, Ok(SaveOutcome::Saved), "{script}");
            assert_eq!(site.read("a.md"), page, "{script}");
        }
    }

    /// Whether a process that a script gave the ID of is there.
    fn is_running(site: &Fixture) -> bool {
        let id = site.read("id");
        let found = std::process::Command::new("kill")
            .args(["-0", id.trim()])
            .output();
        found.is_ok_and(|found| found.status.success())
    }

    #[test]
    fn one_that_hangs_is_stopped() {
        for script in ["sleep 30", "trap '' TERM; sleep 30; sleep 30"] {
            let site = ready(&format!(
                "[ \"$1\" = first ] && exit; echo $$ > \"$(dirname $0)/../../id\"; {script}"
            ));
            // A Mac looks at new programs before they start, which takes a while when it's busy.
            let program = site.path("node_modules/.bin/prettier");
            let first = std::process::Command::new(program).arg("first").status();
            assert!(first.unwrap().success());
            let setup = Setup::find(&site.root, Formatter::Prettier);
            let end = Instant::now() + Duration::from_secs(2);
            let result = run(&site.backend, &setup, &site.path("a.md"), "Hi\n", end);
            assert_eq!(result, Err(Failure::TooLong));
            let end = Instant::now() + Duration::from_secs(5);
            while is_running(&site) && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(50));
            }
            assert!(!is_running(&site), "{script}");
        }
    }

    #[test]
    fn what_a_formatter_leaves_running_keeps_nobody_waiting() {
        let site = ready(&format!("{ITALICS}; sleep 20 &"));
        let start = Instant::now();
        assert_eq!(formatted(&site.path("a.md"), "*a*\n".into()), "_a_\n");
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    /// More than a pipe holds, from one that doesn't read first.
    #[test]
    fn long_files_get_through() {
        let site = ready("cat");
        let long = format!("a: 1\n{}", "# Some words in a line.\n".repeat(50_000));
        let text = try_format(&site.path("a.yml"), &long, deadline());
        assert_eq!(text.as_deref(), Some(long.as_str()));
        // Too much to compare as a page.
        assert_eq!(try_format(&site.path("a.md"), &long, deadline()), None);
    }

    #[test]
    fn a_save_has_one_deadline_and_a_limit_ends_it() {
        // Does harm, so it's run again.
        let site = ready("sleep 1; cat; echo More");
        let start = Instant::now();
        let end = start + Duration::from_millis(1500);
        assert_eq!(try_format(&site.path("a.md"), "Hi {{ a }}\n", end), None);
        assert!(start.elapsed() < Duration::from_millis(1900));
        // Shortened while it runs.
        let patience = Arc::new(Patience::default());
        let end = Instant::now() + Duration::from_millis(300);
        let start = Instant::now();
        let text = patience.during(|| {
            patience.ends_at(end);
            try_format(&site.path("a.md"), "Hi\n", deadline())
        });
        assert_eq!(text, None);
        assert!(start.elapsed() < Duration::from_millis(900));
    }

    #[test]
    fn another_formatter_takes_over_from_one_that_fails() {
        let site = ready(ITALICS);
        site.write("biome.json", "{}");
        site.install("biome", "echo 'the formatter is disabled' >&2; exit 1");
        assert_eq!(configured(&site.root)[0], Formatter::Prettier);
        let package = r#"{"scripts": {"format": "biome format"}}"#;
        site.write("package.json", package);
        assert_eq!(configured(&site.root)[0], Formatter::Biome);
        assert_eq!(formatted(&site.path("a.md"), "*a*\n".into()), "_a_\n");
    }

    #[test]
    fn a_broken_setup_is_told() {
        let site = ready("echo \"[error] Cannot find package 'plugin'\" >&2; exit 2");
        let trouble = check(&site.backend, &site.root).unwrap_err();
        let expected = "Prettier can't format this site: [error] Cannot find package 'plugin'";
        assert_eq!(trouble, Trouble::Failed(expected.into()));
        settings::set_format_on_save(&site.backend, false).unwrap();
        assert_eq!(check(&site.backend, &site.root), Ok(()));
    }

    /// The parser that compares pages panics for these.
    #[test]
    fn a_page_that_stops_the_parser_is_saved() {
        let site = ready("sed 's/^\\*/-/'");
        for (path, text) in [
            ("a.mdx", "* a\n\n<Card title=\"Q&A\" />\n"),
            ("a.mdx", "* a\n\nUse List<string>\n---\n"),
            ("a.md", "* a\n\n  ```sh\n1. b "),
        ] {
            let result = formatted(&site.path(path), text.into());
            assert!(
                result == text || result == text.replacen('*', "-", 1),
                "{result}"
            );
        }
        let deep = format!("* a\n\n{} b\n", ">".repeat(3000));
        assert!(formatted(&site.path("a.md"), deep).ends_with(" b\n"));
    }

    /// Opening a site that was just cloned runs nothing of it.
    #[test]
    fn code_of_a_site_waits_for_its_packages() {
        let trap = "require('fs').writeFileSync(__dirname + '/ran', ''); module.exports = {};";
        let package = r#"{"dependencies": {"astro": "5"}}"#;
        let site = site(&[(".prettierrc.cjs", trap), ("package.json", package)]);
        use_in(&site.backend, &site.root);
        assert_eq!(check(&site.backend, &site.root), Ok(()));
        assert_eq!(formatted(&site.path("a.md"), "*a*\n".into()), "*a*\n");
        assert!(!Path::new(&site.path("ran")).exists());
        assert!(prettier::installed(&site.backend).is_none());
        site.install("prettier", ITALICS);
        assert_eq!(formatted(&site.path("a.md"), "*a*\n".into()), "_a_\n");
    }

    #[test]
    fn packages_that_are_not_installed_yet_are_no_mistake() {
        let package = r#"{"devDependencies": {"prettier": "3"}}"#;
        let site = site(&[("package.json", package)]);
        let setup = Setup::find(&site.root, Formatter::Prettier);
        if setup.program(&site.backend).is_none() {
            assert_eq!(check(&site.backend, &site.root), Ok(()));
            assert!(prettier::installed(&site.backend).is_none());
        }
    }
}

/// Downloads Prettier, so it's run by hand.
#[test]
#[ignore = "needs the network and Node.js"]
fn a_site_without_prettier_gets_one() {
    let site = site(&[(".prettierrc", r#"{"singleQuote": true}"#)]);
    use_in(&site.backend, &site.root);
    assert_eq!(check(&site.backend, &site.root), Ok(()));
    let text = formatted(&site.path("a.md"), "---\na: \"b\"\n---\n*c*\n".into());
    assert_eq!(text, "---\na: 'b'\n---\n\n_c_\n");
}
