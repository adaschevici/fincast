//! Backend selection with logged fallback.

use std::fmt;
use std::str::FromStr;

use crate::error::{Error, Result, Unsupported};
use crate::model::{BackendKind, Item, Plan};
use crate::pipeline::{Acquirer, Media, Resolver};

/// The `--backend` option.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BackendChoice {
    /// Native first where available, then yt-dlp.
    #[default]
    Auto,
    /// Only fincast's own code.
    Native,
    /// Only yt-dlp.
    Ytdlp,
    /// Only recording: play the page in a browser and record its sound.
    Record,
}

impl BackendChoice {
    /// Recording takes real time and a person at the computer, so it is never
    /// picked automatically: `auto` leaves it out.
    fn admits(self, backend: BackendKind) -> bool {
        match self {
            BackendChoice::Auto => backend != BackendKind::Record,
            BackendChoice::Native => backend == BackendKind::Native,
            BackendChoice::Ytdlp => backend == BackendKind::YtDlp,
            BackendChoice::Record => backend == BackendKind::Record,
        }
    }
}

impl fmt::Display for BackendChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            BackendChoice::Auto => "auto",
            BackendChoice::Native => "native",
            BackendChoice::Ytdlp => "ytdlp",
            BackendChoice::Record => "record",
        })
    }
}

impl FromStr for BackendChoice {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "auto" => Ok(BackendChoice::Auto),
            "native" => Ok(BackendChoice::Native),
            "ytdlp" | "yt-dlp" => Ok(BackendChoice::Ytdlp),
            "record" => Ok(BackendChoice::Record),
            other => Err(Error::Invalid(format!(
                "unknown backend '{other}' (expected auto, native, ytdlp or record)"
            ))),
        }
    }
}

/// Picks a backend for each resolve and acquire call.
///
/// Backends are tried native-first. On an error that
/// [allows fallback](Error::allows_fallback) the next one is tried and the
/// switch is logged; DRM and sign-in errors are final.
pub struct Router {
    choice: BackendChoice,
    resolvers: Vec<Box<dyn Resolver>>,
    acquirers: Vec<Box<dyn Acquirer>>,
}

impl Router {
    /// A router with no backends.
    pub fn new(choice: BackendChoice) -> Router {
        Router {
            choice,
            resolvers: Vec::new(),
            acquirers: Vec::new(),
        }
    }

    /// The configured `--backend` value.
    pub fn choice(&self) -> BackendChoice {
        self.choice
    }

    /// Adds a resolver backend.
    pub fn with_resolver(mut self, resolver: Box<dyn Resolver>) -> Router {
        self.resolvers.push(resolver);
        self.resolvers
            .sort_by_key(|backend| rank(backend.backend()));
        self
    }

    /// Adds an acquirer backend.
    pub fn with_acquirer(mut self, acquirer: Box<dyn Acquirer>) -> Router {
        self.acquirers.push(acquirer);
        self.acquirers
            .sort_by_key(|backend| rank(backend.backend()));
        self
    }

    fn no_backend(&self, what: &str) -> Error {
        let hint = match self.choice {
            BackendChoice::Native => {
                " (native backends arrive in later versions; use --backend auto or ytdlp)"
            }
            BackendChoice::Record => " (recording is not available on this computer)",
            _ => "",
        };
        Unsupported::NotYet(format!(
            "no {} backend can {what} this source{hint}",
            self.choice
        ))
        .into()
    }

    /// Resolves `url` with the first backend that can.
    pub async fn resolve(&self, url: &str) -> Result<Plan> {
        let mut last_error = None;
        for resolver in self
            .resolvers
            .iter()
            .filter(|r| self.choice.admits(r.backend()))
        {
            let backend = resolver.backend();
            match resolver.resolve(url).await {
                Ok(plan) => {
                    tracing::info!(%backend, url, "resolved");
                    return Ok(plan);
                }
                Err(err) if err.allows_fallback() => {
                    tracing::warn!(%backend, url, error = %err, "resolve failed, trying next backend");
                    last_error = Some(err);
                }
                Err(err) => return Err(err),
            }
        }
        Err(last_error.unwrap_or_else(|| self.no_backend("resolve")))
    }

