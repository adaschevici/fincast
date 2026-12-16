//! Shared setup for commands: tool locations, cookies, the backend router and
//! URL resolution.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, bail};
use fincast_audio::Ffmpeg;
use fincast_core::ordering::ArrangeOptions;
use fincast_core::{
    BackendChoice, Collection, CollectionKind, Date, Error, Plan, Result, Router, SourceKind,
    SourceRef, SpotifyKind, Unsupported, source,
};
use fincast_sources::apple::{ITUNES_BASE_URL, ItunesClient};
use fincast_sources::forward::Forwards;
use fincast_ytdlp::YtDlp;
use futures_util::stream::{self, Stream, StreamExt};
use tempfile::{NamedTempFile, TempDir};

use crate::args::SelectArgs;
use crate::config::{Config, ToolsMode};
use crate::container::Engine;
use crate::login;
use crate::record::{RecordResolver, RecordSetup, Recorder, SharedRecorder};

/// Cookies copies inside the scratch directory (container mode) start with this.
pub const COOKIES_PREFIX: &str = "cookies";

/// A temporary directory that only the user can look into (downloads, and in
/// container mode copies of cookies, pass through it).
pub fn private_temp_dir(prefix: &str) -> std::io::Result<TempDir> {
    let mut builder = tempfile::Builder::new();
    builder.prefix(prefix);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    builder.tempdir()
}

/// Where the external programs are.
#[derive(Debug, Clone)]
pub struct Tools {
    pub ytdlp: PathBuf,
    pub ffmpeg: PathBuf,
    pub ffprobe: PathBuf,
    /// Set when the tools run inside the container image instead of on this computer.
    pub container: Option<Engine>,
}

impl Tools {
    /// On the host: environment variable, then config file, then the plain
    /// name on PATH. In the container: the plain names inside the image.
    pub fn locate(config: &Config) -> Tools {
        if config.tools == Some(ToolsMode::Container) {
            return Tools {
                ytdlp: PathBuf::from(fincast_ytdlp::DEFAULT_PROGRAM),
                ffmpeg: PathBuf::from("ffmpeg"),
                ffprobe: PathBuf::from("ffprobe"),
                container: Some(Engine::from_env()),
            };
        }
        let pick = |variable: &str, configured: &Option<PathBuf>, default: &str| {
            std::env::var_os(variable)
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
                .or_else(|| configured.clone())
                .unwrap_or_else(|| PathBuf::from(default))
        };
        Tools {
            ytdlp: pick(
                "FINCAST_YTDLP",
                &config.yt_dlp,
                fincast_ytdlp::DEFAULT_PROGRAM,
            ),
            ffmpeg: pick("FINCAST_FFMPEG", &config.ffmpeg, "ffmpeg"),
            ffprobe: pick("FINCAST_FFPROBE", &config.ffprobe, "ffprobe"),
            container: None,
        }
    }

    /// yt-dlp working in `work`.
    pub fn ytdlp_in(&self, work: &Path) -> YtDlp {
        let ytdlp = YtDlp::new(&self.ytdlp, work);
        match &self.container {
            Some(engine) => {
                let (program, args) = engine.launcher(work, true);
                ytdlp.with_launcher(program, args)
            }
            None => ytdlp,
        }
    }

    /// ffmpeg and ffprobe working in `work`. In the container they get no network.
    pub fn ffmpeg_in(&self, work: &Path) -> Ffmpeg {
        let ffmpeg = Ffmpeg::new(&self.ffmpeg, &self.ffprobe, work);
        match &self.container {
            Some(engine) => {
                let (program, args) = engine.launcher(work, false);
                ffmpeg.with_launcher(program, args)
            }
            None => ffmpeg,
        }
    }

    /// Where a tool comes from, for `doctor`.
    pub fn origin(&self, program: &Path) -> String {
        match &self.container {
            Some(engine) => format!("in {}", engine.image()),
            None => program.display().to_string(),
        }
    }
}

/// Copies the cookies into the scratch directory, readable by the owner only,
/// because that directory is all the container can see.
fn share_cookies(source: &Path, work: &Path, name: &str) -> anyhow::Result<PathBuf> {
    let content = std::fs::read(source)
        .with_context(|| format!("could not read the cookies file {}", source.display()))?;
    let copy = work.join(format!("{COOKIES_PREFIX}{name}.txt"));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
        .open(&copy)
        .and_then(|mut file| file.write_all(&content))
        .context("could not copy the cookies into the scratch directory")?;
    Ok(copy)
}

