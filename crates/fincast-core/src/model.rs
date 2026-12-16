//! Data model: what a URL resolves to.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::date::Date;

/// The platform a URL belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SourceKind {
    /// podcasts.apple.com
    ApplePodcasts,
    /// open.spotify.com (never downloaded from; public RSS only)
    Spotify,
    /// youtube.com, youtu.be, music.youtube.com
    YouTube,
    /// linkedin.com
    LinkedIn,
    /// Anything else: a podcast RSS feed or a site only yt-dlp knows.
    Other,
}

/// How a collection's items relate to each other. Drives ordering.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CollectionKind {
    /// A chronological series (podcast feed, channel uploads). Oldest first by default.
    Feed,
    /// A curated list. Keeps the list's own order.
    Playlist,
    /// A single item filed under its show, channel or author.
    Single,
}

/// Whether an item's media is protected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DrmStatus {
    /// Known to be freely downloadable.
    Clear,
    /// Protected. fincast refuses these.
    Protected,
    /// Not known yet (decided at acquire time).
    #[default]
    Unknown,
}

/// Which implementation served a stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BackendKind {
    /// fincast's own Rust code.
    Native,
    /// The external yt-dlp program.
    #[serde(rename = "ytdlp")]
    YtDlp,
    /// Recorded in real time while the page played in a browser.
    Record,
}

impl fmt::Display for BackendKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            BackendKind::Native => "native",
            BackendKind::YtDlp => "yt-dlp",
            BackendKind::Record => "recording",
        })
    }
}

/// A show, playlist, channel or author: one folder on the device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Collection {
    /// Stable id, e.g. `apple:show:1200361736`. Folders are matched on this.
    pub id: String,
    /// Display name; becomes the folder name and the album tag.
    pub title: String,
    /// Publisher, channel or author, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    /// See [`CollectionKind`].
    pub kind: CollectionKind,
    /// See [`SourceKind`].
    pub source: SourceKind,
    /// The URL the user gave.
    pub url: String,
}

/// One episode or video.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Item {
    /// Stable id within the collection (feed guid, video id). Used for incremental runs.
    pub id: String,
    /// Display title.
    pub title: String,
    /// Author or channel, when it differs from the collection's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    /// Publication time as a Unix timestamp (seconds, UTC).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published: Option<i64>,
    /// Duration in seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_secs: Option<f64>,
    /// What the episode is about, as plain text (from the feed).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Source media URL or backend handle to pass to the acquirer.
    pub media_url: String,
    /// Human-facing page for the item; written to the comment tag.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_url: Option<String>,
    /// See [`DrmStatus`].
    #[serde(default)]
    pub drm: DrmStatus,
}

impl Item {
    /// Publication date, if known.
    pub fn published_date(&self) -> Option<Date> {
        self.published.map(Date::from_unix)
    }

    /// The URL to record as the item's source.
    pub fn source_url(&self) -> &str {
        self.page_url.as_deref().unwrap_or(&self.media_url)
    }
}

/// The result of resolving one URL: a collection and its ordered items.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    /// The collection.
    pub collection: Collection,
    /// Items in the order they will be numbered.
    pub items: Vec<Item>,
    /// The backend that produced this plan.
    pub backend: BackendKind,
}