    /// Acquires `item`, returning the media and the backend that served it.
    pub async fn acquire(&self, item: &Item) -> Result<(Media, BackendKind)> {
        let mut last_error = None;
        for acquirer in self
            .acquirers
            .iter()
            .filter(|a| self.choice.admits(a.backend()))
        {
            let backend = acquirer.backend();
            match acquirer.acquire(item).await {
                Ok(media) => {
                    tracing::info!(%backend, item = %item.id, "acquired");
                    return Ok((media, backend));
                }
                Err(err) if err.allows_fallback() => {
                    tracing::warn!(%backend, item = %item.id, error = %err, "acquire failed, trying next backend");
                    last_error = Some(err);
                }
                Err(err) => return Err(err),
            }
        }
        Err(last_error.unwrap_or_else(|| self.no_backend("fetch")))
    }
}

fn rank(backend: BackendKind) -> u8 {
    match backend {
        BackendKind::Native => 0,
        BackendKind::YtDlp => 1,
        BackendKind::Record => 2,
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use async_trait::async_trait;

    use super::*;
    use crate::model::{Collection, CollectionKind, DrmStatus, SourceKind};
    use crate::pipeline::MediaData;

    struct Fake {
        backend: BackendKind,
        outcome: Result<()>,
        calls: Rc<Cell<u32>>,
    }

    fn fake(backend: BackendKind, outcome: Result<()>) -> (Box<Fake>, Rc<Cell<u32>>) {
        let calls = Rc::new(Cell::new(0));
        (
            Box::new(Fake {
                backend,
                outcome,
                calls: calls.clone(),
            }),
            calls,
        )
    }

    #[async_trait(?Send)]
    impl Resolver for Fake {
        fn backend(&self) -> BackendKind {
            self.backend
        }
        async fn resolve(&self, url: &str) -> Result<Plan> {
            self.calls.set(self.calls.get() + 1);
            self.outcome.clone().map(|()| Plan {
                collection: Collection {
                    id: "c".into(),
                    title: "C".into(),
                    author: None,
                    kind: CollectionKind::Single,
                    source: SourceKind::Other,
                    url: url.into(),
                },
                items: Vec::new(),
                backend: self.backend,
            })
        }
    }

    #[async_trait(?Send)]
    impl Acquirer for Fake {
        fn backend(&self) -> BackendKind {
            self.backend
        }
        async fn acquire(&self, _item: &Item) -> Result<Media> {
            self.calls.set(self.calls.get() + 1);
            self.outcome.clone().map(|()| Media {
                data: MediaData::Bytes(vec![1]),
                format: Some("mp3".into()),
            })
        }
    }

    fn item() -> Item {
        Item {
            id: "i".into(),
            title: "I".into(),
            author: None,
            published: None,
            duration_secs: None,
            description: None,
            media_url: "https://example.org/i".into(),
            page_url: None,
            drm: DrmStatus::Unknown,
        }
    }

    fn broken() -> Error {
        Error::Backend {
            backend: BackendKind::Native,
            message: "extractor broke".into(),
        }
    }

    #[tokio::test]
    async fn auto_prefers_native() {
        let (native, native_calls) = fake(BackendKind::Native, Ok(()));
        let (ytdlp, ytdlp_calls) = fake(BackendKind::YtDlp, Ok(()));
        // Registration order must not matter.
        let router = Router::new(BackendChoice::Auto)
            .with_resolver(ytdlp)
            .with_resolver(native);
        let plan = router.resolve("https://example.org").await.unwrap();
        assert_eq!(plan.backend, BackendKind::Native);
        assert_eq!((native_calls.get(), ytdlp_calls.get()), (1, 0));
    }

    #[tokio::test]
    async fn auto_falls_back_on_recoverable_errors() {
        for error in [broken(), Unsupported::Url("x".into()).into()] {
            let (native, _) = fake(BackendKind::Native, Err(error));
            let (ytdlp, ytdlp_calls) = fake(BackendKind::YtDlp, Ok(()));
            let router = Router::new(BackendChoice::Auto)
                .with_resolver(native)
                .with_resolver(ytdlp);
            let plan = router.resolve("https://example.org").await.unwrap();
            assert_eq!(plan.backend, BackendKind::YtDlp);
            assert_eq!(ytdlp_calls.get(), 1);
        }
    }

    #[tokio::test]
    async fn drm_and_auth_errors_are_final() {
        let finals = [
            Unsupported::Drm("protected".into()).into(),
            Error::AuthRequired("sign in".into()),
        ];
        for error in finals {
            let (native, _) = fake(BackendKind::Native, Err(error.clone()));
            let (ytdlp, ytdlp_calls) = fake(BackendKind::YtDlp, Ok(()));
            let router = Router::new(BackendChoice::Auto)
                .with_acquirer(native)
                .with_acquirer(ytdlp);
            assert_eq!(router.acquire(&item()).await.unwrap_err(), error);
            assert_eq!(ytdlp_calls.get(), 0, "must not route around {error}");
        }
    }

    #[tokio::test]
    async fn recording_is_never_picked_automatically() {
        // Even when everything else fails, `auto` does not start a recording.
        let (ytdlp, _) = fake(BackendKind::YtDlp, Err(broken()));
        let (record, record_calls) = fake(BackendKind::Record, Ok(()));
        let router = Router::new(BackendChoice::Auto)
            .with_acquirer(record)
            .with_acquirer(ytdlp);
        assert_eq!(router.acquire(&item()).await.unwrap_err(), broken());
        assert_eq!(record_calls.get(), 0);

        // Asked for by name, it is the only backend used.
        let (ytdlp, ytdlp_calls) = fake(BackendKind::YtDlp, Ok(()));
        let (record, record_calls) = fake(BackendKind::Record, Ok(()));
        let router = Router::new(BackendChoice::Record)
            .with_acquirer(ytdlp)
            .with_acquirer(record);
        let (_, backend) = router.acquire(&item()).await.unwrap();
        assert_eq!(backend, BackendKind::Record);
        assert_eq!((ytdlp_calls.get(), record_calls.get()), (0, 1));
        assert_eq!(
            "record".parse::<BackendChoice>().unwrap(),
            BackendChoice::Record
        );
    }

    #[tokio::test]
    async fn explicit_choice_uses_only_that_backend() {
        let (native, native_calls) = fake(BackendKind::Native, Err(broken()));
        let (ytdlp, ytdlp_calls) = fake(BackendKind::YtDlp, Ok(()));
        let router = Router::new(BackendChoice::Native)
            .with_acquirer(native)
            .with_acquirer(ytdlp);
        assert_eq!(router.acquire(&item()).await.unwrap_err(), broken());
        assert_eq!((native_calls.get(), ytdlp_calls.get()), (1, 0));

        let (native, native_calls) = fake(BackendKind::Native, Ok(()));
        let (ytdlp, _) = fake(BackendKind::YtDlp, Ok(()));
        let router = Router::new(BackendChoice::Ytdlp)
            .with_acquirer(native)
            .with_acquirer(ytdlp);
        let (_, backend) = router.acquire(&item()).await.unwrap();
        assert_eq!(backend, BackendKind::YtDlp);
        assert_eq!(native_calls.get(), 0);
    }

    #[tokio::test]
    async fn missing_backend_is_a_clear_unsupported_error() {
        let (ytdlp, _) = fake(BackendKind::YtDlp, Ok(()));
        let router = Router::new(BackendChoice::Native).with_resolver(ytdlp);
        let err = router.resolve("https://example.org").await.unwrap_err();
        assert!(err.is_unsupported());
        assert!(err.to_string().contains("--backend auto"), "{err}");
    }

    #[tokio::test]
    async fn last_error_is_reported_when_all_fail() {
        let (native, _) = fake(BackendKind::Native, Err(broken()));
        let ytdlp_error = Error::Backend {
            backend: BackendKind::YtDlp,
            message: "also broke".into(),
        };
        let (ytdlp, _) = fake(BackendKind::YtDlp, Err(ytdlp_error.clone()));
        let router = Router::new(BackendChoice::Auto)
            .with_resolver(native)
            .with_resolver(ytdlp);
        assert_eq!(
            router.resolve("https://example.org").await.unwrap_err(),
            ytdlp_error
        );
    }

    #[test]
    fn parses_backend_names() {
        assert_eq!(
            "auto".parse::<BackendChoice>().unwrap(),
            BackendChoice::Auto
        );
        assert_eq!(
            "native".parse::<BackendChoice>().unwrap(),
            BackendChoice::Native
        );
        assert_eq!(
            "yt-dlp".parse::<BackendChoice>().unwrap(),
            BackendChoice::Ytdlp
        );
        assert_eq!(
            BackendChoice::Ytdlp
                .to_string()
                .parse::<BackendChoice>()
                .unwrap(),
            BackendChoice::Ytdlp
        );
        assert!("curl".parse::<BackendChoice>().is_err());
    }
}
