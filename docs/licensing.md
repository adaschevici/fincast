# Licensing

fincast's own code is dual-licensed **MIT OR Apache-2.0**. To keep that true
for the binaries people download, nothing copyleft may be compiled into or
shipped with them.

## How that is enforced

- `deny.toml` lists the only licenses allowed in the dependency tree of the
  distributed crates (MIT, Apache-2.0, BSD-3-Clause, ISC, Zlib, Unicode-3.0,
  CDLA-Permissive-2.0). CI runs `cargo deny check` on every pull request.
- Any new dependency must be named in its pull request with its license,
  maintenance state and (for `fincast-core`) WebAssembly support.

Two dependencies bring code in other languages or licences into the `fincast`
binary; both are permissive: `rusqlite` (MIT) compiles **SQLite** itself
(public domain) into the binary, to read the cookie database of the temporary
Firefox profile in `fincast login`; `command-fds` (Apache-2.0) passes the
debugging pipe to Chromium-based browsers.

## External programs (not part of fincast)

fincast starts these as separate processes. They are installed by the user (or
by the GitHub Action onto the runner, or by the container build onto the
user's own machine) and are **not** distributed with fincast:

| Program | License | Note |
|---|---|---|
| yt-dlp | Unlicense (some bundled builds include GPL components) | Used for resolving and downloading. |
| ffmpeg / ffprobe | LGPL-2.1+ or GPL, depending on the build | Used for decoding and MP3 encoding. MP3 encoding uses the build's `libmp3lame` (LAME, LGPL). |
| Deno | MIT | JavaScript runtime yt-dlp uses for YouTube. fincast never calls it itself. |
| Firefox, Chrome and other browsers | various | `fincast login` starts the user's own installed browser on a temporary profile. |

Running a separate program does not make fincast a derived work of it, so
these do not affect fincast's license.

### The container image

The repository contains `crates/fincast-cli/tools.Dockerfile` (also embedded
in the fincast binary as text, for `--tools container`) and a `Dockerfile`
that adds fincast on top. Both are recipes: building them downloads Ubuntu's
ffmpeg packages (a **GPL** build), yt-dlp and its Python
dependencies from PyPI, and Deno from its GitHub releases, onto the machine
that runs the build. The fincast project **does not publish the resulting
image**, so it distributes none of these.

**Flag:** an image built from these recipes is a bundle that contains GPL
software. Whoever pushes such an image to a registry redistributes that
software and takes on its licences' obligations (for the GPL parts: offering
the corresponding source, keeping the licence texts). Decide this explicitly
and revisit this document before fincast ever publishes an image or an
installer that includes ffmpeg or yt-dlp.

## The macOS recorder

`crates/fincast-capture/helper/audiotap.swift` is part of fincast and under
the same license. It was written for fincast and links only against Apple's
system frameworks (Core Audio, Foundation), which ship with macOS. How it
uses Apple's process-tap API follows Apple's documentation and two
open-source programs that do the same: AudioCap (github.com/insidegui/AudioCap,
BSD 2-Clause) and audiotee (github.com/makeusabrew/audiotee, MIT). Both licenses are permissive and
compatible with fincast's; the file's header names them.

## Flagged for later phases

These are the points where copyleft could creep in. None is in a distributed
binary today.

| Component | License | Where it matters |
|---|---|---|
| `symphonia` (decoder) | MPL-2.0 | Used **only in tests** today (dev-dependency) to verify output audio. A later native audio step would put it in the binary. MPL-2.0 is file-level copyleft and compatible with shipping an MIT/Apache binary as long as symphonia's own source stays available, but it must be an explicit decision and an entry in `deny.toml`. |
| `mp3lame-encoder` / LAME | LGPL-2.1 | Candidate native encoder in phase 4. Statically linking LGPL code into fincast's binaries would impose LGPL relinking obligations. Do not adopt without a decision. |
| `shine` / `shine-rs` | LGPL-2.0 | Candidate pure-Rust/WASM encoder for the browser extension (phase 7). Same concern, and a WASM bundle is always "statically linked". |
| `directories` crate | MIT OR Apache-2.0, but depends on `option-ext` (MPL-2.0) | Dropped: the config path is resolved by hand instead. |

Until an MP3 encoder with a permissive license exists (MP3 patents have
expired, so this is only about the code's license), the options are: keep
encoding in the user's ffmpeg, or accept an LGPL/MPL component deliberately
and document the obligations here.
