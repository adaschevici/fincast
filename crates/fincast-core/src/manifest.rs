//! The per-folder manifest (`.fincast.json`) that makes re-runs incremental.

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::model::{BackendKind, Collection};

/// File name of the manifest inside each output folder.
pub const MANIFEST_FILE: &str = ".fincast.json";

/// Current manifest format version.
pub const MANIFEST_VERSION: u32 = 1;

/// One converted item.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ManifestItem {
    /// The item's stable id (see [`crate::Item::id`]).
    pub id: String,
    /// The item's number within the folder.
    pub index: u32,
    /// Title at conversion time.
    pub title: String,
    /// Files written for this item (several when split).
    pub files: Vec<String>,
    /// Publication time (Unix seconds).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published: Option<i64>,
    /// Where the audio came from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_url: Option<String>,
    /// Which backend fetched it.
    pub backend: BackendKind,
    /// When it was converted (Unix seconds).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub converted_at: Option<i64>,
}

/// What fincast has already put into one folder.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    /// Format version.
    pub version: u32,
    /// The collection this folder holds.
    pub collection: Collection,
    /// Converted items, in conversion order.
    #[serde(default)]
    pub items: Vec<ManifestItem>,
}

impl Manifest {
    /// An empty manifest for a new folder.
    pub fn new(collection: Collection) -> Manifest {
        Manifest {
            version: MANIFEST_VERSION,
            collection,
            items: Vec::new(),
        }
    }

    /// Parses a manifest, rejecting formats newer than this build understands.
    pub fn from_json(text: &str) -> Result<Manifest> {
        let manifest: Manifest = serde_json::from_str(text)
            .map_err(|err| Error::Invalid(format!("{MANIFEST_FILE} is not valid: {err}")))?;
        if manifest.version > MANIFEST_VERSION {
            return Err(Error::Invalid(format!(
                "{MANIFEST_FILE} has format version {} but this fincast only understands up to {MANIFEST_VERSION}; update fincast",
                manifest.version
            )));
        }
        Ok(manifest)
    }

    /// Serializes the manifest as pretty JSON.
    pub fn to_json(&self) -> Result<String> {
        serde_json::to_string_pretty(self)
            .map(|mut text| {
                text.push('\n');
                text
            })
            .map_err(|err| Error::Io(format!("could not serialize {MANIFEST_FILE}: {err}")))
    }

    /// Whether an item was already converted into this folder.
    pub fn contains(&self, item_id: &str) -> bool {
        self.items.iter().any(|item| item.id == item_id)
    }

    /// Highest number used so far (0 for an empty folder).
    pub fn last_index(&self) -> u32 {
        self.items.iter().map(|item| item.index).max().unwrap_or(0)
    }

    /// Newest publication time among converted items.
    pub fn newest_published(&self) -> Option<i64> {
        self.items.iter().filter_map(|item| item.published).max()
    }

    /// Records a converted item, replacing an earlier record with the same id.
    pub fn record(&mut self, item: ManifestItem) {
        self.items.retain(|existing| existing.id != item.id);
        self.items.push(item);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{CollectionKind, SourceKind};

    fn collection() -> Collection {
        Collection {
            id: "apple:show:1".into(),
            title: "The Show".into(),
            author: Some("Publisher".into()),
            kind: CollectionKind::Feed,
            source: SourceKind::ApplePodcasts,
            url: "https://podcasts.apple.com/us/podcast/the-show/id1".into(),
        }
    }

    fn item(id: &str, index: u32, published: Option<i64>) -> ManifestItem {
        ManifestItem {
            id: id.into(),
            index,
            title: format!("Episode {index}"),
            files: vec![format!("{index:03} - Episode {index}.mp3")],
            published,
            source_url: None,
            backend: BackendKind::YtDlp,
            converted_at: Some(1_700_000_000),
        }
    }

    #[test]
    fn round_trips_through_json() {
        let mut manifest = Manifest::new(collection());
        manifest.record(item("a", 1, Some(100)));
        manifest.record(item("b", 2, None));
        let json = manifest.to_json().unwrap();
        assert!(json.ends_with('\n'));
        assert!(json.contains("\"backend\": \"ytdlp\""));
        assert!(json.contains("\"source\": \"apple-podcasts\""));
        assert_eq!(Manifest::from_json(&json).unwrap(), manifest);
    }

    #[test]
    fn tracks_indexes_and_membership() {
        let mut manifest = Manifest::new(collection());
        assert_eq!(manifest.last_index(), 0);
        assert_eq!(manifest.newest_published(), None);
        manifest.record(item("a", 1, Some(100)));
        manifest.record(item("b", 2, Some(300)));
        manifest.record(item("c", 5, Some(200)));
        assert!(manifest.contains("b"));
        assert!(!manifest.contains("z"));
        assert_eq!(manifest.last_index(), 5);
        assert_eq!(manifest.newest_published(), Some(300));
    }

    #[test]
    fn recording_twice_replaces() {
        let mut manifest = Manifest::new(collection());
        manifest.record(item("a", 1, None));
        manifest.record(item("a", 1, Some(5)));
        assert_eq!(manifest.items.len(), 1);
        assert_eq!(manifest.items[0].published, Some(5));
    }

    #[test]
    fn rejects_garbage_and_future_versions() {
        assert!(Manifest::from_json("not json").is_err());
        let mut manifest = Manifest::new(collection());
        manifest.version = MANIFEST_VERSION + 1;
        let json = serde_json::to_string(&manifest).unwrap();
        let err = Manifest::from_json(&json).unwrap_err();
        assert!(err.to_string().contains("update fincast"), "{err}");
    }
}
