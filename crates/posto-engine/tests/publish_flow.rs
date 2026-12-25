//! Publishing, previewing, pulling and switching branches, against real git
//! repositories with a local bare remote (the behaviours of
//! useGitSync.test.ts, cdn-publish-flow.test.tsx and useBranches.test.ts).

mod media_common;

use media_common::{commit_all, FakeMedia, Site};
use posto_backend::git::ChangedFile;
use posto_core::{FileGroup, SiteConfig};
use posto_engine::media::media_io::{MediaCredential, MediaInspection, MediaPublishSummary};
use posto_engine::publish::branches::{
    checkout, conflict_dialog, current_branch, list_branches, Branches, SwitchResult,
};
use posto_engine::publish::cdn_plan::{plan_cdn_publish, CdnPlanWarning, CdnPublishPlan};
use posto_engine::publish::git_sync::{
    check_upstream, fetch_changes, local_changes, preview_media_plan, recover_interrupted_publish,
    revert_change, CredentialRequest, GitSync, MediaPublishState, PublishOutcome, PublishRun,
    PublishStage, PublishStep, Severity, StatusMessage,
};
use posto_engine::publish::publish_modal::{
    close_action, left_out_note, publish_dialog, status_badge, CloseAction, PublishBody,
    DEFAULT_COMMIT_MESSAGE,
};
use posto_engine::publish::publish_notes::{kept_copy_notes, publish_stage_label, upload_notes};
use serde_json::json;
use std::sync::{Arc, Mutex};

fn config(with_library: bool) -> SiteConfig {
    let mut value = json!({
        "media": [],
        "content": [],
        "cdnSources": [{
            "name": "cdn",
            "label": "Media CDN",
            "provider": "bunny",
            "bucket": "site-media",
            "prefix": "images",
            "publicUrl": "https://media.example.com",
        }],
    });
    if with_library {
        value["mediaLibraries"] = json!([{
            "collection": "photos",
            "base": "src/data/photos",
            "patterns": ["**/*.yaml"],
            "metadataExtensions": ["yaml"],
            "imageFieldPath": ["src"],
            "mediaSource": "cdn",
            "fields": [{ "name": "src", "type": "image" }, { "name": "alt", "type": "string" }],
        }]);
    }
    serde_json::from_value(value).expect("config")
}

/// A site with one library image waiting for the CDN, committed and pushed.
fn cdn_site() -> (Site, tempfile::TempDir, FakeMedia) {
    let site = Site::new();
    site.write("index.md", "# Home\n");
    site.write("src/data/photos/harbor.jpg", "IMAGE");
    site.write(
        "src/data/photos/harbor.yaml",
        "src: ./harbor.jpg\nalt: Harbor\n",
    );
    let remote = site.init_git();
    let mut media = FakeMedia::default();
    media.inspections.insert(
        site.abs("src/data/photos/harbor.jpg"),
        MediaInspection {
            sha256: "1a2b3c4d".repeat(8),
            size: 10,
            content_type: "image/jpeg".to_string(),
            dimensions: None,
        },
    );
    (site, remote, media)
}

fn stages() -> (
    Arc<Mutex<Vec<PublishStage>>>,
    posto_engine::publish::git_sync::StageSink,
) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = seen.clone();
    (
        seen,
        Arc::new(move |stage| sink.lock().expect("lock").push(stage)),
    )
}

fn run(site: &Site, config: Option<SiteConfig>) -> PublishRun {
    let (_, sink) = stages();
    PublishRun::new(&site.root, "ship it", config, Vec::<FileGroup>::new(), sink)
}

fn finished(step: PublishStep) -> PublishOutcome {
    match step {
        PublishStep::Finished(outcome) => outcome,
        other => panic!("expected a finished publish, got {other:?}"),
    }
}

fn remote_commits(remote: &tempfile::TempDir) -> usize {
    let repo = git2::Repository::open_bare(remote.path()).expect("remote");
    let mut walk = repo.revwalk().expect("walk");
    for reference in repo.references().expect("refs").flatten() {
        if let Some(target) = reference.target() {
            walk.push(target).expect("push");
        }
    }
    walk.count()
}

