# yt-dlp fixtures

Output of `yt-dlp --flat-playlist -J`, used by offline tests.

| File | Origin |
|---|---|
| `rss-feed.json` | **Recorded** from yt-dlp 2026.12.06 against `fixtures/rss/sample-feed.xml` served locally (host rewritten to `feeds.example.org`). |
| `youtube-*.json`, `linkedin-*.json`, `apple-episode.json` | **Hand-written** in the shape yt-dlp documents for these extractors, with invented ids and titles. Replace with trimmed recordings when a live run is available, and keep the tests passing. |

Never record real cookies, signed media URLs or account names into fixtures.
