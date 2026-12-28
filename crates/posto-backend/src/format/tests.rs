use super::*;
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
    std::fs::create_dir_all(root.join(".git")).unwrap();
    let site = Fixture {
        backend: Backend::new(AppDirs::in_root(&dir.path().join("app"))),
        root: root.to_text(),
        _dir: dir,
    };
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
    // What Biome 2.6 makes of it.
    let heading = "---\n\n## title: 'A'\n\n*Hi*\n";
    assert!(!says_the_same("a.md", page, heading));
    assert!(!says_the_same("a.md", page, &page.replace("'A'", "B")));
    assert!(says_the_same("a.json", "{\"a\":1}", "{ \"a\": 1 }\n"));
    assert!(!says_the_same("a.json", "{\"a\":1}", "{ \"a\": 2 }\n"));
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
fn harm_is_undone_or_refused() {
    let page = "---\ntitle: A\n---\n\n{{% tip %}}\n* a\n{{% /tip %}}\n";
    // Takes frontmatter and tags for Markdown.
    let careless = |text: &str| {
        let text = text.replace("---\ntitle: A\n---", "## title: A");
        Ok(text.replace("* a\n{{", "- a\n  {{").replace("* a", "- a"))
    };
    assert_eq!(
        format_with(&careless, "a.md", page).as_deref(),
        Ok("---\ntitle: A\n---\n\n{{% tip %}}\n- a\n{{% /tip %}}\n")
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
    let result = run(&site.backend, &setup, &path, "*é*\n", CHECK_TIMEOUT);
    assert_eq!(result.as_deref(), Ok("_é_\n"));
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
        site.install("biome", "tr a-z A-Z");
        let text = || formatted(&site.path("a.md"), "*a*\n".into());
        assert_eq!(text(), "_a_\n");
        settings::set_formatter(&site.backend, &site.root, Some(Formatter::Biome)).unwrap();
        assert_eq!(text(), "*A*\n");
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

    #[test]
    fn one_that_hangs_is_stopped() {
        let site = ready("sleep 30");
        let setup = Setup::find(&site.root, Formatter::Prettier);
        let wait = Duration::from_millis(100);
        let result = run(&site.backend, &setup, &site.path("a.md"), "Hi\n", wait);
        assert_eq!(result, Err("Prettier took too long".into()));
    }

    #[test]
    fn a_broken_setup_is_told() {
        let site = ready("echo \"[error] Cannot find package 'plugin'\" >&2; exit 2");
        let error = check(&site.backend, &site.root).unwrap_err();
        assert!(error.contains("Cannot find package 'plugin'"), "{error}");
        settings::set_format_on_save(&site.backend, false).unwrap();
        assert_eq!(check(&site.backend, &site.root), Ok(()));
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
