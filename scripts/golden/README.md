# Golden fixture generators

These scripts run the real TypeScript and record what it does, so the Rust
ports can be tested against it. Run them from the repo root with the installed
`node_modules`.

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

## Form edits and new files (`crates/posto-engine`)

`forms.mjs` replays edits through the frontmatter and data form editors
(`FormEditor.tsx`, `DataFormEditor.tsx` and the `FieldEditor` handlers the
operations stand for) over the real `@posto/core` and editor modules, plus
`buildNewFileFromValues` and `renameTargetForContent`, and writes
`crates/posto-engine/tests/golden/forms.json`:

```sh
node scripts/golden/forms.mjs
```

The form has since moved on from the TypeScript: it leaves out defaults and
empty items, and keeps required text that was cleared. So take new cases from
this script, not its results; `POSTO_RECORD=1 cargo test -p posto-engine --test
forms_golden` records those. `tests/forms_golden.rs` checks every write byte for
byte.
