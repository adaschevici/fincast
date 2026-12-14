//! Decode-and-assert tests for the ffmpeg transcoder.
//!
//! These need `ffmpeg` and `ffprobe` on PATH. Without them the tests skip,
//! unless `FINCAST_REQUIRE_FFMPEG` is set (CI sets it), in which case they fail.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::Command;

use fincast_audio::Ffmpeg;
use fincast_audio::mp3file::write_tagged;
use fincast_core::tagging::encode_id3v23;
use fincast_core::{AudioProfile, Date, Media, MediaData, TrackTags, TranscodeRequest, Transcoder};
use id3::TagLike;
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/audio")
        .join(name)
}

/// Returns false (after saying so) when ffmpeg is missing and not required.
fn ffmpeg_ready() -> bool {
    let found = ["ffmpeg", "ffprobe"].iter().all(|tool| {
        Command::new(tool)
            .arg("-version")
            .output()
            .is_ok_and(|out| out.status.success())
    });
    if !found {
        assert!(
            std::env::var_os("FINCAST_REQUIRE_FFMPEG").is_none(),
            "FINCAST_REQUIRE_FFMPEG is set but ffmpeg/ffprobe are not on PATH"
        );
        eprintln!("skipping: ffmpeg/ffprobe not found on PATH");
    }
    found
}

struct Decoded {
    sample_rate: u32,
    channels: usize,
    seconds: f64,
}

/// Fully decodes an MP3 with symphonia.
fn decode(path: &Path) -> Decoded {
    let stream = MediaSourceStream::new(Box::new(File::open(path).unwrap()), Default::default());
    let mut hint = Hint::new();
    hint.with_extension("mp3");
    let mut format = symphonia::default::get_probe()
        .probe(
            &hint,
            stream,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .expect("output is not a readable MP3");
    let track = format
        .default_track(TrackType::Audio)
        .expect("no audio track");
    let track_id = track.id;
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(
            track.codec_params.as_ref().unwrap().audio().unwrap(),
            &AudioDecoderOptions::default(),
        )
        .expect("not MP3");
    let (mut frames, mut sample_rate, mut channels) = (0u64, 0u32, 0usize);
    loop {
        let packet = match format.next_packet() {
            Ok(Some(packet)) => packet,
            Ok(None) => break,
            Err(err) => panic!("demux error: {err}"),
        };
        if packet.track_id != track_id {
            continue;
        }
        match decoder.decode(&packet) {
            Ok(buffer) => {
                frames += buffer.frames() as u64;
                sample_rate = buffer.spec().rate();
                channels = buffer.num_planes();
            }
            Err(SymphoniaError::DecodeError(_)) => {}
            Err(err) => panic!("decode error: {err}"),
        }
    }
    Decoded {
        sample_rate,
        channels,
        seconds: frames as f64 / f64::from(sample_rate.max(1)),
    }
}

fn stored(path: &Path) -> Media {
    let format = path
        .extension()
        .map(|ext| ext.to_string_lossy().into_owned());
    Media {
        data: MediaData::Stored(path.to_string_lossy().into_owned()),
        format,
    }
}

fn path_of(media: &Media) -> PathBuf {
    match &media.data {
        MediaData::Stored(path) => PathBuf::from(path),
        MediaData::Bytes(_) => panic!("expected a stored file"),
    }
}

fn request(profile: AudioProfile) -> TranscodeRequest {
    TranscodeRequest {
        profile,
        normalize: false,
        split_minutes: None,
    }
}

/// Average bitrate of the audio in kbit/s, from file size and decoded length.
fn kbps(path: &Path, seconds: f64) -> f64 {
    std::fs::metadata(path).unwrap().len() as f64 * 8.0 / seconds / 1000.0
}

#[tokio::test]
async fn aac_becomes_speech_mp3() {
    if !ffmpeg_ready() {
        return;
    }
    let work = tempfile::tempdir().unwrap();
    let ffmpeg = Ffmpeg::new("ffmpeg", "ffprobe", work.path());
    let outputs = ffmpeg
        .transcode(
            &stored(&fixture("tone-3s.m4a")),
            &request(AudioProfile::Speech),
        )
        .await
        .unwrap();
    assert_eq!(outputs.len(), 1);
    let output = path_of(&outputs[0]);
    let decoded = decode(&output);
    assert_eq!(decoded.sample_rate, 44_100);
    assert_eq!(decoded.channels, 1);
    assert!((decoded.seconds - 3.0).abs() < 1.0, "{} s", decoded.seconds);
    let rate = kbps(&output, decoded.seconds);
    assert!(
        (58.0..=70.0).contains(&rate),
        "{rate} kbps, expected CBR 64"
    );

    let info = ffmpeg.probe(&output).await.unwrap();
    assert_eq!(info.codec, "mp3");
    assert_eq!(info.bitrate_bps, Some(64_000));
}

#[tokio::test]
async fn video_keeps_its_sound_and_loses_its_picture() {
    if !ffmpeg_ready() {
        return;
    }
    let work = tempfile::tempdir().unwrap();
    let ffmpeg = Ffmpeg::new("ffmpeg", "ffprobe", work.path());
    let video = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/video/clip-2s.mp4");
    let outputs = ffmpeg
        .transcode(&stored(&video), &request(AudioProfile::Speech))
        .await
        .unwrap();
    assert_eq!(outputs.len(), 1);
    let output = path_of(&outputs[0]);
    let decoded = decode(&output);
    assert_eq!(decoded.sample_rate, 44_100);
    assert_eq!(decoded.channels, 1);
    assert!((decoded.seconds - 2.0).abs() < 1.0, "{} s", decoded.seconds);

    // Exactly one stream is left, and it is the MP3 audio.
    let streams = std::process::Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "stream=codec_type,codec_name",
        ])
        .args(["-of", "csv=p=0"])
        .arg(&output)
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&streams.stdout).trim(), "mp3,audio");
}