fn secret(secret: &str) -> Option<MediaCredential> {
    Some(MediaCredential {
        access_key_id: None,
        secret: secret.to_string(),
    })
}

#[test]
fn uploads_through_the_transaction_and_reloads_content() {
    let (site, remote, media) = cdn_site();
    media.saved.lock().expect("lock").push("cdn".to_string());
    let (seen, sink) = stages();
    let mut publish = PublishRun::new(&site.root, "ship it", Some(config(true)), Vec::new(), sink);
    let outcome = finished(publish.start(&media));
    assert!(outcome.published && outcome.reload_content);
    assert_eq!(outcome.message.as_deref(), Some("ship it"));
    let requests = media.published.lock().expect("lock").clone();
    let request = &requests[0];
    assert_eq!(request.message, "ship it");
    assert_eq!(
        request
            .sources
            .iter()
            .map(|source| source.name.as_str())
            .collect::<Vec<_>>(),
        ["cdn"]
    );
    assert_eq!(request.uploads.len(), 1);
    assert_eq!(
        request.writes[0].path,
        site.abs("src/data/photos/harbor.yaml")
    );
    assert_eq!(request.removals, [site.abs("src/data/photos/harbor.jpg")]);
    assert!(request.deletes.is_empty());
    // Nothing went through a plain git publish.
    assert_eq!(remote_commits(&remote), 1);
    let seen = seen.lock().expect("lock").clone();
    assert_eq!(seen.first(), Some(&PublishStage::Planning));
    assert!(seen.contains(&PublishStage::Uploading {
        completed: 0,
        total: 1
    }));
}

#[test]
fn asks_for_a_password_retries_a_refused_one_then_continues() {
    let (site, _remote, mut media) = cdn_site();
    media.accepted_secret = Some("right".to_string());
    let mut publish = run(&site, Some(config(true)));
    let PublishStep::NeedsCredential(request) = publish.start(&media) else {
        panic!("expected a password request");
    };
    assert_eq!(
        (request.source.name.as_str(), request.error.clone()),
        ("cdn", None)
    );
    let PublishStep::NeedsCredential(retry) = publish.submit_credential(secret("wrong"), &media)
    else {
        panic!("expected another request");
    };
    assert_eq!(
        retry.error.as_deref(),
        Some("Storage refused the password.")
    );
    assert!(media.published.lock().expect("lock").is_empty());
    let outcome = finished(publish.submit_credential(secret("right"), &media));
    assert!(outcome.published);
    assert_eq!(
        media.called("save_credential").last().map(String::as_str),
        Some("save_credential cdn images")
    );
    assert_eq!(media.published.lock().expect("lock").len(), 1);
}

#[test]
fn cancelling_the_password_prompt_uploads_and_commits_nothing() {
    let (site, remote, media) = cdn_site();
    let mut publish = run(&site, Some(config(true)));
    assert!(matches!(
        publish.start(&media),
        PublishStep::NeedsCredential(_)
    ));
    let outcome = finished(publish.submit_credential(None, &media));
    assert!(!outcome.published);
    assert_eq!((outcome.message, outcome.error), (None, None));
    assert!(media.published.lock().expect("lock").is_empty());
    assert_eq!(remote_commits(&remote), 1);
}

#[test]
fn blocking_problems_stop_publishing_before_any_upload() {
    for (astro_config, path) in [
        ("", "src/content.config.ts"),
        (
            "export default { srcDir: './app' };",
            "app/content.config.ts",
        ),
    ] {
        let (site, remote, media) = cdn_site();
        site.write("astro.config.mjs", astro_config);
        site.write(path, "image().describe(\"value=posto.media.cdn\")");
        let outcome = finished(run(&site, Some(config(false))).start(&media));
        assert!(!outcome.published);
        let blocker = format!("Publish failed: {path} assigns images");
        assert!(outcome
            .error
            .is_some_and(|error| error.starts_with(&blocker)));
        assert!(media.published.lock().expect("lock").is_empty());
        assert_eq!(remote_commits(&remote), 1);
    }
}

