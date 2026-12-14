//! A test tone, for checking that recording works without opening a browser.

use std::path::Path;

use crate::Result;
use crate::wav::WavWriter;

/// Sample rate of the test tone.
pub const SAMPLE_RATE: u32 = 44_100;

/// Samples of a 440 Hz tone at a quarter of full scale, mono.
pub fn samples(seconds: f32) -> Vec<f32> {
    let count = (seconds * SAMPLE_RATE as f32) as usize;
    (0..count)
        .map(|index| {
            let time = index as f32 / SAMPLE_RATE as f32;
            0.25 * (2.0 * std::f32::consts::PI * 440.0 * time).sin()
        })
        .collect()
}

/// Writes the tone as a WAV file.
pub fn write(path: &Path, seconds: f32) -> Result<()> {
    let mut wav = WavWriter::create(path, SAMPLE_RATE, 1)?;
    wav.write(&samples(seconds))?;
    wav.finish(None)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tone_is_audible_and_as_long_as_asked() {
        let tone = samples(0.5);
        assert_eq!(tone.len(), 22_050);
        let peak = tone
            .iter()
            .fold(0f32, |peak, sample| peak.max(sample.abs()));
        assert!((0.24..=0.25).contains(&peak), "{peak}");

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tone.wav");
        write(&path, 0.5).unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().len(), 44 + 22_050 * 2);
    }
}
