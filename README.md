<h1 align="center">
  <img src="docs/assets/fincast-logo.svg#gh-light-mode-only" alt="fincast" width="380">
  <img src="docs/assets/fincast-logo-dark.svg#gh-dark-mode-only" alt="fincast" width="380">
</h1>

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
bot checks. See [What fincast will not do](docs/limits.md).

> **Status: first version (0.2).** The command line tool and the GitHub Action
> work by driving `yt-dlp` and `ffmpeg`, either installed on your computer or
> kept in a container. On a Mac, `fincast record` can play a video in a browser
> and record it instead of downloading it (a prototype, see
> [docs/record.md](docs/record.md)). Native Rust backends and the
> browser extension come next.

## What you get

- **One folder per show, playlist or channel**, named `NN Name`, with files
  named `NNN - Title.mp3`: plain ASCII, safe on FAT32/exFAT, at most 80 characters.
- **Play order that survives the device.** Podcasts are numbered oldest first;
  playlists keep their order; `fincast sync` writes one file at a time in that
  order, because the device follows arrival order rather than file names.
- **One folder to look after.** `fincast list`, `move`, `rename` and `remove`
  arrange the output folder, and `sync` makes the device match it.
- **Sensible sizes.** Speech becomes MP3 64 kbps mono (about 29 MB per hour);
  music becomes 160 kbps stereo. An MP3 that is already small enough is not
  re-encoded, only retagged.
- **Clean ID3v2.3 tags**: title, artist, album (the show), track number, date
  and the source URL. No cover art (the device has no screen).
- **Incremental runs.** Each folder keeps a `.fincast.json` manifest, so
  running the same command next week only fetches the new episodes.

## Install

You need **Rust** to build fincast (<https://rustup.rs>):

```
cargo install --locked fincast
```

(From a checkout of this repository: `cargo install --locked --path crates/fincast-cli`.)

fincast drives three programs it did not write: yt-dlp, ffmpeg and Deno. They
can live in a container that fincast builds itself, so that only Docker has to
be installed (`fincast --tools container doctor`), or on your computer
(`fincast doctor` checks that they are found). Both ways, and how to check
that everything works, are in [docs/install.md](docs/install.md).

## Use

```
fincast plan <URL>...        # dry run: show what would be converted, in play order
fincast convert <URL>...     # download, convert, tag and name
fincast record <URL>...      # macOS: play the video in a browser and record it instead
fincast sync                 # make the device match the output folder, in play order
fincast sync --pick          # choose from a list what goes on the device
fincast list                 # the output folder in play order, and how the device compares
fincast move 3 1             # folder 3 plays first (renumbers the names)
fincast remove 2/1           # delete file 1 of folder 2
fincast doctor               # check tools, device and configuration
fincast update-ytdlp         # update yt-dlp (with --tools container: rebuild the image)
fincast login youtube        # a separate login just for fincast (also: linkedin)
fincast logout youtube       # remove it again
fincast clean                # remove what interrupted runs left behind
fincast shows                # macOS: the shows you follow in Apple Podcasts (convert --followed takes them)
fincast examples             # examples for every command (or: fincast examples record)
COMPLETE=fish fincast | source   # switch on completion with the Tab key
```

Every command explains its options with `--help`, and every help ends with
examples to copy. `fincast examples` shows them all, ordered from the first
check of the setup to copying to the headphones. Every link and name in them
is made up: put your own in its place.

## Documentation

The pages in [docs/](docs/README.md) are the documentation; they are also
built into a website (see [docs/development.md](docs/development.md#the-documentation-site)).

| | |
|---|---|
| Getting started | [Install](docs/install.md) · [First run](docs/first-run.md) |
| Converting | [Links and options](docs/convert.md) · [Choosing the episodes yourself](docs/pick.md) · [The shows you follow in Apple Podcasts](docs/followed-shows.md) |
| The headphones | [Copying to the device](docs/sync.md) · [Looking after the output folder](docs/library.md) · [Device notes](docs/device-notes.md) |
| Accounts | [A separate login for fincast](docs/login.md) · [Recording instead of downloading](docs/record.md) (macOS) |
| Running it elsewhere | [The tools in a container](docs/container.md) · [GitHub Action](docs/github-action.md) |
| Reference | [Commands](docs/commands.md) · [Configuration](docs/configuration.md) · [Completion with the Tab key](docs/completion.md) · [Cleaning up](docs/clean.md) |
| Project | [What fincast will not do](docs/limits.md) · [Trying fincast out](docs/testing.md) · [Development](docs/development.md) · [Releasing](docs/releasing.md) · [Licensing](docs/licensing.md) |

## What it will not do

No DRM circumvention, ever, and no evasion of bot checks, rate limits,
logins, paywalls or age gates. Spotify audio and other protected content are
refused with an explanation. The full list is in
[docs/limits.md](docs/limits.md).

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option. fincast runs `yt-dlp` and `ffmpeg` as separate programs that
you install; it does not include them. See [docs/licensing.md](docs/licensing.md).

Unless you explicitly state otherwise, any contribution intentionally submitted
for inclusion in fincast by you, as defined in the Apache-2.0 license, shall be
dual licensed as above, without any additional terms or conditions.

fincast is an independent project. It is not affiliated with, endorsed by or
sponsored by Shokz, Apple, Google, LinkedIn or Spotify. Their names and the
names of their products are used only to say what fincast works with.
