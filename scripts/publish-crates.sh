#!/usr/bin/env bash
# Publishes the crates of this workspace to crates.io: the parts first, the
# `fincast` tool last, because a crate can only be published once everything
# it is built from is there.
#
#   bash scripts/publish-crates.sh
#
# .github/workflows/release.yml runs this for a version tag; docs/releasing.md
# describes the whole release. cargo reads the crates.io token from
# CARGO_REGISTRY_TOKEN (or from `cargo login`); this script never prints it.
#
# Publishing cannot be undone, so the script is safe to run again after a
# failure: a crate whose version is already on crates.io is left alone.
#
# crates.io lets an account publish five new crate names in a row and then one
# every ten minutes. When it says so, the script waits and tries again.
#
# For the tests (crates/fincast-cli/tests/release.rs):
#   FINCAST_PUBLISH_API    where to ask whether a version exists
#   FINCAST_PUBLISH_WAIT   seconds to wait after "too many new crates"
set -euo pipefail

# In the order they are published. tests/release.rs checks that every crate
# of the workspace is here, after the crates it depends on.
CRATES=(
  fincast-core
  fincast-audio
  fincast-capture
  fincast-sources
  fincast-ytdlp
  fincast
)

API="${FINCAST_PUBLISH_API:-https://crates.io/api/v1/crates}"
WAIT="${FINCAST_PUBLISH_WAIT:-630}"
ATTEMPTS=4
AGENT="fincast-release (https://github.com/adaschevici/fincast)"

cd "$(dirname "$0")/.."

# "path+file:///…/crates/fincast-cli#fincast@0.2.21" or "…#0.2.21"
id="$(cargo pkgid -p fincast)"
version="${id##*[#@]}"
case "$version" in
  [0-9]*.[0-9]*.[0-9]*) ;;
  *) echo "could not read the version from: $id" >&2; exit 1 ;;
esac

# 0: this version of the crate is on crates.io. 1: it is not. Anything else
# stops the run, because guessing here could publish something twice.
published() {
  local crate="$1" status
  status="$(curl --proto '=https' --tlsv1.2 --silent --show-error --retry 3 \
    --output /dev/null --write-out '%{http_code}' \
    --user-agent "$AGENT" "$API/$crate/$version")" || {
    echo "could not ask crates.io about $crate $version" >&2
    exit 1
  }
  case "$status" in
    200) return 0 ;;
    404) return 1 ;;
    *)
      echo "crates.io answered $status when asked about $crate $version" >&2
      exit 1
      ;;
  esac
}

publish() {
  local crate="$1" attempt log
  log="$(mktemp)"
  for attempt in $(seq 1 "$ATTEMPTS"); do
    if cargo publish --locked -p "$crate" 2>&1 | tee "$log"; then
      rm -f "$log"
      return 0
    fi
    if grep -q "already exists on crates.io index\|is already uploaded" "$log"; then
      echo "== $crate $version was published in the meantime"
      rm -f "$log"
      return 0
    fi
    if grep -q "published too many new crates" "$log" && [ "$attempt" -lt "$ATTEMPTS" ]; then
      echo "== crates.io asks for a pause before another new crate; waiting $WAIT seconds"
      sleep "$WAIT"
      continue
    fi
    rm -f "$log"
    return 1
  done
  return 1
}

for crate in "${CRATES[@]}"; do
  if published "$crate"; then
    echo "== $crate $version is already on crates.io, skipped"
    continue
  fi
  echo "== publishing $crate $version"
  if ! publish "$crate"; then
    echo "== $crate $version was not published. Nothing that is on crates.io is" >&2
    echo "   lost: run this again and it carries on from here." >&2
    exit 1
  fi
done
echo "== fincast $version is on crates.io"
