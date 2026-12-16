//! `fincast shows`: the shows you follow in Apple Podcasts.
//!
//! The Podcasts app on a Mac keeps its library, with the feed address of
//! every show, in a database in its own folder. fincast copies that file to
//! a private scratch folder, reads the list of shows from the copy and
//! deletes it: the app's own files are never opened by SQLite and nothing is
//! ever written to them. Only the list is read (title, publisher, feed
//! address, Apple's number of the show); nothing about what you played.

use std::path::{Path, PathBuf};

use anyhow::{Context, bail};

use crate::args::ShowsArgs;
use crate::outcome::Outcome;

/// Names a library file to read instead of the Podcasts app's own.
const LIBRARY_VARIABLE: &str = "FINCAST_APPLE_PODCASTS_LIBRARY";

/// The library's file name inside the app's folder.
const LIBRARY_FILE: &str = "MTLibrary.sqlite";

/// One show of the library.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Show {
    pub title: String,
    pub author: Option<String>,
    /// The publisher's feed address, as the app stored it.
    pub feed: Option<String>,
    /// Apple's number of the show.
    pub apple_id: Option<i64>,
    /// `false` for a show that is in the library without being followed
    /// (one whose episode was played once, for example).
    pub followed: bool,
}

impl Show {
    /// What fincast can convert: the feed, else the show's Apple Podcasts
    /// page (fincast looks the feed up from there).
    pub fn link(&self) -> Option<String> {
        if let Some(feed) = self.feed.as_deref().filter(|feed| is_web_address(feed)) {
            return Some(feed.to_owned());
        }
        self.apple_id
            .filter(|id| *id > 0)
            .map(|id| format!("https://podcasts.apple.com/podcast/id{id}"))
    }

    /// Where to ask for the show's feed when the address in the library no
    /// longer works: its page at Apple, whose directory knows the current
    /// feed. `None` when the page is the link already, or is not known.
    pub fn alternate(&self) -> Option<String> {
        let page = self
            .apple_id
            .filter(|id| *id > 0)
            .map(|id| format!("https://podcasts.apple.com/podcast/id{id}"))?;
        (self.link().as_deref() != Some(page.as_str())).then_some(page)
    }
}

fn is_web_address(text: &str) -> bool {
    text.starts_with("https://") || text.starts_with("http://")
}

/// Where the Podcasts app keeps its library: `HOME/Library/Group
/// Containers/<team>.groups.com.apple.podcasts/Documents/MTLibrary.sqlite`.
fn find_library(home: &Path) -> anyhow::Result<PathBuf> {
    let containers = home.join("Library").join("Group Containers");
    let mut tried = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&containers) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !name.ends_with(".groups.com.apple.podcasts") {
                continue;
            }
            let file = entry.path().join("Documents").join(LIBRARY_FILE);
            if file.is_file() {
                return Ok(file);
            }
            tried.push(file);
        }
    }
    let looked = match tried.first() {
        Some(file) => file.display().to_string(),
        None => containers
            .join("*.groups.com.apple.podcasts")
            .join("Documents")
            .join(LIBRARY_FILE)
            .display()
            .to_string(),
    };
    bail!(
        "the library of the Podcasts app was not found (looked for {looked}). Open the Podcasts \
         app on this Mac once, signed in and with \"Sync Library\" switched on in its settings, \
         so that the shows you follow are there. If the library is somewhere else, name the file \
         with the environment variable {LIBRARY_VARIABLE}."
    )
}

/// The library file to read.
fn library_path() -> anyhow::Result<PathBuf> {
    if let Some(path) = std::env::var_os(LIBRARY_VARIABLE).filter(|path| !path.is_empty()) {
        return Ok(PathBuf::from(path));
    }
    if !cfg!(target_os = "macos") {
        bail!(
            "the shows you follow are read from the Podcasts app, which exists on a Mac only \
             (a copy of its library file can be named with {LIBRARY_VARIABLE})"
        );
    }
    let home = std::env::var_os("HOME")
        .filter(|home| !home.is_empty())
        .map(PathBuf::from)
        .context("HOME is not set, so the Podcasts app's library cannot be found")?;
    find_library(&home)
}

