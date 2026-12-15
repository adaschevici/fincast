//! Recording: the third way to get a video's sound, next to fincast's own
//! code and yt-dlp.
//!
//! `fincast record URL` opens the page in a browser of its own (a separate
//! program instance on a profile only fincast uses), lets it play like it
//! would for a person, and records what that one browser sends to the
//! speakers. Nothing is downloaded, no cookies leave the browser, and
//! nothing is attached to the browser or typed into the page. From the
//! recording on, everything is as for a download: MP3, tags, names, folder.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::Context;
use async_trait::async_trait;
use fincast_capture::{Settings, helper};
use fincast_core::{
    Acquirer, BackendKind, Collection, CollectionKind, DrmStatus, Error, Item, Media, Plan,
    Resolver, Result, SourceKind, source,
};
use fincast_ytdlp::YtDlp;

use crate::config::config_path;
use crate::progress::Progress;

/// What `--silence`, `--listen` and friends ask for.
pub struct RecordSetup {
    /// This much silence ends a recording.
    pub silence: Duration,
    /// No recording is longer than this.
    pub max_length: Duration,
    /// Leave the video audible while it is recorded.
    pub listen: bool,
    /// `--browser`, or `browser` from the config file.
    pub browser: Option<String>,
    /// Play in the profile fincast keeps, instead of a new one per run.
    pub keep_profile: bool,
    /// The page plays one song after another: cut the recording into them.
    pub tracks: bool,
    /// Without titles from the browser, a silence this long separates two songs.
    pub track_gap: Duration,
    /// Where status lines go.
    pub progress: Progress,
}

/// Folders in the scratch directory that hold the songs of a recording
/// start with this. They outlive the clean-up after each item.
pub const TRACKS_PREFIX: &str = "tracks-";

/// An item whose `media_url` starts with this was recorded already: the rest
/// is the WAV file, inside this run's scratch directory.
const RECORDED: &str = "fincast-recorded:";

/// The folder for everything recording keeps, next to the config file.
pub fn recording_dir() -> Option<PathBuf> {
    config_path()?.parent().map(|dir| dir.join("recording"))
}

/// The folder with the browser profiles fincast keeps for recording.
pub fn profiles_dir() -> Option<PathBuf> {
    recording_dir().map(|dir| dir.join("profiles"))
}

/// The kept profiles that exist right now, by folder name.
pub fn kept_profiles() -> Vec<String> {
    let Some(dir) = profiles_dir() else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter(|entry| entry.path().is_dir())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// Folder names of the profiles made for one run start with this.
const SESSION_PREFIX: &str = "session-profile-";

/// Deletes the profiles of runs that did not get to delete their own (a run
/// stopped with Ctrl-C, a crash). Returns how many there were.
///
/// A run that is recording right now would lose its profile too; recording
/// is one run at a time.
pub fn remove_leftover_sessions() -> usize {
    let Some(dir) = recording_dir() else {
        return 0;
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with(SESSION_PREFIX)
                && entry.path().is_dir()
        })
        .filter(|entry| std::fs::remove_dir_all(entry.path()).is_ok())
        .count()
}

/// Deletes the kept profiles, and what interrupted runs left behind.
/// Returns whether there was anything.
pub fn forget_profiles() -> anyhow::Result<bool> {
    let leftovers = remove_leftover_sessions() > 0;
    let Some(dir) = profiles_dir() else {
        return Ok(leftovers);
    };
    if !dir.is_dir() {
        return Ok(leftovers);
    }
    std::fs::remove_dir_all(&dir).with_context(|| format!("could not remove {}", dir.display()))?;
    Ok(true)
}

/// A title for a page whose real one cannot be read without signing in.
fn fallback_title(source: &source::Source) -> String {
    let label = match source.source_kind() {
        SourceKind::YouTube => "YouTube",
        SourceKind::LinkedIn => "LinkedIn",
        _ => "Recording",
    };
    let address = source.url.split(['?', '#']).next().unwrap_or(&source.url);
    let segments: Vec<&str> = address
        .split('/')
        .skip(3)
        .filter(|segment| !segment.is_empty())
        .collect();
    // LinkedIn events are read from `/events/<id>/comments/`.
    if let ["events", id, ..] = segments.as_slice() {
        return format!("{label} event {id}");
    }
    let video = source
        .url
        .split_once("v=")
        .map(|(_, rest)| rest.split('&').next().unwrap_or(rest));
    match video.or(segments.last().copied()) {
        Some(last) => {
            let short: String = last.chars().take(40).collect();
            format!("{label} video {short}")
        }
        None => format!("{label} video"),
    }
}

/// A plan with the one page the user named, without asking the site anything.
fn single_page_plan(source: &source::Source, title: &str) -> Plan {
    let kind = source.source_kind();
    let (key, label) = match kind {
        SourceKind::YouTube => ("youtube", "YouTube"),
        SourceKind::LinkedIn => ("linkedin", "LinkedIn"),
        _ => ("other", "Recordings"),
    };
    Plan {
        collection: Collection {
            id: format!("record:{key}"),
            title: label.to_owned(),
            author: None,
            kind: CollectionKind::Single,
            source: kind,
            url: source.url.clone(),
        },
        items: vec![Item {
            id: source.url.clone(),
            title: title.trim().to_owned(),
            author: None,
            published: None,
            duration_secs: None,
            media_url: source.url.clone(),
            page_url: Some(source.url.clone()),
            drm: DrmStatus::Unknown,
        }],
        backend: BackendKind::Record,
    }
}

/// Works out what a link is, for recording.
///
/// With `--title` nothing is asked of the site. Otherwise yt-dlp reads the
/// public page, without any cookies; when the page only shows itself to
/// signed-in visitors, a title is made up from the link.
pub struct RecordResolver {
    /// yt-dlp without cookies of any kind.
    ytdlp: YtDlp,
    title: Option<String>,
    /// `--tracks`: the page is recorded as it plays on, whatever it lists.
    tracks: bool,
}

