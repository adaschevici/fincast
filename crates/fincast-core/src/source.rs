//! URL classification: which platform a URL belongs to and what it points at.

use url::Url;

use crate::error::{Error, Result};
use crate::model::SourceKind;

/// What a Spotify URL points at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpotifyKind {
    /// A podcast show.
    Show,
    /// A podcast episode.
    Episode,
    /// Music or anything else. Never convertible.
    Other,
}

/// What a YouTube URL points at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum YouTubeRef {
    /// One video.
    Video {
        /// The video id.
        id: String,
    },
    /// A playlist.
    Playlist {
        /// The playlist id.
        id: String,
    },
    /// A channel's uploads.
    Channel {
        /// `@handle`, or the id after `/channel/`, `/c/` or `/user/`.
        name: String,
    },
    /// Some other YouTube page; left to the backend.
    Other,
}

/// The parsed meaning of a URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceRef {
    /// An Apple Podcasts show, or one episode of it.
    ApplePodcast {
        /// Numeric show id (the digits after `id`).
        show_id: String,
        /// Numeric episode id from `?i=`.
        episode_id: Option<String>,
    },
    /// A Spotify link. Audio is never downloaded from Spotify.
    Spotify {
        /// What the link points at.
        kind: SpotifyKind,
        /// Spotify's id for it.
        id: String,
    },
    /// A YouTube link.
    YouTube(YouTubeRef),
    /// A LinkedIn post or video.
    LinkedIn,
    /// Anything else, e.g. a podcast RSS feed URL.
    Other,
}

/// A classified, normalized URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    /// The URL to hand to a backend (normalized).
    pub url: String,
    /// What it points at.
    pub kind: SourceRef,
}

impl Source {
    /// The platform.
    pub fn source_kind(&self) -> SourceKind {
        match self.kind {
            SourceRef::ApplePodcast { .. } => SourceKind::ApplePodcasts,
            SourceRef::Spotify { .. } => SourceKind::Spotify,
            SourceRef::YouTube(_) => SourceKind::YouTube,
            SourceRef::LinkedIn => SourceKind::LinkedIn,
            SourceRef::Other => SourceKind::Other,
        }
    }
}

/// Classifies a URL typed or pasted by the user.
///
/// YouTube links are normalized: a `watch?v=…&list=…` link means the single
/// video (mixes and radio lists are endless), `/playlist?list=…` means the
/// playlist, and a bare channel link means the channel's `/videos` tab.
pub fn classify(input: &str) -> Result<Source> {
    let input = input.trim();
    if input.is_empty() {
        return Err(Error::Invalid("empty URL".into()));
    }
    if let Some(rest) = input.strip_prefix("spotify:") {
        return Ok(Source {
            url: input.to_owned(),
            kind: spotify_uri(rest),
        });
    }
    let with_scheme;
    let candidate = if input.contains("://") {
        input
    } else {
        with_scheme = format!("https://{input}");
        &with_scheme
    };
    let url = Url::parse(candidate)
        .map_err(|err| Error::Invalid(format!("not a URL: {input} ({err})")))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(Error::Invalid(format!(
            "only http and https URLs are supported: {input}"
        )));
    }
    let host = url
        .host_str()
        .map(|host| host.trim_start_matches("www.").to_ascii_lowercase())
        .ok_or_else(|| Error::Invalid(format!("URL has no host: {input}")))?;
    if !host.contains('.') {
        return Err(Error::Invalid(format!("not a URL: {input}")));
    }

    let source = match host.as_str() {
        "podcasts.apple.com" => apple(&url),
        "open.spotify.com" | "spotify.com" | "podcasters.spotify.com" => Some(Source {
            url: url.to_string(),
            kind: spotify(&url),
        }),
        "youtu.be" => {
            let id = url
                .path_segments()
                .and_then(|mut parts| parts.next())
                .unwrap_or_default();
            Some(youtube_video(id).unwrap_or(Source {
                url: url.to_string(),
                kind: SourceRef::YouTube(YouTubeRef::Other),
            }))
        }
        "youtube.com" | "m.youtube.com" | "music.youtube.com" | "youtube-nocookie.com" => {
            Some(youtube(&url, &host))
        }
        _ if host == "linkedin.com" || host.ends_with(".linkedin.com") => Some(linkedin(&url)),
        _ => None,
    };
    Ok(source.unwrap_or(Source {
        url: url.to_string(),
        kind: SourceRef::Other,
    }))
}

