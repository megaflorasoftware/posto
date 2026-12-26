//! What a site's tools write by themselves is no change to the site, unless
//! the site commits it.

// See git_parity.rs.
#![cfg(not(feature = "mobile"))]

mod git_common;

use git_common::*;
use posto_backend::git::Client;
use std::path::Path;

fn open(root: &Path) -> Client {
    Client::open(root.to_str().unwrap()).unwrap()
}

fn paths(client: &Client) -> Vec<String> {
    let mut paths: Vec<String> = status_pairs(client)
        .into_iter()
        .map(|(_, path)| path)
        .collect();
    paths.sort();
    paths
}

/// Every file on origin's main.
fn published(f: &Fixture) -> Vec<String> {
    let origin = git2::Repository::open(&f.origin).unwrap();
    let tree = origin.find_commit(origin_main(f)).unwrap().tree().unwrap();
    let mut files = Vec::new();
    tree.walk(git2::TreeWalkMode::PreOrder, |folder, entry| {
        if entry.kind() != Some(git2::ObjectType::Tree) {
            files.push(format!("{folder}{}", entry.name().unwrap()));
        }
        git2::TreeWalkResult::Ok
    })
    .unwrap();
    files.sort();
    files
}

fn commit_files(f: &Fixture, files: &[&str]) {
    for file in files {
        write(&f.local, file, "committed\n");
    }
    commit_all(&f.local, "add files");
    push(&f.local);
}

#[test]
fn a_hugo_build_is_not_published() {
    let f = fixture();
    commit_files(&f, &["hugo.toml"]);
    write(&f.local, "content/posts/über.md", "new\n");
    write(&f.local, "public/index.html", "http://localhost:1313/\n");
    write(&f.local, "public/tags/größe/index.html", "built\n");
    write(&f.local, "resources/_gen/images/a.jpg", "built\n");
    write(&f.local, ".hugo_build.lock", "");
    write(&f.local, ".DS_Store", "finder");
    write(&f.local, "content/.DS_Store", "finder");
    write(&f.local, "node_modules/a/index.js", "installed\n");
    let client = open(&f.local);

    assert_eq!(paths(&client), ["content/posts/über.md"]);
    client.publish("post").unwrap();
    assert_eq!(
        published(&f),
        [
            "content/posts/über.md",
            "hugo.toml",
            "index.md",
            "posts/first.md"
        ]
    );
    assert!(paths(&client).is_empty());
    assert_eq!(
        client.publish("again").unwrap(),
        "Nothing to publish — no local changes."
    );
    assert_eq!(
        read(&f.local, "public/index.html"),
        "http://localhost:1313/\n"
    );
}

#[test]
fn output_that_the_site_commits_is_published() {
    let f = fixture();
    write(&f.local, "hugo.toml", "publishDir = 'docs'\n");
    commit_files(
        &f,
        &[
            "docs/index.html",
            "docs/old/index.html",
            "resources/.gitkeep",
        ],
    );
    write(&f.local, "docs/index.html", "rebuilt\n");
    write(&f.local, "docs/new/index.html", "a new page\n");
    std::fs::remove_file(f.local.join("docs/old/index.html")).unwrap();
    // A placeholder isn't a build that was committed.
    write(&f.local, "resources/_gen/a.jpg", "built\n");
    let client = open(&f.local);

    let expected = [
        "docs/index.html",
        "docs/new/index.html",
        "docs/old/index.html",
    ];
    assert_eq!(paths(&client), expected);
    client.publish("rebuild").unwrap();
    assert_eq!(
        published(&f),
        [
            "docs/index.html",
            "docs/new/index.html",
            "hugo.toml",
            "index.md",
            "posts/first.md",
            "resources/.gitkeep"
        ]
    );
}

#[test]
fn a_folder_that_only_shares_a_name_with_output_is_published() {
    let f = fixture();
    commit_files(&f, &["astro.config.mjs"]);
    let files = [
        "public/logo.svg",
        "src/content/docs/build/index.md",
        "static/out/a.png",
    ];
    for file in files {
        write(&f.local, file, "source\n");
    }
    write(&f.local, "dist/index.html", "built\n");
    assert_eq!(paths(&open(&f.local)), files);
}

