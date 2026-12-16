//! How long an MP3 file plays, read from its first frame.
//!
//! `sync --pick` shows the length of every file and of what is picked. The
//! files are fincast's own, so this reads what its encoder writes: an
//! optional ID3v2 tag, then MPEG audio layer III frames, the first of which
//! usually says how many frames there are (the "Xing" or "Info" header).
//! Without that header the length is worked out from the size of the file
//! and the bit rate of the first frame, which is exact for a constant bit
//! rate and a guess for anything else. A file that does not look like an
//! MP3 has no length.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// How far behind the tag the first frame is looked for.
const SEARCH: usize = 16 * 1024;

/// The first frame of an MP3 stream.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Frame {
    /// Bits per second.
    bit_rate: u32,
    /// Samples per second.
    sample_rate: u32,
    /// Samples in one frame.
    samples: u32,
    /// Where the Xing header would start, counted from the frame's start.
    xing_at: usize,
}

/// Reads a frame header: sync word, MPEG version, layer III, rates.
fn frame(header: [u8; 4]) -> Option<Frame> {
    if header[0] != 0xff || header[1] & 0xe0 != 0xe0 {
        return None;
    }
    // 3: MPEG 1, 2: MPEG 2, 0: MPEG 2.5; 1 is not used.
    let version = (header[1] >> 3) & 0b11;
    // 1 is layer III.
    let layer = (header[1] >> 1) & 0b11;
    if version == 1 || layer != 1 {
        return None;
    }
    let first = version == 3;
    let rates: [u32; 15] = if first {
        [
            0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
        ]
    } else {
        [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160]
    };
    let bit_rate = *rates.get(usize::from(header[2] >> 4))? * 1000;
    let sample_rate = match (version, (header[2] >> 2) & 0b11) {
        (3, 0) => 44_100,
        (3, 1) => 48_000,
        (3, 2) => 32_000,
        (2, 0) => 22_050,
        (2, 1) => 24_000,
        (2, 2) => 16_000,
        (0, 0) => 11_025,
        (0, 1) => 12_000,
        (0, 2) => 8_000,
        _ => return None,
    };
    if bit_rate == 0 {
        return None;
    }
    let mono = header[3] >> 6 == 0b11;
    let side_info = match (first, mono) {
        (true, false) => 32,
        (true, true) | (false, false) => 17,
        (false, true) => 9,
    };
    Some(Frame {
        bit_rate,
        sample_rate,
        samples: if first { 1152 } else { 576 },
        xing_at: 4 + side_info,
    })
}

/// The number of frames a Xing or Info header at the start of `bytes` gives.
fn frames(bytes: &[u8]) -> Option<u32> {
    let tag = bytes.get(..4)?;
    if tag != b"Xing" && tag != b"Info" {
        return None;
    }
    let flags = u32::from_be_bytes(bytes.get(4..8)?.try_into().ok()?);
    // Bit 0: the number of frames follows.
    (flags & 1 == 1)
        .then(|| bytes.get(8..12)?.try_into().ok().map(u32::from_be_bytes))
        .flatten()
        .filter(|frames| *frames > 0)
}

/// The size of an ID3v2 tag at the start of a file, if there is one.
fn tag_size(start: &[u8]) -> u64 {
    match start {
        [b'I', b'D', b'3', _, _, flags, a, b, c, d, ..]
            if [a, b, c, d].iter().all(|byte| **byte < 0x80) =>
        {
            let size = [a, b, c, d]
                .iter()
                .fold(0u64, |size, byte| (size << 7) | u64::from(**byte));
            let footer = if flags & 0x10 != 0 { 10 } else { 0 };
            10 + size + footer
        }
        _ => 0,
    }
}

/// Seconds of audio in `audio`, the bytes from the end of the tag on, of a
/// file `audio_size` bytes long from there.
fn seconds_of(audio: &[u8], audio_size: u64) -> Option<f64> {
    let (at, first) = audio.windows(4).enumerate().find_map(|(at, bytes)| {
        let header: [u8; 4] = bytes.try_into().ok()?;
        Some((at, frame(header)?))
    })?;
    let counted = audio.get(at + first.xing_at..).and_then(frames);
    let seconds = match counted {
        Some(frames) => f64::from(frames) * f64::from(first.samples) / f64::from(first.sample_rate),
        None => {
            let bytes = audio_size.saturating_sub(at as u64);
            bytes as f64 * 8.0 / f64::from(first.bit_rate)
        }
    };
    (seconds.is_finite() && seconds > 0.0).then_some(seconds)
}

