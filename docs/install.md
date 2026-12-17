# Install

You need **Rust** to build fincast (<https://rustup.rs>, version 1.89 or
newer):

```
cargo install --locked fincast
```

This fetches fincast from [crates.io](https://crates.io/crates/fincast) and
builds it on your computer; the same line updates it later. `--locked` uses
the versions of the other crates that fincast was tested with. The build needs
a C compiler: on a Mac the Xcode command line tools (`xcode-select --install`),
which also build the recorder for `fincast record`; on Linux for example
`sudo apt install build-essential`.

From a checkout of the repository instead:

```
cargo install --locked --path crates/fincast-cli
```

fincast drives three programs it did not write: yt-dlp, ffmpeg and Deno. Pick
where they live.

## In a container (nothing else to install)

Install [Docker Desktop](https://docs.docker.com/get-started/get-docker/),
start it, and run:

```
fincast --tools container doctor
```

The first run builds an image that holds yt-dlp, ffmpeg and Deno. From then on
fincast starts each of them inside that image; they see one scratch folder and
nothing else of your computer, and fincast itself writes the MP3s and copies
them to the headphones. Put `tools = "container"` in the
[config file](configuration.md) and you can leave the flag out. Details:
[Keeping the tools in a container](container.md).

## On your computer

1. **yt-dlp**: `pipx install "yt-dlp[default]"`, `brew install yt-dlp`, or see
   its [installation guide](https://github.com/yt-dlp/yt-dlp#installation)
2. **ffmpeg** (with ffprobe): `brew install ffmpeg`, `sudo apt install ffmpeg`,
   or `winget install ffmpeg`
3. **Deno**, only for YouTube (yt-dlp runs YouTube's player code in it):
   `brew install deno` or <https://deno.com>

Then `fincast doctor` checks that yt-dlp, ffmpeg and the JavaScript runtime
are found and looks for the device.

## Check that it works

```
bash scripts/smoke-test.sh
```

builds the tools image, updates it and converts a small test podcast and a
video served from your own machine, reporting each step as PASS or FAIL. See
[Trying fincast out](testing.md).

No Rust either? `bash scripts/fincast-docker.sh` runs fincast itself in a
container ([Keeping the tools in a container](container.md#alternative-fincast-inside-the-container-too)),
and the [GitHub Action](github-action.md) runs in the cloud and hands you a zip
of MP3 folders.
