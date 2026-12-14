#!/usr/bin/env bash
# Serves fixtures/rss/sample-feed.xml and the fixture audio locally, so the
# real yt-dlp + ffmpeg pipeline can be exercised without the internet.
#
#   bash scripts/serve-fixture-feed.sh [PORT] [HOST] [BIND]   # serves until interrupted
#   fincast convert http://127.0.0.1:PORT/feed.xml -o out
#
# HOST is the name the feed uses for its audio links (default 127.0.0.1; a
# container reaches this machine as host.docker.internal). BIND is the address
# to listen on (default 127.0.0.1).
set -euo pipefail

port="${1:-8765}"
host="${2:-127.0.0.1}"
bind="${3:-127.0.0.1}"
root="$(cd "$(dirname "$0")/.." && pwd)"
site="$(mktemp -d)"
trap 'rm -rf "$site"' EXIT

mkdir -p "$site/audio" "$site/video"
cp "$root"/fixtures/audio/* "$site/audio/"
cp "$root"/fixtures/video/*.mp4 "$site/video/"
sed "s#{{BASE}}#http://$host:$port#g" "$root/fixtures/rss/sample-feed.xml" > "$site/feed.xml"
sed "s#{{BASE}}#http://$host:$port#g" "$root/fixtures/rss/video-feed.xml" > "$site/video-feed.xml"

echo "Serving the fixture feed at http://$host:$port/feed.xml"
echo "and a feed with one video episode at http://$host:$port/video-feed.xml"
cd "$site"
python3 -m http.server "$port" --bind "$bind"