/// How long the MP3 file at `path` plays, in seconds. `None` when the file
/// cannot be read or does not start like an MP3.
pub fn seconds(path: &Path) -> Option<f64> {
    let mut file = File::open(path).ok()?;
    let size = file.metadata().ok()?.len();
    let mut start = [0u8; 10];
    let read = file.read(&mut start).ok()?;
    let tag = tag_size(&start[..read]);
    if tag >= size {
        return None;
    }
    file.seek(SeekFrom::Start(tag)).ok()?;
    let mut audio = Vec::with_capacity(SEARCH);
    file.take(SEARCH as u64).read_to_end(&mut audio).ok()?;
    seconds_of(&audio, size - tag)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    /// 64 kbit/s, 44.1 kHz, mono, MPEG 1 layer III: fincast's `speech`.
    const SPEECH: [u8; 4] = [0xff, 0xfb, 0x50, 0xc4];
    /// 160 kbit/s, 44.1 kHz, joint stereo: `music`.
    const MUSIC: [u8; 4] = [0xff, 0xfb, 0xa0, 0x64];

    fn close(seconds: Option<f64>, wanted: f64) -> bool {
        seconds.is_some_and(|seconds| (seconds - wanted).abs() < 0.01)
    }

    #[test]
    fn the_first_frame_tells_the_rates() {
        let speech = frame(SPEECH).unwrap();
        assert_eq!(
            (speech.bit_rate, speech.sample_rate, speech.samples),
            (64_000, 44_100, 1152)
        );
        assert_eq!(speech.xing_at, 4 + 17);
        let music = frame(MUSIC).unwrap();
        assert_eq!((music.bit_rate, music.xing_at), (160_000, 4 + 32));
        // 16 kHz mono at 24 kbit/s is MPEG 2: half the samples per frame.
        let low = frame([0xff, 0xf3, 0x38, 0xc4]).unwrap();
        assert_eq!(
            (low.bit_rate, low.sample_rate, low.samples, low.xing_at),
            (24_000, 16_000, 576, 4 + 9)
        );
        // No sync word, layer II, a free or forbidden bit rate.
        for not_a_frame in [
            [0x00, 0xfb, 0x50, 0xc4],
            [0xff, 0xfd, 0x50, 0xc4],
            [0xff, 0xfb, 0x00, 0xc4],
            [0xff, 0xfb, 0xf0, 0xc4],
            [0xff, 0xfb, 0x5c, 0xc4],
        ] {
            assert!(frame(not_a_frame).is_none(), "{not_a_frame:?}");
        }
    }

    #[test]
    fn the_frame_count_gives_the_length() {
        // An "Info" header that counts 2297 frames: 60 seconds at 44.1 kHz.
        let mut audio = SPEECH.to_vec();
        audio.extend([0u8; 17]);
        audio.extend(b"Info");
        audio.extend(1u32.to_be_bytes());
        audio.extend(2297u32.to_be_bytes());
        audio.extend([0u8; 100]);
        // The size of the file does not matter then.
        assert!(close(seconds_of(&audio, 1), 2297.0 * 1152.0 / 44_100.0));
        // "Xing" is the same header in a file with a changing bit rate.
        audio[21..25].copy_from_slice(b"Xing");
        assert!(close(seconds_of(&audio, 1), 2297.0 * 1152.0 / 44_100.0));
        // A header that does not count frames is no help.
        audio[25..29].copy_from_slice(&2u32.to_be_bytes());
        assert!(close(seconds_of(&audio, 480_000), 60.0));
    }

    #[test]
    fn without_a_count_the_size_and_bit_rate_do() {
        let mut audio = MUSIC.to_vec();
        audio.extend([0u8; 200]);
        // 1 200 000 bytes at 160 kbit/s are 60 seconds.
        assert!(close(seconds_of(&audio, 1_200_000), 60.0));
        // Bytes in front of the first frame are not audio.
        let mut padded = vec![0u8; 50];
        padded.extend(&audio);
        assert!(close(seconds_of(&padded, 1_200_050), 60.0));
        assert_eq!(seconds_of(&[0u8; 300], 300), None);
        assert_eq!(seconds_of(&[], 0), None);
    }

    #[test]
    fn a_tag_in_front_is_skipped() {
        // 300 bytes of tag: 0x02 0x2c in seven-bit bytes.
        assert_eq!(tag_size(b"ID3\x03\x00\x00\x00\x00\x02\x2c"), 310);
        assert_eq!(tag_size(b"ID3\x04\x00\x10\x00\x00\x02\x2c"), 320);
        assert_eq!(tag_size(b"\xff\xfb\x50\xc4\x00\x00\x00\x00\x00\x00"), 0);
        assert_eq!(tag_size(b"ID3"), 0);

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.mp3");
        let mut bytes = b"ID3\x03\x00\x00\x00\x00\x02\x2c".to_vec();
        // A tag may hold bytes that look like a frame (a picture, say).
        bytes.extend(SPEECH);
        bytes.extend([0u8; 296]);
        bytes.extend(SPEECH);
        bytes.extend(vec![0u8; 479_996]);
        std::fs::write(&path, &bytes).unwrap();
        assert!(close(seconds(&path), 60.0));

        std::fs::write(&path, b"not audio at all").unwrap();
        assert_eq!(seconds(&path), None);
        assert_eq!(seconds(&dir.path().join("missing.mp3")), None);
    }
}
