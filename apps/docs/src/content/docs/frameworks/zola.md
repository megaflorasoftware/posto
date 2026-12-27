---
title: Zola sites
description: How Posto finds the sections, fields, taxonomies, and languages of a Zola site.
---

Posto opens a [Zola](https://www.getzola.org/) site without any setup. It goes by the `content` folder and the site's config, `zola.toml`, or `config.toml` in older sites.

## Collections

- Each folder at the top of `content`, with everything below it.
- **Pages**: files at the top of `content`, such as `about.md`, also when they have a folder of their own.
- **Section pages**: the `_index.md` of the home page and of each section, listed by their folder's name.
- **Site settings**, which is the config itself.

A page with a folder of its own, such as `blog/trip/index.md` with its images, is one row called `trip`. Renaming it renames the folder, and deleting it deletes the folder.

Themes that are Git submodules, or that Git ignores, aren't listed.

## Fields

Zola knows what its own fields are for, such as `date`, `weight`, `template`, and `aliases`, and so does Posto. The others are what the pages of a section use. Your taxonomies are under **Taxonomies**, where the terms in use are offered while you type, and your own values under **Extra**.

These are guesses, so nothing is required, and a page that differs from the others shows its own values. To set a label, a type, or a list of choices, [describe the collection](/frameworks/describing-collections/) under the name of its folder. Pages and section pages are called `_pages` and `_index` there.

## New pages

A section with `sort_by` set to `date` or `weight` leaves out pages without one. A new page there starts with today's date, or with a weight that puts it last. Its frontmatter is TOML, unless the others in its collection have YAML.

If most files in a section have a date in front of their name, so does a new one. Renaming a page keeps that date.

## Templates in pages

Since version 0.23, Zola reads every page as a template. Posto keeps `{{ … }}`, `{% … %}`, and `{# … #}` as they are, along with the shortcodes of older versions. They're chips and boxes in the visual editor, where a click opens their source.

## Languages

Translations such as `first.fr.md` are listed right after the page they belong to, for the languages in the site's config. Renaming a page renames its translations too.

## Preview

Posto runs `zola serve`, with drafts. It shows the site at the top of its address, also when `base_url` has a path. [Install Zola](https://www.getzola.org/documentation/getting-started/installation/) first; Posto doesn't.