impl RecordResolver {
    pub fn new(ytdlp: YtDlp, title: Option<String>, tracks: bool) -> RecordResolver {
        RecordResolver {
            ytdlp,
            title,
            tracks,
        }
    }
}

#[async_trait(?Send)]
impl Resolver for RecordResolver {
    fn backend(&self) -> BackendKind {
        BackendKind::Record
    }

    async fn resolve(&self, url: &str) -> Result<Plan> {
        let source = source::classify(url)?;
        if !matches!(
            source.source_kind(),
            SourceKind::YouTube | SourceKind::LinkedIn
        ) {
            return Err(Error::Invalid(
                "recording is for YouTube and LinkedIn links. Podcasts are downloaded from their \
                 public feed, which is faster and needs no account: leave out --backend record"
                    .to_owned(),
            ));
        }
        if self.tracks {
            // What the page will play is not known to anyone but the page
            // (a mix made for one account has no public list), so nothing
            // is looked up.
            let title = self.title.clone().unwrap_or_else(|| {
                match source.source_kind() {
                    SourceKind::LinkedIn => "LinkedIn recording",
                    _ => "YouTube mix",
                }
                .to_owned()
            });
            return Ok(single_page_plan(&source, &title));
        }
        if let Some(title) = &self.title {
            return Ok(single_page_plan(&source, title));
        }
        match self.ytdlp.resolve(&source.url).await {
            Ok(mut plan) => {
                plan.backend = BackendKind::Record;
                Ok(plan)
            }
            // Protected content stays refused, however it would be fetched.
            Err(error) if error.is_drm() => Err(error),
            Err(error) => {
                let title = fallback_title(&source);
                tracing::warn!(
                    "the title could not be read without signing in ({error}); calling it \
                     \"{title}\". Pass --title to name it yourself"
                );
                Ok(single_page_plan(&source, &title))
            }
        }
    }
}

/// Plays one item in fincast's browser and records it.
pub struct Recorder {
    work: PathBuf,
    helper: PathBuf,
    settings: Settings,
    listen: bool,
    keep_profile: bool,
    tracks: bool,
    track_gap: Duration,
    /// The profile of this run, made for the first item and deleted with
    /// the recorder. Unused with `keep_profile`.
    session: RefCell<Option<tempfile::TempDir>>,
    progress: Progress,
    count: Cell<u32>,
    #[cfg(unix)]
    browser: crate::login::browser::Browser,
}

impl Recorder {
    /// Checks that recording can work at all, before anything is opened.
    pub fn prepare(setup: RecordSetup, work: &Path) -> anyhow::Result<Recorder> {
        let Some(dir) = recording_dir() else {
            anyhow::bail!(
                "there is no configuration directory on this system to keep the recorder in"
            );
        };
        let helper = helper::locate(&dir)?;
        let mut settings = Settings {
            silence: setup.silence,
            max_length: setup.max_length,
            ..Settings::default()
        };
        // Test hook: do not wait ten minutes for a sound that never comes.
        if let Some(seconds) = std::env::var("FINCAST_RECORD_START_TIMEOUT_SECS")
            .ok()
            .and_then(|value| value.parse().ok())
        {
            settings.start_timeout = Duration::from_secs(seconds);
        }
        // A run that was interrupted could not delete its signed-in profile.
        let leftovers = remove_leftover_sessions();
        if leftovers > 0 {
            tracing::info!("deleted {leftovers} browser profile(s) an interrupted run left behind");
        }
        #[cfg(unix)]
        {
            let browser = crate::login::browser::find(setup.browser.as_deref())?;
            Ok(Recorder {
                work: work.to_owned(),
                helper,
                settings,
                listen: setup.listen,
                keep_profile: setup.keep_profile,
                tracks: setup.tracks,
                track_gap: setup.track_gap,
                session: RefCell::new(None),
                progress: setup.progress,
                count: Cell::new(0),
                browser,
            })
        }
        #[cfg(not(unix))]
        {
            let _ = (helper, settings, setup, work);
            anyhow::bail!("recording is only available on macOS")
        }
    }
}

impl Recorder {
    /// Whether a page is recorded as it plays on and then cut into songs
    /// (`--tracks`), instead of one recording per item.
    pub fn splits_tracks(&self) -> bool {
        self.tracks
    }
}

/// The site whose tab plays the recording, as a host without `www.`.
fn site_of(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let host = rest
        .split(['/', '?', '#', ':'])
        .next()
        .unwrap_or(rest)
        .to_ascii_lowercase();
    for site in ["youtube.com", "linkedin.com"] {
        if host == site || host.ends_with(&format!(".{site}")) {
            return site.to_owned();
        }
    }
    if host == "youtu.be" {
        return "youtube.com".to_owned();
    }
    host.trim_start_matches("www.").to_owned()
}

/// A song's title from its tab title: without the count of notifications in
/// front and the site's name at the end. `None` when nothing is left.
fn song_title(tab_title: &str) -> Option<String> {
    let mut title = tab_title.trim();
    if let Some(rest) = title.strip_prefix('(')
        && let Some((count, rest)) = rest.split_once(") ")
        && !count.is_empty()
        && count.chars().all(|c| c.is_ascii_digit() || c == '+')
    {
        title = rest.trim();
    }
    for site in [" - YouTube Music", " - YouTube", " | LinkedIn"] {
        if let Some(rest) = title.strip_suffix(site) {
            title = rest.trim();
            break;
        }
    }
    let bare = ["YouTube", "YouTube Music", "LinkedIn", ""];
    // A page that did not load is titled with its own address.
    let address = title.starts_with("https://") || title.starts_with("http://");
    (!bare.contains(&title) && !address).then(|| title.to_owned())
}

/// The id of the video a YouTube watch page shows.
fn youtube_video(url: &str) -> Option<&str> {
    if site_of(url) != "youtube.com" {
        return None;
    }
    let query = url.split_once('?')?.1.split('#').next()?;
    query
        .split('&')
        .find_map(|pair| pair.strip_prefix("v="))
        .filter(|id| {
            (6..=20).contains(&id.len())
                && id
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        })
}

