//! Audio for fincast: probing, transcoding to the output profiles, and
//! writing tagged MP3 files.
//!
//! In this version transcoding runs the user's own `ffmpeg` (feature
//! `ffmpeg`, on by default). fincast does not link or bundle ffmpeg or any
//! MP3 encoder, which keeps fincast's own binaries permissively licensed; see
//! `docs/licensing.md`.

#[cfg(feature = "ffmpeg")]
mod ffmpeg;
pub mod mp3file;

#[cfg(feature = "ffmpeg")]
pub use ffmpeg::{FFMPEG_INSTALL_HINT, Ffmpeg, MP3_ENCODER};
