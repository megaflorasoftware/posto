---
title: Describing collections
description: Tell Posto what a Hugo, Eleventy, or other site contains with files in its .posto folder.
---

Posto reads an Astro site's collections from its [content config](/frameworks/astro/typed-collections/), and works out those of a [Hugo](/frameworks/hugo/), [Eleventy](/frameworks/eleventy/), [Jekyll](/frameworks/jekyll/), or [Zola](/frameworks/zola/) site from its folders. To adjust them, or to describe any other site, use a `.posto` folder at the root of the site. Without either, every Markdown file still opens, with fields guessed from its frontmatter.

A file with the name of a collection that Posto found adjusts that collection. One that gives a place replaces whatever Posto worked out for that place. If its `include` only names some of the folders there, the others keep the collections that Posto found.

New entries go on being named as Posto found the others in that folder to be, such as with a date in front. Set `filename` to name them differently.

- `.posto/collections/<name>.json` describes one collection.
- `.posto/index.json` holds settings for the whole site.

Commit both, so everyone who edits the site gets the same forms.

For a site of a framework that Posto doesn't know, or of an app framework, see the [complete examples](/frameworks/describing-a-site/).

## An example

A Hugo site has posts, a home page, and a data file of authors. Posto lists all of them [without any setup](/frameworks/hugo/), but guesses their fields. Describing the collections says what they are:

```
content/
  _index.md
  posts/
    _index.md
    hello.md
    trip/
      index.md
      harbor.jpg
data/
  authors.yaml
static/
  images/
```

`.posto/collections/posts.json` makes the posts a collection, with a form for their frontmatter:

```json
{
  "$schema": "https://raw.githubusercontent.com/megaflorasoftware/posto/main/crates/posto-core/schemas/posto-collection.schema.json",
  "displayName": "Posts",
  "path": "content/posts",
  "exclude": ["**/_index.md"],
  "layout": "bundle",
  "entryName": "{fields.title}",
  "sort": { "by": "fields.date", "direction": "desc" },
  "fields": {
    "title": { "type": "string", "label": "Title", "required": true },
    "date": { "type": "date" },
    "draft": { "type": "boolean", "default": true },
    "tags": { "type": "string", "list": true },
    "author": { "type": "reference", "options": { "collection": "authors" } },
    "cover": { "type": "image", "options": { "media": "images" } }
  }
}
```

`.posto/collections/authors.json` lists each author in the data file as an entry:

```json
{
  "dataFile": "data/authors.yaml",
  "fields": {
    "name": { "type": "string", "required": true },
    "bio": { "type": "text" }
  }
}
```

`.posto/collections/home.json` puts one page in the sidebar by itself:

```json
{
  "displayName": "Home page",
  "file": "content/_index.md"
}
```

`.posto/index.json` orders them and says where images are:

```json
{
  "$schema": "https://raw.githubusercontent.com/megaflorasoftware/posto/main/crates/posto-core/schemas/posto-index.schema.json",
  "version": 1,
  "collections": { "order": ["home", "posts", "authors"] },
  "frontmatter": "toml",
  "media": {
    "folders": [{ "name": "images", "input": "static/images", "output": "/images" }]
  }
}
```

An Eleventy site is described the same way. Paths start at the root of the site, so with `src` as the input folder they're `src/posts` and `src/_data/authors.json`.

`$schema` is optional. With it, editors such as VS Code complete keys and mark mistakes. Posto also lists mistakes, with the file and key: open the notices at the bottom of the sidebar. A key with a mistake is left out, and the rest of the file still counts.

## Where the entries are

A collection is in one place, named by one of these keys. All paths are relative to the site. When a file has more than one, the first of them counts, in the order below, and Posto says that the others don't.

| Key        | The collection is                                                                        |
| ---------- | ---------------------------------------------------------------------------------------- |
| `path`     | A folder with a file for each entry: Markdown, other text, or data. `"."` is the site.   |
| `dataFile` | One JSON, YAML, or TOML file with many entries.                                          |
| `file`     | One file and nothing else, such as a home page, `src/_data/site.json`, or `_config.yml`. |