/// LinkedIn links. An event is rewritten to its `/comments/` page: that is
/// the page that carries the replay's player data (the event's front page,
/// which the browser shows, does not), and the only form yt-dlp can read.
fn linkedin(url: &Url) -> Source {
    let mut parts = url.path_segments().into_iter().flatten();
    let event = match (parts.next(), parts.next()) {
        (Some("events"), Some(id))
            if !id.is_empty()
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') =>
        {
            Some(format!("https://www.linkedin.com/events/{id}/comments/"))
        }
        _ => None,
    };
    Source {
        url: event.unwrap_or_else(|| url.to_string()),
        kind: SourceRef::LinkedIn,
    }
}

fn all_digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())
}

fn apple(url: &Url) -> Option<Source> {
    let show_id = url
        .path_segments()?
        .filter_map(|segment| segment.strip_prefix("id"))
        .find(|digits| all_digits(digits))?
        .to_owned();
    let episode_id = url
        .query_pairs()
        .find(|(key, value)| key == "i" && all_digits(value))
        .map(|(_, v)| v.into());
    Some(Source {
        url: url.to_string(),
        kind: SourceRef::ApplePodcast {
            show_id,
            episode_id,
        },
    })
}

fn spotify(url: &Url) -> SourceRef {
    let segments: Vec<&str> = url
        .path_segments()
        .map(|parts| parts.filter(|s| !s.is_empty()).collect())
        .unwrap_or_default();
    // Paths may start with a locale such as /intl-de/ or with /embed/.
    for pair in segments.windows(2) {
        let kind = match pair[0] {
            "show" => SpotifyKind::Show,
            "episode" => SpotifyKind::Episode,
            _ => continue,
        };
        return SourceRef::Spotify {
            kind,
            id: pair[1].to_owned(),
        };
    }
    SourceRef::Spotify {
        kind: SpotifyKind::Other,
        id: segments.last().copied().unwrap_or_default().to_owned(),
    }
}

fn spotify_uri(rest: &str) -> SourceRef {
    let mut parts = rest.split(':');
    let kind = match parts.next() {
        Some("show") => SpotifyKind::Show,
        Some("episode") => SpotifyKind::Episode,
        _ => SpotifyKind::Other,
    };
    SourceRef::Spotify {
        kind,
        id: parts.next().unwrap_or_default().to_owned(),
    }
}

fn valid_youtube_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn youtube_video(id: &str) -> Option<Source> {
    valid_youtube_id(id).then(|| Source {
        url: format!("https://www.youtube.com/watch?v={id}"),
        kind: SourceRef::YouTube(YouTubeRef::Video { id: id.to_owned() }),
    })
}

fn youtube(url: &Url, host: &str) -> Source {
    let other = || Source {
        url: url.to_string(),
        kind: SourceRef::YouTube(YouTubeRef::Other),
    };
    let segments: Vec<&str> = url
        .path_segments()
        .map(|parts| parts.filter(|s| !s.is_empty()).collect())
        .unwrap_or_default();
    let query = |name: &str| {
        url.query_pairs()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.into_owned())
    };
    let first = segments.first().copied().unwrap_or_default();
    match first {
        "watch" => query("v")
            .and_then(|id| youtube_video(&id))
            .unwrap_or_else(other),
        "shorts" | "live" | "embed" | "v" => segments
            .get(1)
            .and_then(|id| youtube_video(id))
            .unwrap_or_else(other),
        "playlist" => match query("list").filter(|id| valid_youtube_id(id)) {
            Some(id) => {
                let host = if host == "music.youtube.com" {
                    host
                } else {
                    "www.youtube.com"
                };
                Source {
                    url: format!("https://{host}/playlist?list={id}"),
                    kind: SourceRef::YouTube(YouTubeRef::Playlist { id }),
                }
            }
            None => other(),
        },
        "channel" | "c" | "user" => match segments.get(1) {
            Some(name) => channel(&format!("{first}/{name}"), name, segments.get(2).copied()),
            None => other(),
        },
        handle if handle.starts_with('@') => channel(handle, handle, segments.get(1).copied()),
        _ => other(),
    }
}

