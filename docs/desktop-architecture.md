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
  posto            The GPUI app.
src-tauri          Android only: a thin Tauri wrapper over posto-backend.
packages/, apps/ios, apps/mobile
                   The TypeScript logic, which iOS and Android still run.
```

## Rules

- **Only `posto` knows about GPUI.** The other crates build and test without a
  window, and the iOS app can adopt them later. Keep their APIs plain: owned
  data in and out, serde types, no lifetimes in public structs, and no
  callbacks that assume a thread.
- **Nothing blocks the UI thread.** Functions below `posto` are blocking. The
  app calls them through `cx.background_spawn`.
- **State belongs to a window.** Each window owns a `Workspace` entity with its
  own site, open file, dev server and preview. The only globals are settings,
  the GitHub session and the update check.
- **The TypeScript is the specification** while both exist. Ports keep its
  names (in snake_case) and module boundaries, so a fix on one side is easy to
  find on the other. Where Rust must differ, a comment says why.

## Golden fixtures

User files depend on two JavaScript libraries: `yaml` (frontmatter edits that
keep comments and quoting) and TipTap's markdown support. The Rust versions are
checked against recorded output from the originals.

`scripts/golden/` holds the generators, which run the TypeScript with Vitest
and write JSON to `crates/<crate>/tests/golden/`. The fixtures are committed,
so `cargo test` needs no Node. Regenerate them after changing the TypeScript.

## Preview and overlays

The preview is the system webview (through wry). On macOS GPUI composites it, so
menus and dialogs draw over the page. Windows and Linux attach it as a child
window that always covers GPUI content, so the app hides the page behind a still
image while something overlaps it. Linux runs under X11 or XWayland, because
the webview can't be embedded under Wayland.
