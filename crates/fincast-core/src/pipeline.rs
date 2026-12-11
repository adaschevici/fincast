//! The pipeline stages, each a trait:
//!
//! ```text
//! Input URL ─► Resolve ─► Plan ─► Acquire ─► Transcode ─► Tag ─► Name ─► Sink
//! ```
//!
//! The async traits are `?Send` so the same definitions work on a
//! single-threaded native runtime and in a browser.

use async_trait::async_trait;

use crate::error::Result;
use crate::model::{BackendKind, Collection, Item, Plan};
use crate::naming;
use crate::profile::AudioProfile;
use crate::tagging::{self, TrackTags};

/// Where a piece of media currently lives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MediaData {
    /// Held in memory (browser, tests).
    Bytes(Vec<u8>),
    /// Stored by the backend; the string is a locator only that backend
    /// family understands (a file path on native targets).
    Stored(String),
}

/// Media handed from one stage to the next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Media {
    /// The data or where to find it.
    pub data: MediaData,
    /// Container or codec hint such as `mp3` or `m4a`, when known.
    pub format: Option<String>,
}

/// Turns a URL into a [`Plan`].
#[async_trait(?Send)]
pub trait Resolver {
    /// Which backend this is.
    fn backend(&self) -> BackendKind;
    /// Resolves `url`.
    async fn resolve(&self, url: &str) -> Result<Plan>;
}

/// Fetches one item's media.
#[async_trait(?Send)]
pub trait Acquirer {
    /// Which backend this is.
    fn backend(&self) -> BackendKind;
    /// Fetches `item`.
    async fn acquire(&self, item: &Item) -> Result<Media>;
}

/// What the transcoder should produce.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TranscodeRequest {
    /// Target profile.
    pub profile: AudioProfile,
    /// Loudness-normalize (EBU R128, about -16 LUFS).
    pub normalize: bool,
    /// Split into chunks of this many minutes.
    pub split_minutes: Option<u32>,
}

/// Turns acquired media into untagged MP3 matching a profile.
#[async_trait(?Send)]
pub trait Transcoder {
    /// Returns one MP3, or several when splitting. Implementations skip
    /// re-encoding when the input already satisfies the profile.
    async fn transcode(&self, input: &Media, request: &TranscodeRequest) -> Result<Vec<Media>>;
}

/// Encodes tags as a byte block to put in front of the audio.
pub trait Tagger {
    /// Encodes `tags`.
    fn encode(&self, tags: &TrackTags) -> Result<Vec<u8>>;
}

/// Produces folder and file names.
pub trait Namer {
    /// Folder for the `index`-th collection in an output directory.
    fn folder(&self, index: u32, collection: &Collection) -> String;
    /// File for item number `index`; `part` is `(number, total)` when split.
    fn file(&self, index: u32, width: usize, title: &str, part: Option<(u32, u32)>) -> String;
}

/// Where finished files go.
#[async_trait(?Send)]
pub trait Sink {
    /// Stores `audio` with `tag` in front of it as `folder/file`, replacing
    /// any tags the audio carried. Returns where it ended up.
    async fn store(&self, folder: &str, file: &str, tag: &[u8], audio: &Media) -> Result<String>;
}

/// The standard tagger: ID3v2.3 with UTF-16 text.
#[derive(Debug, Clone, Copy, Default)]
pub struct Id3v23Tagger;

impl Tagger for Id3v23Tagger {
    fn encode(&self, tags: &TrackTags) -> Result<Vec<u8>> {
        tagging::encode_id3v23(tags)
    }
}

/// The standard namer: `NN Collection/` and `NNN - Title.mp3`.
#[derive(Debug, Clone, Copy, Default)]
pub struct DeviceNamer;

impl Namer for DeviceNamer {
    fn folder(&self, index: u32, collection: &Collection) -> String {
        naming::folder_name(index, &collection.title)
    }

    fn file(&self, index: u32, width: usize, title: &str, part: Option<(u32, u32)>) -> String {
        naming::file_name(index, width, title, part)
    }
}