/// The user's opt-in cookies, as a file yt-dlp can read.
///
/// Either `--cookies FILE` / `FINCAST_COOKIES_FILE`, or the cookies.txt
/// *content* in `FINCAST_COOKIES` (how a GitHub Actions secret arrives). The
/// content is written to a private temporary file that is deleted on exit and
/// is never logged.
pub struct Cookies {
    path: Option<PathBuf>,
    _temporary: Option<NamedTempFile>,
}

impl Cookies {
    pub fn load(file: Option<PathBuf>) -> anyhow::Result<Cookies> {
        if let Some(path) = file {
            if !path.is_file() {
                bail!("cookies file {} does not exist", path.display());
            }
            return Ok(Cookies {
                path: Some(path),
                _temporary: None,
            });
        }
        let content = std::env::var(fincast_ytdlp::COOKIES_ENV).unwrap_or_default();
        if content.trim().is_empty() {
            return Ok(Cookies {
                path: None,
                _temporary: None,
            });
        }
        // NamedTempFile is created readable by the owner only.
        let mut temporary = NamedTempFile::with_prefix("fincast-cookies-")
            .context("could not create a temporary cookies file")?;
        temporary
            .write_all(content.as_bytes())
            .context("could not write the temporary cookies file")?;
        temporary
            .flush()
            .context("could not write the temporary cookies file")?;
        Ok(Cookies {
            path: Some(temporary.path().to_owned()),
            _temporary: Some(temporary),
        })
    }

    pub fn path(&self) -> Option<PathBuf> {
        self.path.clone()
    }

    pub fn is_set(&self) -> bool {
        self.path.is_some()
    }
}

/// How many links are looked up at the same time when nothing else is said.
const LOOKUPS_AT_ONCE: usize = 8;

/// Changes how many links are looked up at the same time (1 to 32).
const LOOKUPS_VARIABLE: &str = "FINCAST_LOOKUPS";

/// How many links are looked up at the same time.
fn lookups_at_once() -> usize {
    std::env::var(LOOKUPS_VARIABLE)
        .ok()
        .and_then(|text| text.trim().parse::<usize>().ok())
        .map_or(LOOKUPS_AT_ONCE, |number| number.clamp(1, 32))
}

/// Everything a resolving command needs.
pub struct Session {
    pub router: Router,
    pub tools: Tools,
    /// Scratch space for downloads and transcodes; removed on exit.
    pub work: TempDir,
    itunes: ItunesClient,
    /// Asks a feed address where it forwards to.
    forwards: Forwards,
    /// For the links that have one: the address to try when the link
    /// cannot be read.
    alternates: HashMap<String, String>,
    /// What the user should know about links that were found elsewhere.
    notes: RefCell<Vec<String>>,
    _cookies: Cookies,
    /// The recorder, when this run can record.
    recorder: Option<Rc<Recorder>>,
}