/// What to add when macOS keeps fincast away from another app's files.
#[cfg(unix)]
fn permission_hint(err: &std::io::Error) -> &'static str {
    if cfg!(target_os = "macos") && err.raw_os_error() == Some(1) {
        "\nmacOS did not let the terminal app you run fincast in read the Podcasts app's files.\n\
         Without giving the terminal app any permission: in Finder, copy the files whose names \
         start with MTLibrary.sqlite out of that folder into a folder of your own, then run\n  \
         fincast shows --library YOUR-FOLDER/MTLibrary.sqlite --links > podcasts.txt\n\
         and convert with `--from-file podcasts.txt`. Do it again when you follow new shows.\n\
         Or allow the terminal app to read the Podcasts app's data under System Settings > \
         Privacy & Security (where macOS offers it, limit the access to the Podcasts app \
         instead of the full disk), then run the command again."
    } else {
        ""
    }
}

/// Every show in the library file, sorted by title.
#[cfg(unix)]
pub fn read_library(library: &Path) -> anyhow::Result<Vec<Show>> {
    if !library.is_file() {
        bail!("{} is not there", library.display());
    }
    // The copy holds the whole library: nobody else may read it.
    let scratch = crate::context::private_temp_dir("fincast-")
        .context("could not create a scratch directory")?;
    crate::clean::mark_in_use(scratch.path());
    let copy = scratch.path().join(LIBRARY_FILE);
    std::fs::copy(library, &copy).map_err(|err| {
        anyhow::anyhow!(
            "could not read {}: {err}{}",
            library.display(),
            permission_hint(&err)
        )
    })?;
    // What the app has not yet merged into the main file.
    for suffix in ["-wal", "-shm"] {
        let mut name = library.as_os_str().to_owned();
        name.push(suffix);
        let extra = PathBuf::from(name);
        if extra.is_file() {
            let _ = std::fs::copy(
                &extra,
                scratch.path().join(format!("{LIBRARY_FILE}{suffix}")),
            );
        }
    }

    let connection =
        rusqlite::Connection::open(&copy).context("could not open the copy of the library")?;
    let columns = columns(&connection)
        .with_context(|| format!("{} is not a Podcasts library", library.display()))?;
    let has = |name: &str| columns.iter().any(|column| column == name);
    if !has("ZTITLE") || !(has("ZFEEDURL") || has("ZSTORECOLLECTIONID")) {
        bail!(
            "the Podcasts library is laid out differently than fincast expects (its show table \
             has the columns: {}). Please report this with that list.",
            columns.join(", ")
        );
    }
    let pick = |name: &'static str| if has(name) { name } else { "NULL" };
    let query = format!(
        "SELECT ZTITLE, {}, {}, {}, {} FROM ZMTPODCAST",
        pick("ZAUTHOR"),
        pick("ZFEEDURL"),
        pick("ZSTORECOLLECTIONID"),
        pick("ZSUBSCRIBED"),
    );
    let knows_followed = has("ZSUBSCRIBED");
    let mut statement = connection
        .prepare(&query)
        .context("could not read the shows of the library")?;
    let rows = statement
        .query_map([], |row| {
            let text = |index: usize| -> rusqlite::Result<Option<String>> {
                Ok(row
                    .get::<_, Option<String>>(index)?
                    .map(|text| text.trim().to_owned())
                    .filter(|text| !text.is_empty()))
            };
            Ok(Show {
                title: text(0)?.unwrap_or_else(|| "Untitled show".to_owned()),
                author: text(1)?,
                feed: text(2)?,
                apple_id: row.get::<_, Option<i64>>(3)?,
                followed: !knows_followed || row.get::<_, Option<i64>>(4)?.unwrap_or(0) != 0,
            })
        })
        .context("could not read the shows of the library")?;
    let mut shows = rows
        .collect::<Result<Vec<_>, _>>()
        .context("could not read the shows of the library")?;
    shows.sort_by(|a, b| {
        a.title
            .to_lowercase()
            .cmp(&b.title.to_lowercase())
            .then_with(|| a.feed.cmp(&b.feed))
    });
    shows.dedup();
    Ok(shows)
}

