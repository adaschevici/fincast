//! Parses `yt-dlp --flat-playlist --dump-single-json` output into a [`Plan`].

use fincast_core::{
    BackendKind, Collection, CollectionKind, Date, DrmStatus, Error, Item, Plan, Result, Source,
    SourceKind, SourceRef, Unsupported, YouTubeRef,
};
use serde::{Deserialize, Deserializer};

const SMUGGLE_MARKER: &str = "#__youtubedl_smuggle=";

/// The subset of yt-dlp's info dict fincast reads. Everything is optional:
/// extractors differ and the format drifts between releases.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Info {
    #[serde(rename = "_type")]
    kind: Option<String>,
    #[serde(deserialize_with = "stringish")]
    id: Option<String>,
    title: Option<String>,
    description: Option<String>,
    uploader: Option<String>,
    channel: Option<String>,
    #[serde(deserialize_with = "stringish")]
    channel_id: Option<String>,
    creator: Option<String>,
    series: Option<String>,
    url: Option<String>,
    webpage_url: Option<String>,
    ie_key: Option<String>,
    extractor_key: Option<String>,
    timestamp: Option<f64>,
    release_timestamp: Option<f64>,
    upload_date: Option<String>,
    duration: Option<f64>,
    #[serde(rename = "_has_drm")]
    has_drm: Option<bool>,
    formats: Option<Vec<Format>>,
    entries: Option<Vec<Option<Info>>>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Format {
    has_drm: Option<bool>,
}

/// Accepts a string or a number where yt-dlp promises a string.
fn stringish<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<String>, D::Error> {
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(match value {
        Some(serde_json::Value::String(text)) => Some(text),
        Some(serde_json::Value::Number(number)) => Some(number.to_string()),
        _ => None,
    })
}

fn non_empty(text: &Option<String>) -> Option<String> {
    text.as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

impl Info {
    fn author(&self) -> Option<String> {
        non_empty(&self.channel)
            .or_else(|| non_empty(&self.uploader))
            .or_else(|| non_empty(&self.creator))
    }

    fn published(&self) -> Option<i64> {
        self.timestamp
            .or(self.release_timestamp)
            .map(|secs| secs as i64)
            .or_else(|| {
                self.upload_date
                    .as_deref()
                    .and_then(Date::parse)
                    .map(Date::to_unix)
            })
    }

    fn extractor(&self) -> Option<String> {
        non_empty(&self.ie_key)
            .or_else(|| non_empty(&self.extractor_key))
            .map(|key| key.to_ascii_lowercase())
    }

    fn drm(&self) -> DrmStatus {
        let all_formats_protected = self.formats.as_ref().is_some_and(|formats| {
            !formats.is_empty() && formats.iter().all(|f| f.has_drm == Some(true))
        });
        if self.has_drm == Some(true) || all_formats_protected {
            DrmStatus::Protected
        } else {
            DrmStatus::Unknown
        }
    }

    fn is_playlist(&self) -> bool {
        self.entries.is_some() || matches!(self.kind.as_deref(), Some("playlist" | "multi_video"))
    }
}

/// Splits yt-dlp's "smuggled" data off a URL, returning the clean URL and the
/// forced video id (the RSS item's guid) when present.
fn unsmuggle(url: &str) -> (String, Option<String>) {
    let Some((clean, data)) = url.split_once(SMUGGLE_MARKER) else {
        return (url.to_owned(), None);
    };
    let decoded: Option<String> = url::form_urlencoded::parse(format!("d={data}").as_bytes())
        .next()
        .map(|(_, value)| value.into_owned());
    let guid = decoded
        .and_then(|json| serde_json::from_str::<serde_json::Value>(&json).ok())
        .and_then(|value| {
            value
                .get("force_videoid")
                .and_then(|id| id.as_str().map(str::to_owned))
        });
    (clean.to_owned(), guid)
}

/// LinkedIn page titles look like `Jane Doe on LinkedIn: The post text | 12 comments`.
/// Keep the post text: the author is already the folder and the artist tag.
fn clean_linkedin_title(title: &str) -> String {
    let text = title
        .split_once(" on LinkedIn: ")
        .map_or(title, |(_, text)| text);
    let text = match text.rsplit_once(" | ") {
        Some((before, counter))
            if counter.ends_with("comments")
                || counter.ends_with("comment")
                || counter == "LinkedIn" =>
        {
            before
        }
        _ => text,
    };
    text.trim().to_owned()
}

/// Title fallback: author + first line of the text + date.
fn fallback_title(info: &Info) -> String {
    let first_line = info
        .description
        .as_deref()
        .and_then(|text| text.lines().map(str::trim).find(|line| !line.is_empty()))
        .map(|line| line.chars().take(60).collect::<String>());
    let date = info
        .published()
        .map(|secs| Date::from_unix(secs).to_string());
    let parts: Vec<String> = [info.author(), first_line, date]
        .into_iter()
        .flatten()
        .collect();
    if parts.is_empty() {
        "Untitled".to_owned()
    } else {
        parts.join(" - ")
    }
}

fn item_from(info: &Info, source: &Source, collection_author: Option<&str>) -> Option<Item> {
    let raw_url = non_empty(&info.url).or_else(|| non_empty(&info.webpage_url))?;
    let (media_url, guid) = unsmuggle(&raw_url);
    let extractor = info.extractor();
    let id = match (&guid, &extractor, non_empty(&info.id)) {
        (Some(guid), _, _) => format!("guid:{guid}"),
        (None, Some(extractor), Some(id)) => format!("{extractor}:{id}"),
        (None, None, Some(id)) if source.source_kind() == SourceKind::YouTube => {
            format!("youtube:{id}")
        }
        _ => media_url.clone(),
    };
    let author = info
        .author()
        .filter(|author| Some(author.as_str()) != collection_author);
    let page_url = non_empty(&info.webpage_url).filter(|page| *page != media_url);
    let title = non_empty(&info.title)
        .map(|title| match source.kind {
            SourceRef::LinkedIn => clean_linkedin_title(&title),
            _ => title,
        })
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| fallback_title(info));
    Some(Item {
        id,
        title,
        author,
        published: info.published(),
        duration_secs: info.duration,
        description: info
            .description
            .as_deref()
            .map(fincast_core::text::plain_text)
            .filter(|text| !text.is_empty()),
        media_url,
        page_url,
        drm: info.drm(),
    })
}

