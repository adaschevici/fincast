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
    /// Where status lines go.
    pub progress: Progress,
}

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
}

impl RecordResolver {
    pub fn new(ytdlp: YtDlp, title: Option<String>) -> RecordResolver {
        RecordResolver { ytdlp, title }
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

    use fincast_capture::record::human;
    use fincast_capture::{Stage, Stop, Tap, record, tone};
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
                let prefs = format!("{}{RECORDING_PREFS}", crate::login::firefox::USER_JS);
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

    #[async_trait(?Send)]
    impl Acquirer for Recorder {
        fn backend(&self) -> BackendKind {
            BackendKind::Record
        }

        async fn acquire(&self, item: &Item) -> Result<Media> {
            let url = item.source_url();
            if !(url.starts_with("https://") || url.starts_with("http://")) {
                return Err(Error::Invalid(format!(
                    "'{url}' is not a page a browser can open"
                )));
            }
            let tool = |error: anyhow::Error| Error::Tool(format!("{error:#}"));
            // One new, empty profile for the whole run: signed in once, in the
            // window, and deleted when the run ends. Nothing signed-in stays.
            let first_of_session = self.session.borrow().is_none();
            let profile = if self.keep_profile {
                profile_for(&self.browser).map_err(tool)?
            } else {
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
                    Some(dir) => dir.path().to_owned(),
                    None => return Err(Error::Tool("no browser profile".to_owned())),
                }
            };

            self.count.set(self.count.get() + 1);
            let wav = self
                .work
                .join(format!("recording-{:04}.wav", self.count.get()));
            let mut browser = launch(&self.browser, &profile, url).map_err(tool)?;
            self.progress.line(format!(
                "  playing in {} ({}); {}. If it does not start by itself, press play once. \
                 Closing that window ends the recording early.",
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
            let outcome = match Tap::start(&self.helper, browser.id(), self.listen) {
                Ok(tap) => {
                    let result = record(tap.events(), &wav, &settings, |progress| {
                        let message = match progress.stage {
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
                                None => format!(
                                    "recording {}  {}",
                                    human(progress.recorded),
                                    item.title
                                ),
                            },
                        };
                        self.progress.status(message);
                    });
                    let said = tap.error_output();
                    tap.stop();
                    result.map_err(|error| recording_error(error, &said))
                }
                Err(error) => Err(recording_error(error, "")),
            };
            terminate(&mut browser);

            let recording = outcome?;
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
                data: MediaData::Stored(wav.to_string_lossy().into_owned()),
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
