---
title: Nuxt Content
description: How Posto reads the collections of a site with Nuxt Content 3, and what it doesn't support.
---

Posto finds the collections of a site with [Nuxt Content](https://content.nuxt.com/) 3 by itself. A site has it when `@nuxt/content` is in its `package.json`.

## Collections

Posto reads `content.config.ts` without running it: `defineCollection`, with the `source`, `type`, and `schema` of each. It follows names, imports of the site's own files, and helper functions. Without a config, all of `content/` is one collection of pages, as it is for Nuxt Content.

- **`source`** can be a glob, an object with `include`, `exclude`, `prefix`, and `cwd`, or a list of those. A collection whose source is one file, such as `index.yml`, opens as that file.
- **Data files** are entries like Markdown files are, in collections of either `type`: `authors/*.yml` has a form for each author.
- **Layers** count when they're in the site: folders in `layers/`, and those that `extends` names with a path. Posto doesn't read the config of a layer from a package, such as Docus, and says so.
- **`repository`**: files that come from another repository aren't listed. Edit them there.

When Posto can't tell something, such as a source that a function works out, the site's notices name the collection and the file in `.posto/` to describe it in. See [Describing collections](/frameworks/describing-collections/).

## Fields

The form has the fields in the collection's `schema`, for [Zod](https://zod.dev) 3 and 4. A page also has the fields that Nuxt Content gives every page: `title`, `description`, `navigation`, and `seo`. None of these are required, as Nuxt Content works out a title and description if the file has none.

`navigation` is a switch. In a page where it's an object, with a title or an icon, the form shows those instead.

What `property()` and `.editor()` say for Nuxt Studio counts here too:

| Option                     | In the form                               |
| -------------------------- | ----------------------------------------- |
| `input: 'media'`           | An image                                  |
| `input: 'textarea'`        | Several lines of text                     |
| `label`                    | The field's label                         |
| `description` or `tooltip` | The text with it                          |
| `hidden: true`             | The field isn't shown, and stays as it is |

The fields that Nuxt SEO adds are known as well, with `defineSitemapSchema()` and the like, or with `asSeoCollection()`.

Nuxt Content doesn't check files against the schema. Posto does, and shows what's missing without stopping you from saving.

## Pages

Nuxt Content gives each page a path from its file's name. Numbers in front (`1.guide/2.install.md`) and `index` are left out, and `prefix` takes the place of the folders before the first `*`. Posto works out the same path, or takes the `path` that the file has. The preview goes to that address once the dev server has a page there, which is up to the site's own components.

Renaming a file keeps its number.

To [refer to entries](/frameworks/describing-collections/#fields) from another collection, use `"value": "{id}"`. That's the path of a page, and of other entries what Nuxt Content calls the `stem`: `authors/jane`.

A [`route`](/frameworks/describing-a-site/) in `.posto/` goes over that path.

## Markdown and components

The visual editor keeps [MDC](https://content.nuxt.com/docs/files/markdown#mdc-syntax) exactly as it's written: `::card` up to `::`, `:icon{name="x"}`, `[text]{.class}`, attributes after a link or an image, and `{{ values }}`. They're shown as their source, and can be edited as that. There are no forms for the props of components.

An image from `public/` is written without the site's `app.baseURL`, since Nuxt Content adds that itself.

## What isn't supported

- **Version 2.** Posto says so, and lists no collections.
- **Valibot.** A schema made with it can't be read. Pages still have the fields of every page.
- **`.inherit()`.** The props of a Vue component aren't read, so such a field is only shown. Give it a type in `.posto/`.
- **CSV.** A collection whose entries are the rows of a table isn't listed.
- **Slugs of your own** (`content.build.pathMeta`). Then Posto doesn't know the pages' addresses.
- **Languages.** Collections for each language are listed as separate collections.
