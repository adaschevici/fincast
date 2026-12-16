# Converting links

`fincast convert` takes one or more links, downloads the audio, converts it
to MP3, tags it and files it in the output folder. `fincast plan` takes the
same links and options and only shows what would be converted, in play order.

```
fincast plan https://podcasts.apple.com/us/podcast/some-show/id1234567890 --limit 5
fincast convert https://podcasts.apple.com/us/podcast/some-show/id1234567890 --limit 5
```

Run the same command again later and only what is new is fetched: each folder
keeps a `.fincast.json` list of what it holds.

## Supported links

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

## Options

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

## Content that needs a signed-in account

```
fincast login youtube
```

opens a browser (Firefox if you have it, otherwise Chrome, Chromium, Brave or
Edge) on a **new, empty, temporary profile**. You log in there, press Enter in
the terminal, and fincast keeps that new session's cookies for the one site.
The browser profile you use every day is never read, so the session you
normally browse with is not available to yt-dlp or any other tool fincast
runs. The login is used for that site's links only. Details and limits:
[A separate login for fincast](login.md).

## More ways to choose what is converted

- [Choosing the episodes yourself](pick.md): tick them in a list before
  anything is downloaded.
- [The shows you follow in Apple Podcasts](followed-shows.md): take the list
  of shows from the Podcasts app on a Mac.
- [Recording instead of downloading](record.md): play the video in a browser
  and record it (macOS).
