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
cp web/oa-media-sw.js "$out/oa-media-sw.js"
echo "web bundle: $out"
