# Trying fincast out

## One command

With Docker running and fincast installed (`cargo install --path crates/fincast-cli`):

```
bash scripts/smoke-test.sh
```

It uses the tools-in-a-container setup ([Keeping the tools in a container](container.md)), needs
no account and downloads no real content: the "podcast" it converts is served
from your own machine out of `fixtures/`. Each check ends in `PASS`, `FAIL` or
`SKIP`, with a summary at the end.

| Step | What it proves |
|---|---|
| 1. fincast | The binary on your PATH runs, and which version it is. |
| 2. Tools image | The image with yt-dlp, ffmpeg and Deno builds on your machine, and all four programs answer from inside it. |
| 3. Tool update | `fincast update-ytdlp` rebuilds the image with the newest yt-dlp and reports its version. |
| 4. Test podcast | yt-dlp (in the container) downloads three episodes and ffmpeg (in the container, without network) encodes them; the files are named and numbered oldest first; the first one really is MP3, 64 kbps, mono, 44.1 kHz with tags; a second run converts nothing; and a **video** file comes out as an MP3 with no picture left. |
| 5. Copy in play order | `fincast sync` copies the folder one file at a time (into a folder, not onto the headphones), and `fincast list` then reports the two as equal. |

Options:

```
bash scripts/smoke-test.sh --fresh          # delete the image first: test a build from nothing
bash scripts/smoke-test.sh --skip-update    # leave step 3 out (it needs the internet)
```

The first run, or a `--fresh` one, takes a few minutes for the image. A run
with the image in place takes well under a minute, plus the update step.

## With real links

The development sandbox cannot reach YouTube, LinkedIn or Apple, so these
were never run before release. Pass links and the script converts one item of
each after the other checks, keeping the MP3s in `./fincast-smoke-out`:

```
bash scripts/smoke-test.sh "https://www.youtube.com/watch?v=..." \
                           "https://podcasts.apple.com/.../id1234567890"
```

Things worth trying, one at a time:

- a public YouTube video, then a playlist link;
- an Apple Podcasts show link (fincast looks up its public RSS feed);
- a podcast RSS feed URL;
- a public LinkedIn post with a video;
- a Spotify link, which must be refused with an explanation (exit code 3).

If YouTube answers that it wants a sign-in, that is YouTube, not a bug:
see [A separate login for fincast](login.md).

## Recording (on the Mac)

`fincast record` plays a video in a browser and records it instead of
downloading it ([Recording instead of downloading](record.md)). None of the part that talks to macOS
has been run yet, so these are worth doing in order, stopping at the first one
that goes wrong:

```
fincast doctor
```

Look for `[ok]    recording: ready on macOS ...`. If it says the recorder
could not be built, that line is the thing to report.

```
fincast doctor --record-test
```

A test tone plays for five seconds, silently. macOS should ask once whether
your terminal app may record the computer's sound. Expect
`[ok]    recording test: ... seconds of the tone were recorded`.

```
fincast --tools container record "https://www.linkedin.com/events/<id>/" --title "A title" --collection "Test"
```

A browser window opens on a new, empty profile: sign in there when the page
asks. Things to notice: whether the site brings you back to the video after
the sign-in; whether the video starts by itself or needs one click on
play; whether you hear it (you should not); whether playing something in
another program at the same time ends up in the MP3 (it should not); and
whether the MP3 starts and ends where the video does.

## When something fails

- **Step 1**: `which fincast` and `fincast --version` show which binary runs.
- **Step 2**: the build output is printed. The usual causes are Docker not
  running, no internet, or (on a Mac) Docker Desktop not being allowed to share
  the temporary folder (Settings → Resources → File sharing: `/var/folders`
  and `/private` are there by default).
- **Step 3**: needs the internet; a failed update leaves the old image working.
- **Step 4**: if the download fails, the container cannot reach the test
  podcast on your machine. Set `FINCAST_SMOKE_PORT` to another port if 8765 is
  taken. If only the audio check fails, please send the printed `ffprobe` lines.

Send the whole output when reporting a failure; it contains no secrets.

## After that

- The headphones themselves: [Device notes](device-notes.md) lists what to
  check on the real device (play order above all).
- The separate login: [A separate login for fincast](login.md) has its own short checklist.
- Recording: [Recording instead of downloading](record.md) lists what is still untried on a Mac.
- For developers: `cargo test --workspace` runs the offline test suite, and
  `FINCAST_REQUIRE_FFMPEG=1` makes missing ffmpeg a failure instead of a skip.
