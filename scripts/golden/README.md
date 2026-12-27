# Golden fixture generators

These scripts run the TypeScript that Rust was ported from and that the mobile
apps still use, and record what it does, so Rust can be tested against it. Run
them from the repo root with the installed `node_modules`.

## Markdown parse and serialize (`crates/posto-richtext`)

`richtext-md.test.ts` and `richtext-mdx.test.ts` feed every input in
`richtext-corpus.ts` to the body editor, built exactly as `BodyEditor.tsx`
builds it, and write `crates/posto-richtext/tests/golden/markdown-md.json` and
`markdown-mdx.json`:

```sh
packages/editor/node_modules/.bin/vitest run \
  --config scripts/golden/richtext-markdown.vitest.config.ts
```

Each record holds `input`, the `body` and `imports` after
`splitLeadingImports` (MDX only), the parsed `doc` and `markdown` right after
creation, `composed` (the managed imports above the markdown, as
`composeMarkdown` emits it), and snapshots after the first empty transaction
(`afterTransaction`), after component schemas load (`afterSchemas`, for cases
with `schemas`) and after every component card's raw source is dropped
(`afterRawCleared`). `error`/`errorPhase`, `checkError` and `console` record
failures. See `richtext-shared.ts` for details.

The two modes live in separate test files on purpose: `@tiptap/markdown`
registers tokenizers on the global `marked` singleton, and Vitest gives each
file its own module registry. In the app both modes share one registry (see
the note in `richtext-shared.ts`).

To check a real site, point the site check at it. It writes nothing to the
repo:

```sh
POSTO_GOLDEN_SITE=/path/to/site POSTO_GOLDEN_SITE_OUT=/tmp/site-golden.json \
  packages/editor/node_modules/.bin/vitest run \
  --config scripts/golden/richtext-markdown.vitest.config.ts richtext-site
```

## The others

Each says at its top how to run it and what it writes:

- `yaml.mjs` (cases in `yaml-cases.mjs`): parsing and editing YAML and data files
- `yaml-corpus.mjs`: the same for a folder of your own files; writes nothing to
  the repo
- `mdx.mjs`: scanning MDX components and their props
- `js.mjs`: number formatting, sorting, URL escapes, slugs and globs
- `entities.mjs`: HTML character references
- `marked.mjs`: Markdown tokens
- `media.test.ts`: media moves, renames and CDN plans

## Records that Rust keeps

Schemas, `.posto/`, detection, new files, component props and the form are
Rust's own now, so nothing here records them. Their fixtures stay as they are, or
are recorded from Rust where a behaviour changes on purpose:
`crates/posto-core/tests/golden/project.json`, parts of `mdx.json` (which
`mdx.mjs` keeps) and `crates/posto-engine/tests/golden/forms.json`, which
`POSTO_RECORD=1 cargo test -p posto-engine --test forms_golden` writes.

## Theme stylesheets (`crates/posto-engine`)

`theme-css.mjs` asks Chromium, which Obsidian runs in, what variables and colors
come down to, and writes `crates/posto-engine/tests/golden/theme_css.json`. The
script says how to run it.