fn collection_for_playlist(info: &Info, source: &Source) -> Collection {
    let kind = source.source_kind();
    let id = non_empty(&info.id);
    let all_dated = info.entries.as_ref().is_some_and(|entries| {
        entries
            .iter()
            .flatten()
            .all(|entry| entry.published().is_some())
    });
    let (collection_id, collection_kind, title) = match &source.kind {
        SourceRef::YouTube(YouTubeRef::Channel { name }) => (
            format!(
                "youtube:channel:{}",
                non_empty(&info.channel_id)
                    .or(id)
                    .unwrap_or_else(|| name.clone())
            ),
            CollectionKind::Feed,
            info.author().or_else(|| non_empty(&info.title)),
        ),
        SourceRef::YouTube(_) => (
            format!(
                "youtube:playlist:{}",
                id.unwrap_or_else(|| source.url.clone())
            ),
            CollectionKind::Playlist,
            non_empty(&info.title),
        ),
        SourceRef::ApplePodcast { show_id, .. } => (
            format!("apple:show:{show_id}"),
            CollectionKind::Feed,
            non_empty(&info.title),
        ),
        // RSS feeds come through yt-dlp's generic extractor with dated entries.
        _ if info.extractor().as_deref() == Some("generic") || all_dated => (
            format!("feed:{}", source.url),
            CollectionKind::Feed,
            non_empty(&info.title),
        ),
        _ => (
            format!(
                "{}:{}",
                info.extractor().unwrap_or_else(|| "list".into()),
                id.unwrap_or_else(|| source.url.clone())
            ),
            CollectionKind::Playlist,
            non_empty(&info.title),
        ),
    };
    Collection {
        id: collection_id,
        title: title.unwrap_or_else(|| "Untitled collection".to_owned()),
        author: info.author(),
        kind: collection_kind,
        source: kind,
        url: source.url.clone(),
    }
}