impl Session {
    /// `recording` carries the settings for `--backend record`; without it
    /// (as for `plan`) links can be resolved for recording but not recorded.
    pub fn new(
        config: &Config,
        select: &SelectArgs,
        recording: Option<RecordSetup>,
    ) -> anyhow::Result<Session> {
        let tools = Tools::locate(config);
        let choice: BackendChoice = select.backend.into();
        let cookies = Cookies::load(select.cookies.clone())?;
        if choice == BackendChoice::Record {
            if cookies.is_set() {
                bail!(
                    "recording never uses cookies: leave out --cookies (and FINCAST_COOKIES). The \
                     video plays in fincast's own browser; sign in there when the page asks"
                );
            }
            if select.title.is_some() && collect_urls(select)?.len() != 1 {
                bail!("--title names one page: give exactly one link with it");
            }
        } else if select.title.is_some() {
            bail!("--title is for recording (`fincast record URL --title ...`)");
        } else if recording.as_ref().is_some_and(|setup| setup.tracks) {
            bail!("--tracks is for recording (`fincast record URL --tracks`)");
        }
        if cookies.is_set() {
            tracing::info!("using the cookies you provided");
        }
        let work = private_temp_dir("fincast-").context("could not create a scratch directory")?;
        crate::clean::mark_in_use(work.path());
        let mut cookies_path = cookies.path();
        // Logins made with `fincast login` apply to their own site's links
        // only, and not at all when cookies were given explicitly.
        let mut site_cookies: Vec<(Vec<String>, PathBuf)> = Vec::new();
        // Recording plays the page in a browser instead: no cookie files at all.
        if cookies_path.is_none() && !select.no_login && choice != BackendChoice::Record {
            // Only the logins this run has links for: a run for one site never
            // puts another site's login within reach of the tools.
            let asked: Vec<String> = collect_urls(select)
                .unwrap_or_default()
                .iter()
                .filter_map(|url| source::classify(url).ok())
                .map(|source| source.url)
                .collect();
            for (site, file) in login::saved() {
                let hosts = site.url_hosts();
                if !asked
                    .iter()
                    .any(|url| fincast_ytdlp::host_matches(url, &hosts))
                {
                    continue;
                }
                tracing::info!("using your fincast login for {} links", site.label());
                site_cookies.push((hosts, file));
            }
        }
        if let Some(engine) = &tools.container {
            engine.ensure_ready()?;
            if let Some(path) = &cookies_path {
                cookies_path = Some(share_cookies(path, work.path(), "")?);
            }
            for (index, (_, file)) in site_cookies.iter_mut().enumerate() {
                *file = share_cookies(file, work.path(), &format!("-login-{index}"))?;
            }
        }
        let ytdlp = || {
            tools
                .ytdlp_in(work.path())
                .with_cookies(cookies_path.clone())
                .with_site_cookies(site_cookies.clone())
        };
        let mut recorder = None;
        let mut router = Router::new(choice)
            .with_resolver(Box::new(ytdlp()))
            .with_acquirer(Box::new(ytdlp()));
        if choice == BackendChoice::Record {
            // Titles are read from the public page, by a yt-dlp without cookies.
            let plain = tools.ytdlp_in(work.path());
            let tracks = recording.as_ref().is_some_and(|setup| setup.tracks);
            router = router.with_resolver(Box::new(RecordResolver::new(
                plain,
                select.title.clone(),
                tracks,
            )));
            if let Some(setup) = recording {
                let shared = Rc::new(Recorder::prepare(setup, work.path())?);
                router = router.with_acquirer(Box::new(SharedRecorder(Rc::clone(&shared))));
                recorder = Some(shared);
            }
        }
        // FINCAST_ITUNES_URL points tests at a local stand-in for Apple's lookup API.
        let itunes_url =
            std::env::var("FINCAST_ITUNES_URL").unwrap_or_else(|_| ITUNES_BASE_URL.to_owned());
        let itunes = ItunesClient::with_base_url(&itunes_url)?;
        Ok(Session {
            router,
            tools,
            work,
            itunes,
            forwards: Forwards::new()?,
            alternates: collect_alternates(select),
            notes: RefCell::new(Vec::new()),
            _cookies: cookies,
            recorder,
        })
    }