#[tokio::test]
async fn opus_becomes_music_mp3() {
    if !ffmpeg_ready() {
        return;
    }
    let work = tempfile::tempdir().unwrap();
    let ffmpeg = Ffmpeg::new("ffmpeg", "ffprobe", work.path());
    let outputs = ffmpeg
        .transcode(
            &stored(&fixture("tone-3s.webm")),
            &request(AudioProfile::Music),
        )
        .await
        .unwrap();
    let output = path_of(&outputs[0]);
    let decoded = decode(&output);
    assert_eq!(decoded.sample_rate, 44_100);
    assert_eq!(decoded.channels, 2);
    assert!((decoded.seconds - 3.0).abs() < 1.0, "{} s", decoded.seconds);
    assert_eq!(
        ffmpeg.probe(&output).await.unwrap().bitrate_bps,
        Some(160_000)
    );
}

#[tokio::test]
async fn big_podcast_mp3_is_reencoded_for_speech_but_kept_for_music_and_source() {
    if !ffmpeg_ready() {
        return;
    }
    let work = tempfile::tempdir().unwrap();
    let ffmpeg = Ffmpeg::new("ffmpeg", "ffprobe", work.path());
    let input = fixture("podcast-128k-stereo-3s.mp3");

    let speech = ffmpeg
        .transcode(&stored(&input), &request(AudioProfile::Speech))
        .await
        .unwrap();
    let speech_path = path_of(&speech[0]);
    assert_ne!(speech_path, input);
    assert_eq!(decode(&speech_path).channels, 1);

    for profile in [AudioProfile::Music, AudioProfile::Source] {
        let kept = ffmpeg
            .transcode(&stored(&input), &request(profile))
            .await
            .unwrap();
        assert_eq!(
            path_of(&kept[0]),
            input,
            "{profile}: no re-encode, same file handed on"
        );
    }
}

#[tokio::test]
async fn speech_ready_mp3_is_not_reencoded() {
    if !ffmpeg_ready() {
        return;
    }
    let work = tempfile::tempdir().unwrap();
    let ffmpeg = Ffmpeg::new("ffmpeg", "ffprobe", work.path());
    let input = fixture("speech-64k-mono-3s.mp3");
    let outputs = ffmpeg
        .transcode(&stored(&input), &request(AudioProfile::Speech))
        .await
        .unwrap();
    assert_eq!(path_of(&outputs[0]), input);
}

#[tokio::test]
async fn normalize_forces_an_encode_and_stays_in_profile() {
    if !ffmpeg_ready() {
        return;
    }
    let work = tempfile::tempdir().unwrap();
    let ffmpeg = Ffmpeg::new("ffmpeg", "ffprobe", work.path());
    let input = fixture("speech-64k-mono-3s.mp3");
    let wanted = TranscodeRequest {
        profile: AudioProfile::Speech,
        normalize: true,
        split_minutes: None,
    };
    let outputs = ffmpeg.transcode(&stored(&input), &wanted).await.unwrap();
    let output = path_of(&outputs[0]);
    assert_ne!(output, input);
    let decoded = decode(&output);
    assert_eq!((decoded.sample_rate, decoded.channels), (44_100, 1));
    assert!((decoded.seconds - 3.0).abs() < 1.0);
}

