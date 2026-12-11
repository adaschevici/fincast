//! The local-directory sink and the per-folder manifest on disk.

use std::path::{Path, PathBuf};

use async_trait::async_trait;
use fincast_audio::mp3file::write_tagged;
use fincast_core::tagging::audio_range;
use fincast_core::{
    Collection, Error, MANIFEST_FILE, Manifest, Media, MediaData, Namer, Result, Sink, naming,
};

/// Writes finished files under a root directory.
pub struct DirSink {
    root: PathBuf,
}

impl DirSink {
    pub fn new(root: impl Into<PathBuf>) -> DirSink {
        DirSink { root: root.into() }
    }
}

fn io_error(action: &str, path: &Path, err: std::io::Error) -> Error {
    Error::Io(format!("could not {action} {}: {err}", path.display()))
}

#[async_trait(?Send)]
impl Sink for DirSink {
    async fn store(&self, folder: &str, file: &str, tag: &[u8], audio: &Media) -> Result<String> {
        let dir = self.root.join(folder);
        std::fs::create_dir_all(&dir).map_err(|err| io_error("create", &dir, err))?;
        let dest = dir.join(file);
        match &audio.data {
            MediaData::Stored(source) => {
                write_tagged(Path::new(source), &dest, tag)
                    .map_err(|err| io_error("write", &dest, err))?;
            }
            MediaData::Bytes(bytes) => {
                let mut output = tag.to_vec();
                output.extend_from_slice(&bytes[audio_range(bytes)]);
                std::fs::write(&dest, output).map_err(|err| io_error("write", &dest, err))?;
            }
        }
        Ok(dest.to_string_lossy().into_owned())
    }
}

/// Finds the folder that already holds `collection` (matched by the id in its
/// manifest), or picks the next free `NN Name` folder.
pub fn open_folder(
    root: &Path,
    collection: &Collection,
    namer: &dyn Namer,
) -> Result<(String, Manifest)> {
    std::fs::create_dir_all(root).map_err(|err| io_error("create", root, err))?;
    let mut highest = 0;
    let entries = std::fs::read_dir(root).map_err(|err| io_error("read", root, err))?;
    for entry in entries {
        let entry = entry.map_err(|err| io_error("read", root, err))?;
        if !entry.path().is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if let Some(index) = naming::folder_index(&name) {
            highest = highest.max(index);
        }
        match load_manifest(&entry.path()) {
            Ok(Some(manifest)) if manifest.collection.id == collection.id => {
                return Ok((name, manifest));
            }
            Ok(_) => {}
            Err(error) => tracing::warn!(folder = %name, %error, "ignoring unreadable manifest"),
        }
    }
    let name = namer.folder(highest + 1, collection);
    Ok((name, Manifest::new(collection.clone())))
}

/// Reads a folder's manifest, if it has one.
pub fn load_manifest(folder: &Path) -> Result<Option<Manifest>> {
    let path = folder.join(MANIFEST_FILE);
    match std::fs::read_to_string(&path) {
        Ok(text) => Manifest::from_json(&text).map(Some),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(io_error("read", &path, err)),
    }
}

/// Writes a folder's manifest (to a temporary file first, then renamed).
pub fn save_manifest(folder: &Path, manifest: &Manifest) -> Result<()> {
    std::fs::create_dir_all(folder).map_err(|err| io_error("create", folder, err))?;
    let path = folder.join(MANIFEST_FILE);
    let temporary = folder.join(format!("{MANIFEST_FILE}.tmp"));
    std::fs::write(&temporary, manifest.to_json()?)
        .map_err(|err| io_error("write", &temporary, err))?;
    std::fs::rename(&temporary, &path).map_err(|err| io_error("write", &path, err))
}

#[cfg(test)]
mod tests {
    use fincast_core::pipeline::DeviceNamer;
    use fincast_core::{CollectionKind, SourceKind};

    use super::*;

    fn collection(id: &str, title: &str) -> Collection {
        Collection {
            id: id.into(),
            title: title.into(),
            author: None,
            kind: CollectionKind::Feed,
            source: SourceKind::Other,
            url: "https://example.org".into(),
        }
    }

    #[test]
    fn folders_are_numbered_and_found_again_by_collection_id() {
        let root = tempfile::tempdir().unwrap();
        let first = collection("feed:a", "Show A");
        let (name, manifest) = open_folder(root.path(), &first, &DeviceNamer).unwrap();
        assert_eq!(name, "01 Show A");
        save_manifest(&root.path().join(&name), &manifest).unwrap();

        let (name, _) =
            open_folder(root.path(), &collection("feed:b", "Show B"), &DeviceNamer).unwrap();
        assert_eq!(name, "02 Show B");
        save_manifest(
            &root.path().join(&name),
            &Manifest::new(collection("feed:b", "Show B")),
        )
        .unwrap();

        // Same id, new title: the existing folder is reused, not renamed.
        let (name, _) = open_folder(
            root.path(),
            &collection("feed:a", "Show A (renamed)"),
            &DeviceNamer,
        )
        .unwrap();
        assert_eq!(name, "01 Show A");
    }

    #[test]
    fn foreign_numbered_folders_are_not_reused_or_overwritten() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("07 My own music")).unwrap();
        std::fs::create_dir(root.path().join("notes")).unwrap();
        let (name, _) =
            open_folder(root.path(), &collection("feed:a", "Show A"), &DeviceNamer).unwrap();
        assert_eq!(name, "08 Show A");
    }

    #[test]
    fn broken_manifest_is_ignored() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("01 Broken");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join(MANIFEST_FILE), "{ not json").unwrap();
        let (name, _) =
            open_folder(root.path(), &collection("feed:a", "Show A"), &DeviceNamer).unwrap();
        assert_eq!(name, "02 Show A");
    }

    #[tokio::test]
    async fn stores_in_memory_audio_with_the_new_tag() {
        let root = tempfile::tempdir().unwrap();
        let sink = DirSink::new(root.path());
        let audio = Media {
            data: MediaData::Bytes(vec![0xFF, 0xFB, 1, 2, 3]),
            format: Some("mp3".into()),
        };
        let stored = sink
            .store("01 Show", "001 - A.mp3", b"TAGBYTES", &audio)
            .await
            .unwrap();
        assert_eq!(
            std::fs::read(stored).unwrap(),
            b"TAGBYTES\xFF\xFB\x01\x02\x03"
        );
    }
}
