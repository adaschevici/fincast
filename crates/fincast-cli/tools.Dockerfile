# The third-party programs fincast drives: yt-dlp, ffmpeg/ffprobe and Deno
# (the JavaScript runtime yt-dlp uses for YouTube). fincast itself is not in
# here; it runs on your computer and starts each tool in this image.
#
# `fincast --tools container ...` builds this image by itself on first use and
# `fincast --tools container update-ytdlp` rebuilds it with the newest yt-dlp.
# The recipe needs no build context. The image is meant to be built on your
# own machine: it contains a GPL build of ffmpeg from Ubuntu, so anyone who
# publishes it redistributes that under its licence (docs/licensing.md).

ARG BASE_IMAGE=ubuntu:24.04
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
# runtime). Sites change often, so this is the layer to rebuild: a new
# YTDLP_REFRESH value does that.
ARG YTDLP_REFRESH=0
RUN echo "yt-dlp refresh: ${YTDLP_REFRESH}" \
 && python3 -m venv /opt/yt-dlp \
 && /opt/yt-dlp/bin/pip install --no-cache-dir --upgrade "yt-dlp[default]" \
 && ln -sf /opt/yt-dlp/bin/yt-dlp /usr/local/bin/yt-dlp

# HOME and the caches point at /tmp so the tools work under any user id.
ENV HOME=/tmp \
    XDG_CACHE_HOME=/tmp/cache \
    DENO_DIR=/tmp/deno
