#!/usr/bin/env python3
"""Runs the desktop app on a small site and takes pictures of the screen.

    run.py <posto binary> <output folder>

The binary is a debug build with the `driver` feature. The app is used through
gpui-kit's driver; the pictures are of the whole screen, so they also show what
GPUI doesn't draw: the preview page, and which of the two is in front. Needs
Pillow, node and git, and the network for importing a theme. The app's own data goes to a temp folder, but the test
copies text, which replaces what's on the clipboard.
"""

import json
import os
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

try:
    from PIL import ImageGrab
except ImportError:
    ImageGrab = None

MOD = "cmd" if sys.platform == "darwin" else "ctrl"

SERVER = """import http from "node:http";
import { writeFileSync } from "node:fs";
writeFileSync("ran", "");
const port = Number(process.argv[process.argv.indexOf("--port") + 1]);
const page = (url) => `<!doctype html><title>Page</title>
<body style="margin:0;font:28px system-ui;background:repeating-linear-gradient(45deg,#fde68a 0 40px,#fbbf24 40px 80px)">
<h1 style="background:#fff;margin:0;padding:24px">The page ${url}</h1>`;
http.createServer((request, response) => {
  response.setHeader("content-type", "text/html");
  response.end(page(request.url));
}).listen(port, "localhost");
"""

CONFIG = """import { defineCollection, z } from 'astro:content';
import { glob } from 'astro/loaders';
const posts = defineCollection({
  loader: glob({ pattern: '**/*.{md,mdx}', base: './src/content/posts' }),
  schema: z.object({ title: z.string(), draft: z.boolean().default(false) }),
});
export const collections = { posts };
"""

SCHEMA = {
    "$ref": "#/definitions/posts",
    "definitions": {
        "posts": {
            "type": "object",
            "properties": {
                "title": {"type": "string"},
                "draft": {"type": "boolean", "default": False},
                "$schema": {"type": "string"},
            },
            "required": ["title"],
            "additionalProperties": False,
        }
    },
    "$schema": "http://json-schema.org/draft-07/schema#",
}

POST = """---
title: First post
---

## A heading

Some text with **bold** words, a [link](https://example.com) and `code`.

- one fish
- two fish

The last fish.
"""

STARTED = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(time.time() - 60))
DEPLOYMENT = {
    "slug": {"owner": "example", "name": "site"},
    "runs": [
        {
            "id": 1,
            "workflow_id": 1,
            "status": "in_progress",
            "conclusion": None,
            "run_started_at": STARTED,
            "updated_at": STARTED,
            "created_at": STARTED,
        }
    ],
}


def make_site(root: Path) -> Path:
    site = root / "site"
    files = {
        "package.json": json.dumps({"name": "site", "type": "module", "scripts": {"dev": "node server.mjs"}, "dependencies": {"astro": "^5.0.0"}}),
        "server.mjs": SERVER,
        "astro.config.mjs": "export default {};\n",
        ".gitignore": "node_modules\n.astro\nran\n",
        "src/content.config.ts": CONFIG,
        ".astro/collections/posts.schema.json": json.dumps(SCHEMA),
        "src/content/posts/first.md": POST,
        "src/content/posts/second.md": "---\ntitle: Second\n---\n\nHello.\n",
        "node_modules/.package-lock.json": "{}",
    }
    for name, text in files.items():
        path = site / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8", newline="\n")
    git = ["git", "-c", "user.name=Posto", "-c", "user.email=posto@example.com"]
    for command in (["init", "-q", "-b", "main"], ["add", "-A"], ["commit", "-qm", "Start"], ["branch", "another"]):
        subprocess.run([*git, *command], cwd=site, check=True)
    return site


class App:
    def __init__(self, binary: str, site: Path, data: Path, out: Path):
        deployment = data / "deployment.json"
        deployment.write_text(json.dumps(DEPLOYMENT))
        env = dict(
            os.environ,
            GPUI_KIT_DRIVER="stdin",
            GPUI_KIT_DRIVER_FOREGROUND="1",
            # The screen of a Windows runner is 1024x768.
            GPUI_KIT_DRIVER_SIZE="980x640" if sys.platform == "win32" else "1200x760",
            POSTO_DATA_DIR=str(data / "app"),
            POSTO_FAKE_GITHUB="signed-in",
            POSTO_FAKE_DEPLOYMENT=str(deployment),
        )
        self.out = out
        self.window_count = None
        self.process = subprocess.Popen(
            [binary, str(site)], env=env, text=True, encoding="utf-8",
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
        )
        threading.Thread(target=self.log, daemon=True).start()

    def log(self):
        for line in self.process.stdout:
            if '"windows":[' in line:
                self.window_count = len(json.loads(line)["windows"])
            print("   ", line.rstrip()[:400], flush=True)

    def do(self, *commands: str, pause: float = 0.6):
        for command in commands:
            if self.process.poll() is not None:
                sys.exit(f"the app stopped with {self.process.returncode}")
            print(">", command, flush=True)
            self.process.stdin.write(command + "\n")
            self.process.stdin.flush()
            time.sleep(pause)

    def picture(self, name: str):
        time.sleep(1)
        try:
            ImageGrab.grab().save(self.out / f"{name}.png")
            print("picture:", name, flush=True)
        except Exception as error:  # A locked or missing screen.
            print("no picture:", name, error, flush=True)