#[test]
fn astro_schemas_are_published_without_the_rest_of_its_state() {
    let f = fixture();
    commit_files(&f, &["astro.config.mjs"]);
    let schema = ".astro/collections/blog.schema.json";
    write(&f.local, schema, "{}");
    write(&f.local, ".astro/types.d.ts", "types");
    write(&f.local, ".astro/integrations/a/b.d.ts", "types");
    let client = open(&f.local);
    assert_eq!(paths(&client), [schema]);
    client.publish("schemas").unwrap();

    // Having committed those doesn't bring in the rest.
    write(&f.local, schema, "{\"changed\": true}");
    write(&f.local, ".astro/data-store.json", "cache");
    assert_eq!(paths(&client), [schema]);

    // Astro's own .gitignore leaves out all of it, as git does.
    let f = fixture();
    write(&f.local, ".gitignore", ".astro/\n");
    commit_files(&f, &["astro.config.mjs"]);
    write(&f.local, schema, "{}");
    let client = open(&f.local);
    assert!(paths(&client).is_empty());
    let absolute = f.local.join(schema).to_str().unwrap().to_string();
    assert_eq!(
        client.ignored_paths(vec![absolute.clone()]).unwrap(),
        [absolute]
    );
}

#[test]
fn each_site_in_a_repository_has_its_own_output() {
    let f = fixture();
    commit_files(
        &f,
        &[
            "sites/blog/hugo.toml",
            "sites/shop/astro.config.mjs",
            "tool/package.json",
        ],
    );
    for file in [
        "sites/blog/public/index.html",
        "sites/shop/public/logo.svg",
        "sites/shop/dist/index.html",
        "tool/node_modules/a.js",
        "tool/dist/a.js",
    ] {
        write(&f.local, file, "x\n");
    }
    assert_eq!(
        paths(&open(&f.local)),
        ["sites/shop/public/logo.svg", "tool/dist/a.js"]
    );
    let blog = open(&f.local.join("sites/blog"));
    assert!(paths(&blog).is_empty());
    assert_eq!(
        blog.publish("x").unwrap(),
        "Nothing to publish — no local changes."
    );
    let shop = open(&f.local.join("sites/shop"));
    assert_eq!(paths(&shop), ["sites/shop/public/logo.svg"]);
    shop.publish("logo").unwrap();
    assert!(!published(&f).iter().any(|path| path.contains("index.html")));
}

#[test]
fn what_was_staged_in_a_terminal_is_published() {
    let f = fixture();
    commit_files(&f, &["hugo.toml"]);
    write(&f.local, "public/staged.html", "on purpose\n");
    write(&f.local, "public/other.html", "built\n");
    let repo = git2::Repository::open(&f.local).unwrap();
    let mut index = repo.index().unwrap();
    index.add_path(Path::new("public/staged.html")).unwrap();
    index.write().unwrap();
    let client = open(&f.local);
    assert_eq!(paths(&client), ["public/staged.html"]);
    client.publish("staged").unwrap();
    assert!(published(&f).contains(&"public/staged.html".to_string()));
    assert!(!published(&f).contains(&"public/other.html".to_string()));
}

#[test]
fn output_that_git_was_told_to_forget_leaves_the_site() {
    let f = fixture();
    commit_files(&f, &["hugo.toml", "public/index.html"]);
    // git rm -r --cached public
    let repo = git2::Repository::open(&f.local).unwrap();
    let mut index = repo.index().unwrap();
    index.remove_dir(Path::new("public"), 0).unwrap();
    index.write().unwrap();
    let client = open(&f.local);
    let removed = ("D".to_string(), "public/index.html".to_string());
    assert_eq!(status_pairs(&client), [removed]);
    client.publish("forget the build").unwrap();
    assert!(!published(&f).contains(&"public/index.html".to_string()));
    assert!(f.local.join("public/index.html").exists());
    assert!(paths(&client).is_empty());
}

#[test]
fn a_repository_cloned_into_the_output_folder_is_left_alone() {
    let f = fixture();
    commit_files(&f, &["hugo.toml"]);
    clone(&f.origin, &f.local.join("public"), "local");
    assert!(paths(&open(&f.local)).is_empty());
}

#[test]
fn pulling_leaves_built_files_in_place() {
    let f = fixture();
    commit_files(&f, &["hugo.toml"]);
    open(&f.other).pull().unwrap();
    // The same file isn't lost, and Finder's are no loss.
    write(&f.local, "public/index.html", "from the server\n");
    write(&f.local, "public/.DS_Store", "finder");
    write(&f.other, "public/.DS_Store", "another finder");
    write(&f.local, "public/only-here.html", "built here\n");
    write(&f.local, "index.md", "# home, local draft\n");
    write(&f.local, "posts/first.md", "local draft\n");
    write(&f.other, "posts/first.md", "server version\n");
    // Someone publishes a build with git.
    server_change(&f, "public/index.html", "from the server\n", "build");

    open(&f.local).pull().unwrap();
    assert_eq!(read(&f.local, "public/index.html"), "from the server\n");
    assert_eq!(read(&f.local, "public/only-here.html"), "built here\n");
    assert_eq!(read(&f.local, "posts/first.md"), "server version\n");
    assert_eq!(read(&f.local, "index.md"), "# home, local draft\n");
}

