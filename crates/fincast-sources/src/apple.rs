//! Apple Podcasts: show id → public RSS feed, through the iTunes Lookup API.
//!
//! This is the same public lookup podcast apps use. Shows without a public
//! feed (Apple Podcasts Subscriptions, Apple-hosted exclusives) are reported
//! as unsupported; fincast does not try to reach their audio another way.

use std::time::Duration;

use fincast_core::{BackendKind, Error, Result, Unsupported};
use serde::Deserialize;

/// Production endpoint of the iTunes Lookup API.
pub const ITUNES_BASE_URL: &str = "https://itunes.apple.com";

/// What the lookup knows about a show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppleShow {
    /// The numeric show id.
    pub id: String,
    /// Show title.
    pub title: String,
    /// Publisher.
    pub author: Option<String>,
    /// The publisher's public RSS feed.
    pub feed_url: String,
}

#[derive(Debug, Deserialize)]
struct LookupResponse {
    #[serde(default)]
    results: Vec<LookupResult>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LookupResult {
    kind: Option<String>,
    collection_name: Option<String>,
    track_name: Option<String>,
    artist_name: Option<String>,
    feed_url: Option<String>,
}

/// Client for the iTunes Lookup API.
#[derive(Debug, Clone)]
pub struct ItunesClient {
    base_url: String,
    http: reqwest::Client,
}

impl ItunesClient {
    /// A client for the real API.
    pub fn new() -> Result<ItunesClient> {
        ItunesClient::with_base_url(ITUNES_BASE_URL)
    }

    /// A client for another endpoint (tests).
    pub fn with_base_url(base_url: &str) -> Result<ItunesClient> {
        let http = reqwest::Client::builder()
            .user_agent(concat!("fincast/", env!("CARGO_PKG_VERSION")))
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|err| backend_error(format!("could not set up HTTP: {err}")))?;
        Ok(ItunesClient {
            base_url: base_url.trim_end_matches('/').to_owned(),
            http,
        })
    }

    /// Looks up the public feed of the show with numeric id `show_id`.
    pub async fn lookup_show(&self, show_id: &str) -> Result<AppleShow> {
        if show_id.is_empty() || !show_id.bytes().all(|b| b.is_ascii_digit()) {
            return Err(Error::Invalid(format!(
                "not an Apple Podcasts show id: {show_id}"
            )));
        }
        let url = format!("{}/lookup?id={show_id}&entity=podcast", self.base_url);
        let response =
            self.http.get(&url).send().await.map_err(|err| {
                backend_error(format!("Apple lookup failed: {}", err.without_url()))
            })?;
        let status = response.status();
        if !status.is_success() {
            return Err(backend_error(format!(
                "Apple lookup answered HTTP {status}"
            )));
        }
        let body: LookupResponse = response.json().await.map_err(|err| {
            backend_error(format!(
                "Apple lookup sent an unexpected answer: {}",
                err.without_url()
            ))
        })?;
        parse_lookup(show_id, body)
    }
}

fn backend_error(message: String) -> Error {
    Error::Backend {
        backend: BackendKind::Native,
        message,
    }
}

fn parse_lookup(show_id: &str, body: LookupResponse) -> Result<AppleShow> {
    let show = body
        .results
        .into_iter()
        .find(|result| result.kind.as_deref() == Some("podcast"))
        .ok_or_else(|| {
            Error::Unavailable(format!("Apple Podcasts has no show with id {show_id}"))
        })?;
    let title = show
        .collection_name
        .or(show.track_name)
        .filter(|title| !title.trim().is_empty())
        .unwrap_or_else(|| format!("Apple Podcasts show {show_id}"));
    let feed_url = show
        .feed_url
        .filter(|url| url.starts_with("http://") || url.starts_with("https://"));
    let Some(feed_url) = feed_url else {
        return Err(Unsupported::Drm(format!(
            "\"{title}\" has no public RSS feed: it is only distributed inside Apple Podcasts \
             (for example a paid Apple Podcasts Subscription). fincast does not download \
             protected audio, so it can't be converted. If the publisher offers a public feed \
             elsewhere, pass that feed's URL instead"
        ))
        .into());
    };
    tracing::debug!(show_id, %feed_url, "apple lookup found public feed");
    Ok(AppleShow {
        id: show_id.to_owned(),
        title,
        author: show.artist_name,
        feed_url,
    })
}

