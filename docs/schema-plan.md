# Plan: any website framework

What changes so that Posto can edit sites of frameworks it has no adapter for,
and of app frameworks with a content library. `schema-architecture.md` describes
what is there now. Each part moves into it once it's built, and this file goes
when all of them have.

Its principles stand. Two matter most here: Posto never runs a site's code to
learn its schema, and what it can't tell, it says.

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

## 4. Content libraries

Nuxt Content, Content Collections and Velite are built: see
`schema-architecture.md`. What's left is **Fumadocs** (`source.config.ts`), read from
its config without running it, as the others are.

## Not planned

- Running a site's config.
- Adapters outside of Posto's own code. `.posto/` is how a site describes a
  framework that Posto doesn't know.
- Editing Markdoc, MDC or Svelte components as blocks. They're kept verbatim.
