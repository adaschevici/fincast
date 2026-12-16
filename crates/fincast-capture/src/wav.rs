//! Writing 16-bit PCM WAV files.
//!
//! The recording is only an intermediate file: ffmpeg turns it into MP3
//! right afterwards, so 16 bits are plenty.

use std::fs::File;
use std::io::{BufWriter, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use crate::{Error, Result};

pub(crate) const HEADER_BYTES: u64 = 44;
/// A WAV file counts its size in 32 bits.
const LARGEST_DATA_BYTES: u64 = u32::MAX as u64 - HEADER_BYTES;

/// A WAV file being written.
#[derive(Debug)]
pub struct WavWriter {
    file: BufWriter<File>,
    path: PathBuf,
    sample_rate: u32,
    channels: u16,
    frames: u64,
}

impl WavWriter {
    /// Starts a new file, replacing one that exists.
    pub fn create(path: &Path, sample_rate: u32, channels: u16) -> Result<WavWriter> {
        let context = || format!("could not write {}", path.display());
        let mut file = BufWriter::new(File::create(path).map_err(Error::io(context()))?);
        // The sizes are filled in by `finish`.
        file.write_all(&header(sample_rate, channels, 0))
            .map_err(Error::io(context()))?;
        Ok(WavWriter {
            file,
            path: path.to_owned(),
            sample_rate,
            channels,
            frames: 0,
        })
    }

    /// Frames written so far.
    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// How many more frames fit into the file.
    pub fn frames_left(&self) -> u64 {
        let frame_bytes = u64::from(self.channels) * 2;
        (LARGEST_DATA_BYTES / frame_bytes).saturating_sub(self.frames)
    }

    /// Appends interleaved samples; a trailing partial frame is dropped.
    pub fn write(&mut self, samples: &[f32]) -> Result<()> {
        let channels = usize::from(self.channels);
        let whole = samples.len() - samples.len() % channels;
        let mut bytes = Vec::with_capacity(whole * 2);
        for sample in &samples[..whole] {
            let scaled = (sample.clamp(-1.0, 1.0) * f32::from(i16::MAX)).round() as i16;
            bytes.extend_from_slice(&scaled.to_le_bytes());
        }
        self.file.write_all(&bytes).map_err(Error::io(format!(
            "could not write {}",
            self.path.display()
        )))?;
        self.frames += (whole / channels) as u64;
        Ok(())
    }

    /// Hands everything written so far to the file, so that it can be read
    /// from there while the recording goes on.
    pub fn flush(&mut self) -> Result<()> {
        self.file.flush().map_err(Error::io(format!(
            "could not write {}",
            self.path.display()
        )))
    }

    /// Completes the file, keeping at most `keep_frames` frames.
    /// Returns the number of frames in the file.
    pub fn finish(self, keep_frames: Option<u64>) -> Result<u64> {
        let WavWriter {
            file,
            path,
            sample_rate,
            channels,
            frames,
        } = self;
        let context = || format!("could not write {}", path.display());
        let frames = keep_frames.map_or(frames, |keep| keep.min(frames));
        let mut file = file
            .into_inner()
            .map_err(|err| Error::io(context())(err.into_error()))?;
        let data_bytes = frames * u64::from(channels) * 2;
        file.set_len(HEADER_BYTES + data_bytes)
            .map_err(Error::io(context()))?;
        file.seek(SeekFrom::Start(0))
            .map_err(Error::io(context()))?;
        file.write_all(&header(sample_rate, channels, data_bytes as u32))
            .map_err(Error::io(context()))?;
        file.sync_all().map_err(Error::io(context()))?;
        Ok(frames)
    }
}

pub(crate) fn header(sample_rate: u32, channels: u16, data_bytes: u32) -> [u8; 44] {
    let block_align = channels * 2;
    let byte_rate = sample_rate * u32::from(block_align);
    let mut header = [0u8; 44];
    header[0..4].copy_from_slice(b"RIFF");
    header[4..8].copy_from_slice(&(36 + data_bytes).to_le_bytes());
    header[8..12].copy_from_slice(b"WAVE");
    header[12..16].copy_from_slice(b"fmt ");
    header[16..20].copy_from_slice(&16u32.to_le_bytes());
    header[20..22].copy_from_slice(&1u16.to_le_bytes()); // PCM
    header[22..24].copy_from_slice(&channels.to_le_bytes());
    header[24..28].copy_from_slice(&sample_rate.to_le_bytes());
    header[28..32].copy_from_slice(&byte_rate.to_le_bytes());
    header[32..34].copy_from_slice(&block_align.to_le_bytes());
    header[34..36].copy_from_slice(&16u16.to_le_bytes());
    header[36..40].copy_from_slice(b"data");
    header[40..44].copy_from_slice(&data_bytes.to_le_bytes());
    header
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u32_at(bytes: &[u8], at: usize) -> u32 {
        u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
    }

    #[test]
    fn writes_a_readable_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.wav");
        let mut wav = WavWriter::create(&path, 44_100, 2).unwrap();
        wav.write(&[0.0, 1.0, -1.0, 0.5, 2.0, -2.0]).unwrap();
        // A partial frame at the end is dropped.
        wav.write(&[0.25, 0.25, 0.25]).unwrap();
        assert_eq!(wav.frames(), 4);
        assert_eq!(wav.finish(None).unwrap(), 4);

        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(bytes.len(), 44 + 4 * 4);
        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(u32_at(&bytes, 4) as usize, bytes.len() - 8);
        assert_eq!(&bytes[8..16], b"WAVEfmt ");
        assert_eq!(u32_at(&bytes, 24), 44_100);
        assert_eq!(u32_at(&bytes, 28), 44_100 * 4);
        assert_eq!(u32_at(&bytes, 40), 16);
        let sample =
            |index: usize| i16::from_le_bytes([bytes[44 + index * 2], bytes[45 + index * 2]]);
        assert_eq!(
            [
                sample(0),
                sample(1),
                sample(2),
                sample(3),
                sample(4),
                sample(5)
            ],
            [0, i16::MAX, -i16::MAX, 16_384, i16::MAX, -i16::MAX],
            "full scale maps to full scale, and too loud is clipped"
        );
    }

    #[test]
    fn finish_can_cut_the_end_off() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("b.wav");
        let mut wav = WavWriter::create(&path, 8_000, 1).unwrap();
        wav.write(&vec![0.1; 8_000]).unwrap();
        assert_eq!(wav.finish(Some(2_000)).unwrap(), 2_000);
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(bytes.len(), 44 + 4_000);
        assert_eq!(u32_at(&bytes, 40), 4_000);

        // Asking to keep more than there is keeps everything.
        let mut wav = WavWriter::create(&path, 8_000, 1).unwrap();
        wav.write(&[0.1; 10]).unwrap();
        assert_eq!(wav.finish(Some(99)).unwrap(), 10);
    }
}
