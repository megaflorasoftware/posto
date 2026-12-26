# Plan: any website framework

What changes so that Posto can edit sites of frameworks it has no adapter for,
and of app frameworks with a content library. `schema-architecture.md` describes
what is there now. Each part moves into it once it's built, and this file goes
when all of them have.

Its principles stand. Two matter most here: Posto never runs a site's code to
learn its schema, and what it can't tell, it says.

## 1. Sites are a framework and content sources

Now a site has one `ProjectType`, whose adapter says both what the content is
and how the site is built. A Next.js site with Fumadocs is neither.

- **Framework** (`ProjectAdapter`): how the site is built and served. Static
  folders, routes, dev server, build output, public address, packages.
- **Content source** (`ContentSource`): what the entries are. Derived
  collections and `settle`, schema files, entry IDs, new entries' content and
  names, page names in links, body syntax, components.

Astro, Hugo, Eleventy, Jekyll and Zola are both, and stay one folder each. A
content library, such as Nuxt Content or Fumadocs, is only the second.

`Project` joins one framework and any number of sources, and is what the rest of
the code gets instead of `&dyn ProjectAdapter`. Questions about a file go to the
source that has its collection, and questions about the site to the framework. When
two sources have a collection of the same name, the second gets the source's
name in front. Invalidation, ignored paths and build output are added up.

Detection finds the framework as it does now, then every source whose markers
are there. `project` in `.posto/index.json` names the framework, as now. What
sources a site has isn't a setting until detection turns out to need one.

**App frameworks** differ in little that Posto cares about: markers, static
folder, build output, dev command. They are rows of one table
(`project::app_frameworks`), not adapters of their own: Next.js, Nuxt,
SvelteKit, TanStack Start, React Router, SolidStart and plain Vite. They have no
routes for content, because the site's code decides those. See `route` below.

## 2. An entry can be a data file

`authors/jane.yml` is an entry just as `authors/jane.md` is, whose fields are
the whole file and which has no body.

- A collection has the files its `include` names, also when their extension is
  that of a data file. Without `include` it has content files, as now.
- They're listed, opened, made, renamed, deleted, sorted and referred to like
  any other entry. A new one gets the format the others have.
- `CollectionSchema.files` goes: such a collection is in `SiteConfig.content`.
- Image libraries (a photo with its metadata beside it) stay what they are.
  A collection that is one isn't listed a second time.
- Any extension that `include` names belongs, so `**/*.svx` works.

## 3. `.posto/` version 1

The aim: a site of any framework can be described completely, and what's written
today still means the same later.

**Versions.** Files without a version, or with 0, are read as version 1, which
all existing ones are. The number only goes up when an older Posto would damage
a file or misread it. New keys alone don't raise it. Posto doesn't write to files
of a version it doesn't know.

**Dots.** A key in `fields` is the field's own name, dots and all. Nested fields
are only in `fields` of their parent. In templates (`{fields.seo.title}`) and
`sort`, a dot goes into an object unless a field has that whole name.

**One place.** `path`, `dataFile` and `file` exclude each other. More than one
is a mistake that's reported, and the first of these counts.

### `index.json`

```json
{
  "version": 1,
  "project": "generic",
  "site": {
    "static": [{ "path": "public", "url": "/" }],
    "output": [".output"],
    "base": "/docs",
    "address": "https://example.com"
  },
  "languages": [{ "code": "en" }, { "code": "fr", "folder": "content/fr" }]
}
```

- `site.static`, `base`, `address` and `languages` replace what the framework
  says. `site.output` adds to it.
- Output folders are never published or listed. Naming one that has a collection
  or static folder in it is a mistake, reported and not followed.

### `collections/<name>.json`

- **`route`**: the page an entry makes, such as `/blog/{path}`. `false` says that
  entries have none. It goes over the framework's own answer. As with any route
  that isn't certain, it's used once the dev server has served it.
  - `{path}`: the file's path in the collection, without extension or index name
  - `{name}`: the last part of that
  - `{folder}`: the rest of it
  - `{id}`: the entry's ID, as references have it
  - `{lang}`: the language, empty for the default one
  - `{fields.x}`: a field
  - `{fields.date|year}`, `|month`, `|day`: a part of a date
  - `|slug` as in filenames, and `|unnumbered`, which drops the `01-` or `2.`
    that files are ordered by from each part
  - An empty part leaves no double slash. A missing field means no route.
- **`indexName`**: what the file of an entry that is a folder is called, without
  its extension. `+page` for SvelteKit, `page` for Next.js. `index` without it.
- **`type: "block"`** on a field: an object of one of several kinds, or with
  `list` any number of them.

  ```json
  "sections": {
    "type": "block",
    "list": true,
    "blockKey": "type",
    "blocks": {
      "hero": { "label": "Hero", "fields": { "title": { "type": "string" } } },
      "quote": { "fields": { "text": { "type": "text" } } }
    }
  }
  ```

  It becomes what a discriminated union of the framework's becomes
  (`options.when`), so the form has nothing new to learn. `blockKey` is `type`
  without it. A value of a kind that isn't listed is shown read-only and kept.

## 4. Content libraries

In this order, each read from its config without running it, with the reader for
Zod schemas that Astro's fallback uses:

1. **Nuxt Content 3** (`content.config.ts`): the first test of the split. It has
   conventions for routes, so it answers for those of its collections.
2. **Content Collections** and **Velite**: Zod-like schemas, used with Next.js,
   SvelteKit and others.
3. **Fumadocs** (`source.config.ts`).

Component syntax that Posto doesn't know, such as Vue components in Markdown, is
kept as it is and shown as such.

## Not planned

- Running a site's config.
- Adapters outside of Posto's own code. `.posto/` is how a site describes a
  framework that Posto doesn't know.
- Editing Markdoc, MDC or Svelte components as blocks. They're kept verbatim.
