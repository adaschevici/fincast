//! `fincast login` and `fincast logout`: a login made only for fincast.
//!
//! yt-dlp sometimes needs the cookies of a signed-in account. Instead of
//! handing it the cookies of the browser you use every day, `fincast login`
//! opens a browser on a new, empty, temporary profile and lets you log in
//! there. That creates a separate session. fincast keeps only that session's
//! cookies for the one site, in a private file, and deletes the profile.
//!
//! fincast never reads a profile you use, and never asks yt-dlp to read
//! cookies from a browser.

#[cfg(unix)]
pub(crate) mod browser;
#[cfg(unix)]
mod chromium;
#[cfg(unix)]
mod cookies;
#[cfg(unix)]
pub(crate) mod firefox;

use std::path::PathBuf;

use crate::args::{LoginArgs, LogoutArgs};
use crate::config::{Config, config_path};
use crate::outcome::Outcome;

/// A site fincast can keep a login for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Site {
    Youtube,
    Linkedin,
}

impl Site {
    pub const ALL: [Site; 2] = [Site::Youtube, Site::Linkedin];

    /// Name on the command line and in file names.
    pub fn key(self) -> &'static str {
        match self {
            Site::Youtube => "youtube",
            Site::Linkedin => "linkedin",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Site::Youtube => "YouTube",
            Site::Linkedin => "LinkedIn",
        }
    }

    /// Hosts (and their subdomains) whose links get this login's cookies.
    pub fn url_hosts(self) -> Vec<String> {
        let hosts: &[&str] = match self {
            Site::Youtube => &["youtube.com", "youtu.be", "youtube-nocookie.com"],
            Site::Linkedin => &["linkedin.com"],
        };
        hosts.iter().map(|host| (*host).to_owned()).collect()
    }
}

/// The folder with saved logins, next to the config file.
pub fn logins_dir() -> Option<PathBuf> {
    config_path()?.parent().map(|dir| dir.join("logins"))
}

/// Where the login for `site` is kept.
pub fn file_for(site: Site) -> Option<PathBuf> {
    logins_dir().map(|dir| dir.join(format!("{}.cookies.txt", site.key())))
}

/// Folder names of the temporary browser profiles `fincast login` makes
/// start with this.
pub(crate) const PROFILE_PREFIX: &str = "browser-profile-";

/// Deletes the temporary profiles of logins that did not get to delete their
/// own (stopped with Ctrl-C, a crash). Such a profile holds a signed-in
/// session, so it must not stay. Returns how many there were.
///
/// A login that is running right now would lose its profile too; logging in
/// is one at a time.
pub fn remove_leftover_profiles() -> usize {
    let Some(dir) = logins_dir() else {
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
                .starts_with(PROFILE_PREFIX)
                && entry.path().is_dir()
        })
        .filter(|entry| std::fs::remove_dir_all(entry.path()).is_ok())
        .count()
}

/// The logins that exist right now.
pub fn saved() -> Vec<(Site, PathBuf)> {
    Site::ALL
        .into_iter()
        .filter_map(|site| file_for(site).map(|file| (site, file)))
        .filter(|(_, file)| file.is_file())
        .collect()
}

pub fn logout(args: &LogoutArgs) -> anyhow::Result<Outcome> {
    // `--recording` alone forgets only the recording profile; no site and
    // no flag forgets everything.
    let sites: Vec<Site> = match (args.site, args.recording) {
        (Some(site), _) => vec![site],
        (None, true) => Vec::new(),
        (None, false) => Site::ALL.to_vec(),
    };
    let leftovers = remove_leftover_profiles();
    if leftovers > 0 {
        println!(
            "Removed {leftovers} temporary browser profile(s) that an interrupted `fincast login` \
             left behind."
        );
    }
    for site in sites {
        match file_for(site) {
            Some(file) if file.is_file() => {
                std::fs::remove_file(&file)
                    .map_err(|err| anyhow::anyhow!("could not remove {}: {err}", file.display()))?;
                println!(
                    "Removed the {} login from this computer. The session itself still exists on \
                     {}'s side until it expires; end it in your account's security settings \
                     (devices / active sessions) if you want it gone now.",
                    site.label(),
                    site.label()
                );
            }
            _ => println!("No {} login was saved.", site.label()),
        }
    }
    if args.recording || args.site.is_none() {
        if crate::record::forget_profiles()? {
            println!(
                "Removed the browser profile fincast kept for recording, with every login in it. \
                 Those sessions still exist on the sites' side until they expire; end them in \
                 each account's security settings if you want them gone now."
            );
        } else {
            println!("No recording profile was on this computer.");
        }
    }
    Ok(Outcome {
        succeeded: 1,
        ..Outcome::default()
    })
}

#[cfg(not(unix))]
pub fn run(args: &LoginArgs, config: &Config) -> anyhow::Result<Outcome> {
    // Nothing to choose here yet; the settings are read on other systems.
    let _ = (
        args.site,
        &args.browser,
        &args.start_url,
        args.record,
        &config.browser,
    );
    anyhow::bail!(
        "`fincast login` is not available on Windows yet. Log in to the site in a private browser \
         window, export its cookies as cookies.txt, close the window and pass --cookies FILE."
    )
}