#[test]
fn a_pull_never_moves_what_it_leaves_out() {
    let f = fixture();
    commit_files(&f, &["package.json"]);
    open(&f.other).pull().unwrap();
    write(&f.local, "node_modules/a/index.js", "installed\n");
    write(&f.local, "index.md", "# home, local draft\n");
    server_change(&f, "index.md", "# home, server\n", "server edit");
    let written = || {
        let file = std::fs::metadata(f.local.join("node_modules/a/index.js")).unwrap();
        file.modified().unwrap()
    };
    let before = written();
    open(&f.local).pull().unwrap();
    assert_eq!(read(&f.local, "index.md"), "# home, server\n");
    assert_eq!(
        written(),
        before,
        "a stash would have deleted and rewritten it"
    );
}

#[test]
fn a_build_that_the_server_forgot_is_not_published_again() {
    let f = fixture();
    commit_files(&f, &["hugo.toml", "public/index.html"]);
    open(&f.other).pull().unwrap();
    write(&f.local, "public/index.html", "rebuilt here\n");
    write(&f.local, "public/new.html", "built here\n");
    write(&f.local, "index.md", "# home, local draft\n");
    std::fs::remove_dir_all(f.other.join("public")).unwrap();
    commit_all(&f.other, "forget the build");
    push(&f.other);

    let mut client = open(&f.local);
    client.pull().unwrap();
    assert_eq!(paths(&client), ["index.md"]);
    assert_eq!(read(&f.local, "index.md"), "# home, local draft\n");
}

#[test]
fn a_file_that_is_no_longer_new_is_not_deleted_as_one() {
    let f = fixture();
    write(&f.local, "posts/new.md", "new\n");
    let client = open(&f.local);
    commit_all(&f.local, "in a terminal");
    assert!(client
        .revert_file_with_status("posts/new.md", Some("??"))
        .is_err());
    assert_eq!(read(&f.local, "posts/new.md"), "new\n");
}

#[test]
fn a_new_file_on_both_sides_does_not_cost_the_other_edits() {
    let f = fixture();
    write(&f.local, "posts/[slug].md", "new here\n");
    write(&f.local, "posts/draft.md", "a draft\n");
    write(&f.local, "index.md", "# home, local draft\n");
    server_change(&f, "posts/[slug].md", "new on the server\n", "server edit");
    let mut client = open(&f.local);
    client.pull().unwrap();
    assert_eq!(read(&f.local, "posts/[slug].md"), "new on the server\n");
    assert_eq!(read(&f.local, "posts/draft.md"), "a draft\n");
    assert_eq!(read(&f.local, "index.md"), "# home, local draft\n");
    assert_eq!(read(&f.local, "posts/[slug] (yours).md"), "new here\n");
    assert_eq!(
        paths(&client),
        ["index.md", "posts/[slug] (yours).md", "posts/draft.md"]
    );
    assert_eq!(stash_count(git2::Repository::open(&f.local).unwrap()), 0);
}

#[test]
fn files_left_out_elsewhere_do_not_block_a_pull() {
    let f = fixture();
    write(&f.local, ".gitignore", "*.log\n");
    commit_files(&f, &["site/hugo.toml", "site/index.md", "package.json"]);
    open(&f.other).pull().unwrap();
    write(&f.local, "debug.log", "ignored");
    write(&f.local, ".DS_Store", "finder");
    write(&f.local, "node_modules/a/index.js", "installed\n");
    write(&f.local, "site/index.md", "local\n");
    server_change(&f, "site/index.md", "server\n", "server edit");
    open(&f.local.join("site")).pull().unwrap();
    assert_eq!(read(&f.local, "site/index.md"), "server\n");
}

