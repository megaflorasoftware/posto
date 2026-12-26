---
title: Content Collections, Velite, and Fumadocs
description: How Posto reads the collections that Content Collections, Velite, and Fumadocs define, and what it doesn't support.
---

Posto finds the collections of a site that uses one of these libraries by itself, whatever framework the site is built with. It reads the library's config without running it, and follows names, helper functions, and imports of the site's own files.

What the libraries have in common:

- **Fields** come from the schema, for [Zod](https://zod.dev) 3 and 4. `transform` only changes what the site gets, so it doesn't matter to a form.
- **Data files** are entries like Markdown files are: `authors/*.yml` has a form for each author. A single JSON or YAML file opens as a form.
- **References.** None of these libraries has any. To pick an entry of another collection, [describe the field](/frameworks/describing-collections/#fields) with `"value": "{id}"`. What the ID is differs, and is below.
- **Pages.** The site's own code decides which page shows an entry, so the preview doesn't follow the file you open, except with Fumadocs. Give the collection a [`route`](/frameworks/describing-a-site/) for that.
- **Components** in MDX are kept as they are. You can edit their source, and there's no form for their props.
- **What can't be read** is in the site's notices, with the file in `.posto/` to describe it in. See [Describing collections](/frameworks/describing-collections/).

## Content Collections

A site has [Content Collections](https://www.content-collections.dev/) if there's a `content-collections.ts` in its folder, or `@content-collections/core` in its `package.json`. A config with another name isn't found.

Posto reads `defineCollection`, with `name`, `directory`, `include`, `exclude`, and `schema`, and `defineSingleton`. The functions of `z` that older versions had for schemas work too. `content` is the text of a document, so it isn't in the form.

The ID of an entry is its `_meta.path`: `guides/start` for `guides/start.md` and for `guides/start/index.md`.

Not supported:

- Schemas made with Valibot, ArkType, or another library than Zod. The files are listed, and the form shows what each has.
- Parsers of the site's own, for files that aren't Markdown, JSON, or YAML.

## Velite

A site has [Velite](https://velite.js.org/) if there's a `velite.config.*` in its folder, or `velite` in its `package.json`.

Posto reads the `root` and, of each collection, the `pattern`, `single`, and `schema`. Files that start with an underscore are left out, as Velite does. A YAML or JSON file with a list in it has an entry for each item.

Velite's own schemas have these fields:

| Schema                                    | In the form                                                             |
| ----------------------------------------- | ----------------------------------------------------------------------- |
| `s.slug()`                                | Text, with Velite's rules for a slug. Whether it's unique isn't checked |
| `s.isodate()`                             | A date                                                                  |
| `s.image()`                               | An image, by its path from the document, as Velite needs it             |
| `s.image({ absoluteRoot })`               | An image, by its address                                                |
| `s.file()` and `s.unique()`               | Text                                                                    |
| `s.excerpt()`                             | Text that can be left out                                               |
| `s.markdown()`, `s.mdx()`, and `s.raw()`  | Nothing in a document, where they're its text. Text in a data file      |
| `s.path()`, `s.toc()`, and `s.metadata()` | Nothing, as Velite works them out                                       |

The ID of an entry is what `s.path()` gives: `posts/start` for `posts/start.md` in the root.

The folder with Velite's data isn't listed or published, and neither is the one for `assets`, unless that's a folder at the top of the site, such as `public`.

Not supported: loaders of the site's own, and a `root` that comes from an environment variable.

## Fumadocs

A site has [Fumadocs MDX](https://www.fumadocs.dev/docs/mdx) if `fumadocs-mdx` is in its `package.json`. Posto reads `defineDocs` and `defineCollections`, with `dir`, `files`, and `schema`, from two places:

- `source.config.ts`, for versions 11 to 15.
- TypeScript modules in `lib`, `src/lib`, or `app/lib`, for the versions where collections are defined with `fumadocs-mdx/macro`. In another folder, they aren't found.

Without a `dir`, `defineDocs` has the pages in `content/docs`. Pages have the fields that Fumadocs gives them: `title`, `description`, `icon`, and `full`, with those that the site adds. New pages are MDX files.

`meta.json` files order and name the pages of their folder. They're settings and not entries, so Posto doesn't list them. A collection of `type: "meta"` with a folder of its own, such as `content/authors`, has the site's data, which is listed.

The ID of an entry is its path in the folder, without the extension: `guides/start`.

Fumadocs makes a page's address from its file. Posto takes the `baseUrl` that the site gives to `loader()`, and leaves out `index` and folders in parentheses, as Fumadocs does. The preview goes there once the dev server has the page. In a site with languages (`i18n`), or with its own `slugs` or `url`, Posto doesn't work addresses out.

An image from `public/` is written without the site's `basePath`, as Fumadocs looks for the file by its address.

Not supported:

- Fields that Fumadocs' own tools write, such as `_openapi`, are kept in the file and not shown.
- Sources other than Fumadocs MDX, apart from Content Collections, which is above.
