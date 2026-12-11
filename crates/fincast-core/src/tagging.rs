//! ID3v2.3 tags.
//!
//! v2.3 with UTF-16 text is the most widely understood variant on small
//! players. The tag is produced as a standalone byte block that a sink writes
//! in front of the MPEG audio, after dropping any tags the input carried.

use id3::frame::{Comment, Picture, PictureType};
use id3::{Frame, Tag, TagLike, Version};

use crate::date::Date;
use crate::error::{Error, Result};

/// Cover art for the optional `APIC` frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cover {
    /// MIME type, e.g. `image/jpeg`.
    pub mime_type: String,
    /// Encoded image bytes (keep it small: 300 px JPEG at most).
    pub data: Vec<u8>,
}

/// Everything fincast writes into a file's tag.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TrackTags {
    /// `TIT2`
    pub title: String,
    /// `TPE1`
    pub artist: Option<String>,
    /// `TALB`: show or playlist name.
    pub album: Option<String>,
    /// `TRCK` number.
    pub track: Option<u32>,
    /// `TRCK` total.
    pub total_tracks: Option<u32>,
    /// `TYER` + `TDAT` (the v2.3 spelling of a date).
    pub date: Option<Date>,
    /// `COMM`: where the audio came from.
    pub source_url: Option<String>,
    /// `APIC`; off by default because the device has no screen.
    pub cover: Option<Cover>,
}

/// Encodes `tags` as a complete ID3v2.3 tag.
pub fn encode_id3v23(tags: &TrackTags) -> Result<Vec<u8>> {
    let mut tag = Tag::new();
    tag.set_title(tags.title.as_str());
    if let Some(artist) = &tags.artist {
        tag.set_artist(artist.as_str());
    }
    if let Some(album) = &tags.album {
        tag.set_album(album.as_str());
    }
    match (tags.track, tags.total_tracks) {
        (Some(track), Some(total)) => {
            tag.add_frame(Frame::text("TRCK", format!("{track}/{total}")))
        }
        (Some(track), None) => tag.add_frame(Frame::text("TRCK", track.to_string())),
        _ => None,
    };
    if let Some(date) = tags.date {
        tag.add_frame(Frame::text("TYER", format!("{:04}", date.year)));
        tag.add_frame(Frame::text(
            "TDAT",
            format!("{:02}{:02}", date.day, date.month),
        ));
    }
    if let Some(url) = &tags.source_url {
        tag.add_frame(Comment {
            lang: "eng".to_owned(),
            description: String::new(),
            text: url.clone(),
        });
    }
    if let Some(cover) = &tags.cover {
        tag.add_frame(Picture {
            mime_type: cover.mime_type.clone(),
            picture_type: PictureType::CoverFront,
            description: String::new(),
            data: cover.data.clone(),
        });
    }
    let mut encoded = Vec::new();
    tag.write_to(&mut encoded, Version::Id3v23)
        .map_err(|err| Error::Tag(err.to_string()))?;
    Ok(encoded)
}

/// Length of the ID3v2 tag described by a 10-byte header, footer included.
///
/// Returns `None` when `header` does not start an ID3v2 tag.
pub fn id3v2_tag_len(header: &[u8]) -> Option<usize> {
    if header.len() < 10 || &header[..3] != b"ID3" {
        return None;
    }
    let size_bytes = &header[6..10];
    if header[3] == 0xFF || header[4] == 0xFF || size_bytes.iter().any(|b| b & 0x80 != 0) {
        return None;
    }
    let size = size_bytes
        .iter()
        .fold(0usize, |acc, b| (acc << 7) | usize::from(*b));
    let footer = if header[5] & 0x10 != 0 { 10 } else { 0 };
    Some(10 + size + footer)
}

/// The byte range of `data` that holds audio: everything after leading ID3v2
/// tags and before a trailing ID3v1 tag.
pub fn audio_range(data: &[u8]) -> std::ops::Range<usize> {
    let mut start = 0;
    while let Some(len) = data.get(start..).and_then(id3v2_tag_len) {
        start = (start + len).min(data.len());
        if start == data.len() {
            break;
        }
    }
    let mut end = data.len();
    if end - start >= ID3V1_LEN && &data[end - ID3V1_LEN..end - ID3V1_LEN + 3] == b"TAG" {
        end -= ID3V1_LEN;
    }
    start..end
}

/// Size of an ID3v1 tag at the very end of a file.
pub const ID3V1_LEN: usize = 128;

