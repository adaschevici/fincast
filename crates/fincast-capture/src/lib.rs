//! Real-time recording: the sound one program plays, written to a WAV file.
//!
//! This is the third way fincast gets audio, next to its own code and yt-dlp.
//! Nothing is downloaded: a browser plays the page as it would for a person,
//! and a small helper asks the operating system for a copy of what that one
//! browser sends to the speakers. No cookies leave the browser and nothing
//! is attached to it.
//!
//! The pieces:
//!
//! * [`protocol`]: the messages the helper writes to its standard output.
//! * [`tap`]: starts the helper and turns its output into [`Event`]s.
//! * [`record`](mod@record): decides where the recording starts and ends
//!   (first sound, lasting silence) and writes the WAV file.
//! * [`tracks`]: cuts a long recording into the songs it holds, while it is
//!   being made.
//! * [`session`]: reads which page a Firefox profile of fincast's is showing.
//! * [`helper`]: where the helper program comes from.
//! * [`wav`] and [`tone`]: the file format, and a test tone for self-checks.
//!
//! Only the helper is specific to macOS (Core Audio process taps, macOS
//! 14.2 or later). Everything in Rust runs anywhere, which is how it is
//! tested: a stand-in helper replays a prepared stream.

pub mod helper;
pub mod protocol;
pub mod record;
pub mod session;
pub mod tap;
pub mod tone;
pub mod tracks;
pub mod wav;

pub use protocol::Message;
pub use record::{Next, Progress, Reach, Recording, Settings, Stage, Stop, record, record_watched};
pub use tap::{Event, Tap};

/// What can go wrong while recording.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// This build or this computer cannot record.
    #[error("{0}")]
    Unavailable(String),
    /// The helper could not be started or stopped working.
    #[error("{0}")]
    Helper(String),
    /// Nothing audible arrived.
    #[error("{0}")]
    NoSound(String),
    /// A recording could not be cut into its songs.
    #[error("{0}")]
    Tracks(String),
    /// The helper sent something that is not part of the protocol.
    #[error("the recorder sent data fincast does not understand: {0}")]
    Protocol(String),
    /// A file could not be written.
    #[error("{context}: {source}")]
    Io {
        /// What was being done.
        context: String,
        /// The underlying error.
        source: std::io::Error,
    },
}

impl Error {
    pub(crate) fn io(context: impl Into<String>) -> impl FnOnce(std::io::Error) -> Error {
        let context = context.into();
        move |source| Error::Io { context, source }
    }
}

/// Result alias for this crate.
pub type Result<T> = std::result::Result<T, Error>;