#[cfg(unix)]
pub use unix::run;

#[cfg(unix)]
pub(crate) use unix::{BrowserSession, terminate};

#[cfg(unix)]
mod unix {
    use std::io::Write;
    use std::os::unix::fs::DirBuilderExt;
    use std::process::{Child, Command, Stdio};
    use std::time::{Duration, Instant};

    use anyhow::{Context, bail};

    use super::browser::{self, Family};
    use super::cookies::{self, Cookie};
    use super::{
        Config, LoginArgs, Outcome, PROFILE_PREFIX, Site, chromium, file_for, firefox,
        remove_leftover_profiles,
    };

    /// A browser running on the temporary profile.
    pub(crate) trait BrowserSession {
        /// Every cookie the profile holds right now.
        fn cookies(&mut self) -> anyhow::Result<Vec<Cookie>>;
        /// Whether new cookies take a few seconds to become readable.
        fn settles_slowly(&self) -> bool;
        /// Quits the browser.
        fn close(self: Box<Self>);
    }

    /// What logging in to a site involves.
    struct Spec {
        login_url: String,
        /// Only cookies of these domains are kept.
        cookie_domains: Vec<String>,
        /// A logged-in session has at least one cookie with one of these names.
        markers: Vec<String>,
    }

    fn owned(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| (*word).to_owned()).collect()
    }

    fn spec_for(site: Site, start_url: Option<&str>) -> Spec {
        let mut spec = default_spec(site);
        if let Some(url) = start_url {
            spec.login_url = url.to_owned();
        }
        spec
    }

    fn default_spec(site: Site) -> Spec {
        // Test hook: a local page stands in for the site's login.
        if let Ok(url) = std::env::var("FINCAST_LOGIN_TEST_URL") {
            return Spec {
                login_url: url,
                cookie_domains: owned(&["127.0.0.1", "localhost"]),
                markers: owned(&["session"]),
            };
        }
        match site {
            // YouTube's home page, where the user presses YouTube's own
            // "Sign in" button. fincast neither builds Google's sign-in link nor
            // relies on a redirect to it: a hand-built link was rejected by
            // YouTube ("Invalid url forwarding parameter"), and the button is the
            // one route that is right by construction.
            Site::Youtube => Spec {
                login_url: "https://www.youtube.com/".to_owned(),
                // Not google.com: the saved login cannot reach the rest of the Google account.
                cookie_domains: owned(&["youtube.com"]),
                markers: owned(&[
                    "SAPISID",
                    "__Secure-3PAPISID",
                    "__Secure-1PAPISID",
                    "LOGIN_INFO",
                ]),
            },
            Site::Linkedin => Spec {
                login_url: "https://www.linkedin.com/login".to_owned(),
                cookie_domains: owned(&["linkedin.com"]),
                markers: owned(&["li_at"]),
            },
        }
    }

    /// Asks the process to quit, and stops it if it does not.
    pub(crate) fn terminate(child: &mut Child) {
        if matches!(child.try_wait(), Ok(Some(_))) {
            return;
        }
        let _ = Command::new("kill")
            .arg("-TERM")
            .arg(child.id().to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if matches!(child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = child.kill();
        let _ = child.wait();
    }

    fn settle_seconds() -> u64 {
        std::env::var("FINCAST_LOGIN_SETTLE_SECS")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(12)
    }

    /// Waits for the user, then takes the site's cookies once they show a login.
    fn collect(
        session: &mut dyn BrowserSession,
        spec: &Spec,
        site: Site,
    ) -> anyhow::Result<Vec<Cookie>> {
        loop {
            print!("Press Enter when you are logged in (or type q and Enter to cancel): ");
            std::io::stdout().flush().ok();
            let mut answer = String::new();
            let read = std::io::stdin()
                .read_line(&mut answer)
                .context("could not read from the terminal")?;
            if read == 0 {
                bail!("the login was cancelled (no terminal to confirm on); nothing was saved");
            }
            if answer.trim().eq_ignore_ascii_case("q") {
                bail!("the login was cancelled; nothing was saved");
            }
            let tries = if session.settles_slowly() {
                settle_seconds().max(1)
            } else {
                1
            };
            for attempt in 0..tries {
                if attempt > 0 {
                    std::thread::sleep(Duration::from_secs(1));
                }
                let all = match session.cookies() {
                    Ok(all) => all,
                    // The database may be mid-write; the next try reads it again.
                    Err(error) if session.settles_slowly() => {
                        tracing::debug!(%error, "cookies not readable yet");
                        Vec::new()
                    }
                    Err(error) => return Err(error),
                };
                let kept = cookies::only_domains(all, &spec.cookie_domains);
                if kept
                    .iter()
                    .any(|cookie| spec.markers.contains(&cookie.name))
                {
                    return Ok(kept);
                }
            }
            println!(
                "That window is not logged in to {} yet. Finish logging in there first.",
                site.label()
            );
        }
    }

    /// `fincast login SITE --record`: sign in inside the profile that
    /// `fincast record` plays videos in. Nothing is read from that profile
    /// and nothing is copied out of it.
    fn sign_in_for_recording(
        args: &LoginArgs,
        config: &Config,
        spec: &Spec,
    ) -> anyhow::Result<Outcome> {
        let site = args.site;
        let browser = browser::find(args.browser.as_deref().or(config.browser.as_deref()))?;
        let profile = crate::record::profile_for(&browser)?;
        println!(
            "Opening {} with the profile fincast keeps for recording. The profile you normally \
             use is not touched, and no cookies are copied out of this one.",
            browser.name
        );
        println!("It opens {}", spec.login_url);
        println!("1. Log in to {} in the window that opens.", site.label());
        println!("2. Come back here and press Enter. fincast then closes that window.");
        let mut child = crate::record::launch(&browser, &profile, &spec.login_url)?;
        print!("Press Enter when you are logged in: ");
        std::io::stdout().flush().ok();
        let mut answer = String::new();
        let _ = std::io::stdin().read_line(&mut answer);
        terminate(&mut child);
        println!(
            "The login stays in {} until `fincast logout --recording`. \
             `fincast record URL --keep-profile` plays {} links there, signed in.",
            profile.display(),
            site.label()
        );
        Ok(Outcome {
            succeeded: 1,
            ..Outcome::default()
        })
    }

    pub fn run(args: &LoginArgs, config: &Config) -> anyhow::Result<Outcome> {
        let site = args.site;
        if let Some(url) = args.start_url.as_deref()
            && !(url.starts_with("https://") || url.starts_with("http://"))
        {
            // The page is handed to the browser as an argument: it has to be
            // an address, never something the browser could read as an option.
            bail!("--start-url expects an http or https address, not '{url}'");
        }
        let spec = spec_for(site, args.start_url.as_deref());
        if args.record {
            return sign_in_for_recording(args, config, &spec);
        }
        let Some(file) = file_for(site) else {
            bail!("there is no configuration directory on this system to keep the login in");
        };
        let Some(dir) = file.parent() else {
            bail!("{} has no parent directory", file.display());
        };
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
            .with_context(|| format!("could not create {}", dir.display()))?;

        let browser = browser::find(args.browser.as_deref().or(config.browser.as_deref()))?;
        // A login that was interrupted could not delete its signed-in profile.
        let leftovers = remove_leftover_profiles();
        if leftovers > 0 {
            println!(
                "Deleted {leftovers} temporary browser profile(s) an interrupted login left behind."
            );
        }
        // The profile lives next to the logins (owner-only) and is deleted afterwards.
        let profile = tempfile::Builder::new()
            .prefix(PROFILE_PREFIX)
            .permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700))
            .tempdir_in(dir)
            .context("could not create a temporary browser profile")?;
        crate::clean::mark_in_use(profile.path());

        println!(
            "Opening {} with a new, empty profile. The profile you normally use, and its cookies, \
             are not touched.",
            browser.name
        );
        println!("It opens {}", spec.login_url);
        if site == Site::Youtube {
            println!(
                "1. In the window that opens, press \"Sign in\" (top right; accept or reject the \
                 cookie notice first if one appears) and log in."
            );
        } else {
            println!("1. Log in to {} in the window that opens.", site.label());
        }
        println!("2. Come back here and press Enter. fincast then closes that window.");

        let extra_args: Vec<String> = std::env::var("FINCAST_LOGIN_BROWSER_ARGS")
            .unwrap_or_default()
            .split_whitespace()
            .map(str::to_owned)
            .collect();
        let mut session: Box<dyn BrowserSession> = match browser.family {
            Family::Firefox => Box::new(firefox::start(
                &browser.program,
                profile.path(),
                &spec.login_url,
                &extra_args,
            )?),
            Family::Chromium => Box::new(chromium::start(
                &browser.program,
                profile.path(),
                &spec.login_url,
                &extra_args,
            )?),
        };
        let collected = collect(session.as_mut(), &spec, site);
        session.close();
        let profile_path = profile.path().to_owned();
        if let Err(error) = profile.close() {
            eprintln!(
                "warning: could not delete the temporary profile {} ({error}); delete it yourself",
                profile_path.display()
            );
        }
        let kept = collected?;

        cookies::write_private(&file, &cookies::to_netscape(&kept))?;
        println!(
            "Saved a {} login for fincast: {} cookies in {}",
            site.label(),
            kept.len(),
            file.display()
        );
        println!(
            "fincast uses it for {} links from now on (`--no-login` skips it once, `fincast logout {}` removes it).",
            site.label(),
            site.key()
        );
        Ok(Outcome {
            succeeded: 1,
            ..Outcome::default()
        })
    }
}