/// One song cut out of a recording, before it becomes an item.
#[derive(Debug, Clone, PartialEq)]
struct Song {
    /// The WAV file.
    file: PathBuf,
    length: Duration,
    /// The page that was showing, when the browser told: address and tab title.
    page: Option<(String, String)>,
}

/// The plan for the songs of one recorded page: one item per song, in the
/// order they played. `page` is the plan of the page itself (one item) and
/// `opened` the address the browser was given.
fn plan_of_songs(page: &Plan, opened: &str, songs: &[Song], recorded_at: i64) -> Plan {
    let base = page
        .items
        .first()
        .map_or("Recording", |item| item.title.as_str());
    let page_url = opened.to_owned();
    let mut ids: Vec<String> = Vec::new();
    let mut items = Vec::with_capacity(songs.len());
    for (number, song) in (1u32..).zip(songs) {
        let known = song.page.as_ref();
        let title = known
            .and_then(|(_, title)| song_title(title))
            .unwrap_or_else(|| format!("{base} (track {number:02})"));
        let (mut id, url) = match known {
            Some((url, _)) => match youtube_video(url) {
                // The same id a download of that video gets, so that a song
                // already in the folder is not added again.
                Some(video) => (
                    format!("youtube:{video}"),
                    format!("https://www.youtube.com/watch?v={video}"),
                ),
                None => (url.clone(), url.clone()),
            },
            None => (
                format!("recorded:{recorded_at}:{number}:{page_url}"),
                page_url.clone(),
            ),
        };
        // A song that came round twice in one recording is kept twice.
        let mut round = 2;
        let first = id.clone();
        while ids.contains(&id) {
            id = format!("{first}#{round}");
            round += 1;
        }
        ids.push(id.clone());
        items.push(Item {
            id,
            title,
            author: None,
            published: None,
            duration_secs: Some(song.length.as_secs_f64()),
            media_url: format!("{RECORDED}{}", song.file.display()),
            page_url: Some(url),
            drm: DrmStatus::Unknown,
        });
    }
    Plan {
        collection: page.collection.clone(),
        items,
        backend: BackendKind::Record,
    }
}

/// Advice for a recording that stayed silent.
const NO_SOUND_ADVICE: &str = "If the video never started: press play once in the window fincast \
    opened (sign in there first if the page asks). If it did play: macOS may not have let fincast listen. Allow your terminal app under \
    System Settings > Privacy & Security > Screen & System Audio Recording > System Audio \
    Recording Only, then check with `fincast doctor --record-test`. fincast does not record \
    copy-protected (DRM) content";

fn recording_error(error: fincast_capture::Error, helper_output: &str) -> Error {
    use fincast_capture::Error as Capture;
    let detail = if helper_output.is_empty() {
        String::new()
    } else {
        format!(" [{}]", helper_output.lines().last().unwrap_or_default())
    };
    match error {
        Capture::NoSound(message) => Error::Backend {
            backend: BackendKind::Record,
            message: format!("{message}. {NO_SOUND_ADVICE}"),
        },
        Capture::Io { .. } => Error::Io(error.to_string()),
        other => Error::Tool(format!("{other}{detail}")),
    }
}

#[cfg(unix)]
pub use unix::{launch, profile_for, self_test};

#[cfg(unix)]
mod unix {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    use std::process::{Child, Command, Stdio};

    use std::collections::HashMap;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{Receiver, channel};
    use std::sync::{Arc, Mutex};
    use std::thread::JoinHandle;

    use fincast_capture::record::human;
    use fincast_capture::session::{self, Page};
    use fincast_capture::tracks::{self, Survey};
    use fincast_capture::{Mark, Recording, Stage, Stop, Tap, record, record_marked, tone};
    use fincast_core::pipeline::MediaData;

    use super::*;
    use crate::login::browser::{Browser, Family};
    use crate::login::terminate;

    /// On top of what a login profile sets: let the video start by itself,
    /// and never offer to bring back the tabs of the previous recording.
    const RECORDING_PREFS: &str = r#"// Added by `fincast record`.
user_pref("media.autoplay.default", 0);
user_pref("media.autoplay.blocking_policy", 0);
user_pref("media.block-autoplay-until-in-foreground", false);
user_pref("browser.sessionstore.resume_from_crash", false);
user_pref("browser.sessionstore.max_resumed_crashes", 0);
"#;

