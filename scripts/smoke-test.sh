#!/usr/bin/env bash
# A first test run of fincast with its tools in a container. It checks, in
# order, and reports each as PASS or FAIL:
#
#   1. fincast is installed, and which version
#   2. the tools image (yt-dlp, ffmpeg, Deno) builds and its tools answer
#   3. updating the tools works (the image is rebuilt with the newest yt-dlp)
#   4. the core job: a small test podcast, served from this machine, is
#      downloaded by yt-dlp and turned into tagged MP3s by ffmpeg; a second
#      run finds nothing left to do; and a video file is reduced to its sound
#   5. `fincast sync` copies the result in play order (to a folder, not a device)
#   6. optional: every link you pass is converted for real (one item each)
#
#   bash scripts/smoke-test.sh                       # steps 1 to 5, no internet content
#   bash scripts/smoke-test.sh <URL> [<URL>...]      # also step 6 with your links
#   bash scripts/smoke-test.sh --fresh               # delete the image first: test a build from nothing
#   bash scripts/smoke-test.sh --skip-update         # leave step 3 out
#
# Needs Docker (or Podman) running, fincast on PATH (or FINCAST_BIN), and
# python3 for the test podcast. Nothing is written outside a temporary folder,
# except MP3s from your own links, which are kept in ./fincast-smoke-out.
set -uo pipefail

fincast=${FINCAST_BIN:-fincast}
engine=${FINCAST_ENGINE:-docker}
image=${FINCAST_TOOLS_IMAGE:-fincast-tools:local}
port=${FINCAST_SMOKE_PORT:-8765}
# How a container reaches the test podcast on this machine.
feed_host=${FINCAST_SMOKE_FEED_HOST:-host.docker.internal}
export FINCAST_TOOLS=container
export FINCAST_DOCKER_ARGS=${FINCAST_DOCKER_ARGS:---add-host=host.docker.internal:host-gateway}

fresh=0
skip_update=0
urls=()
for arg in "$@"; do
  case "$arg" in
    --fresh) fresh=1 ;;
    --skip-update) skip_update=1 ;;
    -h | --help)
      sed -n '2,/^set -uo/p' "${BASH_SOURCE[0]}" | sed -e '$d' -e 's/^# \{0,1\}//'
      exit 0
      ;;
    -*)
      echo "smoke-test: unknown option $arg" >&2
      exit 1
      ;;
    *) urls+=("$arg") ;;
  esac
done

script_dir=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
repo_dir=$(dirname "$script_dir")
start_dir=$PWD
work=$(mktemp -d "${TMPDIR:-/tmp}/fincast-smoke-XXXXXX")
# The real path: on macOS the temporary folder is behind a symlink.
work=$(cd "$work" && pwd -P)
server_pid=""
cleanup() {
  if [ -n "$server_pid" ]; then
    kill "$server_pid" 2>/dev/null
    wait "$server_pid" 2>/dev/null
  fi
  rm -rf "$work"
}
trap cleanup EXIT

results=()
failed=0
pass() { results+=("PASS  $1"); }
fail() {
  results+=("FAIL  $1")
  failed=1
}
skip() { results+=("SKIP  $1"); }
title() { printf '\n== %s ==\n' "$1"; }
# Runs a command, shows its output and keeps it in $work/last.txt.
run() {
  printf '$ %s\n' "$*"
  "$@" 2>&1 | tee "$work/last.txt"
  return "${PIPESTATUS[0]}"
}
said() { grep -F -q -- "$1" "$work/last.txt"; }

# ---- 1. fincast --------------------------------------------------------------
title "1. fincast"
if run "$fincast" --version; then
  pass "fincast runs: $(cat "$work/last.txt")"
else
  fail "fincast was not found (install it with: cargo install --path crates/fincast-cli)"
  printf '\n%s\n' "${results[@]}"
  exit 1
fi

# ---- 2. the tools image --------------------------------------------------------
title "2. Tools image"
if [ "$fresh" = 1 ]; then
  echo "Removing $image first, to test a build from nothing."
  "$engine" image rm -f "$image" >/dev/null 2>&1
fi
if "$engine" image inspect "$image" >/dev/null 2>&1; then
  echo "The image $image already exists; doctor will reuse it (--fresh rebuilds it from nothing)."
  built="reused"
else
  echo "The image $image does not exist yet; doctor builds it now (a few minutes)."
  built="built"
fi
if run "$fincast" doctor && said "run in the container image $image" &&
  said "Everything fincast needs is in place."; then
  pass "tools image $built; yt-dlp, ffmpeg, ffprobe and Deno answer from inside it"
else
  fail "tools image: doctor did not report everything in place"
fi

# ---- 3. updating the tools -----------------------------------------------------
title "3. Tool update"
if [ "$skip_update" = 1 ]; then
  skip "tool update (--skip-update)"
elif run "$fincast" update-ytdlp && said "image is now"; then
  pass "tool update: $(grep -F 'image is now' "$work/last.txt" | tail -1)"
else
  fail "tool update: the image could not be rebuilt"
fi

# ---- 4. the core job -----------------------------------------------------------
title "4. Download and convert a test podcast"
out="$work/out"
folder="$out/01 Fincast Fixture Show"
first="$folder/001 - Episode 1 Hello World.mp3"
if ! command -v python3 >/dev/null 2>&1; then
  skip "test podcast (python3 is needed to serve it; pass a real link instead)"