    /// Looks up many links, several at the same time, and hands the
    /// results out in the order of `urls`. `done` is told how many are
    /// finished, each time one more is.
    pub fn resolve_all<'a>(
        &'a self,
        urls: &'a [String],
        done: impl Fn(usize) + 'a,
    ) -> impl Stream<Item = (&'a String, Result<Plan>)> + 'a {
        let finished = Cell::new(0usize);
        let report = Rc::new((finished, done));
        stream::iter(urls)
            .map(move |url| {
                let report = Rc::clone(&report);
                async move {
                    let result = self.resolve(url).await;
                    report.0.set(report.0.get() + 1);
                    (report.1)(report.0.get());
                    (url, result)
                }
            })
            .buffered(lookups_at_once())
    }

    /// The error to end the run with, when `error` means that no other
    /// link or item can work either (a tool that is not installed).
    pub fn stop_for(&self, error: &Error) -> Option<anyhow::Error> {
        if !error.stops_the_run() {
            return None;
        }
        let advice = if self.tools.container.is_none() {
            "\nOr let fincast run yt-dlp and ffmpeg in a container instead of installing them: \
             put `--tools container` right after `fincast`, or set FINCAST_TOOLS=container once."
        } else {
            ""
        };
        Some(anyhow::anyhow!("{error}{advice}"))
    }

    /// The recorder, when this run records pages that play song after song
    /// (`--tracks`).
    pub fn track_recorder(&self) -> Option<&Recorder> {
        self.recorder
            .as_deref()
            .filter(|recorder| recorder.splits_tracks())
    }

    /// Resolves one URL the user gave into a plan. A feed that is not at
    /// its address any more is looked for where the address forwards to,
    /// and then where Apple's directory says the show is now.
    pub async fn resolve(&self, url: &str) -> Result<Plan> {
        let source = source::classify(url)?;
        let error = match self.resolve_source(&source, None).await {
            Err(error) if source.kind == SourceRef::Other && may_have_moved(&error) => error,
            other => return other,
        };
        if let Some(moved) = self.forwards.follow(&source.url).await
            && let Ok(plan) = self.router.resolve(&moved).await
        {
            self.note(format!(
                "note: {url} has moved to {moved}; put the new address into your list"
            ));
            return Ok(plan);
        }
        if let Some(alternate) = self.alternates.get(url)
            && let Ok(page) = source::classify(alternate)
            && let Ok(plan) = self.resolve_source(&page, Some(&source.url)).await
        {
            self.note(format!(
                "note: {url} no longer works; \"{}\" was found through {alternate} instead. Put \
                 that address into your list",
                plan.collection.title
            ));
            return Ok(plan);
        }
        Err(match error {
            Error::Unavailable(detail) => Error::Unavailable(format!(
                "there is no feed at this address any more, and no forward to a new one. The \
                 show has ended or moved: take it off your list, or put its current address \
                 there ({detail})"
            )),
            other => other,
        })
    }

    /// Resolves a classified link. `dead_feed` is a feed address that is
    /// known not to work: a show whose directory entry still names it is
    /// not looked up again.
    async fn resolve_source(
        &self,
        source: &source::Source,
        dead_feed: Option<&str>,
    ) -> Result<Plan> {
        match &source.kind {
            SourceRef::Spotify { kind, .. } => Err(spotify_refusal(*kind)),
            SourceRef::ApplePodcast {
                show_id,
                episode_id: None,
            } => {
                // yt-dlp has no extractor for whole Apple shows. Use the
                // publisher's public RSS feed, like a podcast app would.
                self.require_backend_for_lookup()?;
                let show = self.itunes.lookup_show(show_id).await?;
                if dead_feed == Some(show.feed_url.as_str()) {
                    return Err(Error::Unavailable(format!(
                        "Apple's directory names the same address for \"{}\"",
                        show.title
                    )));
                }
                tracing::info!(show = %show.title, feed = %show.feed_url, "using the show's public RSS feed");
                let mut plan = self.router.resolve(&show.feed_url).await?;
                plan.collection = Collection {
                    id: format!("apple:show:{show_id}"),
                    title: show.title,
                    author: show.author,
                    kind: CollectionKind::Feed,
                    source: SourceKind::ApplePodcasts,
                    url: source.url.clone(),
                };
                Ok(plan)
            }
            _ => self.router.resolve(&source.url).await,
        }
    }

    fn note(&self, text: String) {
        self.notes.borrow_mut().push(text);
    }

    /// What was noted about links since the last call, for the user to read.
    pub fn take_notes(&self) -> Vec<String> {
        std::mem::take(&mut *self.notes.borrow_mut())
    }

    fn require_backend_for_lookup(&self) -> Result<()> {
        if self.router.choice() == BackendChoice::Native {
            return Err(Unsupported::NotYet(
                "the native podcast backend is not finished yet (only the Apple feed lookup is); \
                 use --backend auto or ytdlp"
                    .to_owned(),
            )
            .into());
        }
        Ok(())
    }
}

/// Whether a failed lookup is one that a feed at another address could
/// explain: the address is gone, or what answers there is not a feed.
fn may_have_moved(error: &Error) -> bool {
    matches!(error, Error::Unavailable(_) | Error::Backend { .. })
}

fn spotify_refusal(kind: SpotifyKind) -> Error {
    let message = match kind {
        SpotifyKind::Show | SpotifyKind::Episode => {
            "Spotify's audio is DRM-protected, so fincast never downloads from Spotify. Most \
             podcasts are also published as a public RSS feed: pass the show's Apple Podcasts \
             link or its RSS feed URL instead (finding that feed automatically from a Spotify \
             link is planned). Shows that are exclusive to Spotify can't be converted"
        }
        SpotifyKind::Other => {
            "this Spotify link is not a podcast, and Spotify's audio is DRM-protected. fincast \
             never downloads from Spotify, so it can't be converted"
        }
    };
    Unsupported::Drm(message.to_owned()).into()
}

/// Today's date in UTC.
pub fn today() -> Date {
    Date::from_unix(now_unix())
}

/// The current Unix time in seconds.
pub fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs() as i64)
        .unwrap_or(0)
}

/// Parses `--since`: `YYYY-MM-DD`, or `Nd` for "N days ago".
pub fn parse_since(text: &str, today: Date) -> Result<Date> {
    let text = text.trim();
    if let Some(days) = text
        .strip_suffix(['d', 'D'])
        .and_then(|days| days.parse::<u32>().ok())
    {
        return Ok(today.minus_days(i64::from(days)));
    }
    Date::parse(text).ok_or_else(|| {
        Error::Invalid(format!(
            "--since expects a date like 2024-06-30 or a number of days like 7d, not '{text}'"
        ))
    })
}

