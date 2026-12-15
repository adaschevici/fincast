//! Logging in with Firefox: a normal Firefox on a new, empty profile, whose
//! cookie database fincast reads afterwards. Nothing is attached to the
//! browser while you log in.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use anyhow::Context;

use super::BrowserSession;
use super::cookies::Cookie;

/// Keeps a brand-new profile from opening welcome pages and asking questions.
pub(crate) const USER_JS: &str = r#"// Written by fincast for a profile only fincast uses.
user_pref("browser.shell.checkDefaultBrowser", false);
user_pref("browser.aboutwelcome.enabled", false);
user_pref("browser.startup.homepage_override.mstone", "ignore");
user_pref("startup.homepage_welcome_url", "");
user_pref("startup.homepage_welcome_url.additional", "");
user_pref("datareporting.policy.dataSubmissionEnabled", false);
user_pref("datareporting.healthreport.uploadEnabled", false);
user_pref("toolkit.telemetry.reportingpolicy.firstRun", false);
user_pref("browser.tabs.warnOnClose", false);
user_pref("browser.warnOnQuit", false);
user_pref("signon.rememberSignons", false);
"#;

/// Firefox stores `expiry` in seconds, and in milliseconds since version 142.
const LARGEST_SECONDS: i64 = 100_000_000_000;

pub struct FirefoxSession {
    child: Child,
    profile: PathBuf,
}

pub fn start(
    program: &Path,
    profile: &Path,
    url: &str,
    extra_args: &[String],
) -> anyhow::Result<FirefoxSession> {
    std::fs::write(profile.join("user.js"), USER_JS)
        .context("could not prepare the temporary browser profile")?;
    let mut command = Command::new(program);
    // A separate instance, even while your everyday Firefox is running.
    command.arg("--no-remote").arg("--profile").arg(profile);
    if cfg!(target_os = "macos") {
        // Bring the new window to the front instead of leaving it behind the terminal.
        command.arg("-foreground");
    }
    let child = command
        .args(extra_args)
        .arg(url)
        .env_remove(fincast_ytdlp::COOKIES_ENV)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("could not start {}", program.display()))?;
    Ok(FirefoxSession {
        child,
        profile: profile.to_owned(),
    })
}

impl BrowserSession for FirefoxSession {
    fn cookies(&mut self) -> anyhow::Result<Vec<Cookie>> {
        read_cookies(&self.profile)
    }

    /// Firefox writes cookies to its database a few seconds after it gets them.
    fn settles_slowly(&self) -> bool {
        true
    }

    fn close(mut self: Box<Self>) {
        super::terminate(&mut self.child);
    }
}

/// Reads the cookies of a Firefox profile, also while Firefox is running.
///
/// The database and its write-ahead log are copied first, so Firefox's own
/// files are never opened by SQLite. Cookies of containers, private windows
/// and partitioned third parties (non-empty `originAttributes`) are left out.
pub fn read_cookies(profile: &Path) -> anyhow::Result<Vec<Cookie>> {
    let database = profile.join("cookies.sqlite");
    if !database.is_file() {
        return Ok(Vec::new());
    }
    // The copy holds every cookie of the session: nobody else may read it.
    let scratch = crate::context::private_temp_dir("fincast-cookies-")
        .context("could not create a scratch directory")?;
    let copy = scratch.path().join("cookies.sqlite");
    std::fs::copy(&database, &copy).context("could not copy the browser's cookie database")?;
    let log = profile.join("cookies.sqlite-wal");
    if log.is_file() {
        std::fs::copy(&log, scratch.path().join("cookies.sqlite-wal"))
            .context("could not copy the browser's cookie database")?;
    }

    let connection =
        rusqlite::Connection::open(&copy).context("could not open the cookie database")?;
    let mut statement = connection
        .prepare(
            "SELECT host, path, name, value, expiry, isSecure, isHttpOnly \
             FROM moz_cookies WHERE originAttributes = '' ORDER BY host, name",
        )
        .context("this does not look like a Firefox cookie database")?;
    let rows = statement
        .query_map([], |row| {
            let expiry: i64 = row.get(4)?;
            Ok(Cookie {
                domain: row.get(0)?,
                path: row.get(1)?,
                name: row.get(2)?,
                value: row.get(3)?,
                expires: if expiry > LARGEST_SECONDS {
                    expiry / 1000
                } else {
                    expiry
                },
                secure: row.get::<_, i64>(5)? != 0,
                http_only: row.get::<_, i64>(6)? != 0,
            })
        })
        .context("could not read the cookie database")?;
    rows.collect::<Result<Vec<_>, _>>()
        .context("could not read the cookie database")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A cookie database with the columns of a current Firefox.
    pub(crate) fn database(profile: &Path, rows: &[(&str, &str, &str, i64, &str)]) {
        let connection = rusqlite::Connection::open(profile.join("cookies.sqlite")).unwrap();
        connection
            .execute_batch(
                "CREATE TABLE moz_cookies (id INTEGER PRIMARY KEY, originAttributes TEXT NOT NULL \
                 DEFAULT '', name TEXT, value TEXT, host TEXT, path TEXT, expiry INTEGER, \
                 lastAccessed INTEGER, creationTime INTEGER, isSecure INTEGER, isHttpOnly INTEGER, \
                 inBrowserElement INTEGER DEFAULT 0, sameSite INTEGER DEFAULT 0, \
                 schemeMap INTEGER DEFAULT 0, isPartitionedAttributeSet INTEGER DEFAULT 0);",
            )
            .unwrap();
        for (host, name, value, expiry, origin) in rows {
            connection
                .execute(
                    "INSERT INTO moz_cookies (originAttributes, name, value, host, path, expiry, \
                     isSecure, isHttpOnly) VALUES (?1, ?2, ?3, ?4, '/', ?5, 1, 1)",
                    rusqlite::params![origin, name, value, host, expiry],
                )
                .unwrap();
        }
    }

    #[test]
    fn reads_a_profile_and_normalises_expiry() {
        let profile = tempfile::tempdir().unwrap();
        database(
            profile.path(),
            &[
                (".youtube.com", "SAPISID", "abc", 1_900_000_000, ""),
                (".youtube.com", "LOGIN_INFO", "def", 1_900_000_000_000, ""),
                (
                    ".youtube.com",
                    "tracker",
                    "x",
                    1_900_000_000,
                    "^partitionKey=%28https%2Cexample.org%29",
                ),
                (
                    ".youtube.com",
                    "work",
                    "x",
                    1_900_000_000,
                    "^userContextId=2",
                ),
            ],
        );
        let cookies = read_cookies(profile.path()).unwrap();
        let names: Vec<&str> = cookies.iter().map(|cookie| cookie.name.as_str()).collect();
        assert_eq!(
            names,
            ["LOGIN_INFO", "SAPISID"],
            "only the plain first-party jar"
        );
        assert!(cookies.iter().all(|cookie| cookie.expires == 1_900_000_000));
        assert!(
            cookies
                .iter()
                .all(|cookie| cookie.secure && cookie.http_only)
        );
    }

    #[test]
    fn a_profile_without_cookies_is_empty_not_an_error() {
        let profile = tempfile::tempdir().unwrap();
        assert_eq!(read_cookies(profile.path()).unwrap(), Vec::new());
    }
}