#[test]
fn a_build_that_names_an_image_does_not_keep_its_local_copy() {
    let (site, _remote, media) = cdn_site();
    site.write("hugo.toml", "");
    let page = "<img src=\"/photos/harbor.jpg\">";
    site.write("public/index.html", page);
    let plan = |site: &Site| {
        let preview = preview_media_plan(&site.root, Some(&config(true)), &[], &media);
        preview.plan.expect("plan")
    };
    let harbor = site.abs("src/data/photos/harbor.jpg");
    assert_eq!(plan(&site).removals, std::slice::from_ref(&harbor));

    // The same page in the site itself, or in a build it commits, does.
    site.write("layouts/index.html", page);
    let kept = plan(&site);
    assert!(kept.removals.is_empty());
    let by = "layouts/index.html".to_string();
    assert_eq!(
        kept.warnings,
        [CdnPlanWarning::Referenced { path: harbor, by }]
    );
    std::fs::remove_file(site.path("layouts/index.html")).expect("remove");
    let repo = git2::Repository::open(&site.root).expect("repo");
    commit_all(&repo, "Commit the build");
    assert!(plan(&site).removals.is_empty());
}

#[test]
fn a_build_is_left_out_of_the_changes_and_can_be_ignored() {
    let (site, remote, _media) = cdn_site();
    site.write("hugo.toml", "");
    commit_all(&git2::Repository::open(&site.root).expect("repo"), "Hugo");
    site.write("public/index.html", "http://localhost:1313/");
    site.write("public/tags/index.html", "http://localhost:1313/");
    let mut sync = GitSync::default();
    sync.set_root(Some(&site.root), None);
    sync.local_changes_loaded(&site.root, local_changes(&site.root, None));
    assert!(!sync.can_publish());
    let note = left_out_note(&sync.left_out).expect("note");
    assert_eq!(note.toggle, "public/ is left out");
    assert_eq!(note.paths, ["public/"]);

    site.write("resources/_gen/a.css", "");
    let local = local_changes(&site.root, None);
    let note = left_out_note(&local.left_out).expect("note");
    assert_eq!(note.toggle, "2 generated items are left out");

    posto_backend::git::ignore_left_out(site.root.clone()).expect("ignore");
    sync.local_changes_loaded(&site.root, local_changes(&site.root, None));
    assert_eq!(left_out_note(&sync.left_out), None);
    assert!(sync.can_publish(), "the .gitignore itself is a change");
    assert!(finished(run(&site, None).start(&FakeMedia::default())).published);
    let repo = git2::Repository::open_bare(remote.path()).expect("remote");
    let branch = current_branch(&site.root).expect("branch");
    let head = repo
        .find_reference(&format!("refs/heads/{branch}"))
        .and_then(|head| head.peel_to_tree())
        .expect("head");
    assert!(head.get_name(".gitignore").is_some() && head.get_name("public").is_none());
}

#[test]
fn a_failed_transaction_still_reloads_the_restored_files() {
    let (site, _remote, mut media) = cdn_site();
    media.saved.lock().expect("lock").push("cdn".to_string());
    media.publish_result = Some(Err("Push rejected".to_string()));
    let outcome = finished(run(&site, Some(config(true))).start(&media));
    assert_eq!(
        outcome.error.as_deref(),
        Some("Publish failed: Push rejected")
    );
    assert!(outcome.reload_content && !outcome.published);
}

