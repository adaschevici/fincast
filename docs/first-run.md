# First run

The shortest way from a link to the headphones. The link below is made up:
put your own in its place. fincast has to be [installed](install.md) first.

## 1. Check the setup

```
fincast doctor
```

`doctor` says whether yt-dlp, ffmpeg and the JavaScript runtime are found, and
looks for the device. With the tools in a container the line is
`fincast --tools container doctor`; put `tools = "container"` in the
[configuration](configuration.md) and you can leave the flag out from then on.

## 2. Look before you download

```
fincast plan https://podcasts.apple.com/us/podcast/some-show/id1234567890 --limit 3
```

`plan` shows what would be converted, in play order, and downloads nothing.

## 3. Convert

```
fincast convert https://podcasts.apple.com/us/podcast/some-show/id1234567890 --limit 3
```

The three latest episodes are downloaded, converted to MP3, tagged and filed,
oldest first:

```
fincast-out/
└── 01 Some Show/
    ├── 001 - Episode 96 An older one.mp3
    ├── 002 - Episode 97 The next one.mp3
    └── 003 - Episode 98 The latest one.mp3
```

Other kinds of links, and the options, are in
[Converting links](convert.md).

## 4. See what is there

```
fincast list
```

lists the output folder in play order. With the headphones connected it also
says what a sync would change.

## 5. Copy to the headphones

Connect the OpenSwim Pro in MP3 mode so that it shows up as a drive, then:

```
fincast sync --eject
```

`sync` writes the files one at a time, in play order, and `--eject` ejects the
drive when the copying is done (macOS and Linux). If the drive is not called
`SWIM PRO`, or on Windows, name it with `--to`; see
[Copying to the device](sync.md).

## Next time

Run the same `convert` line again and only the new episodes are fetched; run
`sync` again and only they are copied. To move, rename or delete what is in
the output folder, see [Looking after the output folder](library.md).