    fn slug(name: &str) -> String {
        let slug: String = name
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() {
                    c.to_ascii_lowercase()
                } else {
                    '-'
                }
            })
            .collect();
        let slug = slug.trim_matches('-').to_owned();
        if slug.is_empty() {
            "browser".to_owned()
        } else {
            slug
        }
    }

    fn private_dir(dir: &Path) -> anyhow::Result<()> {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
            .with_context(|| format!("could not create {}", dir.display()))
    }

    /// The profile fincast keeps for `browser`, created if need be.
    pub fn profile_for(browser: &Browser) -> anyhow::Result<PathBuf> {
        let Some(dir) = profiles_dir() else {
            anyhow::bail!(
                "there is no configuration directory on this system to keep a profile in"
            );
        };
        if let Some(parent) = dir.parent() {
            private_dir(parent)?;
        }
        private_dir(&dir)?;
        let profile = dir.join(slug(&browser.name));
        private_dir(&profile)?;
        Ok(profile)
    }

    /// Firefox reads this from its environment: any value but "1" stops it
    /// from treating a covered window as hidden (current releases on macOS and
    /// Windows; older ones ignore it).
    const FIREFOX_OCCLUSION_ENV: &str = "MOZ_WINDOW_OCCLUSION";

    /// Chromium's own switch for the same thing.
    const CHROMIUM_KEEP_COVERED_WINDOWS_VISIBLE: &str = "--disable-backgrounding-occluded-windows";

    /// Starts `browser` on `profile` with `url` open, as a program of its
    /// own. Nothing is attached to it: no debugging pipe, no automation.
    ///
    /// Two things are set, both the browser's own settings for its own
    /// window: videos may start with sound, and a window that is covered or
    /// on another desktop still counts as visible. Without the second, a page
    /// that pauses when it is hidden stops as soon as the window is out of
    /// sight, and the recording with it.
    pub fn launch(browser: &Browser, profile: &Path, url: &str) -> anyhow::Result<Child> {
        let mut command = Command::new(&browser.program);
        match browser.family {
            Family::Firefox => {
                // The last two lines make Firefox write its session file
                // soon after a change, which `--tracks` reads the titles from.
                let prefs = format!(
                    "{}{RECORDING_PREFS}{}",
                    crate::login::firefox::USER_JS,
                    session::PREFS
                );
                std::fs::write(profile.join("user.js"), prefs)
                    .context("could not prepare the browser profile")?;
                // A separate instance, even while your everyday Firefox is running.
                command
                    .arg("--no-remote")
                    .arg("--profile")
                    .arg(profile)
                    .env(FIREFOX_OCCLUSION_ENV, "0");
            }
            Family::Chromium => {
                let mut profile_arg = std::ffi::OsString::from("--user-data-dir=");
                profile_arg.push(profile);
                command
                    .arg(profile_arg)
                    .arg("--no-first-run")
                    .arg("--no-default-browser-check")
                    .arg("--hide-crash-restore-bubble")
                    .arg("--autoplay-policy=no-user-gesture-required")
                    .arg(CHROMIUM_KEEP_COVERED_WINDOWS_VISIBLE);
            }
        }
        command
            .arg(url)
            .env_remove(fincast_ytdlp::COOKIES_ENV)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .with_context(|| format!("could not start {}", browser.program.display()))
    }

    /// How much longer than the video a recording may get. A player that
    /// moves on to the next video by itself must not end up in this one.
    const PAST_THE_END: Duration = Duration::from_secs(5);

    fn stop_reason(stop: Stop, silence: Duration, at_video_length: bool) -> String {
        match stop {
            Stop::Silence => format!("it went silent for {} seconds", silence.as_secs()),
            Stop::ProgramEnded => "the browser was closed".to_owned(),
            Stop::MaxLength if at_video_length => "the video's length was reached".to_owned(),
            Stop::MaxLength => "the length limit was reached".to_owned(),
            Stop::FormatChanged => "the sound output of this computer changed".to_owned(),
        }
    }

    /// What the session file of a Firefox profile has shown so far.
    #[derive(Default)]
    struct Seen {
        /// The latest title of every page, by address.
        titles: HashMap<String, String>,
        /// The address of the page in front.
        current: Option<String>,
    }

    /// Watches which page fincast's own Firefox profile is showing, by
    /// reading the profile's session file whenever Firefox rewrites it.
    /// Nothing is asked of the browser.
    struct PageWatch {
        changes: Receiver<Page>,
        seen: Arc<Mutex<Seen>>,
        stop: Arc<AtomicBool>,
        thread: Option<JoinHandle<()>>,
    }

    impl PageWatch {
        fn start(profile: &Path, site: &str) -> PageWatch {
            let (sender, changes) = channel();
            let seen = Arc::new(Mutex::new(Seen::default()));
            let stop = Arc::new(AtomicBool::new(false));
            let thread = std::thread::spawn({
                let (profile, site) = (profile.to_owned(), site.to_owned());
                let (seen, stop) = (Arc::clone(&seen), Arc::clone(&stop));
                move || {
                    let file = session::file_in(&profile);
                    let mut stamp = None;
                    let mut last: Option<String> = None;
                    loop {
                        // Look once more after being told to stop: Firefox
                        // writes the file a last time when it quits.
                        let last_look = stop.load(Ordering::SeqCst);
                        let now = std::fs::metadata(&file)
                            .ok()
                            .map(|meta| (meta.modified().ok(), meta.len()));
                        if now.is_some()
                            && now != stamp
                            && let Some(tab) = session::read(&profile, &site)
                        {
                            stamp = now;
                            if let Ok(mut seen) = seen.lock() {
                                for page in tab.history.iter().filter(|page| !page.title.is_empty())
                                {
                                    seen.titles.insert(page.url.clone(), page.title.clone());
                                }
                                seen.current = Some(tab.current.url.clone());
                            }
                            if last.as_deref() != Some(tab.current.url.as_str()) {
                                last = Some(tab.current.url.clone());
                                if sender.send(tab.current).is_err() {
                                    break;
                                }
                            }
                        }
                        if last_look {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(250));
                    }
                }
            });
            PageWatch {
                changes,
                seen,
                stop,
                thread: Some(thread),
            }
        }

        /// The pages the tab moved to since the last call.
        fn changes(&self) -> Vec<Page> {
            self.changes.try_iter().collect()
        }

        /// The title of what the tab shows now.
        fn now_playing(&self) -> Option<String> {
            let seen = self.seen.lock().ok()?;
            let title = seen.titles.get(seen.current.as_ref()?)?;
            song_title(title)
        }

        /// Stops watching. Returns the changes not collected yet and the
        /// latest title of every page.
        fn finish(mut self) -> (Vec<Page>, HashMap<String, String>) {
            self.stop.store(true, Ordering::SeqCst);
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
            let rest = self.changes();
            let titles = self
                .seen
                .lock()
                .map(|mut seen| std::mem::take(&mut seen.titles))
                .unwrap_or_default();
            (rest, titles)
        }
    }

    /// How long to wait for Firefox to note a page change that happened
    /// just before the recording ended.
    fn settle_time() -> Duration {
        // Test hook: do not wait that long in tests.
        std::env::var("FINCAST_RECORD_SETTLE_SECS")
            .ok()
            .and_then(|value| value.parse().ok())
            .map_or(
                session::WRITE_LAG + Duration::from_secs(1),
                Duration::from_secs,
            )
    }

    /// One page, played and recorded.
    struct Capture {
        recording: Recording,
        wav: PathBuf,
        /// The pages the tab moved to, and where the recording was when
        /// fincast learned of each. Empty unless the page was watched.
        pages: Vec<Mark<Page>>,
        /// The latest title of every page, by address.
        titles: HashMap<String, String>,
    }

    impl Recorder {
        /// The browser profile to play in, and whether this run uses it for
        /// the first time.
        ///
        /// Without `--keep-profile` it is one new, empty profile for the
        /// whole run: signed in once, in the window, and deleted when the
        /// run ends. Nothing signed-in stays.
        fn profile(&self) -> Result<(PathBuf, bool)> {
            let tool = |error: anyhow::Error| Error::Tool(format!("{error:#}"));
            let first = self.session.borrow().is_none();
            if self.keep_profile {
                return Ok((profile_for(&self.browser).map_err(tool)?, first));
            }
            let mut session = self.session.borrow_mut();
            if session.is_none() {
                let parent = recording_dir()
                    .ok_or_else(|| Error::Tool("no configuration directory".to_owned()))?;
                private_dir(&parent).map_err(tool)?;
                let dir = tempfile::Builder::new()
                    .prefix(SESSION_PREFIX)
                    .permissions(std::fs::Permissions::from_mode(0o700))
                    .tempdir_in(&parent)
                    .map_err(|err| {
                        Error::Io(format!("could not create a browser profile: {err}"))
                    })?;
                *session = Some(dir);
            }
            match session.as_ref() {
                Some(dir) => Ok((dir.path().to_owned(), first)),
                None => Err(Error::Tool("no browser profile".to_owned())),
            }
        }

        /// Opens `url` in the browser and records what it plays, until
        /// `settings` say it is over. `ends` finishes the sentence "it
        /// records until ..." for the user. With `watch`, a Firefox
        /// profile's session file is read for the pages the tab moves to;
        /// `status` gets the title of the one in front.
        fn capture(
            &self,
            url: &str,
            settings: &Settings,
            ends: &str,
            watch: bool,
            status: impl Fn(&fincast_capture::Progress, Option<String>) -> String,
        ) -> Result<Capture> {
            if !(url.starts_with("https://") || url.starts_with("http://")) {
                return Err(Error::Invalid(format!(
                    "'{url}' is not a page a browser can open"
                )));
            }
            let tool = |error: anyhow::Error| Error::Tool(format!("{error:#}"));
            let (profile, first_of_session) = self.profile()?;
            self.count.set(self.count.get() + 1);
            let wav = self
                .work
                .join(format!("recording-{:04}.wav", self.count.get()));
            if watch {
                // What an earlier recording in a kept profile left behind
                // must not be taken for this one's pages.
                for stale in [session::FILE, "sessionstore.jsonlz4"] {
                    let _ = std::fs::remove_file(profile.join(stale));
                }
            }
            let mut browser = launch(&self.browser, &profile, url).map_err(tool)?;
            self.progress.line(format!(
                "  playing in {} ({}); {}. If it does not start by itself, press play once. {ends}",
                self.browser.name,
                if self.keep_profile {
                    "the profile fincast keeps"
                } else if first_of_session {
                    "a new, empty profile that is deleted when fincast finishes: sign in there if \
                     the page asks"
                } else {
                    "this run's profile, as before"
                },
                if self.listen {
                    "you hear it while it is recorded"
                } else {
                    "it is silent on your speakers while it is recorded"
                },
            ));
            let watch = watch.then(|| PageWatch::start(&profile, &site_of(url)));

            let outcome = match Tap::start(&self.helper, browser.id(), self.listen) {
                Ok(tap) => {
                    let result = record_marked(
                        tap.events(),
                        &wav,
                        settings,
                        |progress| {
                            let playing = watch.as_ref().and_then(PageWatch::now_playing);
                            self.progress.status(status(progress, playing));
                        },
                        || watch.as_ref().map(PageWatch::changes).unwrap_or_default(),
                    );
                    let said = tap.error_output();
                    tap.stop();
                    result.map_err(|error| recording_error(error, &said))
                }
                Err(error) => Err(recording_error(error, "")),
            };
            // Firefox notes a new page up to `WRITE_LAG` after the fact. When
            // the length limit ends the recording, a song that began just
            // before it is only known after that long: without waiting, its
            // beginning would count as the end of the song before it.
            let mut late = Vec::new();
            if let (Some(watch), Ok((recording, pages))) = (&watch, &outcome)
                && recording.stop == Stop::MaxLength
                && !pages.is_empty()
            {
                let wait = settle_time();
                let started = std::time::Instant::now();
                while started.elapsed() < wait && matches!(browser.try_wait(), Ok(None)) {
                    self.progress.status(format!(
                        "the limit is reached; waiting {} s for Firefox to note the last song",
                        wait.saturating_sub(started.elapsed()).as_secs() + 1
                    ));
                    std::thread::sleep(Duration::from_millis(250));
                    late.extend(watch.changes());
                }
            }
            terminate(&mut browser);
            let (rest, titles) = watch.map(PageWatch::finish).unwrap_or_default();
            late.extend(rest);

            let (recording, mut pages) = outcome?;
            // What became known after the recording ended happened at its end.
            let frames =
                (recording.duration.as_secs_f64() * f64::from(recording.sample_rate)) as u64;
            pages.extend(late.into_iter().map(|value| Mark {
                frame: frames,
                value,
            }));
            Ok(Capture {
                recording,
                wav,
                pages,
                titles,
            })
        }

        /// Hands over a song that `record_tracks` cut out earlier.
        fn recorded(&self, file: &Path) -> Result<Media> {
            // The name comes from an item this run made itself; all the
            // same, only files of this run's scratch directory are taken.
            let inside = file
                .parent()
                .and_then(Path::parent)
                .is_some_and(|dir| dir == self.work)
                && file.is_file();
            if !inside {
                return Err(Error::Tool(format!(
                    "the recording of this song is gone ({})",
                    file.display()
                )));
            }
            self.count.set(self.count.get() + 1);
            // ffmpeg in the tools container sees the scratch directory itself.
            let wav = self
                .work
                .join(format!("recording-{:04}.wav", self.count.get()));
            std::fs::rename(file, &wav)
                .map_err(|err| Error::Io(format!("could not move {}: {err}", file.display())))?;
            Ok(Media {
                data: MediaData::Stored(wav.to_string_lossy().into_owned()),
                format: Some("wav".to_owned()),
            })
        }

        /// `--tracks`: plays the one page of `page` until it stops, and
        /// cuts the recording into its songs. Returns the plan of the songs,
        /// one item each, to convert like any other plan.
        ///
        /// Where a song ends is read from the pauses between songs and, in
        /// Firefox, from the profile's session file, which also has the
        /// titles (`fincast_capture::session`).
        pub fn record_tracks(&self, page: &Plan, given: &str) -> Result<Plan> {
            let Some(item) = page.items.first() else {
                return Err(Error::Invalid("there is no page to record".to_owned()));
            };
            // The link as the user gave it: the tidied one in the plan names
            // a single video and would not play the mix it belongs to.
            let given = given.trim();
            let url = if (given.starts_with("https://") || given.starts_with("http://"))
                && site_of(given) == site_of(item.source_url())
            {
                given
            } else {
                item.source_url()
            };
            let tool = |error: anyhow::Error| Error::Tool(format!("{error:#}"));
            let capture_error = |error: fincast_capture::Error| recording_error(error, "");
            let firefox = self.browser.family == Family::Firefox;
            let ends = format!(
                "It records song after song until the page is silent for {} seconds, {} have \
                 passed (--max-minutes) or you close that window.",
                self.settings.silence.as_secs(),
                human(self.settings.max_length),
            );
            let capture = self.capture(
                url,
                &self.settings,
                &ends,
                firefox,
                |progress, playing| match progress.stage {
                    Stage::Waiting => format!(
                        "waiting for the first song ({} of at most {})",
                        human(progress.elapsed),
                        human(self.settings.start_timeout)
                    ),
                    Stage::Recording => format!(
                        "recording {} of at most {}  {}",
                        human(progress.recorded),
                        human(self.settings.max_length),
                        playing.unwrap_or_default()
                    ),
                },
            )?;
            let Capture {
                recording,
                wav,
                pages,
                titles,
            } = capture;
            self.progress.line(format!(
                "  recorded {} ({})",
                human(recording.duration),
                stop_reason(recording.stop, self.settings.silence, false)
            ));

            self.progress
                .status("cutting the recording into songs".to_owned());
            let survey = Survey::of(&wav, self.settings.threshold).map_err(capture_error)?;
            let silences = survey.silences();
            let by_page = !pages.is_empty();
            let cuts = if by_page {
                // A change that became known this early happened before the
                // first sound: the page was opened, then it played.
                let early = survey.frames_in(session::WRITE_LAG);
                let mut started = false;
                let seen: Vec<u64> = pages
                    .iter()
                    .map(|mark| {
                        started |= mark.frame > early;
                        if started { mark.frame } else { 0 }
                    })
                    .collect();
                tracks::cuts_for_changes(&seen, &silences, &survey, session::WRITE_LAG)
            } else {
                tracks::cuts_at_silences(&silences, &recording.breaks, self.track_gap, &survey)
            };
            let dir = self
                .work
                .join(format!("{TRACKS_PREFIX}{:04}", self.count.get()));
            private_dir(&dir).map_err(tool)?;
            let frames: Vec<u64> = cuts.iter().map(|cut| cut.frame).collect();
            let mut pieces = tracks::split(&wav, &survey, &frames, &dir, &tracks::Trim::default())
                .map_err(capture_error)?;
            let _ = std::fs::remove_file(&wav);

            if recording.stop == Stop::MaxLength && pieces.len() > 1 {
                // It was cut off in the middle.
                if let Some(last) = pieces.pop() {
                    let _ = std::fs::remove_file(&last.path);
                    self.progress.line(format!(
                        "  the song that was playing when the limit was reached is left out ({} \
                         of it were recorded)",
                        human(last.duration)
                    ));
                }
            }
            if pieces.is_empty() {
                return Err(Error::Backend {
                    backend: BackendKind::Record,
                    message: "nothing of at least five seconds was recorded".to_owned(),
                });
            }

            let songs: Vec<Song> = pieces
                .iter()
                .map(|piece| Song {
                    file: piece.path.clone(),
                    length: piece.duration,
                    // Part 0 is what played before the first known page.
                    page: piece
                        .part
                        .checked_sub(1)
                        .and_then(|index| pages.get(index))
                        .filter(|_| by_page)
                        .map(|mark| {
                            let title = titles
                                .get(&mark.value.url)
                                .unwrap_or(&mark.value.title)
                                .clone();
                            (mark.value.url.clone(), title)
                        }),
                })
                .collect();
            let how = if by_page {
                "cut where the page moved on to the next one; titles from Firefox".to_owned()
            } else {
                format!(
                    "cut at every silence of {} seconds or more (--track-gap); {}",
                    self.track_gap.as_secs_f32(),
                    if firefox {
                        "Firefox did not show what was playing, so they are numbered"
                    } else {
                        "only Firefox shows fincast what is playing, so they are numbered"
                    }
                )
            };
            self.progress
                .line(format!("  {} song(s), {how}", songs.len()));
            if by_page {
                let guessed = pieces
                    .iter()
                    .filter_map(|piece| piece.part.checked_sub(1).and_then(|index| cuts.get(index)))
                    .filter(|cut| !cut.at_silence && cut.frame > 0)
                    .count();
                if guessed > 0 {
                    self.progress.line(format!(
                        "  warning: {guessed} song(s) start without a pause before them; where \
                         they were cut is an estimate"
                    ));
                }
            }
            for (piece, song) in pieces.iter().zip(&songs) {
                tracing::info!(
                    "song at {} ({} long): {}",
                    human(piece.starts_at),
                    human(piece.duration),
                    song.page
                        .as_ref()
                        .map_or("no page known", |(url, _)| url.as_str())
                );
            }
            Ok(plan_of_songs(page, url, &songs, crate::context::now_unix()))
        }
    }

    #[async_trait(?Send)]
    impl Acquirer for Recorder {
        fn backend(&self) -> BackendKind {
            BackendKind::Record
        }

        async fn acquire(&self, item: &Item) -> Result<Media> {
            if let Some(file) = item.media_url.strip_prefix(RECORDED) {
                return self.recorded(Path::new(file));
            }
            let expected = item.duration_secs.filter(|seconds| *seconds > 0.0);
            let mut settings = self.settings.clone();
            let mut at_video_length = false;
            if let Some(seconds) = expected {
                let end = Duration::from_secs_f64(seconds) + PAST_THE_END;
                if end < settings.max_length {
                    settings.max_length = end;
                    at_video_length = true;
                }
            }
            let capture = self.capture(
                item.source_url(),
                &settings,
                "Closing that window ends the recording early.",
                false,
                |progress, _| match progress.stage {
                    Stage::Waiting => format!(
                        "waiting for the video to start ({} of at most {})",
                        human(progress.elapsed),
                        human(self.settings.start_timeout)
                    ),
                    Stage::Recording => match expected {
                        Some(seconds) => format!(
                            "recording {} of {}  {}",
                            human(progress.recorded),
                            human(Duration::from_secs_f64(seconds)),
                            item.title
                        ),
                        None => format!("recording {}  {}", human(progress.recorded), item.title),
                    },
                },
            )?;
            let recording = capture.recording;
            self.progress.line(format!(
                "  recorded {} ({})",
                human(recording.duration),
                stop_reason(recording.stop, self.settings.silence, at_video_length)
            ));
            if let Some(seconds) = expected
                && recording.duration.as_secs_f64() < seconds * 0.9
            {
                self.progress.line(format!(
                    "  warning: the video is {} long but only {} were recorded. If it stopped at \
                     a quiet stretch, record again with a longer --silence",
                    human(Duration::from_secs_f64(seconds)),
                    human(recording.duration)
                ));
            }
            Ok(Media {
                data: MediaData::Stored(capture.wav.to_string_lossy().into_owned()),
                format: Some("wav".to_owned()),
            })
        }
    }

    /// Plays a test tone with the system's own player and records it.
    /// Returns how much of it arrived.
    pub fn self_test() -> anyhow::Result<Duration> {
        let Some(dir) = recording_dir() else {
            anyhow::bail!("there is no configuration directory on this system");
        };
        let helper = helper::locate(&dir)?;
        let scratch = tempfile::TempDir::with_prefix("fincast-record-test-")
            .context("could not create a scratch directory")?;
        let tone_file = scratch.path().join("tone.wav");
        tone::write(&tone_file, 5.0)?;
        // Test hook: another player than macOS's afplay.
        let player = std::env::var_os("FINCAST_RECORD_TEST_PLAYER")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/usr/bin/afplay"));
        let mut playing = Command::new(&player)
            .arg(&tone_file)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .with_context(|| format!("could not start {}", player.display()))?;
        let settings = Settings {
            silence: Duration::from_secs(2),
            start_timeout: Duration::from_secs(15),
            ..Settings::default()
        };
        let result = Tap::start(&helper, playing.id(), false).and_then(|tap| {
            let result = record(
                tap.events(),
                &scratch.path().join("heard.wav"),
                &settings,
                |_| {},
            );
            tap.stop();
            result
        });
        terminate(&mut playing);
        Ok(result?.duration)
    }
}