/// Ordering and filter options from the command line.
pub fn arrange_options(select: &SelectArgs) -> Result<ArrangeOptions> {
    let since = select
        .since
        .as_deref()
        .map(|text| parse_since(text, today()))
        .transpose()?;
    Ok(ArrangeOptions {
        order: select.order.map(Into::into),
        limit: select.limit,
        since,
    })
}

/// URLs from the command line and from `--from-file`.
/// Replaces `--followed` by the links of the shows followed in Apple
/// Podcasts, once, before anything else looks at the URLs.
pub fn take_followed(select: &mut SelectArgs) -> anyhow::Result<()> {
    if std::mem::take(&mut select.followed) {
        for (link, alternate) in crate::shows::followed_links()? {
            if let Some(alternate) = alternate {
                select.alternates.push((link.clone(), alternate));
            }
            select.urls.push(link);
        }
    }
    Ok(())
}

pub fn collect_urls(select: &SelectArgs) -> anyhow::Result<Vec<String>> {
    let mut urls = select.urls.clone();
    if let Some(file) = &select.from_file {
        let text = std::fs::read_to_string(file)
            .with_context(|| format!("could not read {}", file.display()))?;
        urls.extend(parse_url_file(&text).into_iter().map(|(url, _)| url));
    }
    if urls.is_empty() {
        bail!(
            "no URLs given (pass them as arguments, with --from-file FILE, or use --followed for \
             the shows you follow in Apple Podcasts)"
        );
    }
    Ok(urls)
}

/// For the links that have one: the address to try when the link cannot
/// be read. They come from `--followed` and from the second address on a
/// line of the `--from-file` file.
fn collect_alternates(select: &SelectArgs) -> HashMap<String, String> {
    let mut alternates: HashMap<String, String> = select.alternates.iter().cloned().collect();
    if let Some(text) = select
        .from_file
        .as_ref()
        .and_then(|file| std::fs::read_to_string(file).ok())
    {
        for (url, alternate) in parse_url_file(&text) {
            if let Some(alternate) = alternate {
                alternates.insert(url, alternate);
            }
        }
    }
    alternates
}

/// The links of a `--from-file` file: one per line, `#` starts a comment.
/// A second address on a line is the one to try when the first cannot be
/// read.
fn parse_url_file(text: &str) -> Vec<(String, Option<String>)> {
    text.lines()
        .filter_map(|line| {
            let line = line.split_once('#').map_or(line, |(before, _)| before);
            let mut words = line.split_whitespace();
            let url = words.next()?;
            Some((url.to_owned(), words.next().map(str::to_owned)))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn since_accepts_dates_and_day_counts() {
        let today = Date::new(2024, 3, 10).unwrap();
        assert_eq!(
            parse_since("2024-01-31", today).unwrap(),
            Date::new(2024, 1, 31).unwrap()
        );
        assert_eq!(
            parse_since("7d", today).unwrap(),
            Date::new(2024, 3, 3).unwrap()
        );
        assert_eq!(parse_since("0d", today).unwrap(), today);
        assert_eq!(
            parse_since(" 30D ", today).unwrap(),
            Date::new(2024, 2, 9).unwrap()
        );
        for bad in ["yesterday", "7", "d", "-3d", "2024-02-30"] {
            assert!(parse_since(bad, today).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn url_files_skip_comments_and_blank_lines() {
        let text = "# my feeds\nhttps://a.example/feed.xml\n\n  https://b.example/feed.xml  # daily\n#https://c.example\n";
        let urls: Vec<String> = parse_url_file(text)
            .into_iter()
            .map(|(url, _)| url)
            .collect();
        assert_eq!(
            urls,
            ["https://a.example/feed.xml", "https://b.example/feed.xml"]
        );
    }

    #[test]
    fn a_second_address_on_a_line_is_the_one_to_try_next() {
        let text = "https://a.example/feed.xml https://podcasts.apple.com/podcast/id1  # show\n\
                    https://b.example/feed.xml\n";
        assert_eq!(
            parse_url_file(text),
            [
                (
                    "https://a.example/feed.xml".to_owned(),
                    Some("https://podcasts.apple.com/podcast/id1".to_owned())
                ),
                ("https://b.example/feed.xml".to_owned(), None),
            ]
        );
    }

    #[test]
    fn spotify_is_refused_as_protected() {
        for kind in [SpotifyKind::Show, SpotifyKind::Episode, SpotifyKind::Other] {
            let error = spotify_refusal(kind);
            assert!(error.is_drm());
            assert!(error.to_string().contains("never downloads from Spotify"));
        }
    }
}
