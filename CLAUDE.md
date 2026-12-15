# CLAUDE.md: fincast (media to MP3 for Shokz OpenSwim Pro)

> Project instructions for a coding assistant. This file lives in the repository root.
> It also works as a plain system prompt for any other assistant.
> fincast is open source, dual-licensed `MIT OR Apache-2.0`.

## 1. Mission

Build a Rust tool that turns a **podcast show or episode, YouTube video or playlist, or
LinkedIn video** into a folder of well-tagged, correctly ordered **MP3 files** ready to copy onto
a **Shokz OpenSwim Pro** (MP3 mode, appears as a USB drive named `SWIM PRO`, 32 GB).

The same core library powers three front ends:

1. **CLI** (`fincast`): the main, fully capable tool.
2. **Browser extension** (Manifest V3 + Rust compiled to WebAssembly): a convenient trigger and, where possible, an in-browser converter.
3. **GitHub Action**: runs the CLI on a runner and uploads the MP3s as a workflow artifact.

Strategy: **wrap `yt-dlp` first, then replace it piece by piece with native Rust**, in this order:
podcasts (Apple / Spotify via public RSS), YouTube audio, LinkedIn video. `yt-dlp` stays as a
permanent fallback backend even after native backends exist.

## 2. Non-negotiable rules

- **No DRM circumvention, ever.** Do not write, port, or depend on code that decrypts protected
  streams (Widevine, FairPlay, Spotify's encrypted audio, librespot-style downloaders, Apple
  Podcasts Subscriptions paid audio). When content is protected, detect it and fail with a clear,
  friendly error that says why and what the user can do instead.
- **Prefer the publisher's own distribution.** Podcasts are fetched from their public RSS feed
  enclosure URL, the same file any podcast app downloads. Never scrape a platform player when a
  public feed exists.
- **Respect platform terms.** YouTube's and LinkedIn's terms restrict downloading. The tool is for
  personal offline listening of content the user has the right to access. Do not add features
  whose main purpose is evading rate limits, bot checks, or access controls (proxy rotation,
  CAPTCHA solving, account farming). Supporting the user's **own** cookies for content their
  account can already see is acceptable, documented as opt-in. So is recording a video while it
  plays in the user's own signed-in browser (`fincast record`), as long as nothing drives or
  disguises that browser; the docs must say that the terms restrict copying either way.
- **Never log or commit secrets** (cookies, tokens, PATs). In GitHub Actions, secrets come from
  `secrets.*` and must never be echoed.
- **Keep `fincast-core` WASM-compatible.** CI must run
  `cargo check -p fincast-core --target wasm32-unknown-unknown`. No `std::process`, no
  `std::fs`, no tokio-specific types in core.
- **Default test runs never touch the network.**
- **Stay permissively licensed.** fincast is `MIT OR Apache-2.0`. Nothing copyleft (LAME, shine,
  GPL/LGPL ffmpeg builds, MPL crates) may be linked into or bundled with distributed binaries;
  `cargo-deny` enforces the allow-list in `deny.toml`. External tools such as ffmpeg and yt-dlp are
  run as separate programs the user installs. See `docs/licensing.md`.

## 3. Workspace layout

```
fincast/
├── Cargo.toml                    # [workspace], shared lints, profile.release (lto, opt-level="z" for wasm)
├── crates/
│   ├── fincast-core/            # pure logic, WASM-safe: models, traits, planning, naming, tagging, RSS parsing
│   ├── fincast-sources/         # native resolvers per platform (feature-gated: podcast, youtube, linkedin)
│   ├── fincast-audio/           # decode / encode / tag (feature `native-encoder`, `wasm-encoder`)
│   ├── fincast-ytdlp/           # backend that shells out to yt-dlp + ffmpeg (native only)
│   ├── fincast-capture/         # recording backend: Swift helper (macOS process taps) + protocol, WAV, start/stop logic
│   ├── fincast-cli/             # clap binary; also the native-messaging host
│   └── fincast-wasm/            # wasm-bindgen glue exported to the extension
├── extension/                    # MV3 extension: TypeScript UI + service worker, loads fincast-wasm pkg
│   ├── manifest.json
│   ├── src/
│   └── native-host/              # native messaging host manifests (Chrome, Firefox) + install script
├── action.yml                    # composite GitHub Action wrapping the CLI
├── crates/fincast-cli/tools.Dockerfile  # image with yt-dlp + ffmpeg + Deno only; embedded in the binary for --tools container
├── Dockerfile                    # tools image + fincast, for scripts/fincast-docker.sh (everything in a container)
├── scripts/fincast-docker.sh     # runs the CLI in that image, binds the host output folder to /out
├── scripts/smoke-test.sh         # the user's first test run: image build, tool update, fixture podcast + video (docs/testing.md); CI runs it too
├── .github/workflows/
│   ├── ci.yml                    # fmt, clippy, tests, wasm check, cargo-deny, action and container end to end
│   └── convert.yml               # workflow_dispatch / schedule: convert and upload artifact
├── fixtures/                     # RSS feeds, tiny audio files, recorded HTTP responses
└── docs/
```

