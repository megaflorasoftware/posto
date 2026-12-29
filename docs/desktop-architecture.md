# Desktop app architecture

The desktop app is written in Rust with [GPUI](https://gpui.rs) and
[gpui-kit](https://gpui-kit.com). It replaced the Tauri app; the body editor and
most screens follow that app's layout and behavior.

```
crates/
  posto-core       Schemas, frontmatter, MDX, project adapters. Pure functions.
  posto-richtext   Body document model: markdown round trip, transactions, commands.
  posto-backend    Files, git, GitHub, media storage, dev server, settings, secrets.
  posto-images     Image decoding and resizing.
  posto-engine     Headless app logic: sessions, forms, sidebar, media, publishing.
  posto-updater    Checks the release feed, verifies, downloads and installs updates.
  posto            The GPUI app.
src-tauri          Android only: a thin Tauri wrapper over posto-backend and
                   posto-engine.
packages/, apps/ios, apps/mobile
                   The TypeScript that iOS and Android run.
```

## Rules

- **Only `posto` knows about GPUI.** The other crates build and test without a
  window, and the mobile apps use them. Keep their APIs plain: owned
  data in and out, serde types, no lifetimes in public structs, and no
  callbacks that assume a thread.
- **Nothing blocks the UI thread.** Functions below `posto` are blocking. The
  app calls them through `cx.background_spawn`.
- **State belongs to a window.** Each window owns a `Workspace` entity with its
  own site, open file, dev server and preview. The only globals are settings,
  the themes, the GitHub session and the update check.
- **Colors and sizes come from the [design system](design-system.md)**, never from
  a number in a view. A test checks that.
- **Rust is the specification** for what a site is: detection, schemas,
  `.posto/`, which files belong to a collection, routes, entry IDs, components,
  template tags, new files, the sidebar and what a reference offers. The mobile
  apps ask through `posto_engine::mobile` and derive none of it, so a framework
  adapter is written once. Its calls are stateless and answer for a whole list or
  form, because JavaScript has to wait for them.
- **Some logic exists twice**, in Rust for desktop and in TypeScript for mobile:
  the form, listing and importing into image libraries, the steps of a publish
  and, for Android only, the Markdown body. Mobile's form follows desktop's rules for what an edit
  writes, but Rust gives it its fields: fitted to the values of the one file,
  with what that inherits (`mobile::form_fields`). It checks values itself, because an edit has to know at
  once whether the file can take one, and an answer from Rust comes later.
  `posto-engine/tests/golden/field_rules.json` holds both to the same answers:
  change the rules in Rust, record it, and follow in `validate.ts` and
  `formModel.ts`. It only edits YAML frontmatter; other formats can be
  read there but not changed. Keep names and module boundaries alike, so a fix
  on one side is easy to find on the other.
- **Rust makes, renames and deletes entries** for every app, because an entry can
  be a folder, have translations, or be one of many in a data file.
- **Rust lists and changes media** for every app: it renames, moves and deletes
  it with everything on the site that mentions it, validates image libraries, and
  works out what a publish does with media for a CDN. If files can't follow a
  change, or pages would go with a folder, it comes back as a question first
  (`mobile::media::MediaQuestion`). It also says which files moved and went, for
  the open one to follow: mobile runs such work between that file's saves, as the
  desktop does (`changeFiles` in `useCurrentFile.ts` and iOS's `document.ts`).
- **Rust saves files** for every app, with the text that an edit was made from
  (`posto_backend::save`). What changed in the file since then stays, such as
  links that followed a rename. Desktop asks when both changed the same lines; on
  phones the user's edit wins (`mobile::save_file`, and `save_formatted_file` on iOS).

## Golden fixtures

User files depend on two JavaScript libraries: `yaml` (frontmatter edits that
keep comments and quoting) and TipTap's markdown support. The Rust versions are
checked against recorded output from the originals.

`scripts/golden/` holds the generators, which run the TypeScript with Vitest
and write JSON to `crates/<crate>/tests/golden/`. The fixtures are committed,
so `cargo test` needs no Node. Regenerate them after changing the TypeScript.
What only Rust does has no generator; those fixtures are recorded from Rust.

It goes the other way for the mobile apps' demo, which has no Rust behind it.
`crates/posto-engine/tests/mobile.rs` records what Rust says of the demo site in
`packages/ipc/src/demo-project.json`, and fails when that's out of date.

The TypeScript editor, which Android uses, loses some content on save: tables,
comments, links around images, what's nested under numbered items, task list
checkboxes, footnotes, entities such as `&copy;`, HTML that isn't a whole
element, escapes such as `1986\.`, and in MDX escaped braces and expressions
inside of text. It also escapes characters that mean nothing where they are.
The desktop app keeps all of that, so those records are listed as `KEPT` in
`posto-richtext/tests/markdown_golden.rs` and must save unchanged.

## Saving a body

A body is never written from the document alone. `markdown::Original` remembers
the source of each top-level block and of what's between them:

- A block that wasn't edited is written as the file has it.
- An edit to a block is made in its source, with a three-way merge between what
  Posto would write for the block before and after it. The result is only used if
  it reads as the edited block.
- Otherwise, and for new blocks, `serialize` writes Markdown, with only the
  escapes the text needs.

`BodySyntax` in `posto-core` says which template tags are kept as opaque nodes
(`RawBlock`, `RawInline`) and which components are blocks. The adapter gives it
for each file (`ProjectAdapter::body_syntax`), with the shortcodes the site has.
When a file is renamed or the shortcodes change, `BodyEditor` reads the body again.

Shortcodes are components like those in MDX: the same nodes, rows, props and
insert menu, from the same `ComponentSchemaSource`. `TagForm` says how the tag is
written, and `posto_core::shortcodes` reads and writes those that aren't JSX. A
shortcode the site doesn't have stays opaque.

`Original::loss` finds the first block that `serialize` would change the meaning
of. A file that has one opens as text, with a notice.

`tests/corpus/` has bodies as Hugo, Jekyll, Eleventy and Astro sites write them.
Editing any text in one may change nothing else.

While a block with components in it is merged, a character stands in for each of
those that weren't edited (`markdown/stand_ins.rs`). The merge can't change them
then, so moving one only changes where it is.

## The body on iOS

iOS edits the same document. `posto_engine::body::session` keeps an open body and
does everything to it: typing with its input rules, keys, commands, undo, the "/"
menu, adding and moving components, forms for their props, and the text to save.
The app sends it a `Request` and draws the blocks that each `Update` brings, which
are only those that changed. Places are the document's own, so nothing is worked
out twice.

What both apps need of components is in `posto_engine::body`: which hold others,
what a row says, where one can go and what usually goes in it. `rich_text` and
`editor` on the desktop call that, and `Views/Page` on iOS gets it with the blocks.

## Formatting on save

`posto_backend::format` has the site's own formatter read what's about to be
written. `format/tools.rs` has a row for each: Prettier, Oxfmt, Vite+, Biome, dprint,
Deno, mdformat, rumdl, Taplo and ESLint, of which only the rules for layout run. It
finds them in the packages, configuration files and `.pre-commit-config.yaml` of the
site's folder and those around it in the repository. If there are several, a file
gets the first that takes its kind.

People can turn it off, or choose one for a site, in Settings. A site that
configures Prettier without installing it gets Posto's, which is downloaded once, and
`uv` can run Python hooks that aren't installed.

Phones can't run programs, so on iOS the app brings Prettier 3 itself, for sites that
use it (`format/host.rs`). It has no way to look for its configuration there, so
`format/options.rs` finds the options: from `overrides`, `.editorconfig` and the files
that say what to ignore. Swift runs it in a JavaScript engine of its own
(`Formatter.swift` and `engine/src/formatter.ts` in `apps/ios`). A site with another
formatter, with plugins, or with a configuration that's a script isn't formatted there.
The checks below are the same. Saving there only writes, as an app can be gone any
moment (`mobile::save_formatted_file`), and formatting comes afterwards without holding
up the next save (`format_saved_file`). iOS's `document.ts` keeps what the file has apart
from what's edited. When a save brings in changes from elsewhere, text that was typed
meanwhile says which text it was typed in (`textRevision`), and is merged with the rest.
The page shows the new text once nobody is in it. `slow-saves.test.ts` plays all of
this at random.

- `format/programs.rs` runs the programs, and is all that's only for desktop. Cargo's
  feature `format` has the rest.
- Write files with `save::save_formatted`, `save_over` or `formatted`, and several
  at once with `format_all`, which runs a few formatters side by side.
- A save never fails because of a formatter. If it fails or takes too long, the file
  is written as it was.
- What a formatter returns is only used if the page is still the same one. Formatters
  take template tags, shortcodes, MDC and even frontmatter for Markdown, and
  Prettier has an MDX parser of its own that changes text. So `format/reading.rs`
  reads the page before and after with the parser that Astro and others use, and
  compares every block, item, link and character. `posto_core::protect` does that for
  what isn't Markdown, and `posto_core::code` compares code word by word. If something
  changed, the formatter gets the text again with placeholders for tags, for exports
  and for the languages of code. If that doesn't help either, the file is written as it
  was, and so are pages that can't be read and those over 100 kB (on iOS also data files over 200 kB). Jekyll and Nuxt read
  some Markdown in a way of their own, for which `reading::Dialect` has more rules. When
  in doubt, a page isn't formatted. `tests/real_formatters.rs` runs the real ones on pages of each
  framework.
- What was edited and what the formatter changed are told apart by `save::Base`, which
  has the text that the editor had and the one that the file got for it. Merging a
  formatted text with one that isn't takes every line of it for an edit, so all versions
  are formatted before they're merged. Without a formatter that works, `merge::carry`
  makes the edits in what the file had, and only if the page then reads the same as the
  editor's. Otherwise the user is asked. When they keep their version, or the app quits,
  `merge::combine` takes theirs of each paragraph, item or heading that both changed, and
  finds those by their words.
- Nothing of a site runs before the user trusts it (`posto_backend::trust`): not its dev
  server, its package manager, its formatters, what lists its pages, or a credential helper
  in its `.git/config`. The window asks when a site is opened, and the preview offers it
  after a "Not now". Trust is for one repository, and sites that were opened before there
  was a question have it. Whatever starts a program for a site has to ask first.
- Nothing of a site runs before its packages are installed, and Python packages are
  only downloaded once someone agrees. Until then `format/trust.rs` only lets a
  formatter have a configuration whose every option is known to be data. Packages that
  come with the repository don't count as installed, and neither mise nor another
  version manager may choose a program by what's in the site's folder. Only known options
  of hooks are used, as any other argument can be a file to format.
- Quitting writes the text first and formats afterwards, for two seconds at most. Each
  window has its own `format::Patience`, so closing one doesn't stop the others' saves.
  Library entries are formatted in the background, as they're saved on the UI thread.
- The editor doesn't show what the formatter made of its text until the file is
  opened again. Replacing the text would lose the caret and the undo history, so
  `CurrentFile` knows what the file has (`bases`) apart from what the editor has.

## Components in the body

`rich_text/components` draws every component as a row, and those that another
holds as a list of rows. What a row says may only come from what's known of any
component, never from what its props are called or how its site is styled:

- Its label is the first required prop declared as plain text (`body/facts.rs` in posto-engine).
  Other props are shown by name. A picture comes from a prop that takes images.
- It's drawn as a container if it holds components, or if it's empty and holds
  some elsewhere on the site. `body/usage.rs` counts that in the site's MDX,
  which is also where the suggestions for what to add in it come from.

"/" in the text opens a menu of blocks and components (`rich_text/view/slash.rs`,
with its items from `body/slash.rs`). Typing never replaces a selected
component. A component that's moved keeps its `NodeId`, and with that its form
and whether it's open.

## Preview and overlays

The preview is the system webview (through wry). On macOS GPUI composites it, so
menus and dialogs draw over the page. Windows and Linux attach it as a child
window that always covers GPUI content, so there the app hides the page while a
dialog, drawer or the branch menu is open, and shows notifications at the bottom
left. Linux runs under X11 or XWayland, because the webview can't be embedded
under Wayland.

## What differs on Windows and Linux

A Mac shows none of these. `.github/workflows/screens.yml` runs the app on all
three systems and keeps pictures of it.

- **Paths are text with `/` everywhere.** Turn a path into text with
  `PathExt::to_text` and resolve one with `PathExt::canonical`
  (`posto-backend/src/paths.rs`), not `to_string_lossy` and `canonicalize`:
  the engine compares paths as text, and Windows resolves to a `\\?\` form that
  allows no `/`.
- **Don't wait for Windows inside an update.** WebView2 and COM calls from the
  UI thread handle window messages while they wait, which GPUI can't take then.
  The page starts outside of updates, and spelling has its own thread.
- **npm, pnpm, yarn and corepack are `.cmd` files on Windows**, so `env.rs`
  runs them through `cmd`.
- **X errors end the app under GTK.** Closing a window also closes the page's,
  so `web_view.rs` ignores errors about windows that are gone.
- **Linux without a graphics card uses OpenGL.** GPUI's windows stay black with
  Mesa's software Vulkan, so `main.rs` hides it there.

## Trying screens without real services

Debug builds, and builds with the `driver` feature, read these variables. Release
builds ignore them.

- `POSTO_FAKE_GITHUB=signed-out|signed-in|credential-error` replaces the GitHub
  sign-in with a fake one, so its screens can be tried without the keychain or
  github.com. `driver` builds are signed out unless it says otherwise.
- `POSTO_FAKE_DEPLOYMENT` is a JSON file with the repository and workflow runs to
  show, in `driver` builds. See `crates/posto/src/publish/sources.rs`.
- `POSTO_UPDATE_FEED`, `POSTO_UPDATE_PUBKEY` and `POSTO_UPDATE_TARGET` point the
  update check at a feed on localhost, a minisign public key, and a stand-in
  `Posto.app` (or AppImage) to replace. Without them, development builds never
  check for updates. A trial update quits instead of relaunching.
