//! Output profiles for the OpenSwim Pro and the "do we need to re-encode?" rule.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::error::Error;
use crate::model::SourceKind;

/// Target encoding for one profile. Always MP3, constant bitrate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct EncodeSettings {
    /// Constant bitrate in kbit/s.
    pub bitrate_kbps: u32,
    /// 1 = mono, 2 = stereo.
    pub channels: u8,
    /// Sample rate in Hz.
    pub sample_rate: u32,
}

/// Named output profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AudioProfile {
    /// Spoken word: MP3 CBR 64 kbps mono, 44.1 kHz.
    Speech,
    /// Music: MP3 CBR 160 kbps stereo, 44.1 kHz.
    Music,
    /// Keep MP3 input as it is and only retag.
    Source,
}

impl AudioProfile {
    /// Every profile, for help texts.
    pub const ALL: [AudioProfile; 3] = [
        AudioProfile::Speech,
        AudioProfile::Music,
        AudioProfile::Source,
    ];

    /// Encoder settings; `None` for [`AudioProfile::Source`].
    pub fn settings(self) -> Option<EncodeSettings> {
        match self {
            AudioProfile::Speech => Some(EncodeSettings {
                bitrate_kbps: 64,
                channels: 1,
                sample_rate: 44_100,
            }),
            AudioProfile::Music => Some(EncodeSettings {
                bitrate_kbps: 160,
                channels: 2,
                sample_rate: 44_100,
            }),
            AudioProfile::Source => None,
        }
    }

    /// The default profile for a platform: speech for podcasts, feeds and
    /// LinkedIn, music for YouTube (it cannot be told apart from talks, and
    /// the music profile is the one that does not hurt either).
    pub fn default_for(source: SourceKind) -> AudioProfile {
        match source {
            SourceKind::YouTube => AudioProfile::Music,
            SourceKind::ApplePodcasts
            | SourceKind::Spotify
            | SourceKind::LinkedIn
            | SourceKind::Other => AudioProfile::Speech,
        }
    }

    /// The profile's name as used on the command line.
    pub fn as_str(self) -> &'static str {
        match self {
            AudioProfile::Speech => "speech",
            AudioProfile::Music => "music",
            AudioProfile::Source => "source",
        }
    }
}

impl fmt::Display for AudioProfile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for AudioProfile {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text.trim().to_ascii_lowercase().as_str() {
            "speech" => Ok(AudioProfile::Speech),
            "music" => Ok(AudioProfile::Music),
            "source" => Ok(AudioProfile::Source),
            other => Err(Error::Invalid(format!(
                "unknown profile '{other}' (expected speech, music or source)"
            ))),
        }
    }
}

/// What a probe found in an input file's first audio stream.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioInfo {
    /// Codec name as reported by the prober, e.g. `mp3`, `aac`, `opus`.
    pub codec: String,
    /// Channel count.
    pub channels: u8,
    /// Sample rate in Hz.
    pub sample_rate: u32,
    /// Bitrate in bit/s, when known.
    pub bitrate_bps: Option<u32>,
    /// Duration in seconds, when known.
    pub duration_secs: Option<f64>,
}

/// Outcome of [`decide`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TranscodeDecision {
    /// The input already fits: keep the audio bytes and only retag.
    Copy,
    /// Re-encode with these settings.
    Encode(EncodeSettings),
}

