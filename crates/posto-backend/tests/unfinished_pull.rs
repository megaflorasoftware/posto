//! Opening a site after Posto died during an update, when the user's changes
//! were only in git's stash.

mod git_common;

use git_common::*;
use posto_backend::git::Client;
use posto_backend::media::media_publish_recover;
use posto_backend::media::publish::RecoveryOutcome;
use std::collections::BTreeMap;
use std::path::Path;

/// How far the update had come.
#[derive(Clone, Copy, Debug, PartialEq)]
enum At {
    /// The changes were in the stash, and still in the files.
    Stashed,
    Cleared,
    /// Some of the server's files were written.
    PartlyWritten,
    /// All were, but the branch hadn't moved.
    Written,
    Landed,
    /// Some of the changes were back.
    PartlyBack,
    /// All were, and only the stash was left to drop.
    Back,
}

const UNLANDED: [At; 4] = [At::Stashed, At::Cleared, At::PartlyWritten, At::Written];
const LANDED: [At; 3] = [At::Landed, At::PartlyBack, At::Back];

const LINES: &str = "one\ntwo\nthree\nfour\nfive\nsix\nseven\n";

/// Every kind of change, by the user and by the server.
const YOURS: &[(&str, Option<&str>)] = &[
    ("index.md", Some("# home, yours\n")),
    ("posts/first.md", Some("yours\n")),
    ("long.md", Some("ONE\ntwo\nthree\nfour\nfive\nsix\nseven\n")),
    ("gone.md", None),
    ("theirs-deleted.md", Some("yours, kept\n")),
    ("new [1].md", Some("new\n")),
    ("both.md", Some("both, yours\n")),
    ("same.md", Some("same\n")),
];
const THEIRS: &[(&str, Option<&str>)] = &[
    ("posts/first.md", Some("theirs\n")),
    ("long.md", Some("one\ntwo\nthree\nfour\nfive\nsix\nSEVEN\n")),
    ("theirs-deleted.md", None),
    ("both.md", Some("both, theirs\n")),
    ("same.md", Some("same\n")),
    ("other.md", Some("other\n")),
    ("untouched.md", Some("untouched, theirs\n")),
];
/// What they come to together.
const TOGETHER: &[(&str, Option<&str>)] = &[
    ("index.md", Some("# home, yours\n")),
    ("posts/first.md", Some("theirs\n")),
    ("posts/first (yours).md", Some("yours\n")),
    ("long.md", Some("ONE\ntwo\nthree\nfour\nfive\nsix\nSEVEN\n")),
    ("gone.md", None),
    ("theirs-deleted.md", Some("yours, kept\n")),
    ("new [1].md", Some("new\n")),
    ("both.md", Some("both, theirs\n")),
    ("both (yours).md", Some("both, yours\n")),
    ("same.md", Some("same\n")),
    ("other.md", Some("other\n")),
    ("untouched.md", Some("untouched, theirs\n")),
];

fn put(root: &Path, files: &[(&str, Option<&str>)]) {
    for (path, content) in files {
        match content {
            Some(content) => write(root, path, content),
            None => {
                let _ = std::fs::remove_file(root.join(path));
            }
        }
    }
}

fn files(root: &Path) -> BTreeMap<String, String> {
    fn collect(dir: &Path, root: &Path, found: &mut BTreeMap<String, String>) {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if entry.file_name() == ".git" {
                continue;
            } else if path.is_dir() {
                collect(&path, root, found);
            } else {
                let name = path.strip_prefix(root).unwrap().to_string_lossy();
                found.insert(name.into_owned(), std::fs::read_to_string(&path).unwrap());
            }
        }
    }
    let mut found = BTreeMap::new();
    collect(root, root, &mut found);
    found
}

/// A site with both changes, where the server's were fetched.
fn site() -> Fixture {
    let f = fixture();
    for (path, content) in [
        ("long.md", LINES),
        ("gone.md", "gone\n"),
        ("theirs-deleted.md", "deleted\n"),
        ("untouched.md", "untouched\n"),
    ] {
        write(&f.other, path, content);
    }
    commit_all(&f.other, "more");
    push(&f.other);
    Client::open(f.local.to_str().unwrap())
        .unwrap()
        .pull()
        .unwrap();
    put(&f.other, THEIRS);
    commit_all(&f.other, "theirs");
    push(&f.other);
    put(&f.local, YOURS);
    let client = Client::open(f.local.to_str().unwrap()).unwrap();
    assert!(client.fetch_and_check_behind().unwrap());
    f
}

fn stash(repo: &mut git2::Repository, message: &str) {
    let signature = repo.signature().unwrap();
    let flags = Some(git2::StashFlags::INCLUDE_UNTRACKED);
    repo.stash_save(&signature, message, flags).unwrap();
}

