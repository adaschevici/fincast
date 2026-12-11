#!/usr/bin/env bash
# Serves fixtures/rss/sample-feed.xml and the fixture audio on localhost, so
# the real yt-dlp + ffmpeg pipeline can be exercised without the internet.
#
#   bash scripts/serve-fixture-feed.sh [PORT]      # serves until interrupted
#   fincast convert http://127.0.0.1:PORT/feed.xml -o out
set -euo pipefail

port="${1:-8765}"
root="$(cd "$(dirname "$0")/.." && pwd)"
site="$(mktemp -d)"
trap 'rm -rf "$site"' EXIT

mkdir -p "$site/audio"
cp "$root"/fixtures/audio/* "$site/audio/"
sed "s#{{BASE}}#http://127.0.0.1:$port#g" "$root/fixtures/rss/sample-feed.xml" > "$site/feed.xml"

echo "Serving the fixture feed at http://127.0.0.1:$port/feed.xml"
cd "$site"
python3 -m http.server "$port" --bind 127.0.0.1
