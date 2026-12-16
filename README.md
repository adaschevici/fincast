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

You need **Rust** to build fincast (<https://rustup.rs>). From a checkout of
this repository:

```
cargo install --path crates/fincast-cli
```

fincast drives three programs it did not write: yt-dlp, ffmpeg and Deno. Pick
where they live.

### In a container (nothing else to install)

Install [Docker Desktop](https://docs.docker.com/get-started/get-docker/),
start it, and run:

```
fincast --tools container doctor
```

The first run builds an image that holds yt-dlp, ffmpeg and Deno. From then on
fincast starts each of them inside that image; they see one scratch folder and
nothing else of your computer, and fincast itself writes the MP3s and copies
them to the headphones. Put `tools = "container"` in the
[config file](#configuration) and you can leave the flag out. Details:
[docs/container.md](docs/container.md).

### On your computer

1. **yt-dlp**: `pipx install "yt-dlp[default]"`, `brew install yt-dlp`, or see
   its [installation guide](https://github.com/yt-dlp/yt-dlp#installation)
2. **ffmpeg** (with ffprobe): `brew install ffmpeg`, `sudo apt install ffmpeg`,
   or `winget install ffmpeg`
3. **Deno**, only for YouTube (yt-dlp runs YouTube's player code in it):
   `brew install deno` or <https://deno.com>

Then `fincast doctor` checks that yt-dlp, ffmpeg and the JavaScript runtime
are found and looks for the device.

### Check that it works

```
bash scripts/smoke-test.sh
```

builds the tools image, updates it and converts a small test podcast and a
video served from your own machine, reporting each step as PASS or FAIL. See
[docs/testing.md](docs/testing.md).

No Rust either? `bash scripts/fincast-docker.sh` runs fincast itself in a
container ([docs/container.md](docs/container.md#alternative-fincast-inside-the-container-too)),
and the [GitHub Action](#github-action) runs in the cloud and hands you a zip
of MP3 folders.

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
COMPLETE=fish fincast | source   # switch on completion with the Tab key (see below)
```

Every command explains its options with `--help`, and every help ends with
examples to copy. `fincast examples` shows them all, ordered from the first
check of the setup to copying to the headphones; `fincast examples sync` shows
those of one command. Every link and name in them is made up: put your own in
its place.

### Completion with the Tab key

Completion is switched on by one line that your shell runs when it starts.
The shell then asks fincast itself what can come next, so what it offers
always matches the fincast you have installed and nothing has to be renewed
after an update.

```
# fish: in ~/.config/fish/completions/fincast.fish (or config.fish)
COMPLETE=fish fincast | source

# bash: in ~/.bashrc
eval "$(COMPLETE=bash fincast)"

# zsh: in ~/.zshrc, after the line that calls compinit
source <(COMPLETE=zsh fincast)

# PowerShell: in $PROFILE
$env:COMPLETE = "powershell"; fincast | Out-String | Invoke-Expression; Remove-Item Env:\COMPLETE

# elvish: in ~/.config/elvish/rc.elv
eval (E:COMPLETE=elvish fincast | slurp)
```

Run the line once by hand to have it in the shell that is open. The `eval`
form for bash also works in the bash 3.2 that macOS comes with, where
`source <(...)` reads nothing. `fincast completions SHELL` prints the same
script as `COMPLETE=SHELL fincast`.

After that, `fincast re` and the Tab key offers `record`, `rename` and
`remove` with what each does, `fincast record --` lists its options, and
options with a fixed set of values (`--profile`, `--tools`, `--backend`,
`--order`) offer those. `login` and `logout` offer the sites, `--browser` the
browser names, and options that take a folder or a file offer those. Folder
names of your output folder are not completed: use the numbers that
`fincast list` shows.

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
| LinkedIn event replay (`linkedin.com/events/…`) | The replay's audio. Needs `fincast login linkedin` first; a Premium replay needs an account with Premium. Any address of the event works (fincast reads its `/comments/` page, the one that carries the video). Use `--collection NAME` to pick the folder, otherwise it is "LinkedIn". |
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
| `--from-file FILE` | Read URLs from a file, one per line; `#` starts a comment. A second address on a line is tried when the first cannot be read. |
| `--cookies FILE` | Opt in to **your own** cookies for content your account can already see. |
| `--no-login` | Do not use the logins saved by `fincast login` for this run. |
| `--force` | Convert again even if the folder's manifest already lists the item. |
| `--pick` | Choose the episodes in a list before anything is downloaded (see below). |
| `--backend auto\|native\|ytdlp\|record` | Which backend to use. `auto` picks yt-dlp (native ones do not exist yet). `record` plays the video in a browser and records it; it is never picked automatically. |

Exit codes: `0` everything worked, `2` some items failed, `3` nothing could be
converted because it is protected or unsupported, `1` any other error.

### Choosing the episodes yourself

With `--pick`, `convert` first shows what it found and downloads only what
you tick:

```
fincast convert --followed --since 7d --pick     # this week's episodes of the shows you follow
fincast convert https://example.org/feed.xml --pick
```

```
 fincast  Pick episodes                           1 of 3 picked · 42:10 to listen to
╭ Episodes ─────────────────────────────────╮╭ About ────────────────────────────╮
│▾ Morning Laps                         1/2 ││ Open water                        │
│  ✓ 2026-12-14    42:10  Open water        ││ Morning Laps · 2026-12-14 · 42:10 │
│  ○ 2026-12-07    38:02  Turns             ││                                   │
│▾ A Quiet Hour                         0/1 ││ What changes when there is no     │
│  ○ 2026-12-12  1:01:30  Breathing         ││ wall to push off from, and how    │
│                                           ││ to train for it in a pool.        │
╰─────────────────────────────────── 1 of 3 ╯╰───────────────────────────────────╯
 ↑↓ move   space pick   enter download   q cancel   / search   tab next show
```

One panel lists the episodes, grouped by show, a podcast's latest episode on
top, each with its date and length. The other shows what the feed says about
the episode the cursor is on. In a narrow window the panels stand one above
the other. Keys:

| Key | What it does |
|---|---|
| Up, Down (or `k`, `j`), Page Up, Page Down, Home, End | Move. |
| Tab, Shift+Tab | To the next or the previous show. |
| Space | Pick the episode and go on to the next; on a show's line, pick all of its episodes. |
| `a`, `n` | Pick everything in the list, or nothing. |
| `/` | Search: type a word, and the list narrows to the episodes that have it in their title, their show's name or their description. Enter keeps the narrowed list, Esc shows everything again. What you picked stays picked. |
| Shift+Down, Shift+Up (or `J`, `K`) | Scroll a description that is longer than its panel. |
| Enter | Download what is picked. |
| `q`, Esc | Leave without downloading anything. |

The colours are the terminal's own; with `NO_COLOR` set the screen uses bold
and reverse only.

Before the list appears fincast looks up every link, several at the same
time (8 unless `FINCAST_LOOKUPS` says another number from 1 to 32).

Episodes that are in the output folder already are not listed. A podcast
shows its 10 latest episodes; `--limit` or `--since` list more or fewer. A
playlist is listed whole, in its own order. The files are numbered in play
order as always (oldest first for a podcast), whatever order you ticked them
in. The list needs a terminal; in a script, set `FINCAST_PICK` to `all`,
`none` or the numbers of the episodes counted down the list (`1,3,4`).

### The shows you follow in Apple Podcasts (macOS)

If you follow shows in the Podcasts app, fincast can take the list from
there, so that you do not have to collect links:

```
fincast shows                              # the shows you follow, with their feed addresses
fincast convert --followed --since 7d      # this week's episodes of all of them
fincast plan --followed --limit 1          # look first: the latest episode of each
fincast convert --followed --since 7d --pick   # choose from this week's episodes in a list
```

To leave some shows out, write the list to a file, delete what you do not
want, and convert from the file:

```
fincast shows --links > podcasts.txt
fincast convert --from-file podcasts.txt --since 7d
```

Use `--followed` with `--since` or `--limit`: without them every episode of
every show is taken. Run again, only what is new is added.

The library remembers the feed address from the day you followed a show, and
shows move or end. When there is no feed at an address any more, fincast
first asks the address itself where it forwards to, then Apple's directory
for the show's current feed (that is what the second address on a line of
`fincast shows --links` is for), and tells you the new address so that you can
put it into your list. A show that has ended fails with a plain message; take
it off the list.

How it works: the Podcasts app keeps its library in a database in its own
folder on your Mac (`~/Library/Group Containers/….groups.com.apple.podcasts/Documents/MTLibrary.sqlite`).
fincast copies that file to a private scratch folder, reads the list of shows
from the copy (title, publisher, feed address, Apple's number of the show) and
deletes the copy. It never writes to the app's files, reads nothing about
what you played, and sends the list nowhere: the feeds are fetched from their
publishers when you convert, as for any link. No Apple account or password is
involved. The Mac has to have the shows, so the Podcasts app there must be
signed in with "Sync Library" on if you follow them on another device. macOS
may ask whether your terminal app may access data from other apps: allow it.
If you would rather not let the terminal app read other apps' data, copy the
file yourself: in Finder, open that folder (Go > Go to Folder), copy the files
whose names start with `MTLibrary.sqlite` into a folder of your own, and name
the copy:

```
fincast shows --library ~/podcasts-copy/MTLibrary.sqlite --links > podcasts.txt
fincast convert --from-file podcasts.txt --since 7d --pick
```

fincast then reads only your copy, and after the first command not even that:
the links are in `podcasts.txt`. Do it again when you follow new shows.
(`FINCAST_APPLE_PODCASTS_LIBRARY` names the copy for `--followed` too.)

Shows that have no public feed (subscriber-only ones) are listed but cannot be
converted. `fincast shows --all` also lists shows that are in the library
without being followed.

### Copying to the device

Connect the OpenSwim Pro in MP3 mode so it shows up as a drive, then:

```
fincast sync --to "/Volumes/SWIM PRO"        # macOS
fincast sync --to "/media/$USER/SWIM PRO"    # Linux
fincast sync --to E:\                        # Windows
```

On macOS and Linux `--to` can be left out when the drive is called `SWIM PRO`.
`sync` makes the device hold what the output folder holds: it writes folders
and files strictly in name order, one at a time, gives each a later timestamp
than the one before, and takes off what you removed from the folder. It only
ever removes files it copied itself. If something earlier changed, what comes
after it is written again, so that nothing new lands in front of older files.
`--dry-run` shows what would happen; `--rebuild` starts over.

The headphones have no screen and do not say which folder is playing, so a
device that holds just what you want to hear next is the easiest to use.
Two options are for that:

```
fincast sync --pick             # choose what goes on the device
fincast sync --pick --wipe      # the same, on a device emptied first
```

`--pick` shows the output folder as a list, the collections with their files:

```
 fincast  Pick what goes on the headphones          2 of 4 picked · 2:36 to listen to
╭ Collections ──────────────────────────────╮╭ About ────────────────────────────╮
│▾ 01 Morning Laps                      1/2 ││ Turns                             │
│  ✓     1:35  Turns                        ││ 01 Morning Laps · 1:35            │
│  ○     2:10  Open water                   ││                                   │
│▾ 02 A Quiet Hour                      1/1 ││ On the headphones now.            │
│  ✓     1:01  Breathing                    ││                                   │
│▾ 03 Swim Set                          0/1 ││ File: 001 - Turns.mp3 (0.7 MB)    │
│  ○     3:20  Long and steady              ││                                   │
╰─────────────────────────────────── 1 of 4 ╯╰───────────────────────────────────╯
 ↑↓ move   space pick   enter copy   q cancel   / search   tab next collection
```

It is the screen of [`convert --pick`](#choosing-the-episodes-yourself) with
the same keys. What the device holds is ticked when the list opens; the top
line adds up how long the ticked files play. Enter makes the device hold
exactly what is ticked: files of fincast's that are no longer ticked leave
it, a collection with nothing ticked leaves with its folder. `q` changes
nothing. A plain `fincast sync` afterwards puts everything on again.

`--wipe` empties the device before anything is written: every audio file on
it is deleted, also what fincast did not copy there, and everything is
written again in play order. Files that are not audio stay. If files fincast
did not copy would be deleted, it names them and asks first (`--yes` answers
for you, `--dry-run` only shows what would happen). `wipe = true` in the
[configuration](#configuration) makes that the rule; `--no-wipe` leaves it
out for one run.

Eject the drive before unplugging it. Otherwise the system warns that it was
not ejected properly, and files it had not finished writing out can be
damaged. `fincast sync --eject`
does it for you when the copying is done (macOS and Linux). Right after
copying the system is often still busy with the drive, so fincast tries for
up to about 20 seconds before it gives up and tells you why.
`eject = true` in the [configuration](#configuration) makes that the rule;
`--no-eject` leaves it out for one run.

On macOS the first sync can fail with "Operation not permitted": the system
keeps programs off removable drives until you allow it. Switch on "Removable
Volumes" for your terminal app under System Settings > Privacy & Security >
Files and Folders and run the sync again.

How the device really orders files is the one thing fincast cannot check for
you. Please see [docs/device-notes.md](docs/device-notes.md).

### Looking after the output folder

```
fincast list                 # folders in play order; with the device connected, what a sync would change
fincast list 2               # the files of folder 2
fincast move 3 1             # folder 3 plays first
fincast move 2/5 1           # file 5 of folder 2 plays first in its folder
fincast rename 2 "Morning"   # new name, same number
fincast remove 2/1 3         # delete file 1 of folder 2, and all of folder 3
```

Folders and files are named by their number in `fincast list` or by part of
their name. A file manager works just as well: `sync` takes the folder as it
is. Set `output` in the config file so that the folder has one fixed place.
More in [docs/library.md](docs/library.md).

### Cleaning up after an interrupted run

A run that ends normally tidies up after itself. One that was stopped
(Ctrl-C, a crash, a shutdown) cannot. What it leaves:

- its scratch folder in the system's temporary directory, with downloads and
  their fragments, recordings and, with the tools in a container, a copy of
  the cookies it was using;
- the temporary browser profile of a login or a recording, with whatever was
  signed in there;
- a half-written file (`….mp3.part`) in the output folder.

```
fincast clean --dry-run      # show what would be removed
fincast clean                # remove it
fincast clean -o ~/Music/swim    # look for half-written files there
fincast clean --logins       # also sign out, like `fincast logout`
```

Finished MP3s, the folders' lists, saved logins and the profile kept for
recording stay. What a fincast that is running right now is working with is
left alone and listed; `--force` removes that too. Quit a browser window that
a stopped run left open before you clean.

### Content that needs a signed-in account

```
fincast login youtube
```

opens a browser (Firefox if you have it, otherwise Chrome, Chromium, Brave or
Edge) on a **new, empty, temporary profile**. You log in there, press Enter in
the terminal, and fincast keeps that new session's cookies for the one site.
The browser profile you use every day is never read, so the session you
normally browse with is not available to yt-dlp or any other tool fincast
runs. The login is used for that site's links only. Details and limits:
[docs/login.md](docs/login.md).

### Recording instead of downloading (macOS)

```
fincast doctor --record-test
fincast record "https://www.linkedin.com/events/1234567890123456789/" --title "The talk" --collection "Talks"
```

`fincast record` opens the video in a browser of its own (a separate instance
on a new, empty profile that is deleted when the run ends), lets it play, and
records what that browser sends to the speakers. You sign in inside that
window when the page asks. No cookies are copied and nothing is attached to
the browser, so to the site it is someone watching the video. It takes as long as
the video is, and it needs macOS 14.2 or later. The download path stays as it
is; recording is only used when you ask for it. A page that plays one song
after another, such as a mix YouTube makes for your account, becomes one MP3
per song with `--tracks`, each as soon as the song is over (with the songs'
titles when Firefox plays it).
Everything else, including what it cannot do and what is still untested, is in
[docs/record.md](docs/record.md).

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
  Your own login is supported, opt-in, for content your account can already
  play: a separate one made with `fincast login`, or a cookies file you pass.
  Cookies are never logged, and fincast never reads your browser's own profile.
- YouTube's and LinkedIn's terms restrict downloading, and copying in general,
  which includes recording. Use fincast only for content you are allowed to
  keep a personal offline copy of.

## Configuration

Optional `config.toml` (its location is shown by `fincast doctor`):

```toml
profile = "speech"          # default --profile
tools = "container"         # run yt-dlp, ffmpeg and Deno in a container (default "host")
browser = "firefox"         # browser for `fincast login` and `fincast record` (default: first one found)
output = "/Users/me/Swim"   # default output directory
eject = true                # `fincast sync` ejects the device when it is done (as --eject)
wipe = true                 # `fincast sync` empties the device before it writes (as --wipe)
yt_dlp = "/opt/bin/yt-dlp"  # tool paths for "host", if not on PATH
ffmpeg = "/opt/bin/ffmpeg"
ffprobe = "/opt/bin/ffprobe"
```

Environment variables: `FINCAST_TOOLS` (`host` or `container`),
`FINCAST_YTDLP`, `FINCAST_FFMPEG`, `FINCAST_FFPROBE` (tool paths), `FINCAST_COOKIES_FILE` (same as `--cookies`), `FINCAST_COOKIES`
(the cookies.txt content itself, for CI secrets), `FINCAST_OUTPUT` (default
output directory, wins over the config file), `FINCAST_CONFIG`, `FINCAST_EJECT`
(a program that ejects the device for `sync --eject` instead of the system's
own; it is given the mount point), `FINCAST_PICK` (the picks of
`convert --pick` and `sync --pick` where there is no terminal: `all`, `none`
or numbers),
`FINCAST_LOOKUPS` (how many links `plan` and `convert --pick` look up at the
same time, 8 by default).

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

Container mode is tested offline against a stand-in engine (`tests/cli.rs`,
`tests/container_script.rs`); CI also builds the real image and converts the
fixture feed through it.

Layout: `crates/fincast-core` (pure, builds for WebAssembly: models, pipeline
traits, naming, tagging, manifest), `fincast-sources` (native resolvers; today
the Apple feed lookup), `fincast-audio` (ffmpeg transcoding, tagged MP3
writing), `fincast-ytdlp` (yt-dlp backend), `fincast-cli` (the `fincast`
binary).

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option. fincast runs `yt-dlp` and `ffmpeg` as separate programs that
you install; it does not include them. See [docs/licensing.md](docs/licensing.md).

Unless you explicitly state otherwise, any contribution intentionally submitted
for inclusion in fincast by you, as defined in the Apache-2.0 license, shall be
dual licensed as above, without any additional terms or conditions.
