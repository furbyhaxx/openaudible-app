#!/usr/bin/env bash
# Builds the web bundle and adds the media worker that authenticates audio requests.
# Usage: scripts/web-bundle.sh [OUT_DIR] [hobel build web options...]
# Run `just web-dev` for the live-reload preview. Serve OUT_DIR over HTTPS or from localhost.
set -euo pipefail
cd "$(dirname "$0")/.."
out=${1:-target/web}
[ "$#" -gt 0 ] && shift
mkdir -p "$out"
hobel build web --out "$out" "$@"
hobel=$(cargo metadata --offline --locked --format-version 1 --filter-platform wasm32-unknown-unknown | jq -er '.packages[] | select(.name == "hobel") | .manifest_path')
cp "${hobel%/*}"/assets/web/Inter-{Regular,Medium,SemiBold}.ttf "$out/"
cp web/oidc-callback.html "$out/oidc-callback.html"
paths=$(cd "$out" && { printf '/\n/index.html\n/app.js\n/app_bg.wasm\n'; find snippets -type f -name '*.js' -printf '/%p\n'; printf '/%s\n' Inter-*.ttf; } | LC_ALL=C sort | jq -Rsc 'split("\n")[:-1]')
id=$(cd "$out" && { sha256sum index.html app.js app_bg.wasm Inter-*.ttf; find snippets -name '*.js' -type f -print0 | sort -z | xargs -0 sha256sum; } | sha256sum | cut -c1-20)
{ printf 'self.OA_SHELL = {id:"oa-shell-%s",paths:%s};\n' "$id" "$paths"; cat web/oa-media-sw.js; } > "$out/oa-media-sw.js"
echo "web bundle: $out"
