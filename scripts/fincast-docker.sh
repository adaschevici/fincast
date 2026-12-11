#!/usr/bin/env bash
# Runs fincast itself inside a container, together with yt-dlp, ffmpeg and
# Deno, and writes the MP3s into a folder on this machine. Nothing but Docker
# (or Podman) has to be installed here, not even Rust.
#
# If you have fincast built on this machine, prefer `fincast --tools container`:
# then only the third-party tools run in a container (docs/container.md).
#
# Run it through bash:
#
#   bash scripts/fincast-docker.sh convert URL...   MP3s land in ./fincast-out
#   bash scripts/fincast-docker.sh plan URL...      dry run
#   bash scripts/fincast-docker.sh doctor           check the tools in the image
#   bash scripts/fincast-docker.sh sync             copy ./fincast-out to the headphones
#   bash scripts/fincast-docker.sh build            build the image (automatic on first use)
#   bash scripts/fincast-docker.sh update           rebuild with the newest yt-dlp
#
# Every fincast option works. Paths on this machine are mounted for you:
#   -o DIR / --from DIR   the output folder (default ./fincast-out, or FINCAST_OUT)
#   --to DIR              the headphones' mount point for sync
#   --from-file FILE      a list of URLs (read-only)
#   --cookies FILE        your own cookies.txt, opt-in (read-only)
#
# Environment:
#   FINCAST_OUT          output folder on this machine
#   FINCAST_IMAGE        image name (default fincast:local)
#   FINCAST_TOOLS_IMAGE  name of the tools image it is built on (default fincast-tools:local)
#   FINCAST_ENGINE       docker or podman (default: whichever is installed)
#   FINCAST_DOCKER_ARGS  extra arguments for "run", separated by spaces
#   FINCAST_BUILD_ARGS   extra arguments for "build", separated by spaces
#   FINCAST_COOKIES      cookies.txt content, handed to the container when set
set -euo pipefail

VOLUME_LABEL="SWIM PRO"

die() {
  printf 'fincast-docker: %s\n' "$*" >&2
  exit 1
}

usage() {
  # The comment block at the top of this file is the help text.
  sed -n '2,/^set -euo/p' "${BASH_SOURCE[0]}" | sed -e '$d' -e 's/^# \{0,1\}//'
}