#[test]
fn deletes_alone_still_publish_through_the_transaction() {
    let site = Site::new();
    site.write("index.md", "# Home\n");
    let _remote = site.init_git();
    posto_backend::media::media_record_delete(
        site.root.clone(),
        serde_json::from_value(json!({
            "sourceName": "cdn",
            "key": "images/old-1a2b3c4d.jpg",
            "url": "https://media.example.com/images/old-1a2b3c4d.jpg",
        }))
        .expect("intent"),
    )
    .expect("record");
    let mut media = FakeMedia::default();
    media.saved.lock().expect("lock").push("cdn".to_string());
    media.publish_result = Some(Ok(MediaPublishSummary {
        message: "Published.".to_string(),
        kept: Vec::new(),
        failed_deletes: vec!["images/old-1a2b3c4d.jpg".to_string()],
    }));
    let outcome = finished(run(&site, Some(config(true))).start(&media));
    let request = media.published.lock().expect("lock")[0].clone();
    assert_eq!(
        serde_json::to_value(&request.deletes).expect("json"),
        json!([{ "sourceName": "cdn", "key": "images/old-1a2b3c4d.jpg" }])
    );
    let status = outcome.status(false).expect("status");
    assert_eq!(status.severity, Severity::Success);
    assert_eq!(
        status.text,
        "Published. 1 image couldn't be deleted from the CDN and will be retried next time."
    );
}

#[test]
fn publishes_with_git_when_nothing_needs_uploading() {
    let site = Site::new();
    site.write("index.md", "# Home\n");
    let remote = site.init_git();
    site.write("index.md", "# Home again\n");
    let media = FakeMedia::default();
    let outcome = finished(run(&site, Some(config(true))).start(&media));
    assert!(outcome.published && !outcome.reload_content, "{outcome:?}");
    assert!(media.published.lock().expect("lock").is_empty());
    assert_eq!(remote_commits(&remote), 2);

    // Sites without CDN sources never plan media.
    site.write("index.md", "# Third\n");
    let plain: SiteConfig =
        serde_json::from_value(json!({ "media": [], "content": [] })).expect("config");
    let media = FakeMedia::default();
    assert!(finished(run(&site, Some(plain)).start(&media)).published);
    assert!(media.calls.lock().expect("lock").is_empty());
    assert_eq!(remote_commits(&remote), 3);
    let repo = git2::Repository::open_bare(remote.path()).expect("remote");
    let head = repo
        .find_reference(&format!(
            "refs/heads/{}",
            current_branch(&site.root).expect("branch")
        ))
        .expect("head");
    assert_eq!(
        head.peel_to_commit().expect("commit").message().ok(),
        Some("ship it")
    );
}

#[test]
fn offers_publish_when_only_a_migration_is_pending() {
    let (site, _remote, _media) = cdn_site();
    let local = local_changes(&site.root, Some(&config(true)));
    assert_eq!(local.changed.as_deref(), Some(&[][..]));
    assert_eq!(local.pending_media_count, 1);
    let mut sync = GitSync::default();
    sync.set_root(Some(&site.root), Some(&config(true)));
    sync.local_changes_loaded(&site.root, local);
    assert!(!sync.has_local_changes && sync.can_publish());

    // Outside a repository git can't say, which leaves Publish enabled.
    let loose = Site::new();
    let mut sync = GitSync::default();
    sync.set_root(Some(&loose.root), None);
    sync.local_changes_loaded(&loose.root, local_changes(&loose.root, None));
    assert!(sync.can_publish());
}

fn changed(status: &str, path: &str) -> ChangedFile {
    ChangedFile {
        status: status.to_string(),
        path: path.to_string(),
    }
}

#[test]
fn published_images_are_linked_in_every_frontmatter_format() {
    let (site, _remote, mut media) = cdn_site();
    site.write("posts/harbor.jpg", "IMAGE");
    let inspection = media.inspections[&site.abs("src/data/photos/harbor.jpg")].clone();
    media
        .inspections
        .insert(site.abs("posts/harbor.jpg"), inspection);
    let mut config = config(false);
    config.content = serde_json::from_value(json!([{
        "name": "posts", "type": "collection", "path": "posts",
        "fields": [{ "name": "cover", "type": "image", "options": { "mediaSource": "cdn" } }],
    }]))
    .expect("content");
    let files = [
        (
            "posts/toml.md",
            "+++\ndate = 2024-02-01 # c\ncover = ",
            "\n+++\nBody\n",
        ),
        ("posts/json.md", "{\"n\": 1.0, \"cover\": ", "}\nBody\n"),
        ("posts/page.njk", "---\ncover: ", "\n---\n<p>\n"),
    ];
    let mut paths = Vec::new();
    for (path, before, after) in &files {
        site.write(path, &format!("{before}\"./harbor.jpg\"{after}"));
        paths.push(posto_core::FileEntry {
            path: site.abs(path),
            ..Default::default()
        });
    }
    let groups = [FileGroup {
        files: paths,
        ..FileGroup::default()
    }];
    let plan = plan_cdn_publish(&site.root, &config, &groups, &media).expect("plan");
    assert_eq!(plan.blockers, Vec::<String>::new());
    let url = &plan.uploads[0].url;
    for (path, before, after) in &files {
        let write = plan
            .writes
            .iter()
            .find(|write| write.path == site.abs(path))
            .unwrap_or_else(|| panic!("{path} isn't rewritten"));
        assert_eq!(write.content, format!("{before}\"{url}\"{after}"));
    }
}

