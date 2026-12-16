//! Native source resolvers.
//!
//! In this version the only native piece is the Apple Podcasts lookup that
//! turns a show id into the publisher's public RSS feed URL. Full native
//! podcast, YouTube and LinkedIn resolvers follow in later versions;
//! until then the yt-dlp backend does the rest.

#[cfg(feature = "podcast")]
pub mod apple;
#[cfg(feature = "podcast")]
pub mod forward;