#[cfg(not(unix))]
#[async_trait(?Send)]
impl Acquirer for Recorder {
    fn backend(&self) -> BackendKind {
        BackendKind::Record
    }

    async fn acquire(&self, _item: &Item) -> Result<Media> {
        let _ = (
            &self.work,
            &self.helper,
            &self.settings,
            self.listen,
            self.keep_profile,
            &self.session,
        );
        let _ = (
            &self.progress,
            &self.count,
            recording_error,
            NO_SOUND_ADVICE,
        );
        Err(Error::Tool(
            "recording is only available on macOS".to_owned(),
        ))
    }
}

#[cfg(not(unix))]
impl Recorder {
    pub fn record_tracks(&self, page: &Plan, given: &str) -> Result<Plan> {
        let _ = (self.track_gap, plan_of_songs, page, given, TRACKS_PREFIX);
        Err(Error::Tool(
            "recording is only available on macOS".to_owned(),
        ))
    }
}

/// The recorder as the router holds it, while the session keeps it too
/// (for `--tracks`).
pub struct SharedRecorder(pub std::rc::Rc<Recorder>);

#[async_trait(?Send)]
impl Acquirer for SharedRecorder {
    fn backend(&self) -> BackendKind {
        self.0.backend()
    }

    async fn acquire(&self, item: &Item) -> Result<Media> {
        self.0.acquire(item).await
    }
}

