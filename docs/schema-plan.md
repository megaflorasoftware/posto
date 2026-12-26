# Plan: any website framework

What changes so that Posto can edit sites of frameworks it has no adapter for,
and of app frameworks with a content library. `schema-architecture.md` describes
what is there now. Each part moves into it once it's built, and this file goes
when all of them have.

Its principles stand. Two matter most here: Posto never runs a site's code to
learn its schema, and what it can't tell, it says.

## 4. Content libraries

In this order, each read from its config without running it, with the reader for
Zod schemas that Astro's fallback uses:

1. **Nuxt Content 3** (`content.config.ts`). It has conventions for routes, so
   it answers for those of its collections (`ContentSource::entry_routes`).
2. **Content Collections** and **Velite**: Zod-like schemas, used with Next.js,
   SvelteKit and others.
3. **Fumadocs** (`source.config.ts`).

Component syntax that Posto doesn't know, such as Vue components in Markdown, is
kept as it is and shown as such (`UnknownSyntax`).

## Not planned

- Running a site's config.
- Adapters outside of Posto's own code. `.posto/` is how a site describes a
  framework that Posto doesn't know.
- Editing Markdoc, MDC or Svelte components as blocks. They're kept verbatim.
