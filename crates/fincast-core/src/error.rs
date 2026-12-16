//! Error types shared by every stage of the pipeline.

use crate::model::BackendKind;

/// Result alias used across fincast libraries.
pub type Result<T> = std::result::Result<T, Error>;

/// Content or URLs fincast will not or cannot handle. Maps to exit code 3.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Unsupported {
    /// The content is protected. fincast never circumvents DRM.
    #[error("{0}")]
    Drm(String),
    /// The URL is not something any backend understands.
    #[error("unsupported URL: {0}")]
    Url(String),
    /// Planned but not available in this version, or no backend can serve it.
    #[error("{0}")]
    NotYet(String),
}

/// Errors produced by the pipeline.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum Error {
    /// See [`Unsupported`].
    #[error(transparent)]
    Unsupported(#[from] Unsupported),
    /// The platform wants a signed-in session. Only the user's own cookies
    /// (opt-in) can help; fincast never evades bot checks or logins.
    #[error("{0}")]
    AuthRequired(String),
    /// The item does not exist, was removed, or is private.
    #[error("{0}")]
    Unavailable(String),
    /// A backend failed in a way that another backend might not.
    #[error("{backend} backend failed: {message}")]
    Backend {
        /// Which backend reported the failure.
        backend: BackendKind,
        /// Human-readable reason.
        message: String,
    },
    /// A required external tool is missing or broken.
    #[error("{0}")]
    Tool(String),
    /// A required external tool could not be started at all: it is not
    /// installed. Nothing else in the run can work either, so a run stops at
    /// the first of these instead of reporting it for every link.
    #[error("{0}")]
    ToolMissing(String),
    /// Bad input from the user (URL, date, option value).
    #[error("{0}")]
    Invalid(String),
    /// Reading or writing data failed.
    #[error("{0}")]
    Io(String),
    /// Writing tags failed.
    #[error("could not write ID3 tags: {0}")]
    Tag(String),
}

impl Error {
    /// True for DRM and other "we will not do this" outcomes (exit code 3).
    pub fn is_unsupported(&self) -> bool {
        matches!(self, Error::Unsupported(_))
    }

    /// True when the content is protected.
    pub fn is_drm(&self) -> bool {
        matches!(self, Error::Unsupported(Unsupported::Drm(_)))
    }

    /// True when no other link or item of the run can work either.
    pub fn stops_the_run(&self) -> bool {
        matches!(self, Error::ToolMissing(_))
    }

    /// Whether the router may try the next backend after this error.
    ///
    /// DRM, sign-in walls and missing items are final: a different backend
    /// must not be used to get around them.
    pub fn allows_fallback(&self) -> bool {
        match self {
            Error::Unsupported(Unsupported::Drm(_)) => false,
            Error::Unsupported(_) => true,
            Error::Backend { .. } => true,
            Error::AuthRequired(_)
            | Error::Unavailable(_)
            | Error::Tool(_)
            | Error::ToolMissing(_)
            | Error::Invalid(_)
            | Error::Io(_)
            | Error::Tag(_) => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drm_never_falls_back() {
        let drm = Error::from(Unsupported::Drm("protected".into()));
        assert!(drm.is_unsupported());
        assert!(drm.is_drm());
        assert!(!drm.allows_fallback());
    }

    #[test]
    fn backend_and_unsupported_url_fall_back() {
        let backend = Error::Backend {
            backend: BackendKind::Native,
            message: "boom".into(),
        };
        assert!(backend.allows_fallback());
        assert!(Error::from(Unsupported::Url("x".into())).allows_fallback());
        assert!(!Error::AuthRequired("sign in".into()).allows_fallback());
    }
}
