#!/usr/bin/env bash
# Runs native plugins' ignored locator tests on the Discord builds Sunbird's
# stable and prerelease channels pin, so a build that breaks one shows up here
# before users hit it.
#
#   bash registry/check-discord.sh <distros key> <rust target> <plugin>...
#
# Sunbird's own scripts/check-discord.sh downloads, verifies and unpacks each
# build, then runs the program it is given as `<program> <executable> check`.
set -euo pipefail
platform=$1 target=$2
shift 2
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/bin"
PATH="$work/bin:$PATH"

# What the runners lack of that script's tools.
tool() {
  printf '#!/bin/sh\n%s\n' "$2" > "$work/bin/$1"
  chmod +x "$work/bin/$1"
}
command -v brotli > /dev/null || tool brotli \
  'exec node -e "const {createReadStream: r} = require(\"fs\"); require(\"stream\").pipeline(r(process.argv[1]), require(\"zlib\").createBrotliDecompress(), process.stdout, e => { if (e) { console.error(e); process.exitCode = 1 } })" "$2"'
command -v sha256sum > /dev/null || tool sha256sum 'exec shasum -a 256 "$@"'
# jq ends its lines in CRLF on Windows without -b.
case $platform in windows-*) tool jq "exec '$(command -v jq)' -b \"\$@\"" ;; esac

# shader-background's Mac locator compiles everywhere, and only finds its code
# in Mac builds.
skip=(--skip metal_clear::check)
[[ $platform != macos-* ]] || skip=()

# Only plugins whose manifest supports this platform and that locate something
# on it.
plugins=()
for plugin in "$@"; do
  supported=$(tr -d '\r\n' < "$plugin/src/lib.rs" | sed -n 's/.*[^_a-z]platform: *\[\([^]]*\)\].*/\1/p')
  [ -n "$supported" ] || { echo "::error::$plugin lists no platform"; exit 1; }
  [[ $supported == *"\"${platform/macos-aarch64/macos-arm64}\""* ]] || continue
  tests=$(cd "$plugin/native" && cargo +stable test --locked --release --target "$target" -- \
    --ignored --list ${skip[@]+"${skip[@]}"})
  if grep -q ': test$' <<< "$tests"; then
    plugins+=("$plugin")
  else
    echo "$plugin locates nothing on $platform"
  fi
done
[ "${#plugins[@]}" -gt 0 ] || exit 0

{
  echo '#!/usr/bin/env bash'
  echo 'export DISCORD_EXE=$1 DISCORD_MACOS=$1'
  echo 'missed=0'
  for plugin in "${plugins[@]}"; do
    printf '(cd %q && cargo +stable test --locked --release --target %q -- --ignored --nocapture %s) || { echo "::error::%s: a locator missed"; missed=1; }\n' \
      "$PWD/$plugin/native" "$target" "${skip[*]-}" "$plugin"
  done
  echo 'exit $missed'
} > "$work/locate"
chmod +x "$work/locate"

curl -fsSL --retry 3 -o "$work/check.sh" \
  https://raw.githubusercontent.com/sunbird-tools/sunbird/main/scripts/check-discord.sh
missed=0
for channel in '' prerelease/; do
  curl -fsSL --retry 3 -o "$work/discord.json" "https://assets.sunbird.tools/${channel}discord.json"
  DISCORD_PINS="$work/discord.json" sh "$work/check.sh" "$platform" "$work/locate" "$work/distro" || missed=1
done
exit $missed