def main():
    binary, out = sys.argv[1], Path(sys.argv[2])
    out.mkdir(parents=True, exist_ok=True)
    root = Path(tempfile.mkdtemp())
    site = make_site(root)
    posts = site / "src/content/posts"
    app = App(binary, site, root, out)
    failures = []

    def check(what: str, passed: bool):
        print("ok:" if passed else "FAILED:", what, flush=True)
        if not passed:
            failures.append(what)

    time.sleep(20)
    app.picture("00-trust")
    check("nothing runs before the site is trusted", not (site / "ran").exists())
    # The preview has a button of the same name.
    app.do("click id:ok", pause=10)
    check("the preview runs once it is", (site / "ran").exists())
    app.picture("01-start")
    app.do(f"key {MOD}-o", pause=1)
    app.picture("02-open-file")
    app.do('type "first.md"', "key enter", pause=1.5)
    app.picture("03-editor-and-page")

    app.do(f"key {MOD}-f", 'type "fish"', "key enter", pause=1)
    app.picture("04-find")
    app.do("key escape", 'type "bird"', pause=1.5)
    check("typing replaces the found text", "two bird" in (posts / "first.md").read_text(encoding="utf-8"))

    # What's typed replaces the copied word, then comes back from the clipboard.
    copied = "shift-alt-left" if sys.platform == "darwin" else "ctrl-shift-left"
    app.do(f"key {copied}", f"key {MOD}-c", "key right", f"key {MOD}-v", pause=1.2)
    time.sleep(1)
    check("copy and paste", "two birdbird" in (posts / "first.md").read_text(encoding="utf-8"))

    # Leaving the filename renames the file.
    app.do('click "label:Filename"', f"key {MOD}-a", 'type "renamed.md"', "key tab", pause=1)
    time.sleep(2)
    check("leaving the filename renames the file", (posts / "renamed.md").exists())
    app.picture("05-renamed")

    app.do('click "label:Publish…"', pause=2)
    app.picture("06-publish-dialog")
    app.do("key escape", 'click "label:Switch branch (current: main)"', pause=1.5)
    app.picture("07-branch-menu")
    app.do("key escape", 'click "label:Deployment status"', pause=2)
    app.picture("08-deployments")
    app.do('click "label:Themes"', pause=1.5)
    app.picture("08b-themes")
    app.do('click "label:Install Theme…"', pause=6)
    app.do('type "minimal"', pause=2)
    app.picture("08c-search-themes")
    app.do('click "label:Install: Minimal"')
    imported = []
    for _ in range(20):
        imported = list((root / "app").rglob("kepano.obsidian-minimal.json"))
        if imported:
            break
        time.sleep(1)
    app.picture("08d-imported-theme")
    colors = json.loads(imported[0].read_text(encoding="utf-8")) if imported else {}
    check("imports a theme", all("text-normal" in colors.get(side, {}) for side in ("light", "dark")))
    app.do('click "label:Themes"', f"key {MOD}-,", pause=1.5)
    app.picture("09-settings")
    app.do("key escape", f"key {MOD}-shift-f", pause=1.5)
    app.picture("10-editor-only")
    app.do(f"key {MOD}-shift-f", pause=2)
    app.picture("10b-page-is-back")
    if sys.platform != "darwin":
        # Where the window draws its own menus, the page makes way for them.
        app.do('click "label:Close editor"', "click 60 15", pause=1.5)
        app.picture("10c-menu-over-the-page")
        app.do("key escape", pause=1.5)
        app.picture("10d-menu-closed")
    app.do(f"key {MOD}-shift-n", pause=2)
    app.picture("11-second-window")
    # Closes the site's window, with the page in it. The other one stays.
    app.do("windows", f"key {MOD}-w", pause=1.5)
    time.sleep(3)
    app.picture("12-window-closed")
    stayed = app.process.poll() is None
    check("closing a window leaves the others open", stayed)
    if stayed:
        app.do("windows", pause=1)
        check("the shortcut closes the window", app.window_count == 1)
        app.do("quit")
    try:
        check("the app quits cleanly", app.process.wait(20) == 0)
    except subprocess.TimeoutExpired:
        app.process.kill()
        check("the app quits", False)
    print((posts / "renamed.md").read_text(encoding="utf-8") if (posts / "renamed.md").exists() else "")
    if failures:
        sys.exit("failed: " + "; ".join(failures))


main()
