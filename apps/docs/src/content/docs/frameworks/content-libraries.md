---
title: Content Collections and Velite
description: How Posto reads the collections that Content Collections and Velite define, and what it doesn't support.
---

Posto finds the collections of a site that uses one of these libraries by itself, whatever framework the site is built with. It reads the library's config without running it, and follows names, helper functions, and imports of the site's own files.

What the libraries have in common:

- **Fields** come from the schema, for [Zod](https://zod.dev) 3 and 4. `transform` only changes what the site gets, so it doesn't matter to a form.
- **Files of data.** A single JSON or YAML file opens as a form. Folders with a data file for each entry, such as `authors/*.yml`, aren't listed yet.
- **Pages.** The site's own code decides which page shows an entry, so the preview doesn't follow the file you open.
- **Components** in MDX are kept as they are. You can edit their source, and there's no form for their props.
- **What can't be read** is in the site's notices, with the file in `.posto/` to describe it in. See [Describing collections](/frameworks/describing-collections/).

## Content Collections

A site has [Content Collections](https://www.content-collections.dev/) if there's a `content-collections.ts` in its folder, or `@content-collections/core` in its `package.json`. A config with another name isn't found.

Posto reads `defineCollection`, with `name`, `directory`, `include`, `exclude`, and `schema`, and `defineSingleton`. The functions of `z` that older versions had for schemas work too. `content` is the text of a document, so it isn't in the form.

In references, an entry is its `_meta.path`: `guides/start` for `guides/start.md` and for `guides/start/index.md`.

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

In references, an entry is what `s.path()` gives: `posts/start` for `posts/start.md` in the root.

The folder with Velite's data isn't listed or published, and neither is the one for `assets`, unless that's a folder at the top of the site, such as `public`.

Not supported: loaders of the site's own, and a `root` that comes from an environment variable.