/// A site as Posto left it when it died.
fn died(at: At) -> Fixture {
    let f = site();
    let mut repo = git2::Repository::open(&f.local).unwrap();
    stash(&mut repo, "posto-fetch");
    match at {
        At::Stashed => put(&f.local, YOURS),
        At::Cleared => {}
        At::PartlyWritten => put(&f.local, &THEIRS[..4]),
        At::Written => {
            put(&f.local, THEIRS);
            let upstream = repo.revparse_single("refs/remotes/origin/main").unwrap();
            let mut index = repo.index().unwrap();
            index.read_tree(&upstream.peel_to_tree().unwrap()).unwrap();
            index.write().unwrap();
        }
        At::Landed | At::PartlyBack | At::Back => {
            let upstream = repo.revparse_single("refs/remotes/origin/main").unwrap();
            repo.reset(&upstream, git2::ResetType::Hard, None).unwrap();
            match at {
                At::PartlyBack => put(&f.local, &TOGETHER[..6]),
                At::Back => put(&f.local, TOGETHER),
                _ => {}
            }
        }
    }
    f
}

fn recover(f: &Fixture) -> RecoveryOutcome {
    media_publish_recover(f.local.to_string_lossy().into_owned()).unwrap()
}

fn stashes(f: &Fixture) -> usize {
    stash_count(git2::Repository::open(&f.local).unwrap())
}

fn with(
    mut files: BTreeMap<String, String>,
    changes: &[(&str, Option<&str>)],
) -> BTreeMap<String, String> {
    for (path, content) in changes {
        match content {
            Some(content) => files.insert(path.to_string(), content.to_string()),
            None => files.remove(*path),
        };
    }
    files
}

#[test]
fn changes_come_back_wherever_an_update_stopped() {
    let before = files(&site().local);
    for at in UNLANDED {
        let f = died(at);
        let outcome = recover(&f);
        assert_eq!(files(&f.local), before, "{at:?}");
        // Nothing was missing yet, so it needn't say anything.
        let told = matches!(outcome, RecoveryOutcome::Restored { .. });
        assert!(told || at == At::Stashed, "{at:?}: {outcome:?}");
    }
    let landed = with(files(&site().other), TOGETHER);
    for at in LANDED {
        let f = died(at);
        recover(&f);
        assert_eq!(files(&f.local), landed, "{at:?}");
    }
}

#[test]
fn an_update_goes_on_from_there_as_if_nothing_happened() {
    let expected = {
        let f = site();
        let mut client = Client::open(f.local.to_str().unwrap()).unwrap();
        let message = client.pull().unwrap();
        assert!(message.contains("both (yours).md"), "{message}");
        (files(&f.local), status_pairs(&client))
    };
    assert_eq!(expected.0, with(files(&site().other), TOGETHER));
    for at in UNLANDED.into_iter().chain(LANDED) {
        let f = died(at);
        recover(&f);
        // Once more does nothing.
        assert_eq!(recover(&f), RecoveryOutcome::Clean, "{at:?}");
        assert_eq!(stashes(&f), 0, "{at:?}");
        let mut client = Client::open(f.local.to_str().unwrap()).unwrap();
        client.pull().unwrap();
        assert_eq!(files(&f.local), expected.0, "{at:?}");
        assert_eq!(status_pairs(&client), expected.1, "{at:?}");
    }
}

#[test]
fn what_was_written_since_stays() {
    let f = died(At::Landed);
    write(&f.local, "index.md", "written since\n");
    write(&f.local, "new [1].md", "another new one\n");
    let RecoveryOutcome::Restored { message } = recover(&f) else {
        panic!("restored");
    };
    assert!(message.contains("index (yours).md"), "{message}");
    assert_eq!(read(&f.local, "index.md"), "written since\n");
    assert_eq!(read(&f.local, "index (yours).md"), "# home, yours\n");
    assert_eq!(read(&f.local, "new [1].md"), "another new one\n");
    assert_eq!(read(&f.local, "new [1] (yours).md"), "new\n");
}

#[test]
fn other_stashes_are_not_postos_to_touch() {
    let f = died(At::Landed);
    let mut repo = git2::Repository::open(&f.local).unwrap();
    for (content, message) in [("mine\n", "my work"), ("mine too\n", "before posto-fetch")] {
        write(&f.local, "index.md", content);
        stash(&mut repo, message);
    }
    recover(&f);
    assert_eq!(read(&f.local, "index.md"), "# home, yours\n");
    assert_eq!(stashes(&f), 2);
    assert_eq!(recover(&f), RecoveryOutcome::Clean);
    assert_eq!(stashes(&f), 2);
}