#[cfg(test)]
mod tests {
    use wiremock::matchers::{method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;

    macro_rules! fixture {
        ($name:literal) => {
            include_str!(concat!("../../../fixtures/itunes/", $name))
        };
    }

    async fn server_with(id: &str, response: ResponseTemplate) -> MockServer {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/lookup"))
            .and(query_param("id", id))
            .and(query_param("entity", "podcast"))
            .respond_with(response)
            .expect(1)
            .mount(&server)
            .await;
        server
    }

    fn json(body: &str) -> ResponseTemplate {
        // The real API answers `text/javascript`; reqwest must not care.
        ResponseTemplate::new(200).set_body_raw(body, "text/javascript; charset=utf-8")
    }

    #[tokio::test]
    async fn finds_the_public_feed() {
        let server = server_with("1200361736", json(fixture!("lookup-show.json"))).await;
        let client = ItunesClient::with_base_url(&server.uri()).unwrap();
        let show = client.lookup_show("1200361736").await.unwrap();
        assert_eq!(
            show,
            AppleShow {
                id: "1200361736".into(),
                title: "Fixture Publisher Daily".into(),
                author: Some("Fixture Publisher".into()),
                feed_url: "https://feeds.example.org/daily.xml".into(),
            }
        );
    }

    #[tokio::test]
    async fn show_without_public_feed_is_unsupported_with_a_clear_message() {
        let server = server_with("1555555555", json(fixture!("lookup-no-feed.json"))).await;
        let client = ItunesClient::with_base_url(&server.uri()).unwrap();
        let error = client.lookup_show("1555555555").await.unwrap_err();
        assert!(error.is_drm(), "{error:?}");
        let message = error.to_string();
        assert!(message.contains("Members Only Stories"), "{message}");
        assert!(message.contains("no public RSS feed"), "{message}");
    }

    #[tokio::test]
    async fn unknown_show_is_unavailable() {
        let server = server_with("42", json(fixture!("lookup-empty.json"))).await;
        let client = ItunesClient::with_base_url(&server.uri()).unwrap();
        let error = client.lookup_show("42").await.unwrap_err();
        assert!(matches!(error, Error::Unavailable(_)), "{error:?}");
    }

    #[tokio::test]
    async fn server_errors_are_backend_errors() {
        let server = server_with("7", ResponseTemplate::new(503)).await;
        let client = ItunesClient::with_base_url(&server.uri()).unwrap();
        let error = client.lookup_show("7").await.unwrap_err();
        assert!(
            matches!(
                error,
                Error::Backend {
                    backend: BackendKind::Native,
                    ..
                }
            ),
            "{error:?}"
        );
        assert!(error.allows_fallback());
    }

    #[tokio::test]
    async fn garbage_answers_are_backend_errors() {
        let server = server_with("8", json("<html>busy</html>")).await;
        let client = ItunesClient::with_base_url(&server.uri()).unwrap();
        let error = client.lookup_show("8").await.unwrap_err();
        assert!(matches!(error, Error::Backend { .. }), "{error:?}");
    }

    #[tokio::test]
    async fn rejects_non_numeric_ids_without_a_request() {
        let client = ItunesClient::with_base_url("http://127.0.0.1:9").unwrap();
        for bad in ["", "abc", "12&callback=x", "12/../x"] {
            assert!(
                matches!(client.lookup_show(bad).await, Err(Error::Invalid(_))),
                "{bad:?}"
            );
        }
    }
}
