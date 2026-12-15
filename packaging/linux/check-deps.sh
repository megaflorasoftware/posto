#!/usr/bin/env bash
# Checks that the .deb's declared dependencies (DEB_DEPENDS in
# packaging/bundler/src/config.rs) cover every shared library the binary
# links, directly or through what those packages depend on. tauri-bundler
# does not work this out itself, so a library GPUI or wry starts linking
# would otherwise ship as a package that installs but does not start.
#
#   packaging/linux/check-deps.sh target/x86_64-unknown-linux-gnu/release/posto
set -euo pipefail

binary="$1"
config="$(dirname "$0")/../bundler/src/config.rs"

mapfile -t declared < <(sed -n '/^const DEB_DEPENDS/,/^];/p' "$config" | grep -o '"[^"]*"' | tr -d '"')
if [ "${#declared[@]}" -eq 0 ]; then
  echo "no DEB_DEPENDS found in $config" >&2
  exit 1
fi

# Everything the declared packages pull in, plus what every system has.
covered="$(
  {
    printf '%s\n' libc6 libgcc-s1 libstdc++6 zlib1g
    apt-cache depends --recurse --installed --no-recommends --no-suggests \
      --no-conflicts --no-breaks --no-replaces --no-enhances "${declared[@]}" |
      grep -v '^ ' | grep -v '^<' || true
  } | sort -u
)"

# The package that owns a library, trying the /lib and /usr/lib spellings
# merged-/usr systems mix.
owner() {
  local path="$1" candidate pkg
  for candidate in "$path" "$(readlink -f "$path")" "${path#/usr}" "/usr$path"; do
    if pkg="$(dpkg -S "$candidate" 2>/dev/null | head -n 1 | cut -d: -f1)" && [ -n "$pkg" ]; then
      echo "$pkg"
      return
    fi
  done
}

status=0
while read -r lib; do
  path="$(ldconfig -p | awk -v lib="$lib" '$1 == lib && /x86-64/ { print $NF; exit }')"
  if [ -z "$path" ]; then
    echo "MISSING  $lib is not installed here" >&2
    status=1
    continue
  fi
  pkg="$(owner "$path")"
  if [ -z "$pkg" ]; then
    echo "UNKNOWN  $lib ($path) belongs to no package" >&2
    status=1
  elif grep -qxF "$pkg" <<<"$covered"; then
    echo "ok       $lib  ($pkg)"
  else
    echo "UNCOVERED $lib comes from $pkg, which DEB_DEPENDS does not bring in" >&2
    status=1
  fi
done < <(objdump -p "$binary" | awk '/NEEDED/ { print $2 }')

if [ "$status" -ne 0 ]; then
  echo "Update DEB_DEPENDS and RPM_REQUIRES in packaging/bundler/src/config.rs." >&2
fi
exit "$status"