See [data files](#data-files) for what one can hold.

These narrow down a `path`:

- **`include`** — globs for the files that belong, relative to `path`. Without it, every text file in the folder and its subfolders does. Use `["*.md"]` to leave out subfolders, and name their type for [other files](#a-data-file-for-each-entry), as in `["*.yml"]`.
- **`exclude`** — globs for files that don't belong.
- **`layout`** — `"bundle"` when an entry can be a folder with an `index.md` and its images. Other files in such a folder aren't entries. `"mixed"` is for a collection that has such folders beside single files. The default, `"file"`, makes each file an entry.
- **`indexName`** — what the file of such a folder is called, without its extension, when that isn't `index`. See [pages of app frameworks](#pages-of-app-frameworks).

Files in no collection stay in the sidebar, in their folder.

When a file fits several collections, it belongs to the most specific one: a `file` or `dataFile` first, then a glob that names a folder or a file, such as `blog/**/*.md`, then the longest `path`. A glob like `**/*.md` only names a type, so it doesn't count.

## A data file for each entry

An entry can be a JSON, YAML, or TOML file. All of the file is its fields, and it has no body. Name the type in `include`:

```json
{
  "displayName": "Authors",
  "path": "authors",
  "include": ["*.yml"],
  "fields": {
    "name": { "type": "string", "required": true },
    "photo": { "type": "image" }
  }
}
```

`authors/jane.yml` is then an entry like `authors/jane.md` would be: you can make, rename, delete, and search for one, and refer to it. A collection can have both, with `["*.{md,yml}"]`. A new entry gets the type that most of the others have, unless `filename` ends in one.

A file that holds a list or a single value has no fields, so it opens as text. `package.json`, lock files, and the framework's own config aren't entries, unless a glob has their name.

`include` can name any other type of text too, such as `["**/*.svx"]`. Such a file has a form if it starts with frontmatter, and opens as text if it doesn't.

## The page that an entry makes

`route` is the address of an entry's page. With it, the preview follows the entry you open, and links to the page follow when you rename the entry. Posto works this out itself for Astro, Eleventy, Hugo, Jekyll, and Zola. Set it for other sites, or where your site's own code decides:

```json
{
  "path": "content/posts",
  "route": "/blog/{path}",
  "fields": {
    "title": { "type": "string", "required": true }
  }
}
```

It starts with `/`, leaves out the site's `base`, and is written as people read it: Posto escapes spaces and the like. `false` says that the entries have no pages of their own.

| Token        | For `content/posts/2024/01-hello.fr.md` in `content/posts`                           |
| ------------ | ------------------------------------------------------------------------------------ |
| `{path}`     | `2024/01-hello`: the path in the collection, without extension, language, or `index` |
| `{name}`     | `01-hello`: the last part of the path                                                |
| `{folder}`   | `2024`: the rest of the path                                                         |
| `{lang}`     | `fr`: the [language](#site-settings). Empty for the default one                      |
| `{id}`       | The entry's ID, for data files and in Astro and Hugo sites                           |
| `{fields.x}` | The value of the field `x`. Without a value, the entry has no page                   |

A token can have filters, applied from left to right, such as `{name|unnumbered|slug}`:

- **`slug`** — lowercase, with a `-` for whatever isn't a letter or a digit. Each part of a path keeps its place.
- **`unnumbered`** — drops a number that orders files, as in `01-intro` or `2. intro`, from each part. A date such as `2024-05-01` stays.
- **`year`**, **`month`**, and **`day`** — a part of a date, for fields: `/{fields.date|year}/{name}`. Months and days have two digits.

An empty part leaves no double slash: `/{lang}/blog/{path}` is `/blog/hello` in the default language.

Posto only goes to a page once the site's server has it, so a wrong route does no harm to the preview. When two entries get the same address, Posto can't tell which of them is there, and says so.

The entries of a `dataFile` can have pages too, such as `/team/{id}`. They share one file, so `{path}`, `{name}`, and `{folder}` aren't for those.

The filters also work in the templates for filenames, fields, and media folders.

## Pages of app frameworks

Frameworks that make a page of each folder have a name of their own for the file in it, such as `+page.md` in SvelteKit and `page.mdx` in Next.js. Set `indexName` to that name, without its extension:

```json
{
  "path": "src/routes/blog",
  "layout": "bundle",
  "indexName": "+page",
  "route": "/blog/{path}",
  "filename": "{fields.title|slug}/+page.md",
  "fields": {
    "title": { "type": "string", "required": true }
  }
}
```

An entry is then a folder such as `src/routes/blog/hello`, with a `+page.md` and its images. The sidebar shows it as `hello`, and renaming or deleting it takes the whole folder. A translation, `+page.fr.md`, belongs to it too. Other files, such as `+page.svelte` or `+layout.md`, stay as they are.

Without a `filename`, a new entry in a `"bundle"` collection with an `indexName` gets a folder with that file. In a `"mixed"` one, it's a single file.

`indexName` says nothing about IDs, which are the framework's. To Astro, for one, the entry in `hello/post.md` is `hello/post`.

## Data files

A data file holds a list of objects, or an object with an entry under each key. The objects of a list can each have an `id` or `slug`. Without those it's a plain list, such as the links of a menu. The list can also be the only one in the file, as TOML needs (`[[items]]`). For a file that is one entry, use `file` instead.

An edit changes only the text of what you edit. Comments, formatting, and the other entries stay as they are. When a YAML value has an anchor (`&cover`), its aliases (`*cover`) keep the value they had: editing or deleting the original writes that value out in their place.

Posto finds an entry by its `id`, `slug`, or key, also when it moved in the file. An entry of a plain list has none of these, so Posto goes by all of its content. When someone else changed or removed such an entry, or the list has two that are the same, an edit or a delete could reach the wrong one. Posto then refuses and tells you, and you can open the entry again from the sidebar. References can't name such an entry either, unless their `value` is `{primary}`. Give the entries of a list an `id` to avoid all of this.

## Fields

`fields` lists what the form shows, in order. Leave it out to have Posto infer fields from each entry's frontmatter. Values in a file that `fields` doesn't mention are kept.

| Type        | Control                     | Options                                                |
| ----------- | --------------------------- | ------------------------------------------------------ |
| `string`    | One line of text            | `minlength`, `maxlength`                               |
| `text`      | Several lines               | `minlength`, `maxlength`                               |
| `number`    | Number                      | `min`, `max`                                           |
| `boolean`   | Switch                      |                                                        |
| `date`      | Date picker                 | `time` to add a time, `quoted` to save it as text      |
| `select`    | Dropdown                    | `values`: plain values, or `{ "value", "label" }`      |
| `image`     | Image picker                | `media`, a folder by name; `mediaSource`, a CDN source |
| `reference` | Entry of another collection | `collection`; `value` and `label` templates            |
| `object`    | Group of its own `fields`   |                                                        |
| `block`     | One of several kinds        | See [blocks](#blocks)                                  |

A reference stores the ID of an entry of a data file, and in a Hugo site the name of the entry, such as `ada` for `authors/ada/_index.md`. Otherwise it stores the entry's path from the root of the site. Set `value` to store something else: `{filename}` is the name without its extension, `{name}` is the whole name, and `{path}` is the path. `{id}` is the entry's ID in an Astro site, or in one with a [content library](/frameworks/content-libraries/).

Any field also takes:

- **`label`**, **`description`**, and **`hidden`**. A `label` of `false` shows none.
- **`required`**, **`default`**, and **`pattern`**. A pattern is a regular expression, or `{ "regex", "message" }`.
- **`list`** — `true` for a list of values, or `{ "min", "max" }` to limit its length.
- **`template`** and **`editBehavior`** — fill a string from other fields, such as `{fields.title|slug}`. `"controlled"` keeps it in step, and `"manual"` waits for the refresh button.
- **`rows`** — lines the text box shows.

The fields of an object are in its own `fields`. A dot in a key is part of the field's name, so `"seo.title"` is a field called that, and not the `title` in `seo`:

```json
{
  "path": "content/pages",
  "fields": {
    "title": { "type": "string" },
    "seo": {
      "type": "object",
      "fields": {
        "title": { "type": "string", "template": "{fields.title}" }
      }
    }
  }
}
```

In templates and in `sort`, a dot does lead into an object: `{fields.seo.title}` is the `title` in `seo`, unless there's a field whose whole name is `seo.title`.

`fields.filename` isn't a field in the file. Its `template`, such as `{fields.title|slug}.md`, names new entries and renames them as they change. `index` and `_index` files keep their names, and a translation such as `first.fr.md` keeps its language. The extension is only for new entries: renaming an `.mdx` file leaves it an `.mdx` file.

## Blocks

A page can be built from sections of different kinds, each with fields of its own. A field of type `block` describes them:

```json
{
  "path": "content/pages",
  "fields": {
    "title": { "type": "string" },
    "sections": {
      "type": "block",
      "list": true,
      "blocks": {
        "hero": {
          "label": "Hero",
          "fields": {
            "title": { "type": "string", "required": true },
            "image": { "type": "image" }
          }
        },
        "quote": {
          "fields": {
            "body": { "type": "text" },
            "author": { "type": "string" }
          }
        }
      }
    }
  }
}
```

In a file, the key `type` says which kind each one is:

```yaml
sections:
  - type: hero
    title: Welcome
  - type: quote
    body: It works.
```

- **`blocks`** — the kinds, by the name that files have for them. Each takes a `label` for the form and its `fields`. Two kinds can have a field of the same name with different types.
- **`blockKey`** — the key that says which kind a block is, when that isn't `type`.

Without `list`, the field holds one block.

A new block starts as the first kind. When you choose another kind for a block, the values you gave it stay in the file, though the form no longer shows those that the new kind doesn't have. Choose the first kind again to get them back, or remove them in the raw view. Only a new block that you haven't filled in yet starts over.

Posto shows a block of a kind that isn't in `blocks`, but doesn't change it. You can still move it, or remove it from its list. Fields in blocks can't have a `template`, `editBehavior`, or `rows`.

## Collections that the framework defines

A file with the name of an Astro collection adjusts it. It can change how fields look: `label`, `description`, `hidden`, `template`, `rows`, a select's labels, and an image's `media` folder. Astro's schema still decides types and validation, so other keys on its fields have no effect, and Posto says so.

```json
{
  "displayName": "Blog",
  "fields": {
    "pubDate": { "label": "Published" },
    "layout": { "hidden": true },
    "category": {
      "options": { "values": [{ "value": "howto", "label": "How-to" }] }
    }
  }
}
```

Two things can be added to Astro's schema:

- A field it doesn't have, by giving a `type`.
- A `type` for a field Posto can't edit otherwise.

`path` and the other location keys replace what Posto worked out from the loader. Use them when it couldn't tell where a collection's files are.

## Site settings

| Key                 | Meaning                                                                                                                                           |
| ------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------- |
| `site`              | Static folders, output, and address: see [below](#how-the-site-is-served).                                                                        |
| `languages`         | The languages that the content is in: see [below](#languages).                                                                                    |
| `project`           | `astro`, `eleventy`, `hugo`, `jekyll`, `zola`, `generic`, or an [app framework](/frameworks/app-frameworks/), for a site Posto doesn't recognize. |
| `collections.order` | Collection names in sidebar order.                                                                                                                |
| `frontmatter`       | The format of new files: `yaml`, `toml`, `json`, or `fenced-json`.                                                                                |
| `dev.command`       | The command that serves the preview. `{port}` stands for the port.                                                                                |
| `media.folders`     | Folders that images are picked from. The first is the default.                                                                                    |
| `media.sources`     | Storage for [CDN media](/frameworks/cdn-media/).                                                                                                  |

### How the site is served

These say what Posto can't tell from the site's framework, or got wrong:

```json
{
  "version": 1,
  "site": {
    "static": [{ "path": "public" }, { "path": "assets", "url": "/assets" }],
    "output": ["www"],
    "base": "/docs",
    "address": "https://example.com"
  }
}
```

- **`static`** — the folders whose files the site serves as they are, and the address each is at. Without `url`, that's `/`. New images go in the first. These replace the folders that Posto worked out.
- **`output`** — folders that the build writes, besides those that Posto knows. Posto doesn't list or watch them, and only publishes them if the site commits them. A folder that has a collection, a static folder, or the site itself in it can't be output: Posto says so and goes on listing it.
- **`base`** — the path that all of the site is under. `/` is the top of its domain. It isn't part of a `url` or a `route`.
- **`address`** — the site's public address.

### Languages

```json
{
  "version": 1,
  "languages": [{ "code": "en" }, { "code": "fr", "folder": "content/fr" }]
}
```

The first is the default. An entry's language is in its name, as in `first.fr.md`, or in its folder if the language has one. Posto keeps translations together in the sidebar, and renames them together. An empty list is for a site in one language.

### Files and media

Without `frontmatter`, a new file gets the format that most files in its collection have, or without any, YAML (TOML in a Zola site). Setting it decides for all new files, whatever the others have; existing files keep theirs. `json` is a bare object, as Hugo reads it, and `fenced-json` goes between `---json` and `---`, as Eleventy does.

Each of `media.folders` has a `name` for fields to use, the folder as `input`, and the address its files have on the site as `output`. With `"relative": true` content stores paths relative to the document instead, and `output` isn't needed.

Collection settings and templates made in Posto's developer mode are saved to the same files. Posto keeps every key it doesn't change, and doesn't save to a file with a mistake that would make it lose something. It says what to fix first.

`version` is the version of this format, which Posto writes itself. It's 1, also for a file that has none or 0. Settings of a newer version than your Posto knows still work as far as it can read them, but it doesn't change them until you update it.
