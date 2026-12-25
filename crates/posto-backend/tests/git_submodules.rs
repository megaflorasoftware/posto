//! Sites with a repository in them, such as a theme that's a submodule. Posto
//! doesn't show what changes about those, so it doesn't publish it either.

mod git_common;

use git_common::*;
use posto_backend::git::Client;
use posto_backend::media::media_publish_recover;
use std::path::{Path, PathBuf};

const THEME: &str = "themes/mine";

fn open(root: &Path) -> Client {
    Client::open(root.to_str().unwrap()).unwrap()
}

/// Has the next commit in a repository record `theme` for the submodule.
fn record(root: &Path, theme: git2::Oid) {
    let mut index = git2::Repository::open(root).unwrap().index().unwrap();
    let zero = git2::IndexTime::new(0, 0);
    index
        .add(&git2::IndexEntry {
            ctime: zero,
            mtime: zero,
            dev: 0,
            ino: 0,
            mode: 0o160000,
            uid: 0,
            gid: 0,
            file_size: 0,
            id: theme,
            flags: 0,
            flags_extended: 0,
            path: THEME.into(),
        })
        .unwrap();
    index.write().unwrap();
}

/// What HEAD, and git's index, have for the submodule.
fn recorded(root: &Path) -> (Option<git2::Oid>, Option<git2::Oid>) {
    let repo = git2::Repository::open(root).unwrap();
    let head = repo.head().unwrap().peel_to_tree().unwrap();
    let index = repo.index().unwrap();
    (
        head.get_path(Path::new(THEME)).ok().map(|found| found.id()),
        index.get_path(Path::new(THEME), 0).map(|found| found.id),
    )
}

struct Themed {
    f: Fixture,
    theme: PathBuf,
    versions: [git2::Oid; 2],
}

/// Commits in another clone, which has the submodule but not its files.
fn commit_there(themed: &Themed, theme: git2::Oid, files: &[(&str, &str)]) {
    let other = &themed.f.other;
    std::fs::create_dir_all(other.join(THEME)).unwrap();
    for (path, content) in files {
        write(other, path, content);
    }
    commit_all(other, "files");
    record(other, theme);
    let repo = git2::Repository::open(other).unwrap();
    let tree = repo.index().unwrap().write_tree().unwrap();
    let tree = repo.find_tree(tree).unwrap();
    let head = repo.head().unwrap().peel_to_commit().unwrap();
    let signature = repo.signature().unwrap();
    let to = Some("HEAD");
    repo.commit(to, &signature, &signature, "theme", &tree, &[&head])
        .unwrap();
    push(other);
}

/// A site with a theme that the server has a newer version of, along with
/// `files`.
fn themed(files: &[(&str, &str)]) -> Themed {
    let f = fixture();
    let theme = f.dir.path().join("theme");
    let repo = git2::Repository::init(&theme).unwrap();
    init_user(&repo, "theme");
    let versions = ["one\n", "two\n"].map(|content| {
        write(&theme, "theme.toml", content);
        commit_all(&theme, "theme");
        head_oid(&theme)
    });
    let themed = Themed { f, theme, versions };
    let modules = "[submodule \"mine\"]\n\tpath = themes/mine\n\turl = ../theme\n";
    commit_there(&themed, versions[0], &[(".gitmodules", modules)]);
    open(&themed.f.local).pull().unwrap();
    let local = &themed.f.local;
    let _ = std::fs::remove_dir(local.join(THEME));
    let checkout = clone(&themed.theme, &local.join(THEME), "local");
    checkout.set_head_detached(versions[0]).unwrap();
    checkout
        .checkout_head(Some(git2::build::CheckoutBuilder::new().force()))
        .unwrap();
    commit_there(&themed, versions[1], files);
    themed
}

#[test]
fn a_theme_update_from_the_server_is_not_undone() {
    let themed = themed(&[]);
    let (local, [_, new]) = (&themed.f.local, themed.versions);
    let mut client = open(local);
    let message = client.pull().unwrap();
    // The theme itself has to be fetched from its own server.
    assert!(message.contains(THEME), "{message}");
    assert_eq!(read(local, "themes/mine/theme.toml"), "one\n");
    assert_eq!(recorded(local), (Some(new), Some(new)));
    assert_eq!(status_pairs(&client), []);
    write(local, "index.md", "mine\n");
    client.publish("Mine").unwrap();
    assert_eq!(recorded(local), (Some(new), Some(new)));
    assert_eq!(status_pairs(&client), []);
    assert_eq!(head_oid(local), origin_main(&themed.f));
    // And there's nothing to say when it's there.
    let there = git2::Repository::open(local.join(THEME)).unwrap();
    there.set_head_detached(new).unwrap();
    open(&themed.f.other).pull().unwrap();
    server_change(&themed.f, "index.md", "theirs\n", "more");
    assert_eq!(client.pull().unwrap(), posto_backend::git::UPDATED);
}

#[test]
fn a_theme_without_its_folder_is_not_removed() {
    let themed = themed(&[]);
    let (local, [_, old]) = (&themed.f.local, themed.versions);
    let mut client = open(local);
    client.pull().unwrap();
    std::fs::remove_dir_all(local.join(THEME)).unwrap();
    write(local, "index.md", "mine\n");
    assert_eq!(status_pairs(&client), [("M".into(), "index.md".into())]);
    client.publish("Mine").unwrap();
    assert_eq!(recorded(local), (Some(old), Some(old)));
}

/// Git would commit no more of it than its version.
#[test]
fn a_repository_that_is_no_submodule_stops_a_publish() {
    let f = fixture();
    clone(&f.origin, &f.local.join(THEME), "local");
    let client = open(&f.local);
    assert_eq!(
        status_pairs(&client),
        [("??".into(), "themes/mine/".into())]
    );
    let error = client.publish("Theme").unwrap_err();
    assert!(
        error.starts_with("themes/mine is a git repository"),
        "{error}"
    );
    std::fs::remove_dir_all(f.local.join(THEME).join(".git")).unwrap();
    client.publish("Theme").unwrap();
    assert_eq!(status_pairs(&client), []);
}

#[test]
fn an_update_that_moved_a_theme_can_be_cut_short() {
    for landed in [false, true] {
        let themed = themed(&[("index.md", "theirs\n")]);
        let (local, [old, new]) = (&themed.f.local, themed.versions);
        write(local, "index.md", "mine\n");
        let client = open(local);
        client.fetch_and_check_behind().unwrap();
        let mut repo = git2::Repository::open(local).unwrap();
        let signature = repo.signature().unwrap();
        repo.stash_save(&signature, "posto-update", None).unwrap();
        let upstream = repo.revparse_single("refs/remotes/origin/main").unwrap();
        if landed {
            repo.reset(&upstream, git2::ResetType::Hard, None).unwrap();
        } else {
            write(local, "index.md", "theirs\n");
            record(local, new);
        }
        media_publish_recover(local.to_string_lossy().into_owned()).unwrap();
        let expected = if landed { new } else { old };
        assert_eq!(recorded(local), (Some(expected), Some(expected)));
        assert_eq!(stash_count(git2::Repository::open(local).unwrap()), 0);
        let mine = if landed {
            "index (yours).md"
        } else {
            "index.md"
        };
        assert_eq!(read(local, mine), "mine\n");
        assert_eq!(read(local, "themes/mine/theme.toml"), "one\n");
    }
}
