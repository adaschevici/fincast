//! Pure core of fincast.
//!
//! Everything in this crate must build for `wasm32-unknown-unknown`: no
//! `std::process`, no `std::fs`, no tokio types. Front ends (CLI, browser
//! extension, GitHub Action) plug their own backends into the pipeline traits.
//!
//! Pipeline: Resolve → Plan → Acquire → Transcode → Tag → Name → Sink.

pub mod date;
pub mod error;
pub mod manifest;
pub mod model;
pub mod naming;
pub mod ordering;
pub mod pipeline;
pub mod profile;
pub mod router;
pub mod source;
pub mod tagging;
pub mod text;

pub use date::Date;
pub use error::{Error, Result, Unsupported};
pub use manifest::{MANIFEST_FILE, Manifest, ManifestItem};
pub use model::{BackendKind, Collection, CollectionKind, DrmStatus, Item, Plan, SourceKind};
pub use ordering::{ArrangeOptions, Order};
pub use pipeline::{
    Acquirer, Media, MediaData, Namer, Resolver, Sink, Tagger, TranscodeRequest, Transcoder,
};
pub use profile::{AudioInfo, AudioProfile, EncodeSettings, TranscodeDecision};
pub use router::{BackendChoice, Router};
pub use source::{Source, SourceRef, SpotifyKind, YouTubeRef};
pub use tagging::{Cover, TrackTags};
