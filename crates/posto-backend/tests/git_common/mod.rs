//! Git repositories in temporary directories, with a local bare "origin".

// Not every test file uses all of it.
#![allow(dead_code)]

use posto_backend::git::Client;
use std::path::{Path, PathBuf};

pub struct Fixture {
    pub dir: tempfile::TempDir,
    /// The user's clone (what posto operates on).
    pub local: PathBuf,
    /// A second clone standing in for "someone else" / the server side.
    pub other: PathBuf,
    pub origin: PathBuf,
}

pub fn init_user(repo: &git2::Repository, name: &str) {
    let mut config = repo.config().unwrap();
    config.set_str("user.name", name).unwrap();
    config
        .set_str("user.email", &format!("{name}@example.com"))
        .unwrap();
}

pub fn commit_all(repo_path: &Path, message: &str) {
    let repo = git2::Repository::open(repo_path).unwrap();
    let mut index = repo.index().unwrap();
    index
        .add_all(["*"].iter(), git2::IndexAddOption::DEFAULT, None)
        .unwrap();
    index.update_all(["*"].iter(), None).unwrap();
    index.write().unwrap();
    let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
    let sig = repo.signature().unwrap();
    let parents: Vec<git2::Commit> = repo
        .head()
        .ok()
        .and_then(|h| h.peel_to_commit().ok())
        .into_iter()
        .collect();
    let parent_refs: Vec<&git2::Commit> = parents.iter().collect();
    repo.commit(Some("HEAD"), &sig, &sig, message, &tree, &parent_refs)
        .unwrap();
}

pub fn push(repo_path: &Path) {
    let repo = git2::Repository::open(repo_path).unwrap();
    let mut remote = repo.find_remote("origin").unwrap();
    remote
        .push(&["refs/heads/main:refs/heads/main"], None)
        .unwrap();
    // Keep the remote-tracking ref current, as a fetch would.
    repo.reference(
        "refs/remotes/origin/main",
        repo.head().unwrap().target().unwrap(),
        true,
        "test push",
    )
    .unwrap();
}

pub fn write(root: &Path, rel: &str, content: &str) {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

pub fn read(root: &Path, rel: &str) -> String {
    std::fs::read_to_string(root.join(rel)).unwrap()
}

pub fn clone(origin: &Path, dest: &Path, user: &str) -> git2::Repository {
    let repo = git2::build::RepoBuilder::new()
        .clone(origin.to_str().unwrap(), dest)
        .unwrap();
    init_user(&repo, user);
    repo
}

/// Bare origin holding one initial commit, plus two clones of it.
pub fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let origin = dir.path().join("origin.git");
    let mut init_opts = git2::RepositoryInitOptions::new();
    init_opts.bare(true).initial_head("main");
    git2::Repository::init_opts(&origin, &init_opts).unwrap();

    // Seed the origin through a scratch clone so both real clones start with
    // history and an upstream.
    let seed = dir.path().join("seed");
    let mut seed_opts = git2::RepositoryInitOptions::new();
    seed_opts.initial_head("main");
    let seed_repo = git2::Repository::init_opts(&seed, &seed_opts).unwrap();
    init_user(&seed_repo, "seed");
    seed_repo
        .remote("origin", origin.to_str().unwrap())
        .unwrap();
    write(&seed, "index.md", "# home\n");
    write(&seed, "posts/first.md", "first\n");
    commit_all(&seed, "initial");
    push(&seed);

    let local = dir.path().join("local");
    let other = dir.path().join("other");
    clone(&origin, &local, "local");
    clone(&origin, &other, "other");
    Fixture {
        dir,
        local,
        other,
        origin,
    }
}

/// Publishes a change from the "other" clone, so `local` is behind.
pub fn server_change(f: &Fixture, rel: &str, content: &str, message: &str) {
    write(&f.other, rel, content);
    commit_all(&f.other, message);
    push(&f.other);
}

pub fn origin_main(f: &Fixture) -> git2::Oid {
    git2::Repository::open(&f.origin)
        .unwrap()
        .find_reference("refs/heads/main")
        .unwrap()
        .target()
        .unwrap()
}

pub fn head_oid(repo_path: &Path) -> git2::Oid {
    git2::Repository::open(repo_path)
        .unwrap()
        .head()
        .unwrap()
        .target()
        .unwrap()
}

pub fn status_pairs(client: &Client) -> Vec<(String, String)> {
    let mut pairs: Vec<(String, String)> = client
        .changed_files()
        .unwrap()
        .into_iter()
        .map(|file| (file.status, file.path))
        .collect();
    pairs.sort();
    pairs
}

pub fn stash_count(mut repo: git2::Repository) -> usize {
    let mut count = 0;
    repo.stash_foreach(|_, _, _| {
        count += 1;
        true
    })
    .unwrap();
    count
}
