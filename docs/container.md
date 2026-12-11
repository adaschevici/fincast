# Running fincast in a container

The container holds fincast and everything it needs: yt-dlp, ffmpeg/ffprobe
and Deno (the JavaScript runtime yt-dlp uses for YouTube). Nothing is
installed on your computer except Docker. The MP3s are written into a folder
on your computer.

## One-time setup

1. Install [Docker Desktop](https://docs.docker.com/get-started/get-docker/)
   (or Docker Engine / Podman on Linux) and start it.
2. From the fincast folder:

   ```
   bash scripts/fincast-docker.sh doctor
   ```

   The first run builds the image, which takes a few minutes and about 1 GB of
   disk space. `doctor` should end with "Everything fincast needs is in place."

## Each time

```
bash scripts/fincast-docker.sh plan    <URL>...   # dry run
bash scripts/fincast-docker.sh convert <URL>...   # MP3s land in ./fincast-out
bash scripts/fincast-docker.sh sync               # copy them onto the headphones
```

Every fincast option works the same as without the container, for example
`convert <URL> --limit 5 --profile speech --normalize`.

The script can be run from any folder; `./fincast-out` is relative to where
you run it. Each MP3 appears in the output folder as soon as it is finished,
so an interrupted run keeps what it already converted, and the next run only
fetches what is missing.

### Paths on your computer

The container cannot see your files, so the script mounts the ones you name:

| You pass | What happens |
|---|---|
| `-o DIR` (convert), `--from DIR` (sync), or `FINCAST_OUT=DIR` | `DIR` is the output folder. Default: `./fincast-out`. |
| `--to DIR` (sync) | The headphones' mount point. Left out, the script looks for a drive called `SWIM PRO`. |
| `--from-file FILE` | A list of URLs, mounted read-only. |
| `--cookies FILE` | Your own cookies.txt (opt-in), mounted read-only. |

Files are written as your own user, not as root.

### Keeping yt-dlp current

Sites change often and yt-dlp follows with frequent releases. When downloads
start failing, or `doctor` says yt-dlp is old:

```
bash scripts/fincast-docker.sh update
```

This rebuilds the image with the newest yt-dlp (and refreshed base images) and
prints the new version. After updating the fincast source itself, run
`bash scripts/fincast-docker.sh build`.

## Settings

| Variable | Meaning |
|---|---|
| `FINCAST_OUT` | Output folder on your computer. |
| `FINCAST_IMAGE` | Image name (default `fincast:local`). |
| `FINCAST_ENGINE` | `docker` or `podman` (default: whichever is installed). |
| `FINCAST_DOCKER_ARGS` | Extra arguments for `docker run`, separated by spaces. |
| `FINCAST_BUILD_ARGS` | Extra arguments for `docker build`, separated by spaces. |
| `FINCAST_COOKIES` | cookies.txt content, handed to the container when set (never printed). |

## Without the script

```
docker build -t fincast:local .
docker run --rm --init --user "$(id -u):$(id -g)" \
  --mount "type=bind,source=$PWD/fincast-out,target=/out" \
  fincast:local convert <URL>
```

The image's default output directory is `/out` (`FINCAST_OUTPUT`).

## What is in the image

| Part | Where it comes from |
|---|---|
| fincast | Built from this source in a `rust:1-slim-bookworm` stage. |
| ffmpeg, ffprobe | Ubuntu 24.04 packages (a GPL build with `libmp3lame`). |
| yt-dlp | `pip install "yt-dlp[default]"` into its own virtual environment, newest release at build time. |
| Deno | Pinned release from GitHub, checked against its SHA-256. |

The image is built on your machine and stays there. fincast does not publish
images; if you publish one, read [licensing.md](licensing.md) first.

## Limits and things to verify

- `sync` through the container writes to the headphones through Docker's file
  sharing. Files are still created one at a time in play order, but this path
  has not been tested on a real device (see [device-notes.md](device-notes.md)).
  On macOS, Docker Desktop must be allowed to share `/Volumes` (it is in the
  default list under Settings → Resources → File sharing).
- Podman is supported by the script but less tested than Docker.
- YouTube may ask a home connection to sign in less often than a datacenter,
  but it can still happen; fincast reports it and does not work around it.
