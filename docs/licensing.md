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

## External programs (not part of fincast)

fincast starts these as separate processes. They are installed by the user (or
by the GitHub Action onto the runner) and are **not** distributed with fincast:

| Program | License | Note |
|---|---|---|
| yt-dlp | Unlicense (some bundled builds include GPL components) | Used for resolving and downloading. |
| ffmpeg / ffprobe | LGPL-2.1+ or GPL, depending on the build | Used for decoding and MP3 encoding. MP3 encoding uses the build's `libmp3lame` (LAME, LGPL). |

Running a separate program does not make fincast a derived work of it, so
these do not affect fincast's license. **If fincast ever ships installers or
containers that include ffmpeg or yt-dlp, their licenses apply to that bundle**
and this document must be revisited first.

## Flagged for later phases

These are the points where copyleft could creep in. None is in a distributed
binary today.

| Component | License | Where it matters |
|---|---|---|
| `symphonia` (decoder) | MPL-2.0 | Used **only in tests** today (dev-dependency) to verify output audio. Roadmap phase 4 wants it in the binary. MPL-2.0 is file-level copyleft and compatible with shipping an MIT/Apache binary as long as symphonia's own source stays available, but it must be an explicit decision and an entry in `deny.toml`. |
| `mp3lame-encoder` / LAME | LGPL-2.1 | Candidate native encoder in phase 4. Statically linking LGPL code into fincast's binaries would impose LGPL relinking obligations. Do not adopt without a decision. |
| `shine` / `shine-rs` | LGPL-2.0 | Candidate pure-Rust/WASM encoder for the browser extension (phase 7). Same concern, and a WASM bundle is always "statically linked". |
| `directories` crate | MIT OR Apache-2.0, but depends on `option-ext` (MPL-2.0) | Dropped: the config path is resolved by hand instead. |

Until an MP3 encoder with a permissive license exists (MP3 patents have
expired, so this is only about the code's license), the options are: keep
encoding in the user's ffmpeg, or accept an LGPL/MPL component deliberately
and document the obligations here.