#[test]
fn the_change_list_shows_the_plans_rewrites_and_removals_applied() {
    let (site, _remote, media) = cdn_site();
    site.write("index.md", "# Changed\n");
    let preview = preview_media_plan(&site.root, Some(&config(true)), &[], &media);
    assert_eq!(preview.plan_error, None);
    let mut files = preview.preview_changes.expect("preview");
    files.sort_by(|a, b| a.path.cmp(&b.path));
    assert_eq!(
        files,
        [
            changed("M", "index.md"),
            changed("D", "src/data/photos/harbor.jpg"),
            changed("M", "src/data/photos/harbor.yaml"),
        ]
    );
    // A plan that changes no files keeps the plain change list.
    let plain = Site::new();
    plain.write("index.md", "# Home\n");
    let _remote = plain.init_git();
    let preview = preview_media_plan(&plain.root, Some(&config(true)), &[], &FakeMedia::default());
    assert!(preview.plan.is_some() && preview.preview_changes.is_none());
    // Without CDN sources nothing is planned.
    assert_eq!(
        preview_media_plan(&plain.root, None, &[], &FakeMedia::default()).plan,
        None
    );
}

#[test]
fn a_clean_repository_has_nothing_to_recover() {
    let (site, _remote, _media) = cdn_site();
    assert_eq!(recover_interrupted_publish(&site.root), None);
}

#[test]
fn pulls_and_ignores_results_for_another_site() {
    let (site, remote, _media) = cdn_site();
    let other = tempfile::tempdir().expect("clone dir");
    let clone =
        git2::Repository::clone(&remote.path().to_string_lossy(), other.path()).expect("clone");
    {
        let mut config = clone.config().expect("config");
        config.set_str("user.name", "Other").expect("name");
        config
            .set_str("user.email", "other@example.com")
            .expect("email");
    }
    std::fs::write(other.path().join("index.md"), "# From elsewhere\n").expect("write");
    commit_all(&clone, "Elsewhere");
    let branch = current_branch(&site.root).expect("branch");
    clone
        .find_remote("origin")
        .expect("origin")
        .push(&[format!("refs/heads/{branch}:refs/heads/{branch}")], None)
        .expect("push");

    let mut sync = GitSync::default();
    sync.set_root(Some(&site.root), None);
    let behind = check_upstream(&site.root);
    assert!(behind);
    sync.upstream_checked("/another/site", false);
    sync.upstream_checked(&site.root, behind);
    assert!(sync.behind_upstream);
    let root = sync.begin_fetch().expect("root");
    assert!(sync.pulling);
    let status = fetch_changes(&root);
    assert_eq!(status.severity, Severity::Success, "{status:?}");
    sync.fetch_finished(&root, &status);
    assert!(!sync.behind_upstream && !sync.pulling);
    assert_eq!(site.read("index.md"), "# From elsewhere\n");
    assert!(!check_upstream(&site.root));
    let loose = Site::new();
    assert!(!check_upstream(&loose.root));
    assert!(fetch_changes(&loose.root)
        .text
        .starts_with("Fetch failed: "));
}