#[cfg(not(unix))]
pub fn read_library(_library: &Path) -> anyhow::Result<Vec<Show>> {
    bail!("reading the Podcasts library is not built for this system")
}

/// The columns of the table that holds the shows.
#[cfg(unix)]
fn columns(connection: &rusqlite::Connection) -> anyhow::Result<Vec<String>> {
    let mut statement = connection.prepare("SELECT name FROM pragma_table_info('ZMTPODCAST')")?;
    let names = statement
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    if names.is_empty() {
        bail!("it has no table of shows");
    }
    Ok(names)
}

/// The shows of the Podcasts app's library.
pub fn library() -> anyhow::Result<Vec<Show>> {
    read_library(&library_path()?)
}

/// The shows of the library file the user named, or of the app's own.
fn library_or(copy: Option<&Path>) -> anyhow::Result<Vec<Show>> {
    match copy {
        Some(copy) => read_library(copy),
        None => library(),
    }
}

/// The links of the shows you follow, for `--followed`: each with the
/// address to try when it cannot be read.
pub fn followed_links() -> anyhow::Result<Vec<(String, Option<String>)>> {
    let shows = library()?;
    let followed: Vec<&Show> = shows.iter().filter(|show| show.followed).collect();
    let links: Vec<(String, Option<String>)> = followed
        .iter()
        .filter_map(|show| Some((show.link()?, show.alternate())))
        .collect();
    if links.is_empty() {
        bail!(
            "the Podcasts app's library holds no show that you follow (`fincast shows --all` \
             lists everything in it)"
        );
    }
    let without = followed.len() - links.len();
    let mut line = format!(
        "{} you follow in Apple Podcasts",
        count(links.len(), "show", "shows")
    );
    if without > 0 {
        line.push_str(&format!(
            " ({without} more {} no public feed and {} left out)",
            if without == 1 { "has" } else { "have" },
            if without == 1 { "is" } else { "are" },
        ));
    }
    eprintln!("{line}.");
    Ok(links)
}

fn count(number: usize, one: &str, many: &str) -> String {
    format!("{number} {}", if number == 1 { one } else { many })
}

/// The list as a file for `--from-file`: a comment with the title, then the
/// link.
fn links_file(shows: &[&Show]) -> String {
    let mut text = String::from(
        "# Shows from Apple Podcasts, written by `fincast shows --links`.\n\
         # Delete the shows you do not want on the headphones, then:\n\
         #   fincast convert --from-file THIS-FILE --since 7d\n\
         # A second address on a line is the show's page at Apple: it is asked for the\n\
         # show's current feed when the first address no longer works.\n",
    );
    for show in shows {
        // A `#` in a title would be fine here (the whole line is a comment),
        // a line break would not.
        let title = show.title.replace(['\n', '\r'], " ");
        text.push_str(&format!("\n# {title}\n"));
        match (show.link(), show.alternate()) {
            (Some(link), Some(page)) => text.push_str(&format!("{link} {page}\n")),
            (Some(link), None) => text.push_str(&format!("{link}\n")),
            (None, _) => text.push_str("# (no public feed address in the library)\n"),
        }
    }
    text
}

fn listing(shows: &[&Show], all: bool, hidden: usize) -> String {
    let mut text = if all {
        format!("Shows in the Apple Podcasts library ({}):\n", shows.len())
    } else {
        format!("Shows you follow in Apple Podcasts ({}):\n", shows.len())
    };
    for show in shows {
        text.push_str(&format!("  {}", show.title));
        if let Some(author) = &show.author {
            text.push_str(&format!(" ({author})"));
        }
        if all && !show.followed {
            text.push_str(" [not followed]");
        }
        text.push('\n');
        match show.link() {
            Some(link) => text.push_str(&format!("    {link}\n")),
            None => text.push_str("    no public feed address in the library\n"),
        }
    }
    if hidden > 0 {
        text.push_str(&format!(
            "{hidden} more {} in the library without being followed: `fincast shows --all` \
             lists {} too.\n",
            if hidden == 1 { "is" } else { "are" },
            if hidden == 1 { "it" } else { "them" },
        ));
    }
    text.push_str(
        "New episodes of all of them: fincast convert --followed --since 7d\n\
         To choose among them: fincast shows --links > podcasts.txt, delete lines, then \
         fincast convert --from-file podcasts.txt --since 7d\n",
    );
    text
}