#[test]
fn only_built_files_that_would_be_lost_stop_a_branch_switch() {
    let f = fixture();
    commit_files(&f, &["hugo.toml"]);
    let client = open(&f.local);
    client.checkout_branch("built", true, false).unwrap();
    write(&f.local, "public/index.html", "committed build\n");
    write(&f.local, "index.md", "# on built\n");
    commit_all(&f.local, "commit the build");
    client.checkout_branch("main", false, false).unwrap();
    write(&f.local, "public/index.html", "built here\n");
    write(&f.local, "public/only-here.html", "built here\n");

    write(&f.local, "index.md", "# a draft\n");
    let refused = client.checkout_branch("built", false, false).unwrap();
    assert_eq!(
        (refused.switched, refused.conflicts),
        (
            false,
            vec!["index.md".to_string(), "public/index.html".to_string()]
        )
    );
    assert_eq!(read(&f.local, "public/index.html"), "built here\n");

    client.revert_file("index.md").unwrap();
    // The same build again.
    write(&f.local, "public/index.html", "committed build\n");
    assert!(
        client
            .checkout_branch("built", false, false)
            .unwrap()
            .switched
    );
    assert_eq!(read(&f.local, "public/only-here.html"), "built here\n");
}

fn left_out(client: &Client) -> Vec<String> {
    let changes = client.working_changes().unwrap();
    changes.left_out.into_iter().map(|left| left.path).collect()
}

/// Changes as git sees them, without Posto.
fn seen_by_git(root: &Path) -> Vec<String> {
    let repo = git2::Repository::open(root).unwrap();
    let mut options = git2::StatusOptions::new();
    options
        .include_untracked(true)
        .recurse_untracked_dirs(true)
        .include_ignored(false);
    let statuses = repo.statuses(Some(&mut options)).unwrap();
    let paths = statuses
        .iter()
        .map(|entry| entry.path().unwrap().to_string());
    paths.collect()
}

#[test]
fn says_what_it_left_out_and_ignores_it_when_asked() {
    let f = fixture();
    write(&f.local, "hugo.toml", "publishDir = 'öffentlich [neu]'\n");
    write(&f.local, ".gitignore", "*.log\r\nnode_modules");
    commit_files(&f, &["content/a.md"]);
    write(&f.local, "öffentlich [neu]/größe/index.html", "built\n");
    write(&f.local, "node_modules/a.js", "installed\n");
    write(&f.local, ".hugo_build.lock", "");
    write(&f.local, "content/.DS_Store", "finder");
    std::fs::create_dir(f.local.join("resources")).unwrap();
    let client = open(&f.local);
    assert_eq!(left_out(&client), ["öffentlich [neu]/", ".hugo_build.lock"]);
    assert!(paths(&client).is_empty(), "nothing is ignored silently");

    client.ignore_left_out().unwrap();
    assert_eq!(
        read(&f.local, ".gitignore"),
        "*.log\r\nnode_modules\r\n/öffentlich \\[neu]/\r\n/.hugo_build.lock\r\n"
    );
    assert_eq!(seen_by_git(&f.local), [".gitignore", "content/.DS_Store"]);
    assert!(left_out(&client).is_empty());
    assert_eq!(paths(&client), [".gitignore"]);
    let written = read(&f.local, ".gitignore");
    client.ignore_left_out().unwrap();
    assert_eq!(read(&f.local, ".gitignore"), written);
}

#[test]
fn ignoring_what_it_left_out_stays_in_the_project() {
    let f = fixture();
    commit_files(&f, &["site/astro.config.mjs", "blog/hugo.toml"]);
    let schema = "site/.astro/collections/blog.schema.json";
    write(&f.local, schema, "{}");
    write(&f.local, "site/.astro/types.d.ts", "types");
    write(&f.local, "site/dist/index.html", "built\n");
    write(&f.local, "blog/public/index.html", "built\n");
    let site = open(&f.local.join("site"));
    assert_eq!(left_out(&site), ["site/.astro/", "site/dist/"]);
    assert_eq!(
        left_out(&open(&f.local)),
        ["blog/public/", "site/.astro/", "site/dist/"]
    );
    site.ignore_left_out().unwrap();
    assert_eq!(
        read(&f.local, "site/.gitignore"),
        "/.astro/*\n!/.astro/collections/\n/dist/\n"
    );
    assert_eq!(
        seen_by_git(&f.local),
        ["blog/public/index.html", schema, "site/.gitignore"].map(String::from)
    );

    // From the folder that holds both.
    open(&f.local).ignore_left_out().unwrap();
    assert_eq!(read(&f.local, ".gitignore"), "/blog/public/\n");
}

#[test]
fn committed_output_is_not_said_to_be_left_out() {
    let f = fixture();
    commit_files(&f, &["hugo.toml", "public/index.html"]);
    write(&f.local, "public/new.html", "built\n");
    assert!(left_out(&open(&f.local)).is_empty());
}