absolute() {
  case "$1" in
    /*) printf '%s\n' "$1" ;;
    *) printf '%s\n' "$PWD/$1" ;;
  esac
}

script_dir=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
repo_dir=$(dirname "$script_dir")
image=${FINCAST_IMAGE:-fincast:local}
tools_image=${FINCAST_TOOLS_IMAGE:-fincast-tools:local}

if [ $# -eq 0 ]; then
  usage
  exit 1
fi
case "$1" in
  -h | --help | help)
    usage
    exit 0
    ;;
esac

engine=${FINCAST_ENGINE:-}
if [ -z "$engine" ]; then
  if command -v docker >/dev/null 2>&1; then
    engine=docker
  elif command -v podman >/dev/null 2>&1; then
    engine=podman
  else
    die "neither docker nor podman was found. Install Docker Desktop (https://docs.docker.com/get-started/get-docker/) or Podman, start it, and run this again."
  fi
fi
if ! "$engine" info >/dev/null 2>&1; then
  die "$engine is installed but not running (or not reachable). Start it and run this again."
fi

# Splits a space-separated variable into the array named by $1.
split_words() {
  local name=$1 words=$2 word
  set -f
  # shellcheck disable=SC2086
  for word in $words; do
    eval "$name+=(\"\$word\")"
  done
  set +f
}

# Builds the tools image (yt-dlp, ffmpeg, Deno), then the image that adds
# fincast to it. Arguments go to the tools build.
build_image() {
  local extra=()
  split_words extra "${FINCAST_BUILD_ARGS:-}"
  "$engine" build ${extra[@]+"${extra[@]}"} "$@" -t "$tools_image" \
    -f "$repo_dir/crates/fincast-cli/tools.Dockerfile" "$script_dir"
  "$engine" build ${extra[@]+"${extra[@]}"} --build-arg "TOOLS_IMAGE=$tools_image" \
    -t "$image" "$repo_dir"
}

case "$1" in
  build)
    shift
    build_image "$@"
    exit 0
    ;;
  update | update-ytdlp)
    # A new YTDLP_REFRESH value rebuilds the yt-dlp layer; --pull refreshes the base images.
    build_image --pull --build-arg "YTDLP_REFRESH=$(date +%Y%m%d%H%M%S)"
    printf 'yt-dlp in the image is now ' >&2
    "$engine" run --rm --entrypoint yt-dlp "$image" --version >&2
    exit 0
    ;;
esac

# ---- translate paths on this machine into mounts ---------------------------
command_name=""
out=${FINCAST_OUT:-}
device=""
mounts=()
args=()
verbatim=0

mount_file() {
  local option=$1 file=$2 target=$3
  [ -f "$file" ] || die "$option: $file is not a file"
  mounts+=(--mount "type=bind,source=$(absolute "$file"),target=$target,readonly")
  args+=("$option" "$target")
}

while [ $# -gt 0 ]; do
  arg=$1
  shift
  if [ "$verbatim" = 1 ]; then
    args+=("$arg")
    continue
  fi
  case "$arg" in
    --)
      verbatim=1
      args+=("$arg")
      ;;
    -o | --output | --from | --to | --from-file | --cookies)
      [ $# -gt 0 ] || die "$arg needs a value"
      value=$1
      shift
      case "$arg" in
        --to) device=$value ;;
        --from-file) mount_file --from-file "$value" /in/urls.txt ;;
        --cookies) mount_file --cookies "$value" /in/cookies.txt ;;
        *) out=$value ;;
      esac
      ;;
    --output=* | --from=*) out=${arg#*=} ;;
    -o?*) out=${arg#-o} ;;
    --to=*) device=${arg#*=} ;;
    --from-file=*) mount_file --from-file "${arg#*=}" /in/urls.txt ;;
    --cookies=*) mount_file --cookies "${arg#*=}" /in/cookies.txt ;;
    -*) args+=("$arg") ;;
    *)
      [ -n "$command_name" ] || command_name=$arg
      args+=("$arg")
      ;;
  esac
done

case "$command_name" in
  convert | sync)
    out=$(absolute "${out:-fincast-out}")
    mkdir -p "$out"
    mounts+=(--mount "type=bind,source=$out,target=/out")
    ;;
esac

if [ "$command_name" = sync ]; then
  if [ -z "$device" ]; then
    for candidate in "/Volumes/$VOLUME_LABEL" "/media/${USER:-}/$VOLUME_LABEL" "/run/media/${USER:-}/$VOLUME_LABEL"; do
      if [ -d "$candidate" ]; then
        device=$candidate
        break
      fi
    done
  fi
  [ -n "$device" ] || die "no \"$VOLUME_LABEL\" volume found. Connect the headphones in MP3 mode, or pass --to DIR."
  [ -d "$device" ] || die "--to: $device is not a folder"
  mounts+=(--mount "type=bind,source=$(absolute "$device"),target=/device")
  args+=(--to /device)
fi

run=(run --rm --init)
if [ -t 0 ] && [ -t 1 ]; then
  run+=(-it)
fi
# Files written to the mounted folders should belong to you, not to root.
case "$(basename "$engine")" in
  podman) run+=(--userns=keep-id) ;;
  *) run+=(--user "$(id -u):$(id -g)") ;;
esac
if [ -n "${FINCAST_COOKIES:-}" ]; then
  # Passed by name, so the content never shows up in a command line.
  run+=(-e FINCAST_COOKIES)
fi
split_words run "${FINCAST_DOCKER_ARGS:-}"

if ! "$engine" image inspect "$image" >/dev/null 2>&1; then
  printf 'Building the %s image. This happens once and takes a few minutes.\n' "$image" >&2
  build_image
fi

status=0
"$engine" "${run[@]}" ${mounts[@]+"${mounts[@]}"} "$image" ${args[@]+"${args[@]}"} || status=$?

if [ "$command_name" = convert ]; then
  case "$status" in
    0 | 2) printf 'MP3s are in %s\n' "$out" >&2 ;;
  esac
fi
exit "$status"
