<h1 align="center">
  <img src="https://adaschevici.github.io/fincast/assets/fincast-icon.svg" alt="" width="96"><br>
  fincast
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
bot checks. See
[What fincast will not do](https://adaschevici.github.io/fincast/limits.html).

## Install

```
cargo install --locked fincast
```

This builds fincast on your computer, which takes Rust 1.89 or newer
(<https://rustup.rs>) and a C compiler. `--locked` uses the versions of the
other crates that fincast was tested with.

fincast drives three programs it did not write, and `cargo install` does not
bring them: yt-dlp, ffmpeg and Deno. They can live in a container that fincast
builds itself, so that only Docker has to be installed
(`fincast --tools container doctor`), or on your computer (`fincast doctor`
checks that they are found). Both ways are described on the
[Install](https://adaschevici.github.io/fincast/install.html) page.

## Use

```
fincast plan <URL>...        # dry run: show what would be converted, in play order
fincast convert <URL>...     # download, convert, tag and name
fincast sync                 # make the device match the output folder, in play order
fincast doctor               # check tools, device and configuration
fincast examples             # examples for every command
```

Every command explains its options with `--help`, and every help ends with
examples to copy.

## Documentation

Everything else is on <https://adaschevici.github.io/fincast/>:
[First run](https://adaschevici.github.io/fincast/first-run.html) ·
[Converting links](https://adaschevici.github.io/fincast/convert.html) ·
[Copying to the device](https://adaschevici.github.io/fincast/sync.html) ·
[Commands](https://adaschevici.github.io/fincast/commands.html) ·
[Configuration](https://adaschevici.github.io/fincast/configuration.html)

The source is at <https://github.com/adaschevici/fincast>.

## License

Licensed under either of the Apache License, Version 2.0 (`LICENSE-APACHE`) or
the MIT license (`LICENSE-MIT`), at your option. fincast runs `yt-dlp` and
`ffmpeg` as separate programs that you install; it does not include them. See
[Licensing](https://adaschevici.github.io/fincast/licensing.html).

fincast is an independent project. It is not affiliated with, endorsed by or
sponsored by Shokz, Apple, Google, LinkedIn or Spotify. Their names and the
names of their products are used only to say what fincast works with.