/// Decides whether `input` must be re-encoded for `profile`.
///
/// An MP3 that is already at or below the profile's bitrate and channel count,
/// at the profile's sample rate, is kept as it is: re-encoding would only lose
/// quality. With the `source` profile every MP3 is kept; other formats are
/// encoded with the music settings because the device-safe output is MP3.
/// `force_encode` is for filters such as loudness normalization.
pub fn decide(input: &AudioInfo, profile: AudioProfile, force_encode: bool) -> TranscodeDecision {
    let is_mp3 = input.codec.eq_ignore_ascii_case("mp3");
    let Some(target) = profile.settings() else {
        let fallback = EncodeSettings {
            bitrate_kbps: 160,
            channels: 2,
            sample_rate: 44_100,
        };
        return if is_mp3 && !force_encode {
            TranscodeDecision::Copy
        } else {
            TranscodeDecision::Encode(fallback)
        };
    };
    if force_encode || !is_mp3 {
        return TranscodeDecision::Encode(target);
    }
    // Allow 5% slack: probers report container overhead with the stream.
    let bitrate_fits = input
        .bitrate_bps
        .is_some_and(|bps| u64::from(bps) * 100 <= u64::from(target.bitrate_kbps) * 1000 * 105);
    if bitrate_fits && input.channels <= target.channels && input.sample_rate == target.sample_rate
    {
        TranscodeDecision::Copy
    } else {
        TranscodeDecision::Encode(target)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(codec: &str, channels: u8, sample_rate: u32, kbps: Option<u32>) -> AudioInfo {
        AudioInfo {
            codec: codec.into(),
            channels,
            sample_rate,
            bitrate_bps: kbps.map(|k| k * 1000),
            duration_secs: Some(60.0),
        }
    }

    const SPEECH: EncodeSettings = EncodeSettings {
        bitrate_kbps: 64,
        channels: 1,
        sample_rate: 44_100,
    };
    const MUSIC: EncodeSettings = EncodeSettings {
        bitrate_kbps: 160,
        channels: 2,
        sample_rate: 44_100,
    };

    #[test]
    fn profile_settings_match_the_spec() {
        assert_eq!(AudioProfile::Speech.settings(), Some(SPEECH));
        assert_eq!(AudioProfile::Music.settings(), Some(MUSIC));
        assert_eq!(AudioProfile::Source.settings(), None);
    }

    #[test]
    fn default_profile_per_source() {
        assert_eq!(
            AudioProfile::default_for(SourceKind::ApplePodcasts),
            AudioProfile::Speech
        );
        assert_eq!(
            AudioProfile::default_for(SourceKind::LinkedIn),
            AudioProfile::Speech
        );
        assert_eq!(
            AudioProfile::default_for(SourceKind::Other),
            AudioProfile::Speech
        );
        assert_eq!(
            AudioProfile::default_for(SourceKind::YouTube),
            AudioProfile::Music
        );
    }

    #[test]
    fn parses_and_prints_names() {
        for profile in AudioProfile::ALL {
            assert_eq!(
                profile.to_string().parse::<AudioProfile>().unwrap(),
                profile
            );
        }
        assert_eq!(
            " Speech ".parse::<AudioProfile>().unwrap(),
            AudioProfile::Speech
        );
        assert!("flac".parse::<AudioProfile>().is_err());
    }

    #[test]
    fn decision_table() {
        use AudioProfile::{Music, Source, Speech};
        use TranscodeDecision::{Copy, Encode};
        let cases = [
            // Already fits: retag only.
            (info("mp3", 1, 44_100, Some(64)), Speech, false, Copy),
            (info("mp3", 1, 44_100, Some(48)), Speech, false, Copy),
            (info("mp3", 1, 44_100, Some(66)), Speech, false, Copy),
            (info("mp3", 2, 44_100, Some(128)), Music, false, Copy),
            (info("mp3", 1, 44_100, Some(64)), Music, false, Copy),
            // Typical podcast enclosure: 128 kbps stereo, too big for speech.
            (
                info("mp3", 2, 44_100, Some(128)),
                Speech,
                false,
                Encode(SPEECH),
            ),
            (
                info("mp3", 1, 44_100, Some(96)),
                Speech,
                false,
                Encode(SPEECH),
            ),
            (
                info("mp3", 1, 48_000, Some(64)),
                Speech,
                false,
                Encode(SPEECH),
            ),
            (info("mp3", 1, 44_100, None), Speech, false, Encode(SPEECH)),
            (
                info("mp3", 2, 44_100, Some(320)),
                Music,
                false,
                Encode(MUSIC),
            ),
            // Not MP3: always encode.
            (
                info("aac", 1, 44_100, Some(48)),
                Speech,
                false,
                Encode(SPEECH),
            ),
            (
                info("opus", 2, 48_000, Some(128)),
                Music,
                false,
                Encode(MUSIC),
            ),
            // Source profile: keep any MP3, encode the rest with music settings.
            (info("mp3", 2, 48_000, Some(320)), Source, false, Copy),
            (info("MP3", 2, 48_000, None), Source, false, Copy),
            (
                info("aac", 2, 44_100, Some(128)),
                Source,
                false,
                Encode(MUSIC),
            ),
            // Filters force an encode.
            (
                info("mp3", 1, 44_100, Some(64)),
                Speech,
                true,
                Encode(SPEECH),
            ),
            (
                info("mp3", 2, 44_100, Some(128)),
                Source,
                true,
                Encode(MUSIC),
            ),
        ];
        for (input, profile, force, expected) in cases {
            assert_eq!(
                decide(&input, profile, force),
                expected,
                "{input:?} {profile} force={force}"
            );
        }
    }
}