#[test]
fn reverting_a_change_drops_it_from_the_list() {
    let (site, _remote, _media) = cdn_site();
    site.write("index.md", "# Changed\n");
    site.write("new.md", "new\n");
    let mut sync = GitSync::default();
    sync.set_root(Some(&site.root), None);
    assert!(sync.begin_load_changes(&site.root));
    sync.changes_loaded(
        &site.root,
        posto_backend::git::working_changes(site.root.clone()),
    );
    assert_eq!(sync.changes.as_ref().map(Vec::len), Some(2));
    let file = changed("M", "index.md");
    let result = revert_change(&site.root, &file);
    assert!(sync.change_reverted(&site.root, &file, result));
    assert_eq!(sync.changes, Some(vec![changed("??", "new.md")]));
    assert_eq!(site.read("index.md"), "# Home\n");
    // The list is cached for the next open.
    assert!(!sync.begin_load_changes(&site.root));
    assert!(!sync.change_reverted(&site.root, &file, Err("nope".to_string())));
    assert_eq!(sync.changes_error.as_deref(), Some("nope"));
}

#[test]
fn publishing_locks_until_it_finishes() {
    let mut sync = GitSync::default();
    assert_eq!(sync.begin_publish(), None);
    sync.set_root(Some("/site"), Some(&config(true)));
    assert_eq!(sync.begin_publish().as_deref(), Some("/site"));
    assert_eq!(sync.begin_publish(), None);
    sync.credential_requested(CredentialRequest {
        source: config(true).cdn_sources.unwrap_or_default()[0].clone(),
        error: None,
    });
    assert_eq!(sync.media.stage, Some(PublishStage::Credentials));
    sync.publish_finished(&PublishOutcome {
        error: Some("Publish failed: x".to_string()),
        ..PublishOutcome::default()
    });
    assert!(
        !sync.publishing && sync.media.credential_request.is_none() && sync.media.stage.is_none()
    );
    assert_eq!(
        sync.media.publish_error.as_deref(),
        Some("Publish failed: x")
    );
}

#[test]
fn quiet_apps_skip_the_plain_published_line() {
    let published = PublishOutcome {
        published: true,
        message: Some("Published.".to_string()),
        ..PublishOutcome::default()
    };
    assert_eq!(published.status(true), None);
    assert_eq!(
        published.status(false),
        Some(StatusMessage {
            text: "Published.".to_string(),
            severity: Severity::Success
        })
    );
    let failed = PublishOutcome {
        error: Some("Publish failed: x".to_string()),
        ..PublishOutcome::default()
    };
    assert_eq!(failed.status(true), None);
    assert_eq!(
        failed.status(false).map(|status| status.severity),
        Some(Severity::Error)
    );
    assert_eq!(PublishOutcome::default().status(false), None);
}

#[test]
fn a_refused_checkout_surfaces_the_conflict_and_force_retries_it() {
    let site = Site::new();
    site.write("src/blog/post.mdx", "main\n");
    let _remote = site.init_git();
    let main = current_branch(&site.root).expect("branch");
    checkout(&site.root, "drafts", true, false).expect("create");
    site.write("src/blog/post.mdx", "drafts\n");
    commit_all(&git2::Repository::open(&site.root).expect("repo"), "Drafts");
    checkout(&site.root, &main, false, false).expect("back");
    site.write("src/blog/post.mdx", "unpublished\n");

    let mut branches = Branches::default();
    branches.set_root(Some(&site.root));
    branches.branch_loaded(&site.root, current_branch(&site.root));
    assert_eq!(branches.branch.as_deref(), Some(main.as_str()));
    branches.branches_loaded(list_branches(&site.root));
    assert!(branches
        .branches
        .iter()
        .any(|branch| branch.name == "drafts"));

    let root = branches.begin_switch().expect("root");
    assert_eq!(branches.begin_switch(), None);
    let outcome = checkout(&root, "drafts", false, false);
    assert_eq!(
        branches.switch_finished(&root, "drafts", outcome),
        SwitchResult::Conflict
    );
    let conflict = branches.conflict.clone().expect("conflict");
    assert_eq!(conflict.files, ["src/blog/post.mdx"]);
    assert_eq!(branches.branch.as_deref(), Some(main.as_str()));
    assert_eq!(conflict_dialog::TITLE, "Unpublished changes in the way");
    assert_eq!(
        conflict_dialog::explanation(&conflict),
        "Switching to drafts would overwrite your unpublished changes to these files:"
    );

    let name = branches.take_conflict_for_force().expect("conflict");
    let root = branches.begin_switch().expect("root");
    let outcome = checkout(&root, &name, false, true);
    assert_eq!(
        branches.switch_finished(&root, &name, outcome),
        SwitchResult::Switched
    );
    assert_eq!(
        (branches.branch.as_deref(), branches.conflict.clone()),
        (Some("drafts"), None)
    );
    assert_eq!(site.read("src/blog/post.mdx"), "drafts\n");

    let root = branches.begin_switch().expect("root");
    let outcome = checkout(&root, "missing", false, false);
    match branches.switch_finished(&root, "missing", outcome) {
        SwitchResult::Failed(message) => assert!(message.starts_with("Could not switch branch: ")),
        other => panic!("{other:?}"),
    }
    assert_eq!(branches.branch.as_deref(), Some("drafts"));
}