#[test]
fn changes_wait_for_their_own_branch() {
    let f = died(At::Cleared);
    let repo = git2::Repository::open(&f.local).unwrap();
    let head = repo.head().unwrap().peel_to_commit().unwrap();
    repo.branch("other", &head, false).unwrap();
    repo.set_head("refs/heads/other").unwrap();
    let before = files(&f.local);
    let RecoveryOutcome::Blocked { message } = recover(&f) else {
        panic!("blocked");
    };
    assert!(message.contains("Switch to main"), "{message}");
    assert_eq!((files(&f.local), stashes(&f)), (before, 1));
    repo.set_head("refs/heads/main").unwrap();
    assert!(matches!(recover(&f), RecoveryOutcome::Restored { .. }));
    assert_eq!(read(&f.local, "index.md"), "# home, yours\n");
}

/// The user's commits that aren't on the server yet.
#[test]
fn a_merge_that_was_cut_short_is_undone() {
    let f = site();
    let mut repo = git2::Repository::open(&f.local).unwrap();
    stash(&mut repo, "posto-fetch");
    write(&f.local, "mine.md", "committed\n");
    commit_all(&f.local, "mine");
    put(&f.local, YOURS);
    // Its first stash was of another commit.
    repo.stash_drop(0).unwrap();
    let before = files(&f.local);
    stash(&mut repo, "posto-fetch");
    put(&f.local, THEIRS);
    recover(&f);
    assert_eq!(files(&f.local), before);
}

/// Git leaves its own locks when Posto dies, which nobody else can have made.
#[test]
fn only_locks_from_a_dead_posto_are_removed() {
    let held = |f: &Fixture| write(&f.local, ".git/posto/publish.lock", "held\n");
    let locks = [".git/index.lock", ".git/refs/stash.lock"];
    let f = died(At::Landed);
    held(&f);
    for lock in locks {
        write(&f.local, lock, "");
    }
    assert!(matches!(recover(&f), RecoveryOutcome::Restored { .. }));
    assert!(!locks.iter().any(|lock| f.local.join(lock).exists()));

    // Posto was closed as usual, so another program is at work.
    let f = died(At::Landed);
    for lock in locks {
        write(&f.local, lock, "");
    }
    assert!(matches!(recover(&f), RecoveryOutcome::Blocked { .. }));
    assert!(locks.iter().all(|lock| f.local.join(lock).exists()));
    assert_eq!(stashes(&f), 1);
    for lock in locks {
        std::fs::remove_file(f.local.join(lock)).unwrap();
    }
    recover(&f);
    assert_eq!(read(&f.local, "index.md"), "# home, yours\n");
}

/// Pulls in the site of [`an_update_can_be_killed_at_any_moment`].
#[test]
#[ignore = "is started, and killed, by another test"]
fn victim() {
    let root = std::env::var("POSTO_VICTIM").expect("POSTO_VICTIM");
    let _ = Client::open(&root).unwrap().pull_fetched();
}

/// Kills an update for real, at `POSTO_KILLS` moments spread over it.
#[test]
#[cfg(unix)]
fn an_update_can_be_killed_at_any_moment() {
    let kills = std::env::var("POSTO_KILLS").ok();
    let kills: u32 = kills.and_then(|kills| kills.parse().ok()).unwrap_or(12);
    let test = std::env::current_exe().unwrap();
    let pull = |f: &Fixture| {
        let mut command = std::process::Command::new(&test);
        command.args(["--ignored", "--exact", "victim", "--quiet"]);
        command.env("POSTO_VICTIM", &f.local);
        command.stdout(std::process::Stdio::null());
        command.spawn().unwrap()
    };
    let whole = site();
    let started = std::time::Instant::now();
    pull(&whole).wait().unwrap();
    let takes = started.elapsed();
    let expected = files(&whole.local);
    let kill = |kill: u32| {
        let f = site();
        let mut child = pull(&f);
        std::thread::sleep(takes * kill / kills);
        child.kill().unwrap();
        child.wait().unwrap();
        let interrupted = stashes(&f) > 0;
        let at = format!("kill {kill} of {kills}");
        let outcome = recover(&f);
        let blocked = matches!(outcome, RecoveryOutcome::Blocked { .. });
        assert!(!blocked, "{at}: {outcome:?}");
        assert_eq!(stashes(&f), 0, "{at}");
        let mut client = Client::open(f.local.to_str().unwrap()).unwrap();
        client.pull_fetched().expect(&at);
        assert_eq!(files(&f.local), expected, "{at}");
        interrupted
    };
    const AT_ONCE: u32 = 6;
    let interrupted: usize = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..AT_ONCE)
            .map(|first| {
                let kill = &kill;
                let own = (first..kills).step_by(AT_ONCE as usize);
                scope.spawn(move || own.filter(|number| kill(*number)).count())
            })
            .collect();
        threads
            .into_iter()
            .map(|thread| thread.join().unwrap())
            .sum()
    });
    println!("{interrupted} of {kills} left a stash; an update took {takes:?}");
}
