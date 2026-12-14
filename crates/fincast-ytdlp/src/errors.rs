//! Turns yt-dlp failures into fincast errors with advice the user can act on.

use fincast_core::{BackendKind, Error, Unsupported};

pub(crate) const DRM_MESSAGE: &str =
    "this item is DRM-protected. fincast never circumvents DRM, so it can't be converted";

/// The most useful line of yt-dlp's stderr: the last `ERROR:` line.
pub(crate) fn last_error_line(stderr: &str) -> String {
    let lines: Vec<&str> = stderr
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let line = lines
        .iter()
        .rev()
        .find(|line| line.starts_with("ERROR:"))
        .or(lines.last())
        .copied()
        .unwrap_or("yt-dlp failed without a message");
    line.trim_start_matches("ERROR:").trim().to_owned()
}

/// Maps the stderr of a failed yt-dlp run to an [`Error`].
pub fn map_failure(stderr: &str) -> Error {
    let detail = last_error_line(stderr);
    let text = stderr.to_ascii_lowercase();
    let has = |needles: &[&str]| needles.iter().any(|needle| text.contains(needle));

    if has(&[
        "drm protected",
        "drm-protected",
        "is drm",
        "widevine",
        "fairplay",
    ]) {
        return Unsupported::Drm(format!("{DRM_MESSAGE} ({detail})")).into();
    }
    if has(&["not a bot"]) {
        return Error::AuthRequired(format!(
            "the site asked this network to sign in to prove it is not a bot. fincast does not \
             work around bot checks: run it from your own computer, or opt in to your own \
             cookies with --cookies FILE or a separate login made with `fincast login`. On a Mac, \
             `fincast record` plays the video in a browser and records it instead, with no \
             cookies involved ({detail})"
        ));
    }
    if has(&[
        "sign in",
        "login required",
        "logged-in",
        "members-only",
        "members only",
        "join this channel",
        "private video",
        "age-restricted",
        "confirm your age",
        "requires authentication",
        "use --cookies",
        "requires payment",
    ]) {
        return Error::AuthRequired(format!(
            "this item needs a signed-in account. If your own account can play it, pass your \
             cookies with --cookies FILE or make a separate login with `fincast login`. On a Mac, \
             `fincast record` plays it in a browser where you are signed in and records it \
             instead, with no cookies involved. fincast will not bypass the restriction ({detail})"
        ));
    }
    if has(&["unsupported url"]) {
        return Unsupported::Url(detail).into();
    }
    if has(&[
        "video unavailable",
        "is unavailable",
        "has been removed",
        "does not exist",
        "http error 404",
        "http error 410",
    ]) {
        return Error::Unavailable(detail);
    }
    Error::Backend {
        backend: BackendKind::YtDlp,
        message: detail,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_known_failures() {
        enum Kind {
            Drm,
            Auth,
            UnsupportedUrl,
            Unavailable,
            Backend,
        }
        let cases = [
            (
                "ERROR: [youtube] abc: This video is DRM protected",
                Kind::Drm,
            ),
            (
                "ERROR: [Some] 1: The requested content is DRM-protected.",
                Kind::Drm,
            ),
            (
                "ERROR: [youtube] abc: Sign in to confirm you’re not a bot. Use --cookies-from-browser or --cookies for the authentication.",
                Kind::Auth,
            ),
            (
                "ERROR: [youtube] abc: Sign in to confirm your age. This video may be inappropriate for some users.",
                Kind::Auth,
            ),
            (
                "ERROR: [youtube] abc: Join this channel to get access to members-only content like this video.",
                Kind::Auth,
            ),
            (
                "ERROR: [youtube] abc: Private video. Sign in if you've been granted access to this video",
                Kind::Auth,
            ),
            (
                "ERROR: [LinkedIn] 1: This video is only available for registered users. Use --cookies for the authentication",
                Kind::Auth,
            ),
            (
                "ERROR: Unsupported URL: https://example.org/page",
                Kind::UnsupportedUrl,
            ),
            (
                "ERROR: [youtube] abc: Video unavailable. This video has been removed by the uploader",
                Kind::Unavailable,
            ),
            (
                "ERROR: [generic] Unable to download webpage: HTTP Error 404: Not Found",
                Kind::Unavailable,
            ),
            (
                "WARNING: something\nERROR: [youtube] abc: Unable to extract player response",
                Kind::Backend,
            ),
            (
                "ERROR: [youtube] abc: Requested format is not available",
                Kind::Backend,
            ),
            (
                "ERROR: [generic] Unable to download blog index page",
                Kind::Backend,
            ),
            ("", Kind::Backend),
        ];
        for (stderr, kind) in cases {
            let error = map_failure(stderr);
            let ok = match kind {
                Kind::Drm => error.is_drm(),
                Kind::Auth => matches!(error, Error::AuthRequired(_)),
                Kind::UnsupportedUrl => matches!(error, Error::Unsupported(Unsupported::Url(_))),
                Kind::Unavailable => matches!(error, Error::Unavailable(_)),
                Kind::Backend => matches!(
                    error,
                    Error::Backend {
                        backend: BackendKind::YtDlp,
                        ..
                    }
                ),
            };
            assert!(ok, "{stderr:?} mapped to {error:?}");
        }
    }

    #[test]
    fn bot_check_message_does_not_promise_evasion() {
        let error = map_failure("ERROR: [youtube] x: Sign in to confirm you're not a bot.");
        let message = error.to_string();
        assert!(
            message.contains("does not work around bot checks"),
            "{message}"
        );
        assert!(message.contains("--cookies"), "{message}");
    }

    #[test]
    fn picks_the_last_error_line() {
        let stderr = "WARNING: a\nERROR: first\nsome trailing note\nERROR: second\n\n";
        assert_eq!(last_error_line(stderr), "second");
        assert_eq!(last_error_line("just a line"), "just a line");
        assert_eq!(last_error_line(""), "yt-dlp failed without a message");
    }
}
