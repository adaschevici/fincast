# fincast

Turn podcasts, YouTube videos and playlists, and LinkedIn videos into folders of
ordered, tagged MP3 files, ready to copy onto a **Shokz OpenSwim Pro** (or any
small MP3 player that plays files in the order they were copied).

```
fincast convert https://podcasts.apple.com/us/podcast/some-show/id1234567890 --limit 5
fincast sync --to "/Volumes/SWIM PRO"
```

```
fincast-out/
└── 01 Some Show/
    ├── 001 - Episode 96 An older one.mp3
    ├── 002 - Episode 97 The next one.mp3
    └── ...
```

fincast is for personal offline listening of content you have the right to
access. It **never circumvents DRM** and never works around sign-in walls or
bot checks. See [What it will not do](#what-it-will-not-do).

> **Status: first version (0.1).** The command line tool and the GitHub Action
> work by driving `yt-dlp` and `ffmpeg`, either your own or the ones in
> fincast's container. Native Rust backends and the
> browser extension come next; see the roadmap in [CLAUDE.md](CLAUDE.md).

## What you get

- **One folder per show, playlist or channel**, named `NN Name`, with files
  named `NNN - Title.mp3`: plain ASCII, safe on FAT32/exFAT, at most 80 characters.
- **Play order that survives the device.** Podcasts are numbered oldest first;
  playlists keep their order; `fincast sync` copies one file at a time in that
  order, because small players follow copy order rather than file names.
- **Sensible sizes.** Speech becomes MP3 64 kbps mono (about 29 MB per hour);
  music becomes 160 kbps stereo. An MP3 that is already small enough is not
  re-encoded, only retagged.
- **Clean ID3v2.3 tags**: title, artist, album (the show), track number, date
  and the source URL. No cover art (the device has no screen).
- **Incremental runs.** Each folder keeps a `.fincast.json` manifest, so
  running the same command next week only fetches the new episodes.

## Install

### The easy way: in a container

Install [Docker Desktop](https://docs.docker.com/get-started/get-docker/),
start it, and from this folder run:

```
bash scripts/fincast-docker.sh doctor
bash scripts/fincast-docker.sh convert <URL>      # MP3s land in ./fincast-out
```

The first run builds an image that holds fincast, yt-dlp, ffmpeg and Deno, so
nothing else has to be installed on your computer. The MP3s are written to a
folder on your computer, not kept in the container. Everything under [Use](#use)
works the same; write `bash scripts/fincast-docker.sh` where it says `fincast`.
Details: [docs/container.md](docs/container.md).

### Directly on your computer

You need these on your computer:

1. **Rust** (to build fincast): <https://rustup.rs>
2. **yt-dlp**: `pipx install "yt-dlp[default]"`, `brew install yt-dlp`, or see
   its [installation guide](https://github.com/yt-dlp/yt-dlp#installation)
3. **ffmpeg** (with ffprobe): `brew install ffmpeg`, `sudo apt install ffmpeg`,
   or `winget install ffmpeg`
4. **Deno**, only for YouTube (yt-dlp runs YouTube's player code in it):
   `brew install deno` or <https://deno.com>

Then, from a checkout of this repository:

```
cargo install --path crates/fincast-cli
fincast doctor
```

`fincast doctor` checks that yt-dlp, ffmpeg and the JavaScript runtime are
found and looks for the device.

No computer set up for this? Use the [GitHub Action](#github-action) instead:
it runs in the cloud and hands you a zip of MP3 folders.

## Use

```
fincast plan <URL>...        # dry run: show what would be converted, in play order
fincast convert <URL>...     # download, convert, tag and name
fincast sync                 # copy the output onto the device in play order
fincast doctor               # check tools, device and configuration
fincast update-ytdlp         # update yt-dlp with its own updater
```

With the container, the same commands are `bash scripts/fincast-docker.sh plan ...`
and so on, and `bash scripts/fincast-docker.sh update` refreshes yt-dlp.

### Supported links

| Link | What happens |
|---|---|
| Apple Podcasts show (`podcasts.apple.com/.../id123`) | fincast looks up the show's **public RSS feed** and downloads the same files a podcast app would. |
| Apple Podcasts episode (`...id123?i=456`) | That episode, filed in the show's folder. |
| Podcast RSS feed URL | Every episode in the feed (use `--limit` or `--since`). |
| YouTube video (`watch?v=`, `youtu.be/`, shorts, live) | That video's audio, filed under the channel. A `watch?v=…&list=…` link means the single video. |
| YouTube playlist (`/playlist?list=`) | The playlist, in playlist order. |
| YouTube channel (`/@name`) | The channel's uploads, oldest first. |
| LinkedIn post with a video | The video's audio, filed under the author. |
| Spotify | **Refused.** Spotify's audio is DRM-protected. Use the show's Apple Podcasts link or RSS feed instead. |

### `convert` options

| Option | Meaning |
|---|---|
| `-o, --output DIR` | Where the folders go (default `./fincast-out`). |
| `--profile speech\|music\|source` | `speech`: MP3 CBR 64 kbps mono 44.1 kHz (default for podcasts, feeds, LinkedIn). `music`: CBR 160 kbps stereo (default for YouTube). `source`: keep MP3 input untouched and only retag. |
| `--limit N` | The most recent N episodes of a podcast or channel; the first N entries of a playlist. |
| `--since DATE` | Only items published on or after `YYYY-MM-DD`, or in the last N days (`7d`). |
| `--order oldest\|newest` | Play order for podcasts and channels (default oldest first). |
| `--split MIN` | Cut long items into chunks of MIN minutes, named `… (part 03 of 08)`. |
| `--normalize` | Even out loudness (EBU R128, about -16 LUFS). |
| `--collection NAME` | Put everything into one folder called NAME. |
| `--from-file FILE` | Read URLs from a file, one per line. |
| `--cookies FILE` | Opt in to **your own** cookies for content your account can already see. |
| `--force` | Convert again even if the folder's manifest already lists the item. |
| `--backend auto\|native\|ytdlp` | Which backend to use. Only yt-dlp exists so far; `auto` picks it. |

Exit codes: `0` everything worked, `2` some items failed, `3` nothing could be
converted because it is protected or unsupported, `1` any other error.

### Copying to the device

Connect the OpenSwim Pro in MP3 mode so it shows up as a drive, then:

```
fincast sync --to "/Volumes/SWIM PRO"        # macOS
fincast sync --to "/media/$USER/SWIM PRO"    # Linux
fincast sync --to E:\                        # Windows
```

On macOS and Linux `--to` can be left out when the drive is called `SWIM PRO`.
`sync` copies folders and files strictly in sorted order, one at a time. New
episodes are appended on later runs. If appending would break the play order
(for example after you deleted early files on the device), that folder is
skipped; `--rebuild` deletes and re-copies it. `--dry-run` shows what would
happen. Eject the drive safely before unplugging.

Whether your device really plays in copy order is the one thing fincast cannot
check for you. Please see [docs/device-notes.md](docs/device-notes.md).

## GitHub Action

fincast can run on GitHub's servers and give you the MP3 folders as a
downloadable zip. See [docs/github-action.md](docs/github-action.md) for a
step-by-step guide. In short: put this workflow in a **private** repository of
yours, open the Actions tab, press "Run workflow" and paste your links.

```yaml
name: Convert to MP3
on:
  workflow_dispatch:
    inputs:
      urls: { description: "Space-separated URLs", required: true }
permissions:
  contents: read
jobs:
  convert:
    runs-on: ubuntu-latest
    steps:
      - uses: dtolnay/rust-toolchain@stable
      - uses: OWNER/fincast@main
        with:
          urls: ${{ inputs.urls }}
          cookies: ${{ secrets.FINCAST_COOKIES }} # optional, see the guide
```

Podcasts work out of the box. YouTube often refuses GitHub's servers with
"Sign in to confirm you're not a bot"; fincast reports that and does not try to
get around it.

## What it will not do

- **No DRM circumvention, ever.** Spotify audio, Apple Podcasts Subscriptions,
  and DRM-protected video are refused with an explanation (exit code 3).
- **No evasion** of bot checks, rate limits, logins, paywalls or age gates.
  Your own cookies are supported, opt-in, for content your account can already
  play. They are never logged.
- YouTube's and LinkedIn's terms restrict downloading. Use fincast only for
  content you are allowed to keep a personal offline copy of.

## Configuration

Optional `config.toml` (its location is shown by `fincast doctor`):

```toml
profile = "speech"          # default --profile
output = "/Users/me/Swim"   # default output directory
yt_dlp = "/opt/bin/yt-dlp"  # tool paths, if not on PATH
ffmpeg = "/opt/bin/ffmpeg"
ffprobe = "/opt/bin/ffprobe"
```

Environment variables: `FINCAST_YTDLP`, `FINCAST_FFMPEG`, `FINCAST_FFPROBE`
(tool paths), `FINCAST_COOKIES_FILE` (same as `--cookies`), `FINCAST_COOKIES`
(the cookies.txt content itself, for CI secrets), `FINCAST_OUTPUT` (default
output directory, wins over the config file), `FINCAST_CONFIG`.

## Development

```
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace                      # never touches the network
cargo check -p fincast-core --target wasm32-unknown-unknown
cargo deny check
```

The audio and end-to-end tests need `ffmpeg` on PATH and skip without it. To
exercise the real yt-dlp + ffmpeg pipeline offline:

```
bash scripts/serve-fixture-feed.sh 8765 &
cargo run -p fincast-cli -- convert http://127.0.0.1:8765/feed.xml -o /tmp/out
```

The container image is built and tried with `bash scripts/fincast-docker.sh build`
and `doctor`; the script itself is tested against a stand-in engine in
`crates/fincast-cli/tests/container_script.rs`.

Layout: `crates/fincast-core` (pure, builds for WebAssembly: models, pipeline
traits, naming, tagging, manifest), `fincast-sources` (native resolvers; today
the Apple feed lookup), `fincast-audio` (ffmpeg transcoding, tagged MP3
writing), `fincast-ytdlp` (yt-dlp backend), `fincast-cli` (the `fincast`
binary). Architecture, rules and roadmap are in [CLAUDE.md](CLAUDE.md).

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option. fincast runs `yt-dlp` and `ffmpeg` as separate programs that
you install; it does not include them. See [docs/licensing.md](docs/licensing.md).

Unless you explicitly state otherwise, any contribution intentionally submitted
for inclusion in fincast by you, as defined in the Apache-2.0 license, shall be
dual licensed as above, without any additional terms or conditions.