fn channel(path: &str, name: &str, tab: Option<&str>) -> Source {
    // A bare channel link lists several tabs; the uploads live under /videos.
    let tab = tab
        .filter(|tab| matches!(*tab, "videos" | "streams" | "shorts" | "podcasts"))
        .unwrap_or("videos");
    Source {
        url: format!("https://www.youtube.com/{path}/{tab}"),
        kind: SourceRef::YouTube(YouTubeRef::Channel {
            name: name.to_owned(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video(id: &str) -> SourceRef {
        SourceRef::YouTube(YouTubeRef::Video { id: id.into() })
    }

    #[test]
    fn classifies_every_supported_shape() {
        let apple_show = SourceRef::ApplePodcast {
            show_id: "1200361736".into(),
            episode_id: None,
        };
        let apple_episode = SourceRef::ApplePodcast {
            show_id: "1200361736".into(),
            episode_id: Some("1000671234567".into()),
        };
        let cases: Vec<(&str, SourceRef, Option<&str>)> = vec![
            (
                "https://podcasts.apple.com/us/podcast/the-daily/id1200361736",
                apple_show.clone(),
                None,
            ),
            (
                "https://podcasts.apple.com/podcast/id1200361736",
                apple_show.clone(),
                None,
            ),
            (
                "podcasts.apple.com/de/podcast/the-daily/id1200361736",
                apple_show,
                None,
            ),
            (
                "https://podcasts.apple.com/us/podcast/some-episode/id1200361736?i=1000671234567",
                apple_episode.clone(),
                None,
            ),
            (
                "https://podcasts.apple.com/us/podcast/x/id1200361736?l=en&i=1000671234567",
                apple_episode,
                None,
            ),
            (
                "https://open.spotify.com/show/4rOoJ6Egrf8K2IrywzwOMk",
                SourceRef::Spotify {
                    kind: SpotifyKind::Show,
                    id: "4rOoJ6Egrf8K2IrywzwOMk".into(),
                },
                None,
            ),
            (
                "https://open.spotify.com/intl-de/episode/0abc?si=xyz",
                SourceRef::Spotify {
                    kind: SpotifyKind::Episode,
                    id: "0abc".into(),
                },
                None,
            ),
            (
                "spotify:episode:0abc",
                SourceRef::Spotify {
                    kind: SpotifyKind::Episode,
                    id: "0abc".into(),
                },
                None,
            ),
            (
                "https://open.spotify.com/track/11dFghVXANMlKmJXsNCbNl",
                SourceRef::Spotify {
                    kind: SpotifyKind::Other,
                    id: "11dFghVXANMlKmJXsNCbNl".into(),
                },
                None,
            ),
            (
                "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
                video("dQw4w9WgXcQ"),
                Some("https://www.youtube.com/watch?v=dQw4w9WgXcQ"),
            ),
            (
                "https://www.youtube.com/watch?v=dQw4w9WgXcQ&list=RDdQw4w9WgXcQ&index=2",
                video("dQw4w9WgXcQ"),
                Some("https://www.youtube.com/watch?v=dQw4w9WgXcQ"),
            ),
            (
                "https://youtu.be/dQw4w9WgXcQ?t=42",
                video("dQw4w9WgXcQ"),
                Some("https://www.youtube.com/watch?v=dQw4w9WgXcQ"),
            ),
            (
                "https://m.youtube.com/shorts/abc_DEF-123",
                video("abc_DEF-123"),
                Some("https://www.youtube.com/watch?v=abc_DEF-123"),
            ),
            ("https://www.youtube.com/live/abc123", video("abc123"), None),
            (
                "https://music.youtube.com/watch?v=abc123&si=1",
                video("abc123"),
                None,
            ),
            (
                "https://www.youtube.com/playlist?list=PL1234_abcd",
                SourceRef::YouTube(YouTubeRef::Playlist {
                    id: "PL1234_abcd".into(),
                }),
                Some("https://www.youtube.com/playlist?list=PL1234_abcd"),
            ),
            (
                "https://music.youtube.com/playlist?list=OLAK5uy_abc",
                SourceRef::YouTube(YouTubeRef::Playlist {
                    id: "OLAK5uy_abc".into(),
                }),
                Some("https://music.youtube.com/playlist?list=OLAK5uy_abc"),
            ),
            (
                "https://www.youtube.com/@veritasium",
                SourceRef::YouTube(YouTubeRef::Channel {
                    name: "@veritasium".into(),
                }),
                Some("https://www.youtube.com/@veritasium/videos"),
            ),
            (
                "https://www.youtube.com/@veritasium/streams",
                SourceRef::YouTube(YouTubeRef::Channel {
                    name: "@veritasium".into(),
                }),
                Some("https://www.youtube.com/@veritasium/streams"),
            ),
            (
                "https://www.youtube.com/channel/UC1234/featured",
                SourceRef::YouTube(YouTubeRef::Channel {
                    name: "UC1234".into(),
                }),
                Some("https://www.youtube.com/channel/UC1234/videos"),
            ),
            (
                "https://www.youtube.com/feed/subscriptions",
                SourceRef::YouTube(YouTubeRef::Other),
                None,
            ),
            (
                "https://www.linkedin.com/posts/someone_topic-activity-7123456789-abcd",
                SourceRef::LinkedIn,
                None,
            ),
            (
                "https://de.linkedin.com/video/event/urn:li:ugcPost:1/",
                SourceRef::LinkedIn,
                None,
            ),
            // An event always becomes its /comments/ page.
            (
                "https://www.linkedin.com/events/7100000000000000001/",
                SourceRef::LinkedIn,
                Some("https://www.linkedin.com/events/7100000000000000001/comments/"),
            ),
            (
                "https://www.linkedin.com/events/7100000000000000001",
                SourceRef::LinkedIn,
                Some("https://www.linkedin.com/events/7100000000000000001/comments/"),
            ),
            (
                "linkedin.com/events/7100000000000000001/about/?utm_source=share",
                SourceRef::LinkedIn,
                Some("https://www.linkedin.com/events/7100000000000000001/comments/"),
            ),
            (
                "https://uk.linkedin.com/events/27-02energyfreedom7295762520814874625/theater/",
                SourceRef::LinkedIn,
                Some(
                    "https://www.linkedin.com/events/27-02energyfreedom7295762520814874625/comments/",
                ),
            ),
            (
                "https://www.linkedin.com/events/",
                SourceRef::LinkedIn,
                Some("https://www.linkedin.com/events/"),
            ),
            ("https://feeds.example.org/show.xml", SourceRef::Other, None),
            ("https://notlinkedin.com/x", SourceRef::Other, None),
        ];
        for (input, kind, normalized) in cases {
            let source = classify(input).unwrap_or_else(|err| panic!("{input}: {err}"));
            assert_eq!(source.kind, kind, "{input}");
            if let Some(normalized) = normalized {
                assert_eq!(source.url, normalized, "{input}");
            }
        }
    }

    #[test]
    fn rejects_non_urls() {
        for bad in [
            "",
            "   ",
            "not a url",
            "ftp://example.org/file.mp3",
            "file:///etc/passwd",
            "localhost",
        ] {
            assert!(matches!(classify(bad), Err(Error::Invalid(_))), "{bad:?}");
        }
    }

    #[test]
    fn maps_to_source_kind() {
        let kind = |input: &str| classify(input).unwrap().source_kind();
        assert_eq!(
            kind("https://podcasts.apple.com/us/podcast/x/id1"),
            SourceKind::ApplePodcasts
        );
        assert_eq!(kind("https://open.spotify.com/show/x"), SourceKind::Spotify);
        assert_eq!(kind("https://youtu.be/abc"), SourceKind::YouTube);
        assert_eq!(
            kind("https://www.linkedin.com/posts/x"),
            SourceKind::LinkedIn
        );
        assert_eq!(kind("https://example.org/feed.xml"), SourceKind::Other);
    }
}
