//! Formats pages as each framework has them with the real formatters. For that,
//! `POSTO_FORMATTERS` has to be a folder with these packages:
//!
//! ```sh
//! npm install prettier oxfmt @biomejs/biome dprint rumdl @taplo/cli eslint@9 \
//!   @antfu/eslint-config eslint-plugin-format prettier-plugin-mdc \
//!   @htnabe/prettier-plugin-hugo-post prettier-plugin-jinja-template
//! ```
//!
//! `deno` and `uv` have to be installed as well. Without the folder, this does nothing.
#![cfg(all(unix, feature = "desktop"))]

use posto_backend::format::{configured, use_in};
use posto_backend::save::formatted;
use posto_backend::{AppDirs, Backend};
use posto_core::frontmatter::parse_entry;
use posto_core::protect::is_kept;
use std::path::PathBuf;

const PAGES: &[(&str, &str)] = &[
    (
        "content/hugo.md",
        "---\ntitle:   'It works'\ntags: [a,b]\n---\n\nText *here* {{< ref \"a_b.md\" >}} on.\n\n\
         {{< figure src=\"a_b_c.jpg\"   title=\"It *is* here\" >}}\n\n\
         {{% notice tip %}}\n* one\n* two\n{{% /notice %}}\n\n\
         {{< tabs >}}\n{{< tab \"One\" >}}\nText\n{{< /tab >}}\n{{< /tabs >}}\n\n\
         | A | B |\n|---|:-:|\n| long cell | x |\n",
    ),
    (
        "content/zola.md",
        "+++\ntitle = \"A\"\n[extra]\nx = 1\n+++\n\nText *here* {{ youtube(id=\"a_b_c\", autoplay=true) }}\n\n\
         {% quote(author=\"A B\") %}\nSome *text*\n* one\n{% end %}\n\n\
         [link](@/blog/a_b.md)\n\n<!-- more -->\n",
    ),
    (
        "_posts/jekyll.md",
        "---\ntitle: A\n---\n\n{% include figure.html src=\"a_b_c.jpg\"   alt=\"x\" %}\n\n\
         {% if page.x %}\n* one\n{% endif %}\n\n\
         {{ page.title | upcase }} [a]({% post_url 2026-01-02-a_b %})\n\n\
         {: .note }\nText *here*\n\n\
         {% highlight ruby %}\ndef a_b; 1 * 2 * 3; end\n{% endhighlight %}\n",
    ),
    (
        "eleventy.md",
        "---\ntitle: A\npermalink: \"/{{ page.fileSlug }}/\"\n---\n\n{% image \"a_b.jpg\", \"Alt *x*\" %}\n\n\
         {% for post in collections.posts %}\n* [{{ post.data.title }}]({{ post.url }})\n{% endfor %}\n\n\
         {% callout \"info\" %}\nText *here*\n{% endcallout %}\n",
    ),
    (
        "content/nuxt.md",
        "---\ntitle: A\n---\n\n::card{title=\"A\" .big}\nText *here*\n\n#footer\nMore\n::\n\n\
         ::card-group\n---\ncols: 2\nitems: [\"a\",\"b\"]\n---\n  :::card\n  Inner\n  :::\n::\n\n\
         Text :badge[New]{color=\"red\"} end\n",
    ),
    (
        "src/content/docs/starlight.md",
        "---\ntitle: A\n---\n\n:::note[Title]\n* a\n:::\n\n> [!WARNING]\n> Text\n\n* one\n* two\n",
    ),
    (
        "_posts/attributes.md",
        "---\ntitle: A\n---\n\n* first\n\n```\n$ run\n```\n{: .nolineno }\n\nThen:\n\n\
         ```\ndef f():\n    if x:\n        return 1\n# comment\n* a\n```\n\n\
         | A | B |\n|---|---|\n| 1 | 2 |\n{: .table }\n\n* one\n* two\n{: .list}\n",
    ),
    (
        "_posts/code.md",
        "---\ntitle: A\n---\n\n* one\n\n{% highlight python %}\ndef f():\n    if x:\n        \
         return \"a  b\"\n\n# note\n* 1\n{% endhighlight %}\n\n\
         {% raw %}\n    a   =   1\n      b = 2\n{% endraw %}\n",
    ),
    (
        "content/attributes.md",
        "---\ntitle: A\n---\n\n| A | B |\n|---|---|\n| 1 | 2 |\n{.table .big}\n\n* one\n* two\n{.list}\n\n\
         {{< highlight py >}}\ndef f():\n    if x:\n        return \"a  b\"\n* 1\n{{< /highlight >}}\n\n\
         Some text that goes on for quite a while before \
         {{< figure src=\"a.jpg\" title=\"A long title with many words in it\" >}} and more after.\n",
    ),
    (
        "content/docs/fumadocs.mdx",
        "---\ntitle: A\n---\nimport {Tabs,Tab} from 'x'\n\nexport const a = {b:1}\n\n\
         <Tabs items={[\"a\",\"b\"]}>\n  <Tab value='a'>Text *here* {a.b}</Tab>\n</Tabs>\n\n* one\n",
    ),
];

const DATA: &[(&str, &str)] = &[
    (
        "data/a.yaml",
        "a:   'b'\nlist: [1,2]\n# note\nd: 2026-01-02\n",
    ),
    ("data/a.json", "{\"a\":1,\"b\":[1,2]}\n"),
    ("data/a.toml", "a=\"b\"\nlist=[1,2]\n# note\n[t]\nx =1\n"),
];

