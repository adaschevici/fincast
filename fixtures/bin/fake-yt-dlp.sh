#!/bin/sh
# Stand-in for yt-dlp used by offline tests. It understands just enough of the
# command line fincast uses and never touches the network.
#
#   FAKE_YTDLP_JSON        file printed for --dump-single-json
#   FAKE_YTDLP_MEDIA_DIR   directory with media files; a download copies the
#                          file whose name matches the URL's last path segment,
#                          else FAKE_YTDLP_DEFAULT_MEDIA (default tone-3s.m4a)
#   FAKE_YTDLP_FAIL_MATCH  downloads of URLs containing this text fail
#   FAKE_YTDLP_ERROR       resolving fails with this message on stderr
#   FAKE_YTDLP_ERROR_MATCH only URLs containing this text fail to resolve
#   FAKE_YTDLP_LOG         every invocation is appended to this file
#   FAKE_YTDLP_RESOLVE_SECONDS  resolving takes this long; its end is logged
#                          as "done URL", to see which runs overlapped
set -eu

if [ -n "${FAKE_YTDLP_LOG:-}" ]; then
  printf '%s\n' "$*" >> "$FAKE_YTDLP_LOG"
fi

mode=download
output=""
url=""
while [ $# -gt 0 ]; do
  case "$1" in
    --version) echo "2099.01.01"; exit 0 ;;
    -U) echo "fake yt-dlp is up to date (2099.01.01)"; exit 0 ;;
    --dump-single-json | -J) mode=json ;;
    --output | -o) shift; output="$1" ;;
    --format | -f | --cookies) shift ;;
    --) ;;
    -*) ;;
    *) url="$1" ;;
  esac
  shift
done

if [ "$mode" = json ]; then
  if [ -n "${FAKE_YTDLP_ERROR:-}" ]; then
    case "$url" in
      *"${FAKE_YTDLP_ERROR_MATCH:-}"*)
        echo "ERROR: $FAKE_YTDLP_ERROR" >&2
        exit 1
        ;;
    esac
  fi
  if [ -n "${FAKE_YTDLP_RESOLVE_SECONDS:-}" ]; then
    sleep "$FAKE_YTDLP_RESOLVE_SECONDS"
    if [ -n "${FAKE_YTDLP_LOG:-}" ]; then
      printf 'done %s\n' "$url" >> "$FAKE_YTDLP_LOG"
    fi
  fi
  cat "$FAKE_YTDLP_JSON"
  exit 0
fi

if [ -n "${FAKE_YTDLP_FAIL_MATCH:-}" ]; then
  case "$url" in
    *"$FAKE_YTDLP_FAIL_MATCH"*)
      echo "ERROR: [fake] Video unavailable. This video has been removed by the uploader" >&2
      exit 1
      ;;
  esac
fi

name="${url##*/}"
name="${name%%\?*}"
media="$FAKE_YTDLP_MEDIA_DIR/$name"
if [ ! -f "$media" ]; then
  media="$FAKE_YTDLP_MEDIA_DIR/${FAKE_YTDLP_DEFAULT_MEDIA:-tone-3s.m4a}"
fi
extension="${media##*.}"
cp "$media" "${output%.%(ext)s}.$extension"
