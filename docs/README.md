<h1 align="center">
  <img src="assets/fincast-logo.svg#gh-light-mode-only" alt="fincast" width="380">
  <img src="assets/fincast-logo-dark.svg#gh-dark-mode-only" alt="fincast" width="380">
</h1>

<p align="center"><strong>Podcasts, videos and playlists as ordered MP3 folders for your swimming headphones.</strong></p>

fincast turns podcasts, YouTube videos and playlists, and LinkedIn videos into
folders of ordered, tagged MP3 files, ready to copy onto a **Shokz OpenSwim
Pro** (or any small MP3 player that plays files in the order they were copied).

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
bot checks. See [What fincast will not do](limits.md).

> **Status: first version (0.2).** The command line tool and the GitHub Action
> work by driving `yt-dlp` and `ffmpeg`, either installed on your computer or
> kept in a container. On a Mac, `fincast record` can play a video in a browser
> and record it instead of downloading it (a prototype, see
> [Recording instead of downloading](record.md)). Native Rust backends and the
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

## Where to start

| To | Read |
|---|---|
| install fincast and the tools it drives | [Install](install.md) |
| go from a link to the headphones | [First run](first-run.md) |
| see every kind of link and every option | [Converting links](convert.md) |
| tick episodes in a list before downloading | [Choosing the episodes yourself](pick.md) |
| take the shows you follow in Apple Podcasts | [The shows you follow in Apple Podcasts](followed-shows.md) |
| put files on the headphones in play order | [Copying to the device](sync.md) |
| reorder, rename or delete what you converted | [Looking after the output folder](library.md) |
| convert content that needs your account | [A separate login for fincast](login.md) |
| record a video while it plays (macOS) | [Recording instead of downloading](record.md) |
| convert on GitHub's servers, with nothing installed | [Running fincast as a GitHub Action](github-action.md) |
| look up a command or a setting | [Commands](commands.md), [Configuration](configuration.md) |

fincast is open source under the MIT or the Apache 2.0 license, at your
option ([Licensing](licensing.md)). It is an independent project, not
affiliated with or endorsed by Shokz or any of the services it works with.
