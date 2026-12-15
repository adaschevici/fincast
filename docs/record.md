# Recording instead of downloading

`fincast record` is a second way to get a YouTube or LinkedIn video onto the
headphones. Instead of downloading the video with yt-dlp and your account's
cookies, it **plays the video in a browser and records what that browser
sends to the speakers**, in real time. From the recording on, everything is
the same as for a download: MP3, tags, numbered names, the output folder,
`fincast list`, `move` and `sync`.

```
fincast record "https://www.linkedin.com/events/7100000000000000001/" --title "Opening session, part 1 of 4" --collection "Design Talks"
```

Downloading with yt-dlp stays exactly as it was (`fincast convert`,
`fincast login` without `--record`). Recording is never chosen for you: you
ask for it with `fincast record`, or `fincast convert --backend record`.

> **Status: prototype (0.2.5).** Everything except the part that talks to
> macOS's sound system is tested. That part, the small recorder program, was
> written against Apple's documentation and two open-source programs that do
> the same thing, and checked for syntax and types, but it has **not been run
> on a Mac yet**. [What still has to be tried on a Mac](#what-still-has-to-be-tried-on-a-mac)
> lists what that leaves open.

## Why record

A download with a signed-in account is something a site can recognise:
requests that do not come from a browser, carrying your session. YouTube
documents account restrictions for it. A recording has none of that. The site
sees a browser playing a video for a signed-in person, because that is what
happens.

What fincast does and does not do while recording:

- It starts the browser as its own program, on a new, empty profile made for
  this run and deleted when the run ends. The browser you use every day, and
  its profile, are not touched and can stay open.
- It does **not** attach anything to that browser: no debugging connection, no
  automation, no extension, nothing typed or clicked in the page. It sets
  two of the browser's own settings, for that browser instance only: videos
  may start with sound, and a window that is covered or on another desktop
  still counts as visible (see [Out of sight](#out-of-sight)).
- It does **not** read or copy cookies. No cookie file exists for yt-dlp to
  use; with `--title`, fincast itself sends nothing to the site at all.
- It records with a macOS facility for exactly this (a "process tap"), which
  hands over a copy of one program's sound. The page cannot see that.

**What this does not change:** YouTube's and LinkedIn's terms restrict copying
their content however it is done. As far as is known a site cannot tell a
recording from someone watching, so the practical risk to an account is the
risk of watching the video. Whether keeping a personal copy is acceptable is
still your decision, as with downloading. fincast does not record
copy-protected (DRM) content: Spotify links and videos that yt-dlp reports as
protected are refused for recording too.

## What you need

- A Mac with **macOS 14.2 or later**.
- Apple's command line tools, which you already have if `cargo` builds
  fincast. They contain the Swift compiler that builds the recorder. If the
  build prints `the recorder for fincast record was not built`, run
  `xcode-select --install` and build again.
- Firefox, Chrome, Chromium, Brave or Edge. Firefox is tried first; `--browser`
  or `browser` in the config file chooses another.
- Permission to record sound, which macOS asks for once (below).

Recording does not work in the GitHub Action or in the all-in-one container:
there is no browser window and no sound system there. ffmpeg can still run in
the tools container (`--tools container`): the recording is made on the Mac
and only the temporary sound file is handed to the container.

## First time

```
fincast doctor
```

should show `[ok]    recording: ready on macOS ...`. Then:

```
fincast doctor --record-test
```

plays a five second test tone with macOS's own player and tries to record it.
You should **not** hear the tone: what fincast records is silent on the
speakers. The first time, macOS asks whether your terminal app may record the
computer's sound. If no question appears and the test hears nothing, allow it
by hand: System Settings > Privacy & Security > Screen & System Audio
Recording, and under **System Audio Recording Only** add or switch on the
terminal app you run fincast from. Quit and reopen the terminal, then run the
test again. (The permission belongs to the terminal app because fincast is
started by it. "System Audio Recording Only" does not let it see the screen.)

There is nothing to sign in to ahead of time. Every run of `fincast record`
starts in a new, empty browser profile, and you sign in inside the window
when the page asks. See [Signing in](#signing-in).

## Recording

```
fincast record URL [URL...] [--title TITLE] [--collection NAME] [-o DIR]
```

For each video, in turn:

1. The browser opens the page. For the first video of a run, sign in if the
   page asks. If the video does not start by itself, press play once. That one
   click may be needed for every video; fincast does not click for you.
2. fincast waits for the first sound (up to ten minutes, so there is time to
   sign in and press play), and records from just before it.
3. The recording ends when the video's length is reached (when fincast knows
   it), or after 30 seconds of silence, or when you close that browser
   window or quit that browser, whichever comes first. What was recorded up
   to then is kept; the silence at the end is cut off.
4. The browser is closed, the recording becomes an MP3 like any download, and
   the next link starts.

You do not have to watch. The recording browser's window can sit in the
background or on another desktop, and it is silent unless you pass `--listen`.
Keep working in your own browser; only the sound of fincast's browser is
recorded, not other programs, not notifications, not the microphone.

### Out of sight

Some players pause, or go silent, when their page is no longer visible.
LinkedIn's does. Browsers tell a page that it is hidden when its window is
minimised, when another tab is in front, and also when the window is fully
covered or on another desktop (Mission Control space). fincast starts its
browser so that the last two do not count as hidden:

- Firefox: the environment variable `MOZ_WINDOW_OCCLUSION=0`. Firefox reads
  it on macOS in current releases (seen in the source of 162; the ESR 140
  line does not have it). An older Firefox ignores it and behaves as before.
- Chrome, Chromium, Brave, Edge: the switch
  `--disable-backgrounding-occluded-windows`.

So the recording window can be covered or left on another desktop. Do not
minimise it and do not put another tab in front of the video: that is still
hidden, by any browser's rules.

A page can also watch whether its window has the keyboard focus. No browser
setting changes that, and fincast does nothing about it. If a video stops
whenever you click into another program even though the window is visible,
record it while you are away from the computer.

Which browser plays is yours to choose, per run or in the config file:

```
fincast record URL --browser chrome
```

```toml
browser = "chrome"
```

Known names are `firefox`, `chrome`, `chromium`, `brave` and `edge`; the path
of a browser program works too. Without a choice, Firefox is tried first.

It takes as long as the videos are. 90 minutes of talks take 90 minutes, plus
about a minute of conversion.

| Option | Meaning |
|---|---|
| `--title TITLE` | The title for the one link given. With it, fincast asks the site nothing before the page plays. Without it, yt-dlp reads the public page **without any cookies** to learn the title and length; when the page only shows itself to signed-in visitors, the title is made up from the link (for example "LinkedIn event 7100000000000000001") and a warning says so. |
| `--collection NAME` | The folder, as for `convert`. Without it a titled recording goes to "LinkedIn" or "YouTube". |
| `--silence SECONDS` | How much silence ends a recording (default 30). Raise it for talks with long quiet stretches. |
| `--max-minutes MIN` | Stop after this long at the latest (default 240). |
| `--listen` | Leave the video audible while it is recorded. |
| `--browser NAME\|PATH` | The browser to play in, as for `fincast login`. |
| `--keep-profile` | Play in a profile that fincast keeps on disk, signed in once with `fincast login SITE --record`, instead of a new one per run. See [Signing in](#signing-in). |

`--profile`, `--split`, `--normalize`, `--force` and `--from-file` work as for
`convert`. `--cookies` is refused: recording never uses cookies.

Several links, or a playlist link, are recorded one after the other without
anything from you, as far as the videos start by themselves.

## Signing in

**By default nothing signed-in stays on your disk.** Each run of
`fincast record` makes a new, empty browser profile, uses it for every link
of that run, and deletes it when the run ends. You sign in once per run,
inside the window, when the first page asks; the following links of the same
run are already signed in.

Two things follow from a new profile every time:

- To the site, each run is a sign-in from a browser it has not seen before.
  It may ask for a verification code or send a "new sign-in" notice each
  time, as it would for any new browser.
- The session you created still exists on the site's side after the profile
  is deleted, until it expires. End it in the account's security settings
  (devices / active sessions) if you want it gone at once.

A run that is stopped with Ctrl-C cannot delete its profile. The next
`fincast record`, and `fincast logout --recording`, delete what such a run
left behind.

**If you prefer to sign in once**, keep a profile:

```
fincast login linkedin --record
fincast record URL --keep-profile
```

`fincast login SITE --record` opens the site's login page in a profile that
fincast keeps; log in, press Enter in the terminal. Nothing is read from that
profile and no cookie file is written. `--keep-profile` then plays videos
there, signed in, until `fincast logout --recording` (or `fincast logout`)
deletes it.

## What it keeps on your disk

Everything is under fincast's configuration folder
(`~/Library/Application Support/fincast/` on macOS), readable by you only:

| Path | What | Removed by |
|---|---|---|
| `recording/session-profile-…/` | The browser profile of the run in progress. | fincast, when the run ends. |
| `recording/profiles/<browser>/` | Only with `--keep-profile` or `login --record`: the kept profile, including the logins made there. | `fincast logout --recording`, or `fincast logout` |
| `recording/fincast-audiotap` | The recorder program, unpacked from fincast itself. | Deleting it; it is unpacked again when needed. |

While a video is recorded, its sound is in a temporary WAV file in fincast's
scratch folder, about 10 MB per minute. It is deleted as soon as the MP3
exists.

## Limits

- **Real time only.** There is no faster way to record.
- **Everything that browser plays is recorded.** On YouTube without Premium
  that includes advertisements, and they also shift where the recording
  ends. For public YouTube videos the download path needs no account and is
  the better choice; recording is meant for content that needs you signed in.
- **A player that goes on to the next video.** When fincast knows the video's
  length it stops there. With `--title`, or on a sign-in page, it does not
  know the length: switch the player's "autoplay next" off, or close the
  window when the video ends.
- **A mix that YouTube makes for you is one recording.** A real playlist is
  recorded video by video, because fincast can read its list from the public
  page. A mix that YouTube puts together for your account has no public
  list, and fincast does not look into the page, so it cannot tell where one
  song ends: everything played lands in one file, until silence,
  `--max-minutes`, or the window is closed.
- **Silence ends a recording.** A video with more than `--silence` seconds of
  complete silence in the middle is cut there. fincast warns when a recording
  is much shorter than the video's known length.
- **The very beginning.** The recorder attaches when the browser first opens
  a sound output. A fraction of a second at the start of the first sound may
  be missing.
- **Stalls are recorded as they happen.** If the video stops to load, the
  pause is in the recording.
- **No copy-protected content**, as everywhere in fincast.

## When something goes wrong

| What you see | What to do |
|---|---|
| `recording: not in this build (its recorder could not be built: ...)` in `fincast doctor` | Install Apple's command line tools (`xcode-select --install`), then build fincast again. The text in brackets is the Swift compiler's first error; please report it if it is not about missing tools. |
| `recording: needs macOS 14.2 or later` | The macOS facility fincast records with does not exist on this version. Use the download path. |
| `no sound arrived within 10:00` | The video never started (press play; sign in), or macOS did not let fincast listen (run `fincast doctor --record-test`). |
| `macOS did not create the recording tap (error ...)` or a similar line naming a step | The recorder's call to macOS failed. Please report the whole line; the number says which rule was hit. |
| The video pauses or goes silent when its window is out of sight | See [Out of sight](#out-of-sight). With Firefox this needs a current release; `--browser chrome` is the other route. A pause longer than `--silence` seconds ends the recording, so raise `--silence` while you try. |
| The recording has a different video's sound in it | The player moved on. See "A player that goes on to the next video". |
| You hear the video although `--listen` was not given | Recording still works; only the muting did not. Please report it. |

`fincast -v record ...` also prints what the recorder reports while it runs.

## What still has to be tried on a Mac

None of this could be run where fincast is developed (no macOS there):

1. That the recorder program compiles with your Swift compiler.
2. That macOS asks for the permission, for which app, and that the test tone
   is recorded.
3. That only fincast's browser is recorded while other programs play sound.
4. That the recording browser is silent on the speakers, and audible with
   `--listen`.
5. That it records Firefox, whose sound comes from a child process of the one
   fincast starts.
6. Whether a LinkedIn replay starts by itself or needs the one click.
7. That closing the window, and the 30 seconds of silence, end the recording
   where expected.

`docs/testing.md` has the commands, in order.

## For developers

- `crates/fincast-capture` holds everything: `helper/audiotap.swift` (the
  recorder, the only macOS-specific code; Core Audio process taps,
  `AudioHardwareCreateProcessTap`), `build.rs` (compiles it with `swiftc`; a
  failure is a warning, never a broken build), and Rust modules for the
  message protocol, the WAV file, and the decision where a recording starts
  and ends. The recorder is carried inside the fincast binary and unpacked on
  first use.
- The recorder is a separate program because the workspace forbids `unsafe`
  Rust and the Core Audio calls need it. It follows the processes started by
  the browser (`ps`), taps the ones registered with the sound system, and
  writes framed messages to its standard output (`protocol.rs` documents
  them). It stops when its standard input closes or the browser quits.
- `fincast-cli/src/record.rs` is the backend: a `Resolver` (title from
  `--title`, or from yt-dlp without cookies) and an `Acquirer` (browser,
  recorder, WAV). The router admits it only for `--backend record`.
- `FINCAST_AUDIOTAP` names a program to use instead of the built-in recorder.
  The tests use it: a shell script replays a prepared stream, and another
  stands in for the browser (`crates/fincast-cli/tests/record.rs`).
- The Swift file can be type-checked on Linux against stand-ins for Apple's
  declarations:

  ```
  cd crates/fincast-capture/helper
  grep -v '^import AudioToolbox$\|^import CoreAudio$' audiotap.swift > /tmp/audiotap.swift
  cp linux-check/stubs.swift /tmp/stubs.swift
  docker run --rm --network none -v /tmp:/src:ro swift:6.0-jammy \
    swiftc -typecheck -swift-version 5 -parse-as-library /src/audiotap.swift /src/stubs.swift
  ```

  That catches language mistakes. It cannot tell whether the stand-ins match
  Apple's real declarations; the macOS job in CI compiles the real thing.
