---
title: Jekyll sites
description: How Posto edits posts, drafts, collections, and settings of Jekyll and GitHub Pages sites.
---

Posto opens a [Jekyll](https://jekyllrb.com/) site without any setup, including GitHub Pages sites that have no Gemfile. It uses the folders that Jekyll gives a meaning, along with `_config.yml`.

## Collections

- **Posts** in `_posts`, also in a folder for a category, such as `travel/_posts`.
- **Drafts** in `_drafts`.
- Each collection under `collections` in `_config.yml`.
- **Pages**: the other files with front matter, and those in folders that `include` names, such as `_pages`. On GitHub Pages, Markdown files without front matter are pages too.
- Data files in `_data`. A list, or a map of similar items, has an entry for each. Any other file is one form. A folder with three or more files that have the same kind of fields, such as `_data/people/ada.yml`, is a collection with an entry for each. Other files in a folder with more than twelve of them, and files more than one folder deep, aren't listed.
- **Site settings**, which is `_config.yml` itself. Jekyll reads it only when it starts, so restart the preview after changing it.

`collections_dir`, `source`, `data_dir`, `layouts_dir`, `markdown_ext`, `include`, and `exclude` all count.

## Post file names

Jekyll takes a post's date from its file name and leaves out a post without one. A new post gets today's date, by the `timezone` in `_config.yml` if there is one, and keeps its date when you rename it. That goes for every file in a `_posts` folder, also when you [describe the collection](/frameworks/describing-collections/) yourself or give it another name. Posto lists posts without a date in the site's notices.

## Fields

A form has the fields that entries in the collection use, along with Jekyll's own, such as `title`, `date`, `categories`, `tags`, and `layout`. Layouts from `_layouts` and those already in use are offered while you type, and so are categories and tags. Any other value is fine too, such as a layout from the theme.

These are guesses, so nothing is required, and a page that differs from the others shows its own values. To set a label, a type, or a list of choices, [describe the collection](/frameworks/describing-collections/) under the same name.

Values under `defaults` in `_config.yml` are shown in the form as coming from there. They're never copied into a page, and setting the field in the page replaces them. The categories a post has from its folder are shown the same way.

A new entry starts with the layout that its siblings set themselves. If the defaults already give it one, it's left out.

## Authors

`author` is a choice from `_data/authors.yml` when the site's theme is Minimal Mistakes or Chirpy, which use its keys, or when every author in use is one of them.

## Previewing a GitHub Pages site

Without a Gemfile, Posto runs the `jekyll` on your computer. GitHub's own themes and plugins aren't part of that. To preview with them, add a Gemfile with the `github-pages` gem, as [GitHub describes](https://docs.github.com/en/pages/setting-up-a-github-pages-site-with-jekyll/testing-your-github-pages-site-locally-with-jekyll).
