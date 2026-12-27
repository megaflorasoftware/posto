---
title: Hugo sites
description: How Posto finds the sections, fields, languages, and archetypes of a Hugo site.
---

Posto opens a [Hugo](https://gohugo.io/) site without any setup. It goes by the content folder and the site's config, which can be `hugo.toml`, `config.toml`, their YAML and JSON forms, or files in `config/_default`.

## Collections

- Each folder at the top of the content folder is a section, with everything below it.
- **Pages**: files at the top of the content folder that are in no section, such as `about.md`.
- **Section pages**: the `_index.md` of the home page and of each section, listed by their folder's name.
- Pages for terms, such as `content/tags/go/_index.md`, under the name of their taxonomy.
- Data files in `data`. A list, or a map of similar items, has an entry for each. Any other file is one form.

`contentDir`, `[module.mounts]`, `[languages]`, `[taxonomies]`, `ignoreFiles`, and `dataDir` all count. Content that a module or a theme brings isn't listed.

## Entries with a folder of their own

A page bundle, such as `posts/trip/index.md` with its images, is one row called `trip`. Renaming it renames the folder. Deleting it deletes the folder, and Posto first says what else is in there. Other Markdown files in the folder are listed below it.

## Addresses

Posto works out a page's address the way Hugo does, from `[permalinks]`, `url`, `slug`, and the file's name, until Hugo has listed its pages itself. When an address depends on something that Posto can't tell, such as a token it doesn't know or the title that Hugo makes up for a section, it waits for Hugo's list.

Links to a page [follow it](/features/editing-a-site/#renaming-a-page) when you rename it, also those with `ref` and `relref`.

## Fields

Hugo doesn't say which fields a page has, so Posto takes those of the section's archetype and those that its pages use. It knows what Hugo does with its own, such as `date`, `draft`, `weight`, and `aliases`. In `tags`, `categories`, and your other taxonomies, the terms in use are offered while you type, and any other text adds a new one.

These are guesses, so nothing is required, and a page that differs from the others shows its own values. To set a label, a type, or a list of choices, [describe the collection](/frameworks/describing-collections/) under the name of its folder. Pages and section pages are called `_pages` and `_index` there, and a data file in a folder goes by both names, such as `people-ada` for `data/people/ada.yaml`. Three or more files in a folder that have the same kind of fields are one collection instead, called `people`. A data file with the name of a section starts with `data-`.

Values that a section page passes on with `cascade` are shown as coming from there. They're never copied into a page.

## New pages

A new page starts from the site's archetype, as with `hugo new content`: the one for its section, else the default one, from the site or its theme. It's a folder with an `index.md` if most pages in the section are, or if the section's archetype is a folder.

Posto works archetypes out by itself, so this doesn't need Hugo, and a mistake in some other page doesn't get in the way. It knows the usual expressions, such as `.Name`, `.Date`, `.File`, `.Site.Params`, `replace`, `title`, `humanize`, and `now.Format`. It leaves out those it doesn't know, along with `if` and `range` blocks, and tells you which.

## Languages

Translations are listed right after the page they belong to, whether they're named `first.fr.md` or are in a folder for each language. Renaming a page renames its translations too. Deleting one deletes only that translation. Deleting a page bundle's main file deletes the folder with all of them.

## Themes

A theme that is a Git submodule, or that Git ignores, isn't part of the sidebar, **Styles**, or search. A theme whose files are committed with the site is, because you may be working on it.

## Shortcodes

The site's shortcodes can be inserted and edited as cards in the visual editor. See [Shortcodes](/features/editing-a-site/#shortcodes) for the ones that Posto finds.
