# Running fincast as a GitHub Action

No software to install: GitHub's servers do the converting and give you a zip
with the MP3 folders.

## One-time setup

1. Create a **private** repository on GitHub (any name, for example
   `my-swim-audio`). Private matters: artifacts of a public repository can be
   downloaded by anyone who is signed in to GitHub, and its run logs, which
   show the links you pasted, can be read by everyone. The `Convert to MP3`
   workflow that ships in the fincast repository itself refuses to run while
   that repository is public, for the same reason.
2. In that repository, add a file `.github/workflows/convert.yml` with:

   ```yaml
   name: Convert to MP3
   on:
     workflow_dispatch:
       inputs:
         urls:
           description: Space-separated URLs
           required: true
           type: string
         profile:
           description: Output profile
           type: choice
           options: [auto, speech, music, source]
           default: auto
         limit:
           description: Keep at most N items per URL (optional)
           required: false
           type: string
   permissions:
     contents: read
   jobs:
     convert:
       runs-on: ubuntu-latest
       timeout-minutes: 180
       steps:
         - uses: dtolnay/rust-toolchain@stable
         - uses: adaschevici/fincast@main
           with:
             urls: ${{ inputs.urls }}
             profile: ${{ inputs.profile }}
             limit: ${{ inputs.limit }}
             cookies: ${{ secrets.FINCAST_COOKIES }}
   ```

## Each time

1. Open the repository's **Actions** tab, pick **Convert to MP3**, press
   **Run workflow**, paste one or more links, and start it.
2. When the run turns green, open it and download the artifact
   `fincast-mp3-<number>` at the bottom of the page.
3. Unzip it. The folders inside (`01 Some Show/…`) go onto the device.

   Copy them **one folder at a time, in order**, and let each copy finish:
   the device plays in the order files were copied. If you have fincast
   installed locally, `fincast sync --from <unzipped folder>` does this for you.

The first run takes a few minutes longer because fincast is built from source;
later runs reuse the built program.

## What works on GitHub's servers

| Source | Works? |
|---|---|
| Podcasts (Apple Podcasts links, RSS feeds) | Yes. |
| LinkedIn | Public posts usually do. |
| YouTube | Often **no**: YouTube answers GitHub's servers with "Sign in to confirm you're not a bot". fincast reports this and does not try to get around it. |

The action installs Deno, the JavaScript runtime yt-dlp needs for YouTube, so
what stops YouTube here is the sign-in check and not a missing tool.

For YouTube you can either run fincast on your own computer (with
[`--tools container`](container.md) nothing but Docker is needed), or opt in to your own cookies:

1. Export your YouTube cookies as a `cookies.txt` file (Netscape format) from
   your browser.
2. In the repository: **Settings → Secrets and variables → Actions → New
   repository secret**, name `FINCAST_COOKIES`, value: the content of the file.

The secret is handed to fincast through an environment variable, written to a
private temporary file for yt-dlp, deleted afterwards, and never printed.
Cookies are a login to your account: keep the repository private and remove
the secret when you no longer need it. Using an account's cookies from a
datacenter may also cause the site to challenge or restrict that account.

## Daily podcast pull (optional)

Add a schedule and a `feeds.txt` file (one feed or Apple Podcasts link per
line) to the repository:

```yaml
on:
  schedule:
    - cron: "0 5 * * *"
  workflow_dispatch:
    # ...as above
```

and in the step:

```yaml
        - uses: actions/checkout@v7
        - uses: dtolnay/rust-toolchain@stable
        - uses: adaschevici/fincast@main
          with:
            urls: ${{ inputs.urls }}
            urls-file: ${{ github.event_name == 'schedule' && 'feeds.txt' || '' }}
            since: ${{ github.event_name == 'schedule' && '1d' || '' }}
```

Each scheduled run then produces an artifact with the episodes published in
the last day. (Runs do not share a manifest yet, so numbering starts at `001`
in every artifact.)

## Inputs

| Input | Meaning |
|---|---|
| `urls` | Space- or newline-separated links. |
| `urls-file` | File in the repository with one link per line. |
| `profile` | `speech`, `music`, `source`, or empty/`auto` for the default per source. |
| `limit`, `since`, `split`, `normalize` | Same as the command line options. |
| `output` | Output directory (default `fincast-out`). |
| `cookies` | Content of your cookies.txt, from a secret. Optional. |
| `upload` | `false` to skip the artifact upload. |
| `artifact-name`, `retention-days` | Artifact name and how long GitHub keeps it (default 7 days). |
| `fail-on-partial` | `true` to fail the run when only some items converted. |

Outputs: `exit-code`, `files`, `output-dir`.

The action needs a Linux runner with a Rust toolchain; it installs ffmpeg and
the newest yt-dlp itself.