/// Replaces whatever tags `mp3` carries with `tags`.
pub fn retag(mp3: &[u8], tags: &TrackTags) -> Result<Vec<u8>> {
    let mut output = encode_id3v23(tags)?;
    output.extend_from_slice(&mp3[audio_range(mp3)]);
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_tags() -> TrackTags {
        TrackTags {
            title: "Épisode 12: Grüße".into(),
            artist: Some("Jörg Example".into()),
            album: Some("The Show".into()),
            track: Some(12),
            total_tracks: Some(40),
            date: Date::new(2024, 3, 9),
            source_url: Some("https://example.org/ep/12".into()),
            cover: None,
        }
    }

    /// A few bytes that look like the start of MPEG audio.
    const AUDIO: &[u8] = &[0xFF, 0xFB, 0x90, 0x64, 1, 2, 3, 4, 5, 6, 7, 8];

    #[test]
    fn writes_id3v23_and_reads_back() {
        let encoded = encode_id3v23(&sample_tags()).unwrap();
        assert_eq!(&encoded[..5], b"ID3\x03\x00", "ID3v2.3 header");
        assert_eq!(id3v2_tag_len(&encoded), Some(encoded.len()));

        let tag = Tag::read_from2(std::io::Cursor::new(&encoded)).unwrap();
        assert_eq!(tag.version(), Version::Id3v23);
        assert_eq!(tag.title(), Some("Épisode 12: Grüße"));
        assert_eq!(tag.artist(), Some("Jörg Example"));
        assert_eq!(tag.album(), Some("The Show"));
        assert_eq!(tag.track(), Some(12));
        assert_eq!(tag.total_tracks(), Some(40));
        assert_eq!(tag.year(), Some(2024));
        assert_eq!(
            tag.get("TDAT").and_then(|f| f.content().text()),
            Some("0903")
        );
        let comment = tag.comments().next().unwrap();
        assert_eq!(comment.text, "https://example.org/ep/12");
        assert_eq!(comment.lang, "eng");
        assert!(tag.pictures().next().is_none(), "no cover by default");
    }

    #[test]
    fn text_frames_are_utf16() {
        let encoded = encode_id3v23(&sample_tags()).unwrap();
        let position = encoded.windows(4).position(|w| w == b"TIT2").unwrap();
        // Frame header is 10 bytes; the first content byte is the encoding.
        assert_eq!(encoded[position + 10], 0x01, "UTF-16 with BOM");
    }

    #[test]
    fn minimal_tags_only_have_a_title() {
        let tags = TrackTags {
            title: "Only".into(),
            ..TrackTags::default()
        };
        let encoded = encode_id3v23(&tags).unwrap();
        let tag = Tag::read_from2(std::io::Cursor::new(&encoded)).unwrap();
        assert_eq!(tag.frames().count(), 1);
        assert_eq!(tag.title(), Some("Only"));
    }

    #[test]
    fn cover_is_written_when_asked() {
        let mut tags = sample_tags();
        tags.cover = Some(Cover {
            mime_type: "image/jpeg".into(),
            data: vec![0xFF, 0xD8, 0xFF],
        });
        let encoded = encode_id3v23(&tags).unwrap();
        let tag = Tag::read_from2(std::io::Cursor::new(&encoded)).unwrap();
        let picture = tag.pictures().next().unwrap();
        assert_eq!(picture.mime_type, "image/jpeg");
        assert_eq!(picture.picture_type, PictureType::CoverFront);
        assert_eq!(picture.data, vec![0xFF, 0xD8, 0xFF]);
    }

    #[test]
    fn retag_replaces_old_tags() {
        let old = encode_id3v23(&TrackTags {
            title: "Old".into(),
            ..TrackTags::default()
        })
        .unwrap();
        let mut id3v1 = vec![0u8; ID3V1_LEN];
        id3v1[..3].copy_from_slice(b"TAG");
        let mut file = old.clone();
        file.extend_from_slice(&old); // some files carry two leading tags
        file.extend_from_slice(AUDIO);
        file.extend_from_slice(&id3v1);

        assert_eq!(&file[audio_range(&file)], AUDIO);

        let retagged = retag(&file, &sample_tags()).unwrap();
        let tag = Tag::read_from2(std::io::Cursor::new(&retagged)).unwrap();
        assert_eq!(tag.title(), Some("Épisode 12: Grüße"));
        assert!(retagged.ends_with(AUDIO), "audio kept, ID3v1 dropped");
        let new_tag_len = id3v2_tag_len(&retagged).unwrap();
        assert_eq!(retagged.len(), new_tag_len + AUDIO.len());
    }

    #[test]
    fn untagged_audio_is_left_whole() {
        assert_eq!(audio_range(AUDIO), 0..AUDIO.len());
        assert_eq!(audio_range(&[]), 0..0);
    }

    #[test]
    fn tag_len_parses_headers() {
        // 257 bytes of frames: syncsafe 0x00 0x00 0x02 0x01.
        assert_eq!(id3v2_tag_len(b"ID3\x04\x00\x00\x00\x00\x02\x01"), Some(267));
        // Footer flag adds 10 bytes.
        assert_eq!(id3v2_tag_len(b"ID3\x04\x00\x10\x00\x00\x02\x01"), Some(277));
        assert_eq!(
            id3v2_tag_len(b"ID3\x04\x00\x00\x00\x00\x80\x01"),
            None,
            "not syncsafe"
        );
        assert_eq!(id3v2_tag_len(b"ID3"), None);
        assert_eq!(id3v2_tag_len(AUDIO), None);
    }

    #[test]
    fn truncated_tag_does_not_panic() {
        let mut data = b"ID3\x03\x00\x00\x00\x00\x02\x01".to_vec();
        data.extend_from_slice(&[0; 5]);
        assert_eq!(audio_range(&data), data.len()..data.len());
    }
}
