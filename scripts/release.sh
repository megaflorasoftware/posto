#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/.."

if [[ $# -ne 1 ]]; then
  echo "usage: scripts/release.sh <version>   e.g. scripts/release.sh 0.2.0" >&2
  exit 1
fi

VERSION="$1"
if [[ ! "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo "error: version must be semver like 0.2.0" >&2
  exit 1
fi

if [[ -n "$(git status --porcelain)" ]]; then
  echo "error: working tree is not clean, commit or stash first" >&2
  exit 1
fi

if git rev-parse -q --verify "refs/tags/v$VERSION" >/dev/null; then
  echo "error: tag v$VERSION already exists" >&2
  exit 1
fi

echo "Bumping to $VERSION"

node -e '
  const fs = require("fs");
  for (const f of [
    "package.json",
    "apps/ios/package.json",
    "packages/core/package.json",
    "packages/editor/package.json",
    "packages/ipc/package.json",
    "src-tauri/tauri.conf.json",
  ]) {
    const j = JSON.parse(fs.readFileSync(f, "utf8"));
    j.version = process.argv[1];
    fs.writeFileSync(f, JSON.stringify(j, null, 2) + "\n");
  }
' "$VERSION"

sed -i '' "s/^version = \".*\"/version = \"$VERSION\"/" src-tauri/Cargo.toml apps/ios/native/Cargo.toml
# The desktop app's crates all inherit [workspace.package] version.
perl -0pi -e "s/(\[workspace\.package\]\nversion = \")[^\"]*/\${1}$VERSION/" Cargo.toml
if ! grep -q "^version = \"$VERSION\"$" Cargo.toml; then
  echo "error: could not set [workspace.package] version in Cargo.toml" >&2
  exit 1
fi
# the iOS app's version (XcodeGen spec; its Info.plist reads it)
sed -i '' "s/^    MARKETING_VERSION: \".*\"/    MARKETING_VERSION: \"$VERSION\"/" apps/ios/project.yml

# refresh the lockfiles so they pick up the new package versions (the
# release workflow builds with --locked); posto-bundler's lockfile lists
# posto-updater
cargo metadata --format-version 1 >/dev/null
cargo metadata --manifest-path packaging/bundler/Cargo.toml --format-version 1 >/dev/null
cargo metadata --manifest-path src-tauri/Cargo.toml --format-version 1 >/dev/null
cargo metadata --manifest-path apps/ios/native/Cargo.toml --format-version 1 >/dev/null

# JSON.stringify does not preserve the repository's Vite+ formatting.
echo "Formatting release files..."
pnpm format

git add package.json apps/ios/package.json packages/*/package.json \
  Cargo.toml Cargo.lock packaging/bundler/Cargo.lock \
  apps/ios/project.yml apps/ios/native/Cargo.toml apps/ios/native/Cargo.lock \
  src-tauri/tauri.conf.json src-tauri/Cargo.toml src-tauri/Cargo.lock
git commit -m "release v$VERSION"
git tag "v$VERSION"

echo "Pushing branch and tag..."
# without a TTY, ssh can't show an auth prompt and git push hangs forever;
# BatchMode makes it fail immediately instead
if [[ ! -t 0 ]]; then
  export GIT_SSH_COMMAND="ssh -o BatchMode=yes"
fi
if ! git push origin HEAD "v$VERSION"; then
  echo "error: push failed. The commit and tag exist locally; from a terminal run:" >&2
  echo "  git push origin HEAD v$VERSION" >&2
  exit 1
fi

echo "Pushed v$VERSION — release workflow is running: https://github.com/$(git remote get-url origin | sed -E 's#(git@github.com:|https://github.com/)##; s/\.git$//')/actions"