fn collection_for_single(info: &Info, source: &Source) -> Collection {
    let author = info.author();
    let (id, title) = match &source.kind {
        SourceRef::ApplePodcast { show_id, .. } => (
            format!("apple:show:{show_id}"),
            non_empty(&info.series).or_else(|| author.clone()),
        ),
        SourceRef::YouTube(_) => {
            let channel = non_empty(&info.channel_id).or_else(|| author.clone());
            (
                format!(
                    "youtube:channel:{}",
                    channel.unwrap_or_else(|| "unknown".into())
                ),
                author.clone(),
            )
        }
        SourceRef::LinkedIn => {
            let who = author.clone().unwrap_or_else(|| "posts".into());
            (
                format!("linkedin:{}", who.to_lowercase()),
                Some(author.clone().unwrap_or_else(|| "LinkedIn".into())),
            )
        }
        _ => {
            let extractor = info.extractor().unwrap_or_else(|| "web".into());
            let name = non_empty(&info.series).or_else(|| author.clone());
            let key = name
                .clone()
                .unwrap_or_else(|| "singles".into())
                .to_lowercase();
            (format!("{extractor}:{key}"), name)
        }
    };
    Collection {
        id,
        title: title.unwrap_or_else(|| "Singles".to_owned()),
        author,
        kind: CollectionKind::Single,
        source: source.source_kind(),
        url: source.url.clone(),
    }
}

/// Parses the JSON printed by `yt-dlp --flat-playlist --dump-single-json`.
pub fn parse_dump(json: &str, source: &Source) -> Result<Plan> {
    let info: Info = serde_json::from_str(json).map_err(|err| Error::Backend {
        backend: BackendKind::YtDlp,
        message: format!("could not understand yt-dlp's JSON output: {err}"),
    })?;

    if !info.is_playlist() {
        let collection = collection_for_single(&info, source);
        let mut item = item_from(&info, source, None).ok_or_else(|| Error::Backend {
            backend: BackendKind::YtDlp,
            message: "yt-dlp returned an item without a URL".to_owned(),
        })?;
        // Fetch a single item through its page so yt-dlp re-resolves fresh
        // media URLs (the ones in the dump expire).
        item.media_url = non_empty(&info.webpage_url).unwrap_or_else(|| source.url.clone());
        item.page_url = None;
        return Ok(Plan {
            collection,
            items: vec![item],
            backend: BackendKind::YtDlp,
        });
    }

    let collection = collection_for_playlist(&info, source);
    let mut items = Vec::new();
    for entry in info.entries.iter().flatten().flatten() {
        let nested = entry.is_playlist()
            || matches!(
                entry.ie_key.as_deref(),
                Some("YoutubeTab" | "YoutubePlaylist")
            );
        if nested {
            return Err(Unsupported::Url(format!(
                "{} lists several playlists (for example a channel's home page). Pass one \
                 playlist, or the channel's /videos link",
                source.url
            ))
            .into());
        }
        // Placeholders yt-dlp emits for entries nobody can fetch.
        if matches!(
            entry.title.as_deref(),
            Some("[Private video]" | "[Deleted video]")
        ) {
            tracing::warn!(id = ?entry.id, "skipping private or deleted playlist entry");
            continue;
        }
        if let Some(item) = item_from(entry, source, collection.author.as_deref()) {
            items.push(item);
        }
    }
    Ok(Plan {
        collection,
        items,
        backend: BackendKind::YtDlp,
    })
}

#[cfg(test)]
mod tests {
    use fincast_core::source::classify;

    use super::*;

    macro_rules! fixture {
        ($name:literal) => {
            include_str!(concat!("../../../fixtures/ytdlp/", $name))
        };
    }

    fn parse(json: &str, url: &str) -> Plan {
        parse_dump(json, &classify(url).unwrap()).unwrap()
    }