#[tokio::test]
async fn long_audio_is_split_into_ordered_chunks() {
    if !ffmpeg_ready() {
        return;
    }
    let work = tempfile::tempdir().unwrap();
    // 130 s of tone, generated here to keep the repository small.
    let long = work.path().join("long.m4a");
    let status = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
        ])
        .arg("sine=frequency=440:duration=130:sample_rate=44100")
        .args(["-c:a", "aac", "-b:a", "32k"])
        .arg(&long)
        .status()
        .unwrap();
    assert!(status.success());

    let ffmpeg = Ffmpeg::new("ffmpeg", "ffprobe", work.path());
    let wanted = TranscodeRequest {
        profile: AudioProfile::Speech,
        normalize: false,
        split_minutes: Some(1),
    };
    let parts = ffmpeg.transcode(&stored(&long), &wanted).await.unwrap();
    assert_eq!(parts.len(), 3, "60 s + 60 s + 10 s");
    let lengths: Vec<f64> = parts
        .iter()
        .map(|part| decode(&path_of(part)).seconds)
        .collect();
    assert!((lengths[0] - 60.0).abs() < 1.5, "{lengths:?}");
    assert!((lengths[1] - 60.0).abs() < 1.5, "{lengths:?}");
    assert!((lengths[2] - 10.0).abs() < 1.5, "{lengths:?}");
    let total: f64 = lengths.iter().sum();
    assert!((total - 130.0).abs() < 1.5, "nothing lost: {total}");

    // Shorter than one chunk: no split.
    let short = ffmpeg
        .transcode(&stored(&fixture("tone-3s.m4a")), &wanted)
        .await
        .unwrap();
    assert_eq!(short.len(), 1);
}

#[tokio::test]
async fn retagged_file_decodes_and_carries_only_our_tags() {
    if !ffmpeg_ready() {
        return;
    }
    let work = tempfile::tempdir().unwrap();
    let input = fixture("podcast-128k-stereo-3s.mp3");
    let old = id3::Tag::read_from_path(&input).unwrap();
    assert_eq!(
        old.title(),
        Some("Old embedded title"),
        "fixture carries tags to replace"
    );

    let tags = TrackTags {
        title: "Episode 1: Hello/World".into(),
        artist: Some("Fixture Publisher".into()),
        album: Some("Fincast Fixture Show".into()),
        track: Some(1),
        total_tracks: Some(3),
        date: Date::new(2024, 1, 1),
        source_url: Some("https://feeds.example.org/audio/podcast-128k-stereo-3s.mp3".into()),
        cover: None,
    };
    let dest = work.path().join("001 - Episode 1 Hello World.mp3");
    write_tagged(&input, &dest, &encode_id3v23(&tags).unwrap()).unwrap();

    let tag = id3::Tag::read_from_path(&dest).unwrap();
    assert_eq!(tag.version(), id3::Version::Id3v23);
    assert_eq!(tag.title(), Some("Episode 1: Hello/World"));
    assert_eq!(tag.artist(), Some("Fixture Publisher"));
    assert_eq!(tag.album(), Some("Fincast Fixture Show"));
    assert_eq!((tag.track(), tag.total_tracks()), (Some(1), Some(3)));
    assert_eq!(tag.year(), Some(2024));
    assert_eq!(
        tag.frames().count(),
        7,
        "TIT2 TPE1 TALB TRCK TYER TDAT COMM and nothing else"
    );
    let bytes = std::fs::read(&dest).unwrap();
    assert_ne!(
        &bytes[bytes.len() - 128..bytes.len() - 125],
        b"TAG",
        "ID3v1 dropped"
    );

    let decoded = decode(&dest);
    assert_eq!((decoded.sample_rate, decoded.channels), (44_100, 2));
    assert!((decoded.seconds - 3.0).abs() < 1.0);
}

#[tokio::test]
async fn garbage_input_is_a_clear_error() {
    if !ffmpeg_ready() {
        return;
    }
    let work = tempfile::tempdir().unwrap();
    let junk = work.path().join("junk.mp3");
    std::fs::write(&junk, b"this is not audio").unwrap();
    let ffmpeg = Ffmpeg::new("ffmpeg", "ffprobe", work.path());
    let error = ffmpeg
        .transcode(&stored(&junk), &request(AudioProfile::Speech))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("junk.mp3"), "{error}");
}

#[tokio::test]
async fn missing_ffmpeg_points_to_installation() {
    let work = tempfile::tempdir().unwrap();
    let ffmpeg = Ffmpeg::new(
        "fincast-no-such-ffmpeg",
        "fincast-no-such-ffprobe",
        work.path(),
    );
    let error = ffmpeg.version().await.unwrap_err();
    assert!(error.to_string().contains("install ffmpeg"), "{error}");
}
