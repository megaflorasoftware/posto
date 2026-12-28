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
    record_at(root, THEME, theme);
}

fn record_at(root: &Path, path: &str, theme: git2::Oid) {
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
            path: path.into(),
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
    // Not as long as what the page had. Git takes a file that's as long, and written in the
    // same few milliseconds, for the one it knows.
    let theirs = "theirs by now\n";
    for landed in [false, true] {
        let themed = themed(&[("index.md", theirs)]);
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
            write(local, "index.md", theirs);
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

/// One that nobody has.
fn another_version() -> git2::Oid {
    git2::Oid::from_str(&"a".repeat(40)).unwrap()
}

fn listed(status: &str, path: &str) -> (String, String) {
    (status.into(), path.into())
}

#[test]
fn a_version_that_was_staged_is_listed_and_published() {
    let themed = themed(&[]);
    let (local, [_, new]) = (&themed.f.local, themed.versions);
    let mut client = open(local);
    client.pull().unwrap();
    let staged = another_version();
    record(local, staged);
    assert_eq!(status_pairs(&client), [listed("M", THEME)]);
    // Reverting it is only about what's staged.
    client.revert_file_with_status(THEME, Some("M")).unwrap();
    assert_eq!(recorded(local), (Some(new), Some(new)));
    assert_eq!(read(local, "themes/mine/theme.toml"), "one\n");
    assert_eq!(status_pairs(&client), []);
    record(local, staged);
    client.publish("Theme").unwrap();
    assert_eq!(recorded(local), (Some(staged), Some(staged)));
    assert_eq!(status_pairs(&client), []);
    // So is one that goes.
    let mut index = git2::Repository::open(local).unwrap().index().unwrap();
    index.remove_path(Path::new(THEME)).unwrap();
    index.write().unwrap();
    std::fs::remove_dir_all(local.join(THEME)).unwrap();
    assert_eq!(status_pairs(&client), [listed("D", THEME)]);
    client.publish("No theme").unwrap();
    assert_eq!(recorded(local), (None, None));
}

/// Whatever way an update takes, and also when it's cut short.
#[test]
fn what_was_staged_stays_so_after_an_update() {
    const OTHER: &str = "themes/other";
    for way in ["forward", "edited", "merged", "cleared", "landed"] {
        for removes in [false, true] {
            let themed = themed(&[]);
            let (local, [_, new]) = (&themed.f.local, themed.versions);
            open(local).pull().unwrap();
            if way == "merged" {
                write(local, "mine.md", "mine\n");
                commit_all(local, "mine");
                // That staged the version in the folder.
                record(local, new);
                commit_all_staged(local);
            }
            server_change(&themed.f, "index.md", "theirs\n", "more");
            // Git can't stash one that's new, so it isn't in there.
            let adds = way != "cleared" && way != "landed";
            if adds {
                clone(&themed.theme, &local.join(OTHER), "local");
                record_at(local, OTHER, new);
            }
            let staged = another_version();
            if removes {
                let mut index = git2::Repository::open(local).unwrap().index().unwrap();
                index.remove_path(Path::new(THEME)).unwrap();
                index.write().unwrap();
                std::fs::remove_dir_all(local.join(THEME)).unwrap();
            } else {
                record(local, staged);
            }
            if way != "forward" && way != "merged" {
                write(local, "index.md", "mine\n");
            }
            let mut client = open(local);
            if !adds {
                client.fetch_and_check_behind().unwrap();
                let mut repo = git2::Repository::open(local).unwrap();
                let signature = repo.signature().unwrap();
                repo.stash_save(&signature, "posto-update", None).unwrap();
                if way == "landed" {
                    let upstream = repo.revparse_single("refs/remotes/origin/main").unwrap();
                    repo.reset(&upstream, git2::ResetType::Hard, None).unwrap();
                }
                media_publish_recover(local.to_string_lossy().into_owned()).unwrap();
            } else {
                client.pull().unwrap();
            }
            let at = format!("{way}, {removes}");
            let expected = if removes { None } else { Some(staged) };
            assert_eq!(recorded(local).1, expected, "{at}");
            let status = if removes { "D" } else { "M" };
            let shown = status_pairs(&client);
            assert!(shown.contains(&listed(status, THEME)), "{at}: {shown:?}");
            if adds {
                assert!(shown.contains(&listed("A", OTHER)), "{at}: {shown:?}");
                assert_eq!(read(local, "themes/other/theme.toml"), "two\n", "{at}");
            }
        }
    }
}

/// Commits what's staged, and nothing else.
fn commit_all_staged(root: &Path) {
    let repo = git2::Repository::open(root).unwrap();
    let tree = repo.index().unwrap().write_tree().unwrap();
    let tree = repo.find_tree(tree).unwrap();
    let head = repo.head().unwrap().peel_to_commit().unwrap();
    let signature = repo.signature().unwrap();
    let to = Some("HEAD");
    repo.commit(to, &signature, &signature, "staged", &tree, &[&head])
        .unwrap();
}

#[test]
fn a_version_staged_here_and_updated_there_is_told() {
    let themed = themed(&[]);
    let (local, [_, new]) = (&themed.f.local, themed.versions);
    let staged = another_version();
    record(local, staged);
    let mut client = open(local);
    let message = client.pull().unwrap();
    assert!(message.contains("still staged"), "{message}");
    assert_eq!(recorded(local), (Some(new), Some(staged)));
    assert_eq!(status_pairs(&client), [listed("M", THEME)]);

    // Another branch with another version.
    let repo = git2::Repository::open(local).unwrap();
    let old = repo.head().unwrap().peel_to_commit().unwrap();
    let old = old.parent(0).unwrap();
    repo.branch("old", &old, false).unwrap();
    let outcome = client.checkout_branch("old", false, false).unwrap();
    assert_eq!(
        (outcome.switched, outcome.conflicts),
        (false, vec![THEME.to_string()])
    );
    assert_eq!(recorded(local), (Some(new), Some(staged)));
    // And one with the same.
    let head = repo.head().unwrap().peel_to_commit().unwrap();
    repo.branch("same", &head, false).unwrap();
    assert!(
        client
            .checkout_branch("same", false, false)
            .unwrap()
            .switched
    );
    assert_eq!(recorded(local), (Some(new), Some(staged)));
}
