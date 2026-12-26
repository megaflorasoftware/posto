---
title: Next.js, Nuxt, SvelteKit, and other apps
description: What Posto knows about sites built with an app framework, and how to describe their content.
---

Posto recognizes sites built with these frameworks:

| Framework      | Recognized by                                      | Static files | Not listed or published    |
| -------------- | -------------------------------------------------- | ------------ | -------------------------- |
| Next.js        | `next.config.*`, or `next` in `package.json`       | `public/`    | `.next`, `out`             |
| Nuxt           | `nuxt.config.*`, or `nuxt`                         | `public/`    | `.nuxt`, `.output`, `dist` |
| SvelteKit      | `@sveltejs/kit`                                    | `static/`    | `.svelte-kit`, `build`     |
| TanStack Start | `@tanstack/react-start` or `@tanstack/solid-start` | `public/`    | `.output`, `dist`          |
| React Router   | `react-router.config.*`, or `@react-router/dev`    | `public/`    | `build`                    |
| SolidStart     | `@solidjs/start`                                   | `public/`    | `.output`, `dist`          |
| Vite           | `vite.config.*`, or `vite`                         | `public/`    | `dist`                     |

A package in `package.json` only counts if one of the scripts there runs the framework, such as `next dev`. Otherwise it's a library for one.

A site that also has Astro, Eleventy, Hugo, Jekyll, or Zola counts as one of those. A site only counts as a Vite site if it has none of the others.

If Posto takes a site for something else, [name its framework](/frameworks/describing-collections/) as `project` in `.posto/index.json`: `next`, `nuxt`, `sveltekit`, `tanstack-start`, `react-router`, `solid-start`, or `vite`.

## Content needs a description

In these frameworks, the site's own code decides where content is and what its fields mean. **Posto can't tell from the framework, so it finds no collections.** Markdown files still open, with controls worked out from their frontmatter.

For typed forms, new entries, and references, [describe the collections](/frameworks/describing-collections/) in `.posto/`. This is `.posto/collections/posts.json` for posts in `content/posts`:

```json
{
  "path": "content/posts",
  "fields": {
    "title": { "type": "string", "required": true },
    "date": { "type": "date" }
  }
}
```

The exception is a site with a content library that Posto can read, whose collections it finds by itself: [Nuxt Content](/frameworks/nuxt-content/), or [Content Collections and Velite](/frameworks/content-libraries/).

## Preview

Posto runs the site's `dev` script. Without one, it runs the framework's own command. `basePath` in Next.js, `app.baseURL` in Nuxt, `paths.base` in SvelteKit, and `base` in Vite's config count, if they're written out in the config. From version 3, SvelteKit has its settings in Vite's config, where Posto doesn't read them.

Posto doesn't know which page shows an entry, so the preview doesn't follow the file you open. Go to the page in the preview itself. For a Vite site, that's different for its HTML files, which are pages themselves.

## Static files

New images go in the folder above, or in the one that the config names: `publicDir` for Vite, SolidStart, TanStack Start, and React Router, `dir.public` for Nuxt, and `files.assets` for SvelteKit.

## Several projects in a repository

Posto offers the sites of these frameworks when a repository has several projects. A folder that only uses Vite isn't offered unless it has a `.posto` folder, since many packages are built with Vite that aren't sites.
