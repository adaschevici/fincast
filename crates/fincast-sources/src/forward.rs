//! Where a feed address leads today.
//!
//! A show that changes its host leaves a forward at the old address. A
//! backend that treats the old address specially (yt-dlp has handlers for
//! some podcast hosts) may not follow it; this module asks the address
//! itself, the way a podcast app would.

use std::time::Duration;

use fincast_core::{BackendKind, Error, Result};

/// Follows the forwards of an address.
#[derive(Debug, Clone)]
pub struct Forwards {
    http: reqwest::Client,
}

impl Forwards {
    /// A client that follows up to ten forwards.
    pub fn new() -> Result<Forwards> {
        let http = reqwest::Client::builder()
            .user_agent(concat!("fincast/", env!("CARGO_PKG_VERSION")))
            .timeout(Duration::from_secs(20))
            .build()
            .map_err(|err| Error::Backend {
                backend: BackendKind::Native,
                message: format!("could not set up HTTP: {err}"),
            })?;
        Ok(Forwards { http })
    }

    /// The address `url` forwards to, when it forwards somewhere else and
    /// something answers there. `None` when it does not forward, or when
    /// nothing useful answers: the caller keeps the error it already has.
    pub async fn follow(&self, url: &str) -> Option<String> {
        let response = self.http.get(url).send().await.ok()?;
        if !response.status().is_success() {
            return None;
        }
        let end = response.url().as_str();
        // The body is not needed: what the address leads to is.
        (!same_address(url, end)).then(|| end.to_owned())
    }
}

/// Whether two addresses are the same but for a trailing slash.
fn same_address(a: &str, b: &str) -> bool {
    a.trim_end_matches('/') == b.trim_end_matches('/')
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;

    #[tokio::test]
    async fn a_forward_is_followed_to_its_end() {
        let server = MockServer::start().await;
        let base = server.uri();
        Mock::given(method("GET"))
            .and(path("/old"))
            .respond_with(
                ResponseTemplate::new(302).insert_header("Location", format!("{base}/between")),
            )
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/between"))
            .respond_with(
                ResponseTemplate::new(301).insert_header("Location", format!("{base}/new.xml")),
            )
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/new.xml"))
            .respond_with(ResponseTemplate::new(200).set_body_string("<rss/>"))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/gone"))
            .respond_with(ResponseTemplate::new(404))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/to-nothing"))
            .respond_with(
                ResponseTemplate::new(302).insert_header("Location", format!("{base}/gone")),
            )
            .mount(&server)
            .await;

        let forwards = Forwards::new().unwrap();
        assert_eq!(
            forwards.follow(&format!("{base}/old")).await,
            Some(format!("{base}/new.xml"))
        );
        // Nothing to say about an address that answers itself, is gone, or
        // forwards to something that is gone.
        assert_eq!(forwards.follow(&format!("{base}/new.xml")).await, None);
        assert_eq!(forwards.follow(&format!("{base}/gone")).await, None);
        assert_eq!(forwards.follow(&format!("{base}/to-nothing")).await, None);
        // Nothing listens here.
        assert_eq!(forwards.follow("http://127.0.0.1:9/feed").await, None);
    }

    #[test]
    fn a_trailing_slash_is_no_other_address() {
        assert!(same_address(
            "https://example.org/feed/",
            "https://example.org/feed"
        ));
        assert!(!same_address(
            "https://example.org/a",
            "https://example.org/b"
        ));
    }
}