fn plan(overrides: serde_json::Value) -> CdnPublishPlan {
    let mut value = json!({
        "uploads": [{
            "sourceName": "cdn",
            "path": "/site/src/data/photos/harbor.jpg",
            "key": "images/harbor-1a2b3c4d.jpg",
            "url": "https://media.example.com/images/harbor-1a2b3c4d.jpg",
            "sha256": "1a2b3c4d".repeat(8),
            "size": 10,
            "contentType": "image/jpeg",
        }],
        "writes": [{ "path": "/site/src/data/photos/harbor.yaml", "previous": "a", "content": "b" }],
        "removals": ["/site/src/data/photos/harbor.jpg"],
        "deletes": [],
        "warnings": [],
        "blockers": [],
    });
    for (key, field) in overrides.as_object().cloned().unwrap_or_default() {
        value[key] = field;
    }
    serde_json::from_value(value).expect("plan")
}

fn media_state(plan: CdnPublishPlan) -> MediaPublishState {
    MediaPublishState {
        plan: Some(plan),
        sources: config(true).cdn_sources.unwrap_or_default(),
        ..MediaPublishState::default()
    }
}

#[test]
fn the_publish_dialog() {
    // Pending uploads can be published without other changes.
    let media = media_state(plan(json!({})));
    let dialog = publish_dialog(
        Some(&[]),
        None,
        Some(&media),
        false,
        DEFAULT_COMMIT_MESSAGE,
        None,
    );
    assert_eq!(dialog.body, PublishBody::Empty("No other changes."));
    assert!(dialog.can_publish);
    let none = publish_dialog(Some(&[]), None, None, false, "x", None);
    assert_eq!(none.body, PublishBody::Empty("No changes to publish."));
    assert!(!none.can_publish);
    assert!(
        !publish_dialog(Some(&[changed("M", "a.md")]), None, None, false, "  ", None).can_publish
    );

    // The change list shows the end state; rows the publish adds can't revert.
    let mut preview = media.clone();
    preview.preview_changes = Some(vec![
        changed("M", "index.md"),
        changed("D", "src/data/photos/harbor.jpg"),
    ]);
    let dialog = publish_dialog(
        Some(&[changed("M", "index.md")]),
        None,
        Some(&preview),
        false,
        "x",
        Some("blog"),
    );
    let PublishBody::Changes { toggle, rows } = dialog.body else {
        panic!("expected a change list");
    };
    assert_eq!(toggle, "2 changed files");
    assert_eq!(
        rows.iter().map(|row| row.revertible).collect::<Vec<_>>(),
        [true, false]
    );
    assert_eq!(rows[1].badge, ("deleted".to_string(), "red"));
    assert_eq!(dialog.scope.as_deref(), Some("Showing changes in blog"));

    // Each source gets its own upload line, named by its label.
    let mut two = plan(json!({}));
    let mut second = two.uploads[0].clone();
    second.source_name = "other".to_string();
    two.uploads.push(second.clone());
    two.uploads.push(second);
    assert_eq!(
        upload_notes(&two, &config(true).cdn_sources.unwrap_or_default()),
        [
            "1 image will be uploaded to Media CDN",
            "2 images will be uploaded to other"
        ]
    );

    // Uploads show progress.
    let mut uploading = media.clone();
    uploading.stage = Some(PublishStage::Uploading {
        completed: 1,
        total: 4,
    });
    let dialog = publish_dialog(Some(&[]), None, Some(&uploading), true, "x", None);
    assert_eq!(
        dialog.progress,
        Some(("Uploading 4 images (1 done)…".to_string(), Some(25.0)))
    );
    assert_eq!(
        publish_stage_label(&PublishStage::Committing),
        "Saving changes…"
    );

    // Blocking problems and planning disable Publish.
    let blocked = media_state(plan(json!({ "blockers": ["Commit .astro/collections."] })));
    let dialog = publish_dialog(
        Some(&[changed("M", "a.md")]),
        None,
        Some(&blocked),
        false,
        "x",
        None,
    );
    assert!(!dialog.can_publish);
    assert_eq!(dialog.media_notes.blockers, ["Commit .astro/collections."]);
    let mut planning = media.clone();
    planning.planning = true;
    let dialog = publish_dialog(
        Some(&[changed("M", "a.md")]),
        None,
        Some(&planning),
        false,
        "x",
        None,
    );
    assert_eq!(
        dialog.body,
        PublishBody::Loading {
            checking_images: true
        }
    );
    assert!(!dialog.can_publish);

    // Read errors and plan errors are shown.
    let mut failed = media.clone();
    failed.plan_error = Some("boom".to_string());
    let dialog = publish_dialog(None, Some("no repo"), Some(&failed), false, "x", None);
    assert_eq!(
        dialog.body,
        PublishBody::Error("Could not read changes: no repo".to_string())
    );
    assert_eq!(
        dialog.media_notes.plan_error.as_deref(),
        Some("Could not check images: boom")
    );

    // Badges.
    assert_eq!(status_badge("??"), ("new".to_string(), "green"));
    assert_eq!(status_badge("RM"), ("renamed".to_string(), "blue"));
    assert_eq!(status_badge("U"), ("U".to_string(), "gray"));
}

