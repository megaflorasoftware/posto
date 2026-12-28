# Posto for iOS

> Trouble building it? [HANDOFF.md](HANDOFF.md) has setup and troubleshooting notes.

The iOS app, in SwiftUI. It replaced the Tauri mobile app on iOS (that app,
`apps/mobile`, stays for Android). Every screen is native; the logic
underneath is the same code the Tauri apps run:

```
SwiftUI views ──► Swift models ──► engine.js in JavaScriptCore ──► Rust bridge
 (Posto/Views)     (Posto/Models)   (engine/, @posto/core+editor)   (native/, posto-engine)
```

- **`engine/`** bundles `@posto/core` and the non-React parts of
  `@posto/editor` into one script. It owns repository sessions, the form
  model and autosave queue, git sync and publish, media, and deployments.
  `@posto/ipc` resolves to `engine/src/ipc.ts`, which sends commands to the
  native transport. The browser mock (`@posto/ipc/mock`) doubles as the
  **demo backend**. It also bundles Prettier into a second script,
  `formatter.js`, which formats what's saved.
- **`native/`** exposes `crates/posto-backend`'s commands, and what
  `crates/posto-engine` says about a site and its schemas, under the names the
  Tauri app uses, through one C function, `posto_invoke(command, argsJSON)`,
  packaged as `PostoNative.xcframework`.
- **`Posto/`** is the app: `Engine/` hosts the script, `Models/` hold
  observable state, and `Views/` hold the screens.

The body of a page goes past the script. `Views/Page` edits it in place, on the
document that the desktop edits: `PageCore` calls `posto_editor`, which answers at
once, and `PageCanvas` draws the blocks it gives and is the system's text input
(`UITextInput`). `PageLayout` sets text and boxes, and `PageItemViews` draws those on
the screen. `PageModel` joins that with the file, the bars and the sheets.

## Building

You need Xcode 26 or later with an iOS simulator runtime, Rust (via rustup),
Node 24 with pnpm, and XcodeGen (`brew install xcodegen`).

```sh
pnpm build:ios                         # Release build, installed on a paired iPhone or iPad
pnpm build:ios --debug                 # Debug build; --no-install only builds
pnpm ios:simulator                     # build, install, and launch on an iPhone simulator
apps/ios/scripts/bootstrap.sh          # JS deps, both scripts, the Rust xcframework, Posto.xcodeproj
apps/ios/scripts/run-simulator.sh --demo
apps/ios/scripts/run-simulator.sh --tour   # demo walkthrough, a snapshot per screen
```

`pnpm build:ios` runs the bootstrap itself; `DEVICE=<name or identifier>`
picks the device when several are paired. It never launches the app.

Or open `apps/ios/Posto.xcodeproj` and run the **Posto** scheme to sign in
with GitHub, or **Posto Demo** for fixture content with no network. On the
sign-in screen, "Explore a demo site" switches modes too.

The app is `net.megaflora.posto`, the identifier the Tauri iOS app had, and
signs with the same team (`K56D2LK4DS`; change it under Signing &
Capabilities if needed). Installed over the Tauri app, it keeps that app's
GitHub sign-in (the same Keychain item) and downloaded repositories (the same
`Application Support/net.megaflora.posto/repos`). The Tauri iOS build
(`pnpm build:ios:tauri`) now installs separately, as "Posto (Tauri)",
`net.megaflora.posto.tauri`.

The first Rust build takes several minutes. After editing Rust, rerun
`scripts/build-native.sh`, with `--simulator` to build only what this Mac's
simulator needs; the engine is rebundled on every Xcode build.

## Checks that don't need Xcode

```sh
pnpm --filter ios test             # engine flows against the demo backend
apps/ios/scripts/engine-smoke.sh   # the bundle in JavaScriptCore through the Swift host
apps/ios/scripts/typecheck.sh      # every Swift file, as Mac Catalyst
apps/ios/scripts/catalyst-demo.sh  # run the demo on this Mac (--tour snapshots each screen)
```

## Differences from the Tauri app

- The body is the desktop's document in a native view, instead of TipTap. The
  props of a component open in a sheet, rather than in its row, and components
  are dragged by holding them.
- A page shows its fields at a glance above the body. They open in a sheet.
- An image-library reference's metadata opens in the asset editor (long-press
  or swipe the field) rather than inline under the field.
- iPad gets the file tree and the editor side by side.
