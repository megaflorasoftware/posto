---
title: Typed collections
description: See how Astro loaders and Zod schemas map to collections, controls, and validation in Posto.
---

Each supported [content collection](https://docs.astro.build/en/guides/content-collections/) becomes a group in Posto, and each field in its Zod schema becomes a form control. The mappings below determine how entries appear in the editor.

## How loaders become collections

A collection's [loader](https://docs.astro.build/en/guides/content-collections/#loading-data-with-loaders) determines how Posto presents it:

- **`glob()`** — a folder-backed collection. The loader's `base` sets the folder, while `pattern` sets the file type (`**/*.md` selects Markdown) and whether subfolders are included. Each entry is one file.
- **`file()`** — a single-file data collection. One JSON, YAML, or TOML file holds many entries, edited one at a time.
- **Starlight's `docsLoader()`** — the `src/content/docs` folder.
- **Any other loader** leaves the collection without a location, and Posto says so in the sidebar.

Posto works out `base`, `pattern`, and the `file()` path without running the config. It follows constants, template strings, spreads, and your own helper functions, also into files the config imports, with or without a `tsconfig.json` alias. The config can have any name Astro takes, in the `srcDir` your `astro.config` sets.

It does not guess. When a value depends on running code, such as an environment variable, a condition, a helper from an npm package, or a `file()` parser, the collection's files aren't matched to its schema. Posto then says why, and which file in [`.posto`](/frameworks/describing-collections/#collections-that-the-framework-defines) can tell it where the entries are. Schema files left over from a renamed or removed collection are ignored.

Entry IDs follow Astro's default `generateId` (the frontmatter `slug`, otherwise the base-relative path slugified), so the filenames Posto manages match the site's URLs.

## How Zod schemas become form fields

Posto reads the JSON Schema that Astro generates, or [the source of your schemas](#before-astro-has-run) until there is one. These common Zod types produce dedicated controls:

| Zod schema                                    | Posto field                                                              |
| --------------------------------------------- | ------------------------------------------------------------------------ |
| `z.string()`                                  | Text input (honors `.min()`, `.max()`, `.regex()`, `.url()`, `.email()`) |
| `z.number()`                                  | Number input (honors `.min()`, `.max()`, `.positive()`, `.int()`, …)     |
| `z.boolean()`                                 | Toggle switch                                                            |
| `z.enum([...])`, `z.literal(1)`, their unions | Select dropdown, saved as the text or number the schema names            |
| `z.date()` / `z.coerce.date()`                | Date picker, saved as a plain YAML date                                  |
| `z.string().date()` / `z.iso.date()`          | Date picker, saved as a quoted string                                    |
| `z.string().datetime()` / `z.iso.datetime()`  | Date and time picker, saved as a quoted string (new values are in UTC)   |
| `z.array(...)`                                | Repeatable list (honors `.min()`, `.max()`)                              |
| `z.object({...})`, `.and()`                   | Nested group of fields                                                   |
| `z.discriminatedUnion("type", [...])`         | Select dropdown, then the fields of the chosen branch                    |
| `z.union([...])` of objects                   | The fields of every branch; those not in all of them are optional        |
| `z.union([z.string(), z.number()])`           | Text input. A number stays a number until you type something else        |
| `z.union([z.number(), z.literal("auto")])`    | Text input that takes a number or one of the words                       |
| `image()`                                     | Image picker                                                             |
| `reference("collection")`                     | Dropdown of that collection's entries                                    |
| `.optional()`                                 | Same control, not required                                               |
| `.nullable()`                                 | Same control; clearing it saves `null`                                   |
| `.default(...)`                               | Same control. Toggles, dropdowns, and lists show the default             |

Posto doesn't write a default into the file, because Astro applies it when it builds.

### `image()` and `reference()`

Astro compiles [`image()`](https://docs.astro.build/en/guides/images/#images-in-content-collections) and [`reference()`](https://docs.astro.build/en/guides/content-collections/#defining-collection-references) fields to plain strings in the generated schema, so Posto recovers them from the source of `content.config.ts`. It finds them at any depth, in schemas you build with `.extend()`, `.merge()`, `.pick()`, `.omit()`, or a spread `.shape`, and in schemas and helpers from other files.

```ts
// src/content.config.ts
const blog = defineCollection({
  loader: glob({ base: "./src/content/blog", pattern: "**/*.md" }),
  schema: ({ image }) =>
    z.object({
      title: z.string(),
      cover: image(), // → image picker
      author: reference("authors"), // → dropdown of `authors` entries
    }),
});
```

If a schema comes from a package or depends on running code, these fields fall back to plain string inputs. Validation is unaffected; only the specialized control is lost.

### Data collections

A `glob()` of JSON, YAML, or TOML files is a collection like any other, as is one with `type: "data"`. All of the file is the form, and there's no body. A `reference()` to it is a dropdown of its entries, and follows when you rename one.

A collection of YAML or JSON with one `image()` field is an [image library](/frameworks/astro/media-libraries/) if most of its entries are about their image: the image is beside the entry's file and has the same name, as `beach.jpg` and `beach.yml` do, or it's on a CDN. You find it in the media library, and not among the collections. Others, such as authors with a portrait, are collections like any other.

### Before Astro has run

A fresh clone has no generated schemas, unless you [commit them](/frameworks/astro/getting-started/#recommended-gitignore). Posto then works out the fields from the source of your schemas, in Zod 3 or 4, without running it. It follows constants, spreads, enums, your own functions, and schemas from other files of the site, and gives you the same form that the generated schema would.

What it can't read, such as a schema from an npm package, is shown read-only. A notice names those fields. Either have Astro generate its schemas, by starting the preview or running `astro sync`, or give the fields a type in [`.posto`](/frameworks/describing-collections/#collections-that-the-framework-defines).

Once there are generated schemas, Posto goes by them. If one has other fields than your content config, because it was generated before the last change, a notice says which.

## Not supported

Posto has no control for these values. It shows them read-only, keeps them as they are in the file, and never blocks a save because of them. Edit them in the raw file, which **Show raw file** above the fields opens. You don't need developer mode for that.

- **Records and tuples**, e.g. `z.record(...)` and `z.tuple([...])`.
- **Arrays of arrays.**
- **Unions that mix objects or lists with other values**, e.g. `z.union([z.boolean(), z.object({...})])`, and those of dates and numbers.
- **Schemas that contain themselves**, from where they repeat.
- **`z.custom()`, `z.any()`, `z.unknown()`**, and other schemas with no concrete shape.

Two further limits:

- **The body of Markdoc** and other text that isn't Markdown is edited as plain text, below the form.
- **Zod carries no editor metadata.** Fields are labeled with their names, and dropdowns show the stored values, unless [`.posto`](/frameworks/describing-collections/#collections-that-the-framework-defines) gives them labels.

:::note[Custom entry IDs] If a `glob()` loader uses a custom `generateId`, Posto cannot predict entry IDs. `reference()` fields to that collection become plain strings, and the collection cannot be managed as an image library. :::