#[test]
fn explains_why_local_copies_stay_grouped_by_cause() {
    let warnings: Vec<CdnPlanWarning> = serde_json::from_value(json!([
        { "reason": "referenced", "path": "/a.jpg", "by": "src/styles/site.css" },
        { "reason": "referenced", "path": "/b.jpg", "by": "src/styles/site.css" },
        { "reason": "referenced", "path": "/c.jpg", "by": "README.md" },
        { "reason": "outside-library", "path": "/d.jpg" },
        { "reason": "unreadable", "path": "/e.jpg", "error": "Could not read the image" },
        { "reason": "unreadable", "path": "/f.jpg", "error": "Could not read the image." },
    ]))
    .expect("warnings");
    assert_eq!(
        kept_copy_notes(&warnings),
        [
            "Local copies of 2 images will stay after uploading, because src/styles/site.css still mentions them.",
            "The local copy of 1 image will stay after uploading, because README.md still mentions it.",
            "The local copy of 1 image will stay after uploading, because it's outside the library's folder.",
            "1 image couldn't be read and won't upload: Could not read the image.",
            "1 image couldn't be read and won't upload: Could not read the image.",
        ]
    );
}

#[test]
fn the_dialog_cannot_be_dismissed_mid_publish() {
    let mut media = media_state(plan(json!({})));
    assert_eq!(close_action(Some(&media), true), CloseAction::Stay);
    assert_eq!(close_action(Some(&media), false), CloseAction::Close);
    media.credential_request = Some(CredentialRequest {
        source: media.sources[0].clone(),
        error: None,
    });
    assert_eq!(
        close_action(Some(&media), true),
        CloseAction::CancelCredential
    );
}