pub fn run(args: &ShowsArgs) -> anyhow::Result<Outcome> {
    let shows = library_or(args.library.as_deref())?;
    let chosen: Vec<&Show> = shows
        .iter()
        .filter(|show| args.all || show.followed)
        .collect();
    let hidden = shows.len() - chosen.len();
    if args.links {
        print!("{}", links_file(&chosen));
    } else {
        print!("{}", listing(&chosen, args.all, hidden));
    }
    Ok(Outcome {
        succeeded: chosen.len() as u32,
        ..Outcome::default()
    })
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// A stand-in library with the given columns besides the title.
    #[allow(clippy::unwrap_used)]
    fn library_with(dir: &Path, columns: &str, rows: &[&str]) -> PathBuf {
        let path = dir.join(LIBRARY_FILE);
        let connection = rusqlite::Connection::open(&path).unwrap();
        connection
            .execute_batch(&format!(
                "CREATE TABLE ZMTPODCAST (Z_PK INTEGER PRIMARY KEY, ZTITLE VARCHAR{columns});"
            ))
            .unwrap();
        for row in rows {
            connection
                .execute_batch(&format!("INSERT INTO ZMTPODCAST VALUES ({row});"))
                .unwrap();
        }
        path
    }

    const FULL: &str = ", ZAUTHOR VARCHAR, ZFEEDURL VARCHAR, ZSTORECOLLECTIONID INTEGER, \
                        ZSUBSCRIBED INTEGER, ZUUID VARCHAR";

    #[test]
    fn reads_followed_shows_sorted_by_title() {
        let dir = tempfile::tempdir().unwrap();
        let path = library_with(
            dir.path(),
            FULL,
            &[
                "1, 'Morning Laps', 'Pool Radio', 'https://example.org/laps.xml', 1234567890, 1, 'a'",
                "2, 'a quiet hour', NULL, 'https://example.org/quiet.xml', NULL, 1, 'b'",
                "3, 'Played Once', 'Somebody', 'https://example.org/once.xml', 1234567891, 0, 'c'",
                "4, 'Apple Only', 'Studio', NULL, 1234567892, 1, 'd'",
                "5, 'Nowhere', NULL, '  ', 0, 1, 'e'",
                "6, NULL, NULL, 'internal://not-a-feed', NULL, 1, 'f'",
            ],
        );
        let shows = read_library(&path).unwrap();
        let titles: Vec<&str> = shows.iter().map(|show| show.title.as_str()).collect();
        assert_eq!(
            titles,
            [
                "a quiet hour",
                "Apple Only",
                "Morning Laps",
                "Nowhere",
                "Played Once",
                "Untitled show"
            ]
        );
        let by = |title: &str| shows.iter().find(|show| show.title == title).unwrap();
        assert_eq!(
            by("Morning Laps").link().as_deref(),
            Some("https://example.org/laps.xml")
        );
        assert_eq!(by("Morning Laps").author.as_deref(), Some("Pool Radio"));
        // No feed in the library: the show's Apple page, which fincast can look up.
        assert_eq!(
            by("Apple Only").link().as_deref(),
            Some("https://podcasts.apple.com/podcast/id1234567892")
        );
        assert_eq!(by("Nowhere").link(), None);
        assert_eq!(by("Untitled show").link(), None);
        assert!(by("Morning Laps").followed && !by("Played Once").followed);

        // The app's file is as it was: nothing was written next to it.
        let names: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, [LIBRARY_FILE]);
    }

    #[test]
    fn what_the_app_has_not_merged_yet_is_read_too() {
        let dir = tempfile::tempdir().unwrap();
        let path = library_with(dir.path(), FULL, &[]);
        // The app is running: its latest changes are in the write-ahead log.
        let app = rusqlite::Connection::open(&path).unwrap();
        let mode: String = app
            .query_row("PRAGMA journal_mode=WAL", [], |row| row.get(0))
            .unwrap();
        assert_eq!(mode, "wal");
        app.execute_batch(
            "INSERT INTO ZMTPODCAST VALUES \
             (1, 'Followed Today', NULL, 'https://example.org/today.xml', NULL, 1, 'a');",
        )
        .unwrap();
        assert!(dir.path().join(format!("{LIBRARY_FILE}-wal")).is_file());
        let shows = read_library(&path).unwrap();
        assert_eq!(shows.len(), 1);
        assert_eq!(shows[0].title, "Followed Today");
        drop(app);
    }

    #[test]
    fn a_library_without_the_followed_mark_counts_every_show() {
        let dir = tempfile::tempdir().unwrap();
        let path = library_with(
            dir.path(),
            ", ZFEEDURL VARCHAR",
            &["1, 'Morning Laps', 'https://example.org/laps.xml'"],
        );
        let shows = read_library(&path).unwrap();
        assert_eq!(shows.len(), 1);
        assert!(shows[0].followed);
        assert_eq!(shows[0].author, None);
    }

    #[test]
    fn an_unknown_layout_is_reported_with_its_columns() {
        let dir = tempfile::tempdir().unwrap();
        let path = library_with(dir.path(), ", ZSOMETHING VARCHAR", &[]);
        let err = read_library(&path).unwrap_err().to_string();
        assert!(err.contains("laid out differently"), "{err}");
        assert!(err.contains("ZSOMETHING"), "{err}");

        let other = dir.path().join("other.sqlite");
        rusqlite::Connection::open(&other)
            .unwrap()
            .execute_batch("CREATE TABLE t (a);")
            .unwrap();
        let err = format!("{:#}", read_library(&other).unwrap_err());
        assert!(err.contains("is not a Podcasts library"), "{err}");

        let err = read_library(&dir.path().join("missing.sqlite"))
            .unwrap_err()
            .to_string();
        assert!(err.contains("is not there"), "{err}");
    }

    #[test]
    fn the_library_is_found_in_the_apps_folder() {
        let home = tempfile::tempdir().unwrap();
        let err = find_library(home.path()).unwrap_err().to_string();
        assert!(err.contains("Sync Library"), "{err}");
        assert!(err.contains(LIBRARY_VARIABLE), "{err}");

        let documents = home
            .path()
            .join("Library/Group Containers/ABCDE12345.groups.com.apple.podcasts/Documents");
        std::fs::create_dir_all(&documents).unwrap();
        std::fs::create_dir_all(home.path().join("Library/Group Containers/group.other")).unwrap();
        let err = find_library(home.path()).unwrap_err().to_string();
        assert!(err.contains("ABCDE12345"), "{err}");
        std::fs::write(documents.join(LIBRARY_FILE), b"").unwrap();
        assert_eq!(
            find_library(home.path()).unwrap(),
            documents.join(LIBRARY_FILE)
        );
    }

    #[test]
    fn the_links_file_can_be_read_back() {
        let shows = [
            Show {
                title: "Morning # Laps\nextra".to_owned(),
                author: None,
                feed: Some("https://example.org/laps.xml".to_owned()),
                apple_id: None,
                followed: true,
            },
            Show {
                title: "Nowhere".to_owned(),
                author: None,
                feed: None,
                apple_id: None,
                followed: true,
            },
            // With Apple's number of the show, its page is where to ask
            // when the feed address stops working.
            Show {
                title: "A Quiet Hour".to_owned(),
                author: None,
                feed: Some("https://example.org/quiet.xml".to_owned()),
                apple_id: Some(1234567890),
                followed: true,
            },
            // The page is the link itself: nothing else to try.
            Show {
                title: "Page Only".to_owned(),
                author: None,
                feed: None,
                apple_id: Some(1234567891),
                followed: true,
            },
        ];
        let refs: Vec<&Show> = shows.iter().collect();
        let text = links_file(&refs);
        assert!(text.contains("# Morning # Laps extra\nhttps://example.org/laps.xml\n"));
        let links: Vec<&str> = text
            .lines()
            .filter(|line| !line.starts_with('#') && !line.is_empty())
            .collect();
        assert_eq!(
            links,
            [
                "https://example.org/laps.xml",
                "https://example.org/quiet.xml https://podcasts.apple.com/podcast/id1234567890",
                "https://podcasts.apple.com/podcast/id1234567891",
            ]
        );
    }
}
