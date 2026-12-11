# fincast together with its tools, for running everything inside a container
# (scripts/fincast-docker.sh, see docs/container.md). The tools come from the
# image that crates/fincast-cli/tools.Dockerfile describes; the script builds
# that one first.

ARG RUST_IMAGE=rust:1-slim-bookworm
ARG TOOLS_IMAGE=fincast-tools:local

# Debian bookworm's C library is older than the one in the tools image, so the
# binary built here runs there.
FROM ${RUST_IMAGE} AS build
WORKDIR /src
COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked -p fincast-cli \
 && cp target/release/fincast /fincast

FROM ${TOOLS_IMAGE}
COPY --from=build /fincast /usr/local/bin/fincast

# MP3s go to /out, which the run script binds to a folder on the host.
ENV FINCAST_OUTPUT=/out
WORKDIR /out
ENTRYPOINT ["fincast"]
CMD ["--help"]
