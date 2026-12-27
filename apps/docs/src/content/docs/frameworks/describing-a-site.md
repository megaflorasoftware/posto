---
title: Describing a whole site
description: Complete examples of sites that Posto doesn't know by itself, described in .posto so that forms, preview, media, links, and publishing work.
---

Posto can edit the site of any framework once `.posto/` says what it doesn't know: where the content is, which page each entry makes, where static files are served, and what the build writes. These are complete examples. [Describing collections](/frameworks/describing-collections/) explains every key.

## A framework that Posto doesn't know

A handbook in two languages, built by a program of its own with `make`:

```
assets/
  logo.png
content/
  en/
    home.md
    posts/
      01-welcome.md
      02-first-week.md
  fr/
    posts/
      01-welcome.md
data/
  team.yaml
  offices.yaml
public/
  robots.txt
www/                 written by the build
Makefile
```

The site itself is described in `.posto/index.json`:

```json title=".posto/index.json"
{
  "version": 1,
  "project": "generic",
  "site": {
    "static": [{ "path": "assets", "url": "/assets" }, { "path": "public" }],
    "output": ["www"],
    "base": "/handbook",
    "address": "https://example.com"
  },
  "languages": [
    { "code": "en", "folder": "content/en" },
    { "code": "fr", "folder": "content/fr" }
  ],
  "dev": { "command": "make serve PORT={port}" },
  "collections": { "order": ["home", "posts", "team", "offices"] }
}
```

New images go to `assets/`, and a page shows them as `/handbook/assets/logo.png`. `www/` is neither listed nor published.

Posts are in a folder for each language. Their numbers only order them, and aren't in their addresses:

```json title=".posto/collections/posts.json"
{
  "displayName": "Posts",
  "path": "content",
  "include": ["en/posts/**/*.md", "fr/posts/**/*.md"],
  "route": "/{lang}/blog/{name|unnumbered}/",
  "fields": {
    "title": { "type": "string", "required": true },
    "date": { "type": "date" },
    "author": { "type": "reference", "options": { "collection": "team" } },
    "cover": { "type": "image" }
  }
}
```

`content/en/posts/01-welcome.md` is at `/blog/welcome/`, and its translation at `/fr/blog/welcome/`. English is the first language, so it's the default one, which has no part in the address.

The home page is one file:

```json title=".posto/collections/home.json"
{
  "displayName": "Home page",
  "file": "content/en/home.md",
  "route": "/"
}
```

Everyone in `data/team.yaml` has a page, by their ID:

```json title=".posto/collections/team.json"
{
  "displayName": "Team",
  "dataFile": "data/team.yaml",
  "route": "/team/{id}/",
  "fields": {
    "name": { "type": "string", "required": true },
    "role": { "type": "string" }
  }
}
```

The offices are only named on other pages, so they have none of their own:

```json title=".posto/collections/offices.json"
{
  "displayName": "Offices",
  "dataFile": "data/offices.yaml",
  "route": false,
  "fields": { "city": { "type": "string", "required": true } }
}
```

## SvelteKit with a page in each folder

Posto recognizes SvelteKit, and knows where its static files are and what it writes. What's missing is the content. Here each post is a folder in `src/routes/blog`, with its page in `+page.md`:

```
src/routes/blog/
  +page.svelte
  first-trip/
    +page.md
    harbor.jpg
  second-trip/
    +page.md
static/
```

```json title=".posto/collections/blog.json"
{
  "displayName": "Blog",
  "path": "src/routes/blog",
  "layout": "bundle",
  "indexName": "+page",
  "route": "/blog/{path}",
  "filename": "{fields.title|slug}/+page.md",
  "fields": {
    "title": { "type": "string", "required": true },
    "date": { "type": "date" }
  }
}
```

`src/routes/blog/first-trip/+page.md` is at `/blog/first-trip`: `{path}` leaves out what index files are called.

## Next.js with MDX files

Next.js decides nothing about content, so the site's own code reads `content/posts` and makes the pages, in `app/blog/[slug]/page.tsx` for one:

```
app/
  blog/
    [slug]/
      page.tsx
content/
  posts/
    hello-world.mdx
    release-notes.mdx
public/
```

```json title=".posto/collections/posts.json"
{
  "displayName": "Posts",
  "path": "content/posts",
  "include": ["*.mdx"],
  "route": "/blog/{name}",
  "filename": "{fields.title|slug}.mdx",
  "sort": { "by": "fields.date", "direction": "desc" },
  "fields": {
    "title": { "type": "string", "required": true },
    "date": { "type": "date" },
    "summary": { "type": "text" }
  }
}
```

If the site's code takes the address from a field instead of the file's name, so does the route: `/blog/{fields.slug}`.
