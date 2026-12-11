# fincast with everything it needs: yt-dlp, ffmpeg/ffprobe and Deno (the
# JavaScript runtime yt-dlp uses for YouTube).
#
# Build and run it with scripts/fincast-docker.sh (see docs/container.md).
# The image is meant to be built on your own machine. It contains a GPL build
# of ffmpeg from Ubuntu, so anyone who publishes the image redistributes that
# under its licence (docs/licensing.md).

ARG RUST_IMAGE=rust:1-slim-bookworm
ARG BASE_IMAGE=ubuntu:24.04

# ---- build fincast -------------------------------------------------------
# Debian bookworm's C library is older than the one in the runtime image, so
# the binary built here runs there.
FROM ${RUST_IMAGE} AS build
WORKDIR /src
COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked -p fincast-cli \
 && cp target/release/fincast /fincast

# ---- runtime -------------------------------------------------------------
FROM ${BASE_IMAGE}

# ffmpeg and ffprobe (with libmp3lame) from Ubuntu; Python for yt-dlp.
RUN apt-get update \
 && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
      ca-certificates curl ffmpeg python3 python3-venv unzip \
 && rm -rf /var/lib/apt/lists/*

# Deno, pinned and checked against the SHA-256 of the release archive.
ARG DENO_VERSION=2.9.9
ARG DENO_SHA256_AMD64=96d071a7efe3104f3aab665ea4cfd7be8268a9b0e1ecdb4648b0108da91dd909
ARG DENO_SHA256_ARM64=038787cef2029b4c8260abfea17bbfd7b7af2d62e023d4d629d0006848c36df1
RUN set -eu; \
    case "$(dpkg --print-architecture)" in \
      amd64) target=x86_64-unknown-linux-gnu; sum="$DENO_SHA256_AMD64" ;; \
      arm64) target=aarch64-unknown-linux-gnu; sum="$DENO_SHA256_ARM64" ;; \
      *) echo "fincast: no Deno build for $(dpkg --print-architecture)" >&2; exit 1 ;; \
    esac; \
    curl -fsSL -o /tmp/deno.zip \
      "https://github.com/denoland/deno/releases/download/v${DENO_VERSION}/deno-${target}.zip"; \
    echo "${sum}  /tmp/deno.zip" | sha256sum -c -; \
    unzip -q /tmp/deno.zip deno -d /usr/local/bin; \
    chmod 0755 /usr/local/bin/deno; \
    rm /tmp/deno.zip

# yt-dlp with its default extras (they include the scripts for the JavaScript
# runtime). Sites change often, so this layer is the one to rebuild:
# `scripts/fincast-docker.sh update` passes a new YTDLP_REFRESH value.
ARG YTDLP_REFRESH=0
RUN echo "yt-dlp refresh: ${YTDLP_REFRESH}" \
 && python3 -m venv /opt/yt-dlp \
 && /opt/yt-dlp/bin/pip install --no-cache-dir --upgrade "yt-dlp[default]" \
 && ln -sf /opt/yt-dlp/bin/yt-dlp /usr/local/bin/yt-dlp

COPY --from=build /fincast /usr/local/bin/fincast

# MP3s go to /out, which the run script binds to a folder on the host. HOME
# and the caches point at /tmp so the container works under any user id.
ENV FINCAST_OUTPUT=/out \
    HOME=/tmp \
    XDG_CACHE_HOME=/tmp/cache \
    DENO_DIR=/tmp/deno
WORKDIR /out
ENTRYPOINT ["fincast"]
CMD ["--help"]