/// Formats what a site with this configuration has, and says what stayed as it was.
fn check(name: &str, config: &[(&str, &str)]) -> Vec<&'static str> {
    let Some(formatters) = std::env::var_os("POSTO_FORMATTERS") else {
        return Vec::new();
    };
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("site");
    git2::Repository::init(&root).unwrap();
    let modules = PathBuf::from(formatters).join("node_modules");
    std::os::unix::fs::symlink(modules, root.join("node_modules")).unwrap();
    for (path, content) in config {
        std::fs::write(root.join(path), content).unwrap();
    }
    let backend = Backend::new(AppDirs::in_root(&dir.path().join("app")));
    let root = root.to_str().unwrap();
    posto_backend::trust::trust(&backend, root, root).unwrap();
    use_in(&backend, root);
    assert!(!configured(root).is_empty(), "{name}");
    let mut same = Vec::new();
    for (path, content) in PAGES.iter().chain(DATA) {
        let full = format!("{root}/{path}");
        std::fs::create_dir_all(PathBuf::from(&full).parent().unwrap()).unwrap();
        let text = formatted(&full, content.to_string());
        let [was, is] = [content, text.as_str()].map(|text| parse_entry(path, text));
        assert_eq!(
            was.doc.to_value(),
            is.doc.to_value(),
            "{name} {path}\n{text}"
        );
        assert_eq!(was.had_frontmatter, is.had_frontmatter, "{name} {path}");
        let is_page = PAGES.iter().any(|(page, _)| page == path);
        assert!(!is_page || is_kept(content, &text), "{name} {path}\n{text}");
        // What's saved next time is the same.
        assert_eq!(formatted(&full, text.clone()), text, "{name} {path}");
        if text == **content {
            same.push(*path);
        }
    }
    println!("{name}: not formatted {same:?}");
    same
}

#[test]
fn prettier() {
    assert!(check("Prettier", &[(".prettierrc", "{}")])
        .iter()
        .all(|path| *path == "data/a.toml"));
}

#[test]
fn prettier_with_plugins() {
    let config = r#"{"plugins": ["@htnabe/prettier-plugin-hugo-post", "prettier-plugin-mdc"],
        "overrides": [{"files": "content/hugo.md", "options": {"parser": "hugo-post"}},
                      {"files": "content/nuxt.md", "options": {"parser": "mdc"}}]}"#;
    let same = check("Prettier with plugins", &[(".prettierrc", config)]);
    assert!(same.iter().all(|path| *path == "data/a.toml"), "{same:?}");
}

#[test]
fn oxfmt() {
    let same = check("Oxfmt", &[(".oxfmtrc.json", "{}")]);
    assert!(same.is_empty(), "{same:?}");
}

#[test]
fn biome_with_prettier() {
    let config = &[("biome.json", "{}"), (".prettierrc", "{}")];
    let same = check("Biome with Prettier", config);
    assert!(same.iter().all(|path| *path == "data/a.toml"), "{same:?}");
}

#[test]
fn dprint() {
    let config = r#"{"plugins": ["https://plugins.dprint.dev/markdown-0.20.0.wasm"]}"#;
    let same = check("dprint", &[("dprint.json", config)]);
    assert!(same.iter().all(|path| !path.ends_with(".md")), "{same:?}");
}

/// Wraps lines, as it does by default.
#[test]
fn deno_that_wraps() {
    check("Deno that wraps", &[("deno.json", r#"{"fmt": {}}"#)]);
    let config = r#"{"markdown": {"textWrap": "always"},
        "plugins": ["https://plugins.dprint.dev/markdown-0.20.0.wasm"]}"#;
    check("dprint that wraps", &[("dprint.json", config)]);
}

#[test]
fn deno() {
    let same = check(
        "Deno",
        &[("deno.json", r#"{"fmt": {"proseWrap": "preserve"}}"#)],
    );
    let others = [".mdx", ".toml"];
    let is_other = |path: &&str| others.iter().any(|ending| path.ends_with(ending));
    assert!(same.iter().all(is_other), "{same:?}");
}

#[test]
fn mdformat_from_pre_commit() {
    for packages in [
        "[]",
        "[mdformat-frontmatter, mdformat-gfm]",
        "[mdformat-hugo]",
    ] {
        let config = format!(
            "repos:\n  - repo: https://github.com/hukkin/mdformat\n    rev: 1.0.0\n    hooks:\n      \
             - id: mdformat\n        additional_dependencies: {packages}\n"
        );
        let same = check("mdformat", &[(".pre-commit-config.yaml", &config)]);
        assert!(
            same.iter().all(|path| !path.ends_with(".md")),
            "{packages} {same:?}"
        );
    }
}

#[test]
fn rumdl_and_taplo() {
    let config = &[(".rumdl.toml", ""), ("taplo.toml", "")];
    let same = check("rumdl and Taplo", config);
    assert!(!same.contains(&"data/a.toml"), "{same:?}");
}

#[test]
fn eslint() {
    let package = r#"{"type": "module", "devDependencies": {"@antfu/eslint-config": "1"}}"#;
    let config = "import antfu from '@antfu/eslint-config'\n\
                  export default antfu({ formatters: { markdown: 'prettier' }, typescript: false })\n";
    let files = &[("package.json", package), ("eslint.config.js", config)];
    let same = check("ESLint", files);
    assert!(!same.contains(&"content/nuxt.md"), "{same:?}");
    assert!(!same.contains(&"data/a.yaml"), "{same:?}");
}
