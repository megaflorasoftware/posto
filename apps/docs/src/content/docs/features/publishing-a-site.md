---
title: Publishing a site
description: Review and publish local changes, pull remote updates, and understand how Posto scopes Git operations.
---

Posto uses Git to publish local edits and pull changes made elsewhere. You do not need to run Git commands directly.

## Publishing changes

When there are unpublished changes in the selected site, **Publish** opens a review showing each added, changed, renamed, or deleted file. Enter a commit message, then publish to commit and push those changes. Pushing to the default branch typically starts the host's deployment.

You can revert an individual file from the review. Reverting a new file deletes it, so Posto asks for confirmation first.

On desktop, Posto uses the credentials that the repository would use for `git push`. On mobile, it uses the GitHub account that cloned the repository.

In a repository with several projects, the review and commit include only changes under the selected project directory. Unrelated changes elsewhere in the repository remain unpublished.

:::caution[Publishing goes directly to the default branch] Publishing commits and pushes straight to the repository's default branch (usually `main`). There is no draft branch or review step — once the host finishes deploying, the change is live. :::

### What Posto leaves out

Some files in a site's folder aren't part of the site: the pages its framework builds, such as Hugo's `public`, Astro's `dist` or Eleventy's `_site`, along with caches and installed packages in `node_modules`. Posto doesn't show or publish them, even when the repository has no `.gitignore`. Folders called `build`, `dist`, `out`, `target`, `_site`, or `_vendor` count as built where a site or package has its own files, such as `package.json`. Deeper down, as in `content/docs/build`, they're pages like any other. So are they at the top of an Eleventy or Jekyll site, which can have pages in any folder, unless the site builds into them or leaves them out. The review has a line saying what was left out. Open it to see the list, or choose **Add to .gitignore** so that Git and other tools leave those files out too. That edits the site's `.gitignore`, which you then publish like any other change. Finder's `.DS_Store` files are always left out.

Some sites commit their build on purpose, for example to serve GitHub Pages from `docs`. Posto keeps publishing changes and new pages in a folder like that once it has been committed. To start doing this, commit the folder once with Git. To stop, run `git rm -r --cached <folder>`.

For Astro sites, the generated schemas in `.astro/collections` are still published, because [the mobile app needs them](/frameworks/astro/getting-started/#recommended-gitignore).

A theme or other folder that is a Git submodule isn't published either, and the version of it that the site records stays what it was. To change that, stage another version with Git: it's then in the list of changes, and stays staged until you publish or revert it. If a folder is a Git repository of its own without being a submodule, Posto says so instead of publishing.

## Publishing CDN images

When a site stores images on a [CDN](/frameworks/cdn-media/), the review also lists how many images will upload or be deleted, and a progress bar tracks the upload. The list of changed files shows what the commit will contain, after uploaded images leave the repository and content points at their CDN URLs. The first time this device publishes to a CDN, Posto asks for the storage password and saves it in the device's keychain.

The review stays open while publishing and shows each step. If anything fails, your changes are left exactly as they were, ready to publish again. If Posto quits partway through, it finishes or undoes that publish the next time you open the project.

## Pulling in updates

When the upstream branch has new commits—because another person published or you edited from another device—Posto replaces **Publish** with **Fetch Changes** on desktop and shows a **Pull** action on mobile.

Pulling updates the local repository, then refreshes project detection, the file list, schemas, and the open file. Your unpublished edits stay. If you and someone else changed the same part of a file, the file has the published version, and yours is kept beside it as `post (yours).md`, also when you both added a file of that name. Posto says which files those are. Copy over what you need, then delete the extra file, because it would be published like any other. A file that you edited and someone else deleted stays where it is. If someone else made a folder of a page that you edited, or a page of your folder, yours goes beside it in the same way, such as in `about (yours)/index.md`. A pull is blocked if unpublished changes outside the selected project conflict with incoming changes; resolve those repository changes with Git before trying again.

While Posto pulls, your unpublished edits can be in Git's stash for a moment. If Posto is closed or stops right then, it puts them back the next time you open the project, and tells you so. Stashes that you made yourself stay as they are. So do those that earlier versions of Posto left behind, which may be out of date: Posto mentions them once, with the command that brings them back.

When an update has a new version of a submodule, such as a theme, Posto says so. It doesn't download it, so run `git submodule update` in a terminal to see it on your computer. The published site isn't affected.

Files that Posto [leaves out](#what-posto-leaves-out), or that `.gitignore` lists, aren't in Git, so yours may be the only copy. If a pull or another branch has a different version of one, nothing changes and Posto names the file. Before a pull, move or delete yours. When you switch branches, Posto asks whether to replace it.

Pull before starting a new edit so your work begins from the latest published version.