### Core pipeline (in `fincast-core`)

```
Input URL ─► Resolve ─► Plan ─► Acquire ─► Transcode ─► Tag ─► Name ─► Sink
```

- `Resolver`: URL to `Plan` (collection metadata + ordered `Vec<Item>`; each item has a stable id,
  title, author, published date, duration, source media URL or backend handle, `DrmStatus`).
- `Acquirer`: item to a byte stream (native HTTP, or yt-dlp backend).
- `Transcoder`: bytes to MP3 matching an `AudioProfile`; **skips re-encoding** if the input is
  already an MP3 that satisfies the profile (most podcast enclosures), then only retags.
- `Tagger`: writes ID3 (see section 5).
- `Namer`: deterministic, ordered, filesystem-safe names (see section 5).
- `Sink`: where files go. Implementations: local directory (CLI), mounted SWIM PRO drive (CLI
  `sync`), browser download or File System Access directory (extension), artifact dir (Action).

Model each stage as a trait. Native code and yt-dlp are both **backends** chosen by a `Router`:
`--backend auto|native|ytdlp`. `auto` tries native for sources marked stable, and falls back to
yt-dlp on `Unsupported` or recoverable errors, logging which backend served each item.

Use `async` traits with runtime-agnostic types. HTTP via `reqwest` (works on native and on
wasm32 through `fetch`). Errors: `thiserror` in libraries, `anyhow` only in binaries. No
`unwrap()`/`expect()` in library code. Logging via `tracing`.

## 4. Browser extension constraints (design around them)

A browser extension **cannot run `yt-dlp`, `ffmpeg`, or any process**, and WASM cannot either.
So the extension has three modes, picked automatically per URL:

1. **In-browser (pure WASM)**: for podcasts. Resolve the RSS feed, download the enclosure with
   extension host permissions (MV3 extension contexts with `host_permissions` are not subject to
   page CORS), retag in WASM, and save via `chrome.downloads` or, on Chromium, write straight to
   the user-picked `SWIM PRO` folder with the File System Access API from an extension page.
2. **Native messaging**: the extension sends the request to the locally installed CLI
   (`fincast --native-messaging`), which has full yt-dlp/ffmpeg power and writes to disk or the
   device. Provide host manifests for Chrome and Firefox and an installer command
   (`fincast install-native-host`).
3. **Remote (GitHub Action)**: the extension calls `workflow_dispatch` on the user's own repo with
   a fine-grained PAT (scope: that repo, Actions write) stored in `chrome.storage.local`, then
   polls the run and links to the artifact. Warn in the UI that the token is stored locally.

Keep the WASM bundle small (`wasm-opt -Oz`, no heavy codecs unless needed). Service workers in
MV3 get terminated when idle, so long jobs run in an offscreen document or an extension page.
Support Chrome first, Firefox second (it supports MV3 with differences; test both).

## 5. Output profile for OpenSwim Pro