else
  # Docker Desktop reaches this machine's localhost; plain Docker on Linux
  # reaches it through the bridge, so listen on every address there.
  bind=127.0.0.1
  [ "$(uname -s)" = Darwin ] || bind=0.0.0.0
  [ "$feed_host" = 127.0.0.1 ] && bind=127.0.0.1
  # The same test podcast as scripts/serve-fixture-feed.sh, served from the
  # temporary folder so that stopping it leaves nothing behind.
  mkdir -p "$work/site/audio" "$work/site/video"
  cp "$repo_dir"/fixtures/audio/* "$work/site/audio/"
  cp "$repo_dir"/fixtures/video/*.mp4 "$work/site/video/"
  sed "s#{{BASE}}#http://$feed_host:$port#g" "$repo_dir/fixtures/rss/sample-feed.xml" \
    >"$work/site/feed.xml"
  sed "s#{{BASE}}#http://$feed_host:$port#g" "$repo_dir/fixtures/rss/video-feed.xml" \
    >"$work/site/video-feed.xml"
  (cd "$work/site" && exec python3 -m http.server "$port" --bind "$bind") >"$work/server.log" 2>&1 &
  server_pid=$!
  sleep 2
  if ! kill -0 "$server_pid" 2>/dev/null; then
    cat "$work/server.log"
    fail "test podcast: could not serve it on port $port (set FINCAST_SMOKE_PORT to a free port)"
  else
    feed="http://$feed_host:$port/feed.xml"
    if run "$fincast" convert "$feed" -o "$out" && said "Converted 3, already there 0, failed 0"; then
      pass "convert: 3 episodes downloaded by yt-dlp and encoded by ffmpeg"
    else
      fail "convert: the test podcast was not converted"
    fi

    echo
    echo "Files:"
    ls -l "$folder" 2>/dev/null
    names_ok=1
    for name in "001 - Episode 1 Hello World.mp3" "002 - Episode 2 Already small.mp3" \
      "003 - Episode 3 Uber Wasser - Finale.mp3"; do
      [ -s "$folder/$name" ] || names_ok=0
    done
    if [ "$names_ok" = 1 ]; then
      pass "naming: oldest first, numbered, plain ASCII file names"
    else
      fail "naming: expected files are missing in the output folder"
    fi

    # Ask the image's ffprobe what the result really is.
    echo
    if run "$engine" run --rm --network none \
      --mount "type=bind,source=$folder,target=/check,readonly" "$image" \
      ffprobe -v error -select_streams a:0 \
      -show_entries stream=codec_name,sample_rate,channels,bit_rate:format_tags=title,album,track \
      -of default=noprint_wrappers=1 "/check/001 - Episode 1 Hello World.mp3" &&
      said "codec_name=mp3" && said "sample_rate=44100" && said "channels=1" &&
      said "bit_rate=64000" && said "TAG:album=Fincast Fixture Show"; then
      pass "audio: MP3, 64 kbps, mono, 44.1 kHz, with title and album tags"
    else
      fail "audio: the MP3 is not in the expected speech format"
    fi

    echo
    if run "$fincast" convert "$feed" -o "$out" && said "Converted 0, already there 3, failed 0"; then
      pass "incremental: a second run converts nothing again"
    else
      fail "incremental: the second run did not skip the finished episodes"
    fi

    # A video file: the sound must come out as MP3 and the picture must be gone.
    echo
    video_folder="$work/video/01 Fincast Video Fixture"
    if run "$fincast" convert "http://$feed_host:$port/video-feed.xml" -o "$work/video" &&
      said "Converted 1, already there 0, failed 0" &&
      run "$engine" run --rm --network none \
        --mount "type=bind,source=$video_folder,target=/check,readonly" "$image" \
        ffprobe -v error -show_entries stream=codec_type,codec_name -of csv=p=0 \
        "/check/001 - Clip 1 Moving picture.mp3" &&
      said "mp3,audio" && ! said "video"; then
      pass "video: the sound of a video file became an MP3, the picture is gone"
    else
      fail "video: the video file was not reduced to its sound"
    fi
  fi
fi

# ---- 5. sync -------------------------------------------------------------------
title "5. Copy in play order"
if [ -s "$first" ]; then
  mkdir -p "$work/device"
  if run "$fincast" sync --from "$out" --to "$work/device" && said "Copied 3 file(s)"; then
    pass "sync: 3 files copied in order (to a folder; the real device is yours to test)"
  else
    fail "sync: the copy did not work"
  fi
  if run "$fincast" list -o "$out" --to "$work/device" && said "is up to date"; then
    pass "list: the folder and the copy agree"
  else
    fail "list: the folder and the copy do not agree"
  fi
else
  skip "sync (nothing was converted)"
fi

# ---- 6. your own links ---------------------------------------------------------
if [ "${#urls[@]}" -gt 0 ]; then
  title "6. Your links (one item each)"
  kept="$start_dir/fincast-smoke-out"
  for url in "${urls[@]}"; do
    echo
    run "$fincast" convert "$url" --limit 1 -o "$kept"
    case $? in
      0) pass "real link converted: $url" ;;
      # Exit code 3 is fincast declining on purpose (DRM, Spotify, unsupported site).
      3) results+=("REFUSED  real link, protected or unsupported (exit 3): $url") ;;
      *) fail "real link failed: $url" ;;
    esac
  done
  echo
  echo "MP3s from your links are in $kept"
fi

printf '\n== Result ==\n'
printf '%s\n' "${results[@]}"
if [ "$failed" = 0 ]; then
  echo "All checks passed."
else
  echo "Some checks failed. The output above shows where."
fi
exit "$failed"
