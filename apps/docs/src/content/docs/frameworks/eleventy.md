---
title: Eleventy sites
description: How Posto finds an Eleventy site's collections, fields, and inherited data.
---

Posto opens an [Eleventy](https://www.11ty.dev/) site without any setup. It works out the site's collections from its folders, data files, and config, and the fields of each from what its entries have.

## Config

Posto reads the config that Eleventy reads: `.eleventy.js` or `eleventy.config.js`, `.mjs`, or `.cjs`, or the file that `--config` names in the site's `dev` or `start` script. Without either of those running Eleventy, another script in `package.json` that does counts. `--input`, `--output`, `--formats`, and `--pathprefix` in that script go over what the config says.

Eleventy doesn't look for `eleventy.config.ts` by itself. Name it in the script: `eleventy --serve --config=eleventy.config.ts`.

Posto reads the config without running it. The site's notices say so when there is a config that Eleventy won't read, when it has a syntax error, or when its folders can't be told, and Posto then goes by Eleventy's defaults.

## Collections

Each folder in the input folder that has entries is a collection. A folder that only groups others, such as `content` with `blog` and `notes` in it, isn't. Pages directly in the input folder are together under **Pages**.

A collection has the name that Eleventy uses for it, if there is one:

- The tag that the folder's data file gives to everything in it. With `"tags": "posts"` in `blog/blog.json`, the folder `blog` is the collection `posts`.
- The name in the config, for `addCollection` with `getFilteredByGlob` on the whole folder.
- Otherwise, the name of the folder.

Pages in the input folder that the config collects with `getFilteredByTag` are listed as a collection of their own. Add new ones by making a page and giving it the tag.

The folders for includes, layouts, and data aren't content, and neither is what `.gitignore`, `.eleventyignore`, or `eleventyConfig.ignores.add()` leaves out. With `setUseGitIgnore(false)`, `.gitignore` doesn't count. Unlike in Git, a name in these files is only the one beside the file: `drafts` doesn't leave out `posts/drafts`. Other folders that start with an underscore are content, as they are to Eleventy. Posto doesn't list files and folders that start with a dot.

[WebC](https://www.11ty.dev/docs/languages/webc/) files are pages when the config uses its plugin, apart from those that the plugin's `components` name.

## Fields

A form has the fields that entries in the collection use, along with Eleventy's own: `title`, `date`, `tags`, `layout`, and `permalink`. Layouts and tags that the site already uses are offered while you type, and any other value is fine too.

These are guesses, so nothing is required, and a page that differs from the others shows its own values. To set a label, a type, or a list of choices, [describe the collection](/frameworks/describing-collections/) under the same name.

`author` and `authors` become a choice from a collection of authors when there is one and every value in use is the key, or the file name, of one of its entries.

Front matter in JavaScript (`---js`) is never run, and stays as it is in the file. The form says so instead of showing fields, but Posto does use the title, tags, and permalink of an object without anything to run in it. One that's also valid JSON can be edited like any other.

## Values from data files

What a page gets from a data file is shown in its form, with the file it comes from: "From posts/posts.json". Posto reads [directory and template data files](https://www.11ty.dev/docs/data-template-dir/) (`posts.json`, `posts.11tydata.json`, and `posts.11tydata.js`) and `addGlobalData`. Such a value is never copied into the page. Setting the field in the page replaces it, except for tags and other lists, which Eleventy adds together.

Posto reads JavaScript data files without running them. A value that only running it would tell, such as a `permalink` function, is shown as set in that file, without the value.

## New entries

A new entry starts with the layout and tags that most of its siblings set themselves, and with today's date if they have one. If each of them has a description, it starts with an empty one, because templates may count on it. Its file name follows the others: with a date in front, or as a folder with an `index.md`.

## Data files

JSON and YAML files in the data folder open as forms. A list, or a map of similar items, has an entry for each. Any other file is one form. Files in a folder with more than twelve of them, and files more than one folder deep, aren't listed.

Images need a folder that Eleventy copies to the site. If the config has no `addPassthroughCopy`, Posto says so when you import one. See [Managing site media](/features/managing-site-media/).

## Shortcodes

The site's shortcodes can be inserted and edited as cards in the visual editor. See [Shortcodes](/features/editing-a-site/#shortcodes) for the ones that Posto finds.