Facts (from Shokz's OpenSwim Pro MP3 storage guide): MP3 mode plays MP3, AAC, M4A, FLAC, WAV,
APE, WMA; 32 GB; files are dragged onto a USB drive; **playback order does not reliably follow
filename order**; folders are supported and Volume +/- held ~2 s skips between folders.

We standardize on MP3 for maximum compatibility and predictable size.

| Profile | Use | Settings |
|---|---|---|
| `speech` (default for podcasts, LinkedIn) | spoken word | MP3 CBR 64 kbps **mono**, 44.1 kHz (or 22.05 kHz option for max storage) |
| `music` (default for YouTube music playlists) | music | MP3 CBR 160 kbps stereo, 44.1 kHz (192 option) |
| `source` | already MP3 | no re-encode, retag only |

- CBR is preferred over VBR for reliable seeking and duration display on small players.
- Optional `--normalize`: loudness normalization (EBU R128, target about -16 LUFS for speech) so
  episodes play at similar volume underwater.
- Optional `--split <minutes>`: split long episodes into chunks (e.g. 15 min), since resuming
  inside a 2-hour file on a buttons-only device is painful. Chunks are named `… (part 03 of 08)`.
- **ID3v2.3** (better small-device compatibility than v2.4), UTF-16 text frames: `TIT2` title,
  `TPE1` artist/author, `TALB` show or playlist name, `TRCK` n/total, `TDRC`/`TYER` date,
  `COMM` source URL. Cover art off by default (saves space, the device has no screen); `--cover` enables
  a small (≤ 300 px JPEG) `APIC`.
- **Naming**: one folder per collection, `NN Collection Name/`, files `NNN - Title.mp3`,
  zero-padded to the collection size, ASCII-transliterated, stripped of `<>:"/\|?*`, trimmed
  to ≤ 80 chars, no trailing dots or spaces (FAT32/exFAT safe).
- **Ordering**: podcasts default to oldest-first (`--order newest` available); playlists keep
  playlist order.
- **Device order is arrival order, not name order**: Shokz only says that file names do not
  decide it. Other tools for the device say it plays in the order files arrived, read from their
  timestamps; FAT players in general follow directory entry order. So `fincast sync --to <mount>`
  writes files **one at a time in sorted order**, stamps each with a later modification time, and
  never creates anything behind a gap (section 12). Treat this as likely, not guaranteed, and
  verify on a real device.
- Keep a manifest (`.fincast.json`) in each output folder with item ids, so re-runs are
  incremental and only fetch new episodes.

## 6. Sources: how each one works and its limits

### Podcasts: Apple Podcasts
- Parse the show id from `podcasts.apple.com/.../id<digits>` (and `?i=<episode id>`).
- Look up the public feed URL with the iTunes Lookup API (`itunes.apple.com/lookup?id=...`, field
  `feedUrl`), then parse RSS with `feed-rs` or `rss`. Download `<enclosure>` URLs.
- **Apple Podcasts Subscriptions** (paid, Apple-hosted) episodes are not in public feeds. Report
  them as unsupported.

### Podcasts: Spotify
- Spotify does not expose RSS or downloadable audio. Spotify's audio is DRM-protected and **must
  not** be downloaded from Spotify.
- Instead: read the show/episode title and publisher (from the page's Open Graph metadata or the
  Spotify Web API with the user's own client credentials), then find the **same show's public RSS feed**
  via the iTunes Search API or the Podcast Index API, matching on title + publisher, and
  episodes on title + date ± 1 day + duration ± 2%. Show the match and its confidence; ask for
  confirmation in interactive mode when confidence is low.
- **Spotify exclusives / Spotify Originals / video-only shows** have no public feed. Fail
  clearly: "This show is exclusive to Spotify and protected; it can't be converted."

### YouTube (video or playlist audio)
- Phase 1: `yt-dlp -f bestaudio --extract-audio --audio-format mp3` (or download `bestaudio` and
  transcode ourselves so the profile logic stays ours). Use `--flat-playlist -J` for planning.
- Pin and self-update yt-dlp (`fincast doctor` shows versions; `fincast update-ytdlp`). YouTube
  breaks extractors often; yt-dlp updates fast, our native code will not.
- Native phase: evaluate maintained crates (e.g. `rustypipe`, `rusty_ytdl`) before writing our
  own; check recent commit activity and open issues at the time. Prefer the AAC `m4a` audio format
  (itag 140) so the native decoder can handle it. Expect ongoing breakage (signature/`n`-parameter
  changes, PO tokens), so keep yt-dlp fallback forever.
- Members-only, paid, age-gated or DRM content: unsupported unless the user's own cookies grant
  normal access, or the user records it while it plays for their signed-in account
  (`fincast record`); never bypass. DRM content is refused for recording as well.
- GitHub-hosted runner IPs are often met with "Sign in to confirm you're not a bot". Document that
  YouTube jobs in Actions may need the user's cookies as a secret, or a self-hosted runner, and
  that podcast jobs do not.

### LinkedIn video
- Phase 1: yt-dlp's LinkedIn extractors: posts, and event replays (`linkedin.com/events/<id>`,
  which need the `li_at` cookie, so `fincast login linkedin` first). Premium replays only work
  with an account that has Premium; that is normal access, not a bypass. `source::classify`
  rewrites every event link to `https://www.linkedin.com/events/<id>/comments/`: the event's
  front page has no player data and yt-dlp fails on it with "Unable to extract video player
  data" (seen on a Premium replay, December 2026; the `/comments/` form then worked).
- Native phase: for **public** posts, parse the post page for the video source (progressive MP4
  or HLS manifest), download, extract the AAC audio track, transcode. Many posts need login;
  support opt-in user cookies (`--cookies <file>`), never credentials.
- Title fallback: post author + first line of the post text + date.
- Recording (`fincast record`, macOS) is the route that involves no cookies; see section 12 and
  `docs/record.md`.

## 7. Audio implementation notes

- Phase 1 uses `ffmpeg` (yt-dlp needs it for extraction anyway). `fincast doctor` checks for both.
- Native decode: `symphonia` (MP3, AAC, FLAC, WAV, OGG Vorbis, MP4/MKV containers). It has no
  Opus decoder in its core set, so prefer AAC sources or add an Opus decoder deliberately.
- Resampling and downmix: `rubato`.
- MP3 encode options to evaluate (verify maintenance, licensing, wasm32 support before adopting):
  `mp3lame-encoder` (LAME bindings, best quality, C dependency, hard on wasm32-unknown-unknown),
  `shine-rs` (pure-Rust port of shine, LGPL, lower quality but fine at speech bitrates). A pure-Rust
  encoder is what makes in-browser transcoding possible; until then the extension only does
  "retag" for already-MP3 podcasts and hands transcoding to the CLI/Action.
- Tags: `id3` crate. Write v2.3 explicitly.
- Track licenses with `cargo-deny`; LGPL/GPL components (LAME, some ffmpeg builds, shine) affect
  how binaries may be distributed. Flag any new copyleft dependency in the PR description.

## 8. CLI surface

```
fincast plan <URL>...            # dry run: print the resolved plan as a table or --json
fincast convert <URL>... [-o DIR] [--profile speech|music|source] [--backend auto|native|ytdlp|record]
                          [--order oldest|newest] [--limit N] [--since DATE]
                          [--split MIN] [--normalize] [--cover] [--cookies FILE]
fincast record <URL>... [--title TITLE] [--silence SECONDS] [--max-minutes MIN] [--listen]
                          [--browser NAME|PATH] [--keep-profile]    # = convert --backend record
fincast sync --from DIR --to "/Volumes/SWIM PRO"   # make the device match DIR, in play order
fincast list [FOLDER] [-o DIR] [--to DEVICE]       # the output folder in play order, device status
fincast move WHAT POSITION                         # reorder a folder or FOLDER/FILE, renumbering
fincast rename FOLDER NAME                         # new folder name, number kept
fincast remove WHAT... [--yes]                     # delete folders or files from the output folder
fincast doctor [--record-test]   # versions of yt-dlp/ffmpeg, device detection, config, recording
fincast install-native-host      # register the extension's native messaging host
fincast --native-messaging       # stdio JSON protocol used by the extension
```

Also: `fincast login <youtube|linkedin> [--browser NAME|PATH] [--record]`,
`fincast logout [SITE] [--recording]`,
`--no-login`, `fincast update-ytdlp`, `convert --from-file FILE`, `--collection NAME`, `--force`, and
`sync --dry-run` / `--rebuild`. `--cover`, `install-native-host` and `--native-messaging` are not
implemented yet (the tagger supports covers; the other two arrive with the extension in phase 3).

Global `--tools host|container` (also `FINCAST_TOOLS`, config key `tools`) chooses where yt-dlp,
ffmpeg and Deno run; see section 12. `fincast doctor` also reports the JavaScript runtime (Deno)
that yt-dlp needs for YouTube; a missing one is a warning. `FINCAST_OUTPUT` sets the default
output directory.

Config file `config.toml` at the platform config dir (resolved by hand; the `directories` crate
pulls in an MPL-2.0 dependency) for default profile, output dir and tool paths. Progress via `indicatif`; non-TTY output is plain lines suitable for Actions logs.
Exit codes: 0 ok, 2 partial success (some items failed), 3 unsupported/DRM, 1 other error.

## 9. GitHub Action

Ship a composite `action.yml` plus an example `convert.yml`:

```yaml
name: Convert to MP3
on:
  workflow_dispatch:
    inputs:
      urls:    { description: "Space-separated URLs", required: true }
      profile: { description: "speech | music | source", default: "speech" }
  schedule:
    - cron: "0 5 * * *"          # optional: daily pull of saved podcast feeds
jobs:
  convert:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - uses: dtolnay/rust-toolchain@stable
      - uses: Swatinem/rust-cache@v2
      - run: |
          sudo apt-get update && sudo apt-get install -y ffmpeg
          pipx install yt-dlp
      - run: cargo run --release -p fincast-cli -- convert $URLS --profile "$PROFILE" -o out
        env:
          URLS: ${{ inputs.urls }}
          PROFILE: ${{ inputs.profile || 'speech' }}
          FINCAST_COOKIES: ${{ secrets.FINCAST_COOKIES }}   # optional, never echoed
      - uses: actions/upload-artifact@v4
        with:
          name: fincast-mp3-${{ github.run_id }}
          path: out/
          retention-days: 7
```

- Check action major versions are current when writing this; don't trust the snippet blindly.
- Pass inputs to `run:` through `env:` variables, never inline `${{ }}`, to avoid shell injection.
  Scheduled runs have no inputs: read saved feeds from a `feeds.txt` in the repo instead.
- Prefer installing a released `fincast` binary over compiling on every run once releases exist.
- Recommend a **private** repo; artifacts in public repos are downloadable by anyone signed in.
- Artifacts download as a zip; keep folder structure inside so it unzips straight onto the device.

## 10. Testing

- **Unit**: naming, sanitizing, ordering, ID3 writing, profile selection, Spotify-to-RSS matching
  scores, URL parsing for every supported URL shape (table-driven tests).
- **Fixtures**: real-world RSS feeds (trimmed), iTunes lookup JSON, yt-dlp `-J` output, LinkedIn
  page snippets, and 1 to 3 second audio files in each input format.
- **HTTP mocking**: `wiremock` (native). No network in `cargo test`.
- **Audio validation**: decode our output with `symphonia` and assert sample rate, channels,
  duration ± 1 s, and bitrate; read tags back with `id3`.
- **Backend parity**: for the same fixture, native and yt-dlp backends produce equal plans
  (titles, order, count). Runs as an ignored test with `--features live-tests`, scheduled weekly in
  CI so breakage on platforms is caught early.
- **WASM**: `wasm-bindgen-test` for core and retag paths in headless Chrome and Firefox.
- **Extension**: Playwright smoke test that loads the unpacked extension and converts a fixture feed.
- **Recording**: the Swift helper cannot run in CI or the sandbox. Everything around it is
  tested with a stand-in helper that replays a prepared stream in the real protocol
  (`FINCAST_AUDIOTAP`) and a stand-in browser (`crates/fincast-cli/tests/record.rs`); the Swift
  file is type-checked on Linux against stand-in declarations (`docs/record.md`), and
  `cargo test` on macOS fails if it does not compile there.
- **CI gates**: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, tests on
  Linux/macOS/Windows, wasm32 check, `cargo-deny check`.

## 11. Phased roadmap

Each phase ends with a working, released tool. Do not start a phase before the previous one's
exit criteria pass.

| Phase | Scope | Exit criteria |
|---|---|---|
| 0. Skeleton | Workspace, traits, CI, `doctor`, naming + tagging with tests | CI green incl. wasm check |
| 1. yt-dlp wrapper | `plan`/`convert` for all sources through yt-dlp + ffmpeg; profiles; manifest; `sync`; Action | A YouTube playlist, an Apple podcast and a LinkedIn post end up on the device in the right order |
| 2. Native podcasts | Apple lookup, RSS, Spotify-to-RSS matching, direct enclosure download, retag-only path | Podcasts need no yt-dlp; DRM/exclusive shows fail with a clear message |
| 3. Extension v1 | MV3 extension: podcasts fully in WASM; other sources via native messaging or Action dispatch | Click on a podcast page saves tagged MP3s; YouTube page triggers CLI or Action |
| 4. Native audio | symphonia decode + chosen encoder + normalize/split; ffmpeg optional | Podcast and AAC inputs transcode with no external binaries |
| 5. Native YouTube | Native resolver/downloader with yt-dlp fallback in `auto` | Parity tests pass for sample playlists; fallback is logged |
| 6. Native LinkedIn | Public post resolver, cookie opt-in | Parity with yt-dlp on fixtures |
| 7. Polish | In-browser transcoding if a pure-Rust encoder is good enough; write to SWIM PRO from the extension | Extension works end to end without the CLI for podcasts |

## 12. Status and decisions so far

Phases 0 and 1 are implemented (first version, December 2026). Decisions taken along the way:

- **Apple Podcasts shows** go through the iTunes Lookup API to the public RSS feed already in
  phase 1 (`fincast-sources::apple`), because yt-dlp only handles single Apple episodes. The feed
  itself is still read by yt-dlp's generic extractor until phase 2.
- **Spotify links are refused** with exit code 3 and advice to use the Apple or RSS link.
  Spotify-to-RSS matching is phase 2.
- **YouTube defaults to the `music` profile** (talks and music cannot be told apart); podcasts,
  feeds and LinkedIn default to `speech`.
- **`--limit N`** keeps the most recent N items of a feed or channel and the first N of a playlist.
- **A `watch?v=…&list=…` link means the single video**; `/playlist?list=…` means the playlist; a
  bare channel link means its `/videos` tab.
- **The manifest is the source of truth for incremental runs**: an item listed in `.fincast.json`
  is not fetched again even if its file was deleted (`--force` overrides).
- **The output folder is the one place to arrange things; `sync` mirrors it** (asked for by
  the maintainer, December 2026: a friendly way to manage the output that respects how the device orders
  files). `fincast-cli::library` has `list`, `move`, `rename`, `remove`; `WHAT` is `FOLDER` or
  `FOLDER/FILE`, each a position from `fincast list`, a name, part of a name, or a path. `move`
  renumbers names (`NN `, `NNN - `) and keeps parts of a split item together; file moves and
  removals update the manifest, where a removed item stays listed with `index` 0 and no files so
  it is not fetched again. Anything a file manager does to the folder is equally valid.
- **`sync` rules** (`fincast-cli::sync`):
  - It keeps `.fincast-sync.json` in the device's top folder: the folders and files it copied,
    in creation order, with `null` where one has left, plus the output folder it came from and
    an `interrupted` flag that is set while a sync runs.
  - It deletes only files listed there (name and size must match what is on the device). Names
    from the record are validated before they are joined onto a path. Other files are never
    removed, except same-named ones with `--rebuild`.
  - `reconcile` decides per directory: keep the longest run that is already in play order;
    entries that are no longer wanted leave a gap; as soon as something has to be created, cut
    at the first gap or out-of-order entry, remove everything from there on and create the rest
    in order. Removals run before creations.
  - Every copied file gets a modification time later than the previous one (2 s steps, the FAT
    resolution) and later than everything that stays; new folders get a time in the same
    sequence, folders that only gain files keep theirs.
  - A different output folder than last time is refused if it would remove files (`--rebuild`
    overrides). An `interrupted` record makes the next run start over. `--rebuild` starts over.
  - Unrecorded files that match a wanted file by name and size are taken over as already there.
  - Manifests and other hidden files are never copied to the device.
  - Not tried: reordering by renaming on the device instead of copying again. It would be
    faster but depends on how each FAT driver reuses directory entries.
- **The Action builds from source** and caches the binary until releases exist.
- **Third-party executables live in a container; fincast runs on the host** (decided by the maintainer,
  December 2026, instead of a `fincast setup` command that downloads tools onto the host).
  With `--tools container`, `fincast-cli::container::Engine` turns every tool call into
  `docker run --rm --init --cap-drop=ALL --security-opt=no-new-privileges --user <owner>
  --mount <scratch>=<scratch> IMAGE tool ...` through the
  `with_launcher` hooks on `YtDlp` and `Ffmpeg`. Rules to keep:
  - The session's scratch directory is the only mount, under the same path on both sides. Files
    are exchanged through it, not through pipes (ffmpeg needs seekable input, `--split` writes
    several files). Output folder, device and the user's cookies file are never mounted; cookies
    are copied into the scratch directory (mode 0600).
  - ffmpeg and ffprobe run with `--network none`; only yt-dlp gets the network.
  - The image (`fincast-tools:local`) comes from `crates/fincast-cli/tools.Dockerfile`, which is
    embedded in the binary and needs no build context. It is built on first use; `update-ytdlp`
    rebuilds it with `--pull` and a new `YTDLP_REFRESH`. Contents: ffmpeg (Ubuntu package),
    yt-dlp (`pip install "yt-dlp[default]"`), Deno (pinned release, SHA-256 checked).
  - The image is built on the user's machine and never published, because it contains GPL
    ffmpeg (`docs/licensing.md`).
  - `host` stays the default mode (the Action and existing setups use it). Not on Windows yet.
  - One container per tool call is simple but costs start-up time; a long-lived container with
    `exec` is the optimisation to consider if that hurts.
  - `scripts/fincast-docker.sh` + the root `Dockerfile` are the secondary route (fincast inside
    the container too, for hosts without Rust). Keep the script working under macOS's bash 3.2.
- **Cookies come from a fresh login, never from the user's everyday browser** (decided by the maintainer,
  December 2026: the user's existing sessions must not be available to any third-party executable).
  `fincast login <site>` (`fincast-cli::login`) starts the user's installed browser on a new,
  empty, temporary profile inside fincast's `logins/` folder, waits for Enter, saves that
  session's cookies as `logins/<site>.cookies.txt` (mode 0600) and deletes the profile. Rules:
  - Never read a profile the user browses with, and never use yt-dlp's `--cookies-from-browser`.
  - Do not assume a browser: Firefox is tried first, then Chrome, Chromium, Brave, Edge;
    `--browser` or config `browser` chooses. Firefox family: read a copy of the profile's
    `cookies.sqlite` (rusqlite, bundled SQLite), nothing attached to the browser. Chromium
    family: `--remote-debugging-pipe` and `Storage.getCookies`, used only after the user
    confirms (the cookie database is encrypted; no network port is opened).
  - No embedded login window and no disguising of the browser: Google refuses those, and
    working around that would break the no-evasion rule. If a site refuses the login, say so
    and point to `--cookies FILE`.
  - Keep only the site's own cookie domains (YouTube: `youtube.com`, not `google.com`), and a
    login counts only when a marker cookie is present.
  - A saved login is passed to yt-dlp only for links to that site's hosts
    (`YtDlp::with_site_cookies`); explicit `--cookies` wins; `--no-login` skips logins. Making
    the login is the user's opt-in.
  - Never hand-build a site's sign-in link. For YouTube open the home page and let the user
    press YouTube's own "Sign in" button: a hand-built Google `ServiceLogin` link made YouTube
    answer "Invalid url forwarding parameter" (December 2026). `--start-url` overrides
    the page, and `fincast login` prints the page it opens.
  - Not verified with real accounts yet (sandbox cannot reach the sites): see the checklist in
    `docs/login.md`. Unix only for now.
- **Recording is a third backend, next to native and yt-dlp** (decided by the maintainer, December 2026: keep
  the yt-dlp download path for YouTube and LinkedIn, and add a way that cannot affect the user's account;
  real time is fine for an hour or two of audio a week). `fincast record URL` (or
  `--backend record`) plays the page in a browser and records that browser's sound; transcode,
  tag, name, sink, manifest, list, move and sync are unchanged. Rules:
  - Never automatic. `BackendChoice::Auto` does not admit `BackendKind::Record`; a sign-in or
    bot-check error on the download path is final and only mentions that recording exists.
  - No cookies on this path: `--cookies` is refused, saved cookie logins are not loaded, and the
    title is read by a yt-dlp without cookies (or not at all with `--title`, or made up from the
    link when the page needs a sign-in).
  - Nothing drives the browser: its own instance, no debugging pipe, no automation flags, no
    extension, no clicks. The only setting is the browser's own autoplay preference.
  - **No signed-in profile stays on disk by default** (decided by the maintainer, December 2026: "sign in
    for every session"). Each run gets one new, empty profile
    (`recording/session-profile-*`, mode 0700) for all its links; the user signs in inside the
    window, and the profile is deleted when the run ends. Leftovers of an interrupted run are
    deleted by the next run and by `logout --recording`. Keeping a profile is opt-in:
    `fincast login SITE --record` signs in to `recording/profiles/<browser>/` (copying nothing
    out) and `record --keep-profile` plays there; `fincast logout --recording` (and plain
    `fincast logout`) deletes it. Do not make the kept profile the default again.
  - Only YouTube and LinkedIn links. Podcasts have feeds; Spotify and anything yt-dlp reports as
    DRM stay refused.
  - The sound comes from Core Audio process taps (macOS 14.2+, "System Audio Recording Only"
    permission, attributed to the terminal app), not ScreenCaptureKit and not anything inside the
    page. The Core Audio calls live in a small Swift program
    (`crates/fincast-capture/helper/audiotap.swift`) because the workspace forbids `unsafe` Rust;
    `build.rs` compiles it with `swiftc` on macOS (a failure is a warning and `fincast record`
    then explains itself), the binary carries it and unpacks it on first use, and it speaks a
    framed protocol on stdout (`fincast-capture::protocol`). It taps the processes started by the
    browser fincast launched, never by name, so the everyday browser is not recorded. It mutes
    what it records unless `--listen`.
  - A recording starts just before the first sound and ends at the video's known length plus
    five seconds, after `--silence` seconds of silence (default 30), when the browser quits, or
    at `--max-minutes`. The WAV lives in the scratch folder, so ffmpeg in the tools container
    can read it.
  - Recording runs on the user's Mac only: not in the GitHub Action, not in the all-in-one
    container.
  - **Not run on macOS yet** (2026-12-14): the helper is checked for syntax and types only. The
    list of what to try is in `docs/record.md`; update this entry when it has been run on a Mac.
- **Security rules added by the audit before the repository went public** (0.2.2). Keep them:
  - Nothing personal in the repository: examples, tests and fixtures use invented links, ids and
    titles, never ones a real person converted. No names, accounts or local paths in files or
    commit messages.
  - A browser profile that held a sign-in never stays behind: `fincast login` and `fincast logout`
    delete `logins/browser-profile-*` left by an interrupted login, as `record` does for
    `recording/session-profile-*`.
  - Scratch directories that can hold cookies are owner-only (`context::private_temp_dir`).
  - `FINCAST_COOKIES` (cookies.txt content) is removed from the environment of every program
    fincast starts for a conversion (yt-dlp, ffmpeg, ffprobe, browsers); yt-dlp gets a file.
  - A saved login is offered (and, in container mode, copied into the scratch directory) only
    when the run has links for that login's site.
  - A name read from a file (`.fincast.json`, `.fincast-sync.json`) passes `sync::safe_name`
    before it is joined onto a path. A page handed to a browser is an http(s) address.
  - Workflows pin actions to commits, check out without keeping the token, and
    `convert.yml` refuses to run in a public repository unless the repository variable
    `FINCAST_ALLOW_PUBLIC` is `true` (run logs and artifacts there are public).
- **No `.claude/` folder** (0.2.3). The agent definition that used to sit in `.claude/agents/`
  was removed: the project is not developed with Claude Code on a local machine. This file is
  the only assistant spec; do not add the folder back.
- **yt-dlp needs a JavaScript runtime for YouTube.** fincast relies on yt-dlp finding Deno on
  PATH; the image and the Action install it, and `doctor` reports it.
- Fixtures under `fixtures/ytdlp/` for YouTube, LinkedIn and Apple episodes are hand-written;
  only the RSS one is recorded from a real yt-dlp. Replace them with recordings when possible.

## 13. How to work in this repo

- Read this file first on every task. If a request conflicts with section 2, explain why and
  offer the closest allowed alternative.
- Work in small, reviewable PRs: one feature or backend per PR, with tests in the same PR.
- Before adding a dependency, check it is maintained, its license, and whether it builds for
  wasm32 (if used by core). State this in the PR.
- Platform behaviour changes often. Before implementing or fixing a platform resolver, look up
  the current state (yt-dlp issue tracker, crate changelogs, API docs) instead of relying on memory.
- When unsure about device behaviour (ordering, tag support), say so and add an item to
  `docs/device-notes.md` for the user to verify on real hardware.
- Update this file when an architectural decision changes.
- Every archive handed to the user gets a new version: bump `version` in the workspace
  `Cargo.toml` and name the file `fincast-<version>-source.tar.gz`. Archives with the same name
  cannot be told apart once downloaded; `fincast --version` is how the user checks which build
  runs.
