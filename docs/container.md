# Keeping the third-party tools in a container

fincast drives three programs it did not write: yt-dlp, ffmpeg/ffprobe and
Deno (the JavaScript runtime yt-dlp uses for YouTube). With `--tools container`
they are not installed on your computer at all. fincast runs on your computer
and starts each tool inside a container image that it builds itself.

```
your computer                               container (fincast-tools:local)
─────────────                               ───────────────────────────────
fincast  ── docker run … yt-dlp …  ───────► yt-dlp + Deno   (network)
         ── docker run … ffprobe … ───────► ffprobe         (no network)
         ── docker run … ffmpeg …  ───────► ffmpeg          (no network)
   │                                             │
   │        one scratch folder, mounted          │
   ◄─────────────────────────────────────────────┘
   │
   ├─ tags and names the MP3s, writes them to ./fincast-out
   └─ `fincast sync` copies them to the headphones, directly
```

What that buys:

- **Nothing to install except Docker** (and fincast). No Python, no ffmpeg, no
  Deno on your computer, and nothing to keep up to date by hand.
- **The tools see one scratch folder and nothing else**: not your home
  folder, not the output folder, not the headphones. ffmpeg and ffprobe, which
  parse files from the internet, run without network access.
- **Your files are written by fincast itself**, so the output folder and the
  copy to the headphones never pass through Docker's file sharing.

## One-time setup

1. Install [Docker Desktop](https://docs.docker.com/get-started/get-docker/)
   (or Docker Engine / Podman on Linux) and start it.
2. Build fincast (needs [Rust](https://rustup.rs)):

   ```
   cargo install --path crates/fincast-cli
   ```

3. Tell fincast to use the container, once, in its config file (`fincast doctor`
   prints where that file goes):

   ```toml
   tools = "container"
   ```

   Or per command with `--tools container`, or with `FINCAST_TOOLS=container`
   in the environment.

4. Check:

   ```
   fincast doctor
   ```

   The first run builds the image (a few minutes, about 1 GB). `doctor` should
   say the tools run in the container image and end with "Everything fincast
   needs is in place."

## Each time

Exactly as without a container:

```
fincast plan <URL>...
fincast convert <URL>...
fincast sync
```

## Keeping yt-dlp current

Sites change often and yt-dlp follows with frequent releases. When downloads
start failing, or `doctor` says yt-dlp is old:

```
fincast update-ytdlp
```

In container mode this rebuilds the image with the newest yt-dlp (and
refreshed base images) and prints the new version.

## How files move

Every run creates a private scratch folder in your temporary directory and
mounts it into each container under the same path. yt-dlp downloads into it,
ffmpeg converts inside it, and fincast then reads the result, adds the tags
and writes the final MP3 to the output folder. The scratch folder is emptied
after each item and removed when fincast exits.

Files are exchanged through that folder rather than piped through
stdin/stdout, because ffmpeg and ffprobe need to seek in many formats (MP4
audio keeps its index at the end), and `--split` writes several files.

If you pass `--cookies FILE`, fincast puts a private copy of the file into the
scratch folder for yt-dlp; your own file is not mounted and not modified. The
same goes for a login made with `fincast login`, and only when the run has
links for that login's site.

Containers run as your user, without any Linux capabilities and without the
right to gain new privileges, are removed after each call (`--rm`), and cost
roughly a second of start-up per tool call on Docker Desktop.

## Settings

| Setting | Meaning |
|---|---|
| `--tools host\|container`, `FINCAST_TOOLS`, `tools = "…"` in the config | Where the tools run. Default `host`. |
| `FINCAST_ENGINE` | `docker` or `podman` (default: Docker, else Podman). |
| `FINCAST_TOOLS_IMAGE` | Image name (default `fincast-tools:local`). |
| `FINCAST_DOCKER_ARGS` | Extra arguments for every `run`, separated by spaces. |
| `FINCAST_BUILD_ARGS` | Extra arguments for `build`, separated by spaces. |

In container mode `FINCAST_YTDLP`, `FINCAST_FFMPEG` and `FINCAST_FFPROBE` are
ignored: the tools are the ones in the image.

## What is in the image

The recipe is `crates/fincast-cli/tools.Dockerfile`. It is embedded in the
fincast binary, so the image can be built from any folder.

| Part | Where it comes from |
|---|---|
| ffmpeg, ffprobe | Ubuntu 24.04 packages (a GPL build with `libmp3lame`). |
| yt-dlp | `pip install "yt-dlp[default]"` into its own virtual environment, newest release at build time. |
| Deno | Pinned release from GitHub, checked against its SHA-256. |

The image is built on your machine and stays there. fincast does not publish
images; if you publish one, read [licensing.md](licensing.md) first.

## Limits

- Not on Windows yet (the scratch folder's path cannot be mirrored into a
  Linux container); use `--tools host` there.
- On macOS, Docker Desktop must be allowed to share your temporary directory
  (`/var/folders` and `/private` are in its default list under Settings →
  Resources → File sharing).
- Podman is supported but less tested than Docker.
- Tested on Linux x86-64; the first run on an Apple Silicon Mac still needs
  checking.

## Alternative: fincast inside the container too

If you would rather not build fincast on your computer (no Rust),
`scripts/fincast-docker.sh` runs fincast itself in a container on top of the
same tools image and mounts your output folder into it:

```
bash scripts/fincast-docker.sh doctor
bash scripts/fincast-docker.sh convert <URL>...   # MP3s land in ./fincast-out
bash scripts/fincast-docker.sh sync
bash scripts/fincast-docker.sh update             # newest yt-dlp
```

It turns `-o DIR`, `--from DIR`, `--to DIR`, `--from-file FILE` and
`--cookies FILE` into mounts; `bash scripts/fincast-docker.sh --help` lists its
settings. The trade-off is the reverse of the above: nothing but Docker is
needed, but fincast's own file writing, including the copy to the headphones,
goes through Docker's file sharing, which is untested on a real device
(see [device-notes.md](device-notes.md)).