#[test]
fn files_in_output_count_as_ignored_unless_git_tracks_them() {
    let f = fixture();
    write(&f.local, ".gitignore", "*.log\n");
    commit_files(&f, &["hugo.toml"]);
    let repo = git2::Repository::open(&f.local).unwrap();
    for file in ["public/a.html", "content/a.md", "kept.log", "other.log"] {
        write(&f.local, file, "x\n");
    }
    let mut index = repo.index().unwrap();
    index.add_path(Path::new("kept.log")).unwrap();
    index.write().unwrap();
    let path = |rel: &str| f.local.join(rel).to_str().unwrap().to_string();
    let listed = ["public/a.html", "content/a.md", "kept.log", "other.log"].map(path);
    assert_eq!(
        open(&f.local).ignored_paths(listed.to_vec()).unwrap(),
        [path("public/a.html"), path("other.log")]
    );
}

#[test]
fn reverting_a_file_with_brackets_in_its_name_reverts_only_that() {
    let f = fixture();
    commit_files(&f, &["src/pages/[slug].md", "src/pages/s.md"]);
    write(&f.local, "src/pages/[slug].md", "edited\n");
    write(&f.local, "src/pages/s.md", "edited\n");
    let client = open(&f.local);
    client.revert_file("src/pages/[slug].md").unwrap();
    assert_eq!(paths(&client), ["src/pages/s.md"]);
}

/// On `main`, with a file in the build's folder that the branch `other` has
/// another version of.
fn with_files_of_another_branch(f: &Fixture) -> Client {
    write(&f.local, "astro.config.mjs", "");
    commit_all(&f.local, "a site");
    let client = open(&f.local);
    client.checkout_branch("other", true, false).unwrap();
    write(&f.local, "dist/notes.md", "committed\n");
    commit_all(&f.local, "notes");
    client.checkout_branch("main", false, false).unwrap();
    assert!(!f.local.join("dist").exists());
    write(&f.local, "dist/notes.md", "only here\n");
    client
}

#[test]
fn switching_branches_keeps_files_that_are_left_out() {
    let f = fixture();
    let client = with_files_of_another_branch(&f);
    assert!(paths(&client).is_empty(), "it's left out");
    let refused = client.checkout_branch("other", false, false).unwrap();
    assert!(!refused.switched);
    assert_eq!(refused.conflicts, ["dist/notes.md"]);
    assert_eq!(read(&f.local, "dist/notes.md"), "only here\n");
    // Once the user has seen which they are.
    let forced = client.checkout_branch("other", false, true).unwrap();
    assert!(forced.switched);
    assert_eq!(read(&f.local, "dist/notes.md"), "committed\n");
}

#[test]
fn switching_branches_keeps_files_that_git_ignores() {
    let f = fixture();
    let client = with_files_of_another_branch(&f);
    write(&f.local, ".gitignore", "dist\n");
    let refused = client.checkout_branch("other", false, false).unwrap();
    assert_eq!(refused.conflicts, ["dist/notes.md"]);
    assert_eq!(read(&f.local, "dist/notes.md"), "only here\n");
}

#[test]
fn pulling_keeps_files_that_are_left_out() {
    for edited in [false, true] {
        for diverged in [false, true] {
            let f = fixture();
            commit_files(&f, &["astro.config.mjs"]);
            open(&f.other).pull().unwrap();
            server_change(&f, "dist/notes.md", "from the server\n", "notes");
            write(&f.local, "dist/notes.md", "only here\n");
            if diverged {
                write(&f.local, "posts/second.md", "mine\n");
                let repo = git2::Repository::open(&f.local).unwrap();
                let mut index = repo.index().unwrap();
                index.add_path(Path::new("posts/second.md")).unwrap();
                index.write().unwrap();
                let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
                let (sig, head) = (repo.signature().unwrap(), repo.head().unwrap());
                let head = head.peel_to_commit().unwrap();
                repo.commit(Some("HEAD"), &sig, &sig, "mine", &tree, &[&head])
                    .unwrap();
            }
            if edited {
                write(&f.local, "index.md", "edited\n");
            }
            let before = head_oid(&f.local);
            let error = open(&f.local).pull().unwrap_err();
            assert!(error.contains("dist/notes.md"), "{error}");
            assert_eq!(read(&f.local, "dist/notes.md"), "only here\n");
            assert_eq!(head_oid(&f.local), before);
            let index = if edited { "edited\n" } else { "# home\n" };
            assert_eq!(read(&f.local, "index.md"), index);
        }
    }
}
