//! Writing the final MP3: fincast's tag followed by the audio, without the
//! tags the input carried.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

use fincast_core::tagging::{ID3V1_LEN, id3v2_tag_len};

/// Byte range of the audio in an MP3 file: after any leading ID3v2 tags and
/// before a trailing ID3v1 tag.
fn audio_range(file: &mut File) -> io::Result<(u64, u64)> {
    let len = file.metadata()?.len();
    let mut start = 0u64;
    let mut header = [0u8; 10];
    while start + 10 <= len {
        file.seek(SeekFrom::Start(start))?;
        file.read_exact(&mut header)?;
        match id3v2_tag_len(&header) {
            Some(tag_len) => start = (start + tag_len as u64).min(len),
            None => break,
        }
    }
    let mut end = len;
    if end - start >= ID3V1_LEN as u64 {
        let mut marker = [0u8; 3];
        file.seek(SeekFrom::Start(end - ID3V1_LEN as u64))?;
        file.read_exact(&mut marker)?;
        if &marker == b"TAG" {
            end -= ID3V1_LEN as u64;
        }
    }
    Ok((start, end))
}

/// Writes `tag` followed by the audio of the MP3 at `source` to `dest`.
///
/// The file is written under a temporary name next to `dest` and renamed
/// into place, so an interrupted run never leaves a half-written MP3 under
/// its final name. Returns the number of bytes written.
pub fn write_tagged(source: &Path, dest: &Path, tag: &[u8]) -> io::Result<u64> {
    let mut input = File::open(source)?;
    let (start, end) = audio_range(&mut input)?;
    input.seek(SeekFrom::Start(start))?;

    let mut partial = dest.as_os_str().to_owned();
    partial.push(".part");
    let partial = Path::new(&partial);
    let result = (|| {
        let mut output = File::create(partial)?;
        output.write_all(tag)?;
        let copied = io::copy(&mut Read::by_ref(&mut input).take(end - start), &mut output)?;
        output.sync_all()?;
        Ok(tag.len() as u64 + copied)
    })();
    match result {
        Ok(written) => {
            std::fs::rename(partial, dest)?;
            Ok(written)
        }
        Err(err) => {
            let _ = std::fs::remove_file(partial);
            Err(err)
        }
    }
}

#[cfg(test)]
mod tests {
    use fincast_core::TrackTags;
    use fincast_core::tagging::encode_id3v23;
    use id3::TagLike;

    use super::*;

    const AUDIO: &[u8] = &[0xFF, 0xFB, 0x90, 0x64, 9, 8, 7, 6, 5, 4, 3, 2, 1];

    fn tag(title: &str) -> Vec<u8> {
        encode_id3v23(&TrackTags {
            title: title.into(),
            ..TrackTags::default()
        })
        .unwrap()
    }

    #[test]
    fn replaces_existing_tags_and_keeps_audio() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("in.mp3");
        let dest = dir.path().join("out.mp3");
        let mut id3v1 = vec![0u8; ID3V1_LEN];
        id3v1[..3].copy_from_slice(b"TAG");
        let mut bytes = tag("Old");
        bytes.extend_from_slice(AUDIO);
        bytes.extend_from_slice(&id3v1);
        std::fs::write(&source, &bytes).unwrap();

        let new_tag = tag("New title");
        let written = write_tagged(&source, &dest, &new_tag).unwrap();

        let output = std::fs::read(&dest).unwrap();
        assert_eq!(written as usize, output.len());
        assert_eq!(output.len(), new_tag.len() + AUDIO.len());
        assert!(output.ends_with(AUDIO));
        assert_eq!(
            id3::Tag::read_from_path(&dest).unwrap().title(),
            Some("New title")
        );
        assert!(!dir.path().join("out.mp3.part").exists());
    }

    #[test]
    fn untagged_input_is_copied_whole() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("in.mp3");
        let dest = dir.path().join("out.mp3");
        std::fs::write(&source, AUDIO).unwrap();
        let new_tag = tag("T");
        write_tagged(&source, &dest, &new_tag).unwrap();
        let output = std::fs::read(&dest).unwrap();
        assert_eq!(&output[new_tag.len()..], AUDIO);
    }

    #[test]
    fn missing_source_leaves_nothing_behind() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("out.mp3");
        assert!(write_tagged(&dir.path().join("nope.mp3"), &dest, &tag("T")).is_err());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn tiny_and_empty_files_do_not_panic() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("in.mp3");
        let dest = dir.path().join("out.mp3");
        for bytes in [&b""[..], &b"ID3"[..], &b"TAG"[..]] {
            std::fs::write(&source, bytes).unwrap();
            let new_tag = tag("T");
            write_tagged(&source, &dest, &new_tag).unwrap();
            assert_eq!(
                std::fs::read(&dest).unwrap().len(),
                new_tag.len() + bytes.len()
            );
        }
    }
}
