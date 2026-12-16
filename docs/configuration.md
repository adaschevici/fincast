# Configuration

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
