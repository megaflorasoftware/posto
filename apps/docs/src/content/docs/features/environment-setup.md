---
title: Environment setup
description: How the desktop app prepares a site's toolchain, installs dependencies, and starts its development server.
---

The desktop app prepares and runs a site without requiring a terminal. That local environment powers the [live preview](/features/previewing-a-site/).

## What happens when a site opens

When you open a site, Posto:

1. **Detects the toolchain** the selected project needs. A site without npm packages, such as a plain Hugo site, isn't asked to install Node.
2. **Installs Node and the package manager** if they're needed and missing, in Posto's managed environment, without changing a system-wide Node installation.
3. **Installs the project's dependencies** with its package manager: the one in `packageManager` in `package.json`, or else the one whose lockfile the project has (npm, pnpm, Yarn, or Bun).
4. **Starts the development server** and connects the preview pane to it.

Posto doesn't install Bun, Hugo, Ruby, or Zola. If one is missing, the preview says where to get it; select **Retry** once it's installed.

Posto shows each setup step as it runs. The first setup takes the longest; later sessions reuse the installed toolchain and dependencies.

If the site changes—for example, after pulling new dependencies—Posto updates the environment the next time it opens the project. **Restart Preview** restarts the development server without repeating the full setup.

## How the development server is started

Posto uses the first of these that the site has:

1. The command in `.posto/index.json`.
2. The `dev` script in `package.json`, or else its `start` script. Posto adds `--port` with a free port.
3. The framework's own command, for Astro, Eleventy, Hugo, Jekyll, Zola, and [app frameworks](/frameworks/app-frameworks/). Hugo and Jekyll also show drafts and future posts this way, and Zola drafts. Posto's command for Hugo needs version 0.123 or later.
4. Its own server for plain HTML, if there is an `index.html` at the top of the site. It needs nothing installed, and reloads the page when a file changes. It serves only files inside the site's folder, and none whose name starts with a dot, except in `.well-known`.

Set a command if a site needs something else. `{port}` stands for the port to serve on, which is also in the `PORT` environment variable:

```json
{
  "dev": { "command": "hugo server --port {port} --environment staging" }
}
```

A changed command is used from the next **Restart Preview**.

### Running the site in a terminal too

The preview runs its own server beside one you started yourself, and never stops yours. Astro 7 refuses a second server for a site unless it's given `--ignore-lock`, which Posto adds to its own Astro command and to a `dev` script that ends with `astro dev`. Add it yourself to a command in `.posto/index.json`. Astro 7.0 doesn't have that option: there the preview says where the other server is running, so you can stop it and select **Retry**.

## Mobile

The mobile app does not run a development server. It edits repository files directly and relies on committed schema files for typed forms. For Astro sites, see the [recommended `.gitignore`](/frameworks/astro/getting-started/#recommended-gitignore).