#[cfg(not(unix))]
pub fn self_test() -> anyhow::Result<Duration> {
    anyhow::bail!("recording is only available on macOS")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn classified(url: &str) -> source::Source {
        source::classify(url).unwrap()
    }

    #[test]
    fn pages_get_a_usable_title_from_their_link() {
        let cases = [
            (
                "https://www.linkedin.com/events/7100000000000000001/",
                "LinkedIn event 7100000000000000001",
            ),
            (
                "https://www.linkedin.com/posts/someone_a-talk-activity-7300000000000000000-AbCd",
                "LinkedIn video someone_a-talk-activity-7300000000000000",
            ),
            (
                "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
                "YouTube video dQw4w9WgXcQ",
            ),
        ];
        for (url, expected) in cases {
            assert_eq!(fallback_title(&classified(url)), expected, "{url}");
        }
    }

    #[test]
    fn a_titled_page_is_a_one_item_plan_that_asks_the_site_nothing() {
        let source = classified("https://www.linkedin.com/events/7100000000000000001/");
        let plan = single_page_plan(&source, "  Opening session, part 1 ");
        assert_eq!(plan.backend, BackendKind::Record);
        assert_eq!(plan.collection.id, "record:linkedin");
        assert_eq!(plan.collection.source, SourceKind::LinkedIn);
        assert_eq!(plan.items.len(), 1);
        let item = &plan.items[0];
        assert_eq!(item.title, "Opening session, part 1");
        assert_eq!(item.source_url(), source.url);
        assert_eq!(item.id, source.url, "the same page is not recorded twice");
    }

    #[test]
    fn tab_titles_become_song_titles() {
        let cases = [
            (
                "Some Band - A Song (Official Video) - YouTube",
                Some("Some Band - A Song (Official Video)"),
            ),
            (
                "(3) Some Band - A Song - YouTube",
                Some("Some Band - A Song"),
            ),
            ("(99+) A Song - YouTube Music", Some("A Song")),
            ("(Live) A Song - YouTube", Some("(Live) A Song")),
            ("A talk | LinkedIn", Some("A talk")),
            ("  Plain title ", Some("Plain title")),
            ("YouTube", None),
            ("(1) YouTube", None),
            ("https://www.youtube.com/watch?v=fixtureVid1", None),
            ("", None),
        ];
        for (tab, expected) in cases {
            assert_eq!(song_title(tab).as_deref(), expected, "{tab:?}");
        }
    }

    #[test]
    fn the_video_of_a_watch_page_is_recognised() {
        let video = youtube_video;
        assert_eq!(
            video("https://www.youtube.com/watch?v=fixtureVid2&list=RDfixtureVid1&index=2"),
            Some("fixtureVid2")
        );
        assert_eq!(
            video("https://music.youtube.com/watch?list=RDx&v=fixtureVid3#t=1"),
            Some("fixtureVid3")
        );
        assert_eq!(video("https://www.youtube.com/"), None);
        assert_eq!(video("https://www.youtube.com/watch?v=../../etc"), None);
        assert_eq!(video("https://example.net/watch?v=fixtureVid2"), None);
        assert_eq!(
            site_of("https://www.YouTube.com:443/watch?v=x"),
            "youtube.com"
        );
        assert_eq!(site_of("https://youtu.be/fixtureVid1"), "youtube.com");
        assert_eq!(
            site_of("https://www.linkedin.com/events/1/"),
            "linkedin.com"
        );
        assert_eq!(site_of("https://www.example.net/a"), "example.net");
    }

    #[test]
    fn songs_become_items_in_the_order_they_played() {
        let source = classified("https://www.youtube.com/watch?v=fixtureVid1&list=RDfixtureVid1");
        let page = single_page_plan(&source, "Morning mix");
        let opened = "https://www.youtube.com/watch?v=fixtureVid1&list=RDfixtureVid1";
        let song = |name: &str, page: Option<(&str, &str)>| Song {
            file: PathBuf::from(format!("/scratch/tracks-0001/{name}")),
            length: Duration::from_secs(200),
            page: page.map(|(url, title)| (url.to_owned(), title.to_owned())),
        };
        let songs = [
            // Played before the browser told what it was.
            song("piece-0001.wav", None),
            song(
                "piece-0002.wav",
                Some((
                    "https://www.youtube.com/watch?v=fixtureVid2&list=RDfixtureVid1",
                    "(1) Second Song - YouTube",
                )),
            ),
            // A page without a title of its own.
            song(
                "piece-0003.wav",
                Some(("https://www.youtube.com/watch?v=fixtureVid3", "YouTube")),
            ),
            // The second song came round again.
            song(
                "piece-0004.wav",
                Some((
                    "https://www.youtube.com/watch?v=fixtureVid2",
                    "Second Song - YouTube",
                )),
            ),
            // Not a video page.
            song(
                "piece-0005.wav",
                Some(("https://www.youtube.com/feed/library", "Library - YouTube")),
            ),
        ];
        let plan = plan_of_songs(&page, opened, &songs, 1_800_000_000);
        assert_eq!(plan.collection, page.collection);
        assert_eq!(plan.backend, BackendKind::Record);
        let seen: Vec<(&str, &str, &str)> = plan
            .items
            .iter()
            .map(|item| (item.id.as_str(), item.title.as_str(), item.source_url()))
            .collect();
        assert_eq!(
            seen,
            [
                (
                    "recorded:1800000000:1:https://www.youtube.com/watch?v=fixtureVid1&list=RDfixtureVid1",
                    "Morning mix (track 01)",
                    opened
                ),
                (
                    "youtube:fixtureVid2",
                    "Second Song",
                    "https://www.youtube.com/watch?v=fixtureVid2"
                ),
                (
                    "youtube:fixtureVid3",
                    "Morning mix (track 03)",
                    "https://www.youtube.com/watch?v=fixtureVid3"
                ),
                (
                    "youtube:fixtureVid2#2",
                    "Second Song",
                    "https://www.youtube.com/watch?v=fixtureVid2"
                ),
                (
                    "https://www.youtube.com/feed/library",
                    "Library",
                    "https://www.youtube.com/feed/library"
                ),
            ]
        );
        assert_eq!(
            plan.items[1].media_url,
            "fincast-recorded:/scratch/tracks-0001/piece-0002.wav"
        );
        assert_eq!(plan.items[1].duration_secs, Some(200.0));
    }

    #[test]
    fn silent_recordings_come_with_advice() {
        let error = recording_error(
            fincast_capture::Error::NoSound("no sound arrived within 10:00".into()),
            "",
        );
        let text = error.to_string();
        assert!(text.contains("press play once"), "{text}");
        assert!(text.contains("System Audio Recording Only"), "{text}");
        let error = recording_error(
            fincast_capture::Error::Helper("the recorder stopped unexpectedly".into()),
            "first line\nmacOS did not create the recording tap (error -1)",
        );
        assert!(
            error
                .to_string()
                .ends_with("[macOS did not create the recording tap (error -1)]")
        );
    }
}