    #[test]
    fn rss_feed_recorded_from_real_ytdlp() {
        let plan = parse(
            fixture!("rss-feed.json"),
            "https://feeds.example.org/feed.xml",
        );
        assert_eq!(plan.backend, BackendKind::YtDlp);
        assert_eq!(
            plan.collection.id,
            "feed:https://feeds.example.org/feed.xml"
        );
        assert_eq!(plan.collection.title, "Fincast Fixture Show");
        assert_eq!(plan.collection.kind, CollectionKind::Feed);
        assert_eq!(plan.collection.source, SourceKind::Other);

        let ids: Vec<&str> = plan.items.iter().map(|item| item.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "guid:fixture-ep-3",
                "guid:fixture-ep-2",
                "guid:fixture-ep-1"
            ]
        );
        let first = &plan.items[0];
        assert_eq!(first.title, "Episode 3: Über Wasser – \"Finale\"?");
        assert_eq!(
            first.media_url, "https://feeds.example.org/audio/tone-3s.m4a",
            "smuggled data removed"
        );
        assert_eq!(first.published, Some(1_704_261_600));
        assert_eq!(first.published_date().unwrap().to_string(), "2024-01-03");
        assert_eq!(first.duration_secs, Some(3.0));
        assert_eq!(first.drm, DrmStatus::Unknown);
    }

    #[test]
    fn apple_show_feed_gets_the_show_id() {
        let source = Source {
            url: "https://feeds.example.org/feed.xml".into(),
            kind: SourceRef::ApplePodcast {
                show_id: "1200361736".into(),
                episode_id: None,
            },
        };
        let plan = parse_dump(fixture!("rss-feed.json"), &source).unwrap();
        assert_eq!(plan.collection.id, "apple:show:1200361736");
        assert_eq!(plan.collection.kind, CollectionKind::Feed);
        assert_eq!(plan.collection.source, SourceKind::ApplePodcasts);
    }

    #[test]
    fn youtube_playlist_keeps_order_and_skips_private_entries() {
        let url = "https://www.youtube.com/playlist?list=PLfixture0000000000000000000000001";
        let plan = parse(fixture!("youtube-playlist.json"), url);
        assert_eq!(
            plan.collection.id,
            "youtube:playlist:PLfixture0000000000000000000000001"
        );
        assert_eq!(plan.collection.title, "Swim Set: Long & Steady");
        assert_eq!(plan.collection.author.as_deref(), Some("Fixture Curator"));
        assert_eq!(plan.collection.kind, CollectionKind::Playlist);

        let titles: Vec<&str> = plan.items.iter().map(|item| item.title.as_str()).collect();
        assert_eq!(
            titles,
            [
                "Opening Theme (Live)",
                "Zweites Stück: “Wellen”",
                "Closing Track"
            ]
        );
        let first = &plan.items[0];
        assert_eq!(first.id, "youtube:aaaaaaaaaa1");
        assert_eq!(
            first.media_url,
            "https://www.youtube.com/watch?v=aaaaaaaaaa1"
        );
        assert_eq!(first.author.as_deref(), Some("Artist One"));
        assert_eq!(first.duration_secs, Some(215.0));
        assert_eq!(first.published, None, "flat playlists carry no dates");
        assert_eq!(plan.items[1].duration_secs, Some(187.5));
    }

    #[test]
    fn youtube_channel_is_a_feed_named_after_the_channel() {
        let plan = parse(
            fixture!("youtube-channel.json"),
            "https://www.youtube.com/@fixturetalks",
        );
        assert_eq!(
            plan.collection.id,
            "youtube:channel:UCfixturechannel000000aa"
        );
        assert_eq!(plan.collection.title, "Fixture Talks");
        assert_eq!(plan.collection.kind, CollectionKind::Feed);
        assert_eq!(plan.items.len(), 3);
        assert_eq!(
            plan.items[0].author, None,
            "same as the collection's author"
        );
    }

    #[test]
    fn channel_home_page_is_rejected_with_advice() {
        let source = Source {
            url: "https://www.youtube.com/@fixturetalks".into(),
            kind: SourceRef::YouTube(YouTubeRef::Other),
        };
        let error = parse_dump(fixture!("youtube-channel-home.json"), &source).unwrap_err();
        assert!(error.is_unsupported());
        assert!(error.to_string().contains("/videos"), "{error}");
    }

    #[test]
    fn youtube_single_video_is_filed_under_its_channel() {
        let plan = parse(
            fixture!("youtube-video.json"),
            "https://youtu.be/fixtureVid1",
        );
        assert_eq!(
            plan.collection.id,
            "youtube:channel:UCfixturechannel000000aa"
        );
        assert_eq!(plan.collection.title, "Fixture Talks");
        assert_eq!(plan.collection.kind, CollectionKind::Single);
        assert_eq!(plan.items.len(), 1);
        let item = &plan.items[0];
        assert_eq!(item.id, "youtube:fixtureVid1");
        assert_eq!(item.title, "Why Swimmers Count Strokes: A Short Talk");
        assert_eq!(
            item.media_url,
            "https://www.youtube.com/watch?v=fixtureVid1"
        );
        assert_eq!(item.published_date().unwrap().to_string(), "2024-06-01");
        assert_eq!(item.duration_secs, Some(912.0));
        assert_eq!(item.drm, DrmStatus::Unknown);
    }

    #[test]
    fn drm_is_detected_in_the_plan() {
        let plan = parse(
            fixture!("youtube-video-drm.json"),
            "https://youtu.be/fixtureDrm1",
        );
        assert_eq!(plan.items[0].drm, DrmStatus::Protected);
    }

    #[test]
    fn linkedin_post() {
        let url = "https://www.linkedin.com/posts/janeexample_build-times-activity-7123456789012345678-AbCd";
        let plan = parse(fixture!("linkedin-post.json"), url);
        assert_eq!(plan.collection.id, "linkedin:jane example");
        assert_eq!(plan.collection.title, "Jane Example");
        assert_eq!(plan.collection.source, SourceKind::LinkedIn);
        let item = &plan.items[0];
        assert_eq!(item.id, "linkedin:7123456789012345678");
        assert_eq!(
            item.title, "How we cut our build times in half",
            "page-title decoration removed"
        );
        assert_eq!(
            item.media_url, url,
            "fetched through the post page, not the expiring media URL"
        );
        assert_eq!(item.duration_secs, Some(95.4));
    }

    #[test]
    fn linkedin_title_falls_back_to_author_text_and_date() {
        let url = "https://www.linkedin.com/posts/janeexample_build-times-activity-7123456789012345678-AbCd";
        let plan = parse(fixture!("linkedin-post-untitled.json"), url);
        assert_eq!(
            plan.items[0].title,
            "Jane Example - How we cut our build times in half. - 2024-06-03"
        );
    }

    #[test]
    fn apple_episode_is_filed_under_its_show() {
        let url = "https://podcasts.apple.com/us/podcast/episode-42/id1200361736?i=1000671234567";
        let plan = parse(fixture!("apple-episode.json"), url);
        assert_eq!(plan.collection.id, "apple:show:1200361736");
        assert_eq!(plan.collection.title, "Fixture Publisher Daily");
        assert_eq!(plan.collection.kind, CollectionKind::Single);
        let item = &plan.items[0];
        assert_eq!(item.id, "applepodcasts:1000671234567");
        assert_eq!(item.title, "Episode 42: The Long Way Round");
        assert_eq!(item.media_url, url);
        assert_eq!(item.published_date().unwrap().to_string(), "2024-06-04");
    }

    #[test]
    fn tolerates_sparse_and_odd_json() {
        let source = classify("https://example.org/list").unwrap();
        let json = r#"{"_type":"playlist","id":42,"entries":[null,{"url":"https://example.org/a.mp3","id":7,"ie_key":"Generic","duration":"n/a-ignored-below"}]}"#;
        // A wrongly typed field is a backend error, not a panic.
        assert!(matches!(
            parse_dump(json, &source),
            Err(Error::Backend { .. })
        ));

        let json = r#"{"_type":"playlist","id":42,"entries":[null,{"url":"https://example.org/a.mp3","id":7,"ie_key":"Generic"},{"title":"no url"}]}"#;
        let plan = parse_dump(json, &source).unwrap();
        assert_eq!(plan.collection.title, "Untitled collection");
        assert_eq!(plan.items.len(), 1);
        assert_eq!(plan.items[0].id, "generic:7");
        assert_eq!(plan.items[0].title, "Untitled");
    }

    #[test]
    fn garbage_is_a_backend_error() {
        let source = classify("https://example.org/x").unwrap();
        assert!(matches!(
            parse_dump("<html>", &source),
            Err(Error::Backend { .. })
        ));
    }

    #[test]
    fn cleans_linkedin_page_titles() {
        let cases = [
            (
                "Jane Example on LinkedIn: How we cut build times | 12 comments",
                "How we cut build times",
            ),
            (
                "Jane Example on LinkedIn: One | two | 1 comment",
                "One | two",
            ),
            ("Jane Example on LinkedIn: Just text", "Just text"),
            ("A talk about A | B testing", "A talk about A | B testing"),
            ("Something | LinkedIn", "Something"),
            ("Plain title", "Plain title"),
        ];
        for (input, expected) in cases {
            assert_eq!(clean_linkedin_title(input), expected, "{input:?}");
        }
    }

    #[test]
    fn unsmuggles_urls() {
        let (url, guid) = unsmuggle(
            "https://a.example/x.mp3#__youtubedl_smuggle=%7B%22force_videoid%22%3A+%22abc+def%2F1%22%7D",
        );
        assert_eq!(url, "https://a.example/x.mp3");
        assert_eq!(guid.as_deref(), Some("abc def/1"));
        assert_eq!(
            unsmuggle("https://a.example/x.mp3"),
            ("https://a.example/x.mp3".to_owned(), None)
        );
        assert_eq!(
            unsmuggle("https://a.example/x#__youtubedl_smuggle=garbage").1,
            None
        );
    }
}
