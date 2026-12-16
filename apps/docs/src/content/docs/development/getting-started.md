---
title: Getting started
description: Set up the Posto monorepo and run the app, tests, linting, and formatting locally.
---

The desktop app is written entirely in Rust with [GPUI](https://gpui.rs). It lives in `crates/`, a Cargo workspace. The mobile apps share the TypeScript packages in `packages/`, a [pnpm](https://pnpm.io) workspace: the iOS app is native SwiftUI (`apps/ios`) and runs them in JavaScriptCore, and the Android app is a [Tauri](https://tauri.app) wrapper (`src-tauri`) around `apps/mobile`. All of them use the same Rust backend, `crates/posto-backend`.

```
crates/
  posto/           The desktop app's windows and views (GPUI)
  posto-engine/    What the desktop app does, without any interface
  posto-richtext/  The body editor's document model and Markdown
  posto-core/      Framework adapters, parsing, and configuration logic
  posto-backend/   Files, git, GitHub, media storage, and the dev server
  posto-images/    Image resizing and encoding
  posto-updater/   The desktop app's updates
apps/
  ios/       iOS app (SwiftUI), with its engine (engine/) and Rust bridge (native/)
  mobile/    The Android app's interface (React + Mantine)
  docs/      This documentation site (Astro Starlight)
packages/
  core/      posto-core's TypeScript counterpart, for the mobile apps
  editor/    Shared rich-text editor components, for the mobile apps
  ipc/       Typed wrappers around the backend's commands
packaging/   The desktop app's installers
src-tauri/   The Android app's Tauri wrapper
```

## Prerequisites

For the desktop app, the **[Rust toolchain](https://www.rust-lang.org/tools/install)** is enough on macOS and Windows. On Linux, `packaging/linux/install-build-deps.sh` installs the system libraries it needs on Ubuntu.

For the mobile apps, the TypeScript packages, and this site:

- **Node 24** (the exact development version is in `.nvmrc`)
- **pnpm 11.8.0** (pinned in `package.json`)
- For Android, the Rust toolchain and **[Tauri's system dependencies](https://tauri.app/start/prerequisites/)**

Install workspace dependencies from the repo root:

```sh
pnpm install
```

## Everyday commands

Run these from the repo root:

| Command          | What it does                                                |
| ---------------- | ----------------------------------------------------------- |
| `pnpm dev`       | Run the desktop app in development                          |
| `pnpm build`     | Build the desktop app for release, without packaging it     |
| `pnpm test`      | Run the TypeScript test suites (Vitest) across all packages |
| `pnpm typecheck` | Type-check every package and app (`tsc --noEmit`)           |
| `pnpm check`     | Run formatting, lint, and type-aware Vite+ checks           |
| `pnpm format`    | Format supported files with Vite+                           |
| `pnpm lint`      | Run Vite+ lint checks                                       |

The iOS app needs Xcode, XcodeGen (`brew install xcodegen`) and Rust; see `apps/ios/README.md`.

| Command                | What it does                                                     |
| ---------------------- | ---------------------------------------------------------------- |
| `pnpm build:ios`       | Build the iOS app and install it on a paired iPhone or iPad      |
| `pnpm ios:simulator`   | Build the iOS app and run it on a simulator                      |
| `pnpm build:ios:tauri` | Build the Tauri iOS app, installed separately as "Posto (Tauri)" |

`pnpm dev` runs `cargo run -p posto`, which also takes the folder of a site to open: `cargo run -p posto -- ~/sites/my-site`. Set `POSTO_DATA_DIR` to a folder to keep a development build's settings and caches apart from the installed app's.

Rust checks for the desktop app and the crates run from the repo root:

```sh
cargo fmt --all                              # format
cargo clippy --workspace --all-targets       # lint
cargo test --workspace                       # test
```

The Android wrapper (`src-tauri`) and the iOS bridge (`apps/ios/native`) are Cargo workspaces of their own. Run the same checks from inside them.

## Testing

TypeScript tests use [Vitest](https://vitest.dev) and live alongside the code they cover (for example, `packages/core/test/`).

```sh
pnpm test                      # run every package's suite once
pnpm --filter @posto/core test:watch   # watch mode for a single package
```

Rust tests run with `cargo test --workspace`. Many of them compare the Rust code with results recorded from the TypeScript packages; `scripts/golden/README.md` explains how to record them again.

## Linting and formatting with Vite+

Formatting, linting, and type-aware analysis use [Vite+](https://viteplus.dev) (`vp`), which combines Oxfmt, Oxlint, and tsgolint:

```sh
pnpm check          # format, lint, and type-aware checks
pnpm format         # write formatting changes
pnpm lint           # lint without formatting
```

The root `vite.config.ts` defines repository-wide formatting, ignore patterns, and type-aware linting. Each app keeps a separate `vite.config.ts` for development and builds.

:::note[Installing Vite+] Install Vite+ with the official script: `curl -fsSL https://vite.plus | bash`. If `vp` reports that it cannot find a native binding, reinstall it with the same script to restore the platform-specific Oxfmt and Oxlint packages. :::

## Continuous integration

`.github/workflows/check.yml` runs on pull requests and pushes to `main`:

- **TypeScript** — install with the lockfile, type-check, test, verify formatting, and lint with warnings denied
- **Desktop** — `cargo fmt --check`, `cargo clippy -- -D warnings`, and `cargo test` for the desktop app and its crates, on macOS, Linux, and Windows
- **Rust** — the same checks for the Android wrapper (`src-tauri`)
- **Rust (native apps)** — the same checks for the iOS app's bridge (`apps/ios/native`) on macOS, plus a check build for iOS devices

The Rust jobs always report a result, but their expensive steps run only when the Rust sources they build or the workflow change. A documentation-only or frontend-only pull request therefore skips the Rust compile. The Rust version and components are pinned in each workspace's `rust-toolchain.toml` for both CI and local commands.

`packaging.yml` builds the installers and tries the updates, and `screens.yml` runs the desktop app on macOS, Linux, and Windows and keeps pictures of the screen.

A separate `release.yml` builds and publishes the desktop app on tagged releases; `docs/releasing.md` describes it.
