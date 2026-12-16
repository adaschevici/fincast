//! `fincast clean`: removes what interrupted runs left behind.
//!
//! A run that ends normally tidies up after itself. One that is stopped
//! (Ctrl-C, a crash, the computer going down) cannot, and leaves:
//!
//! * its scratch folder in the system's temporary directory: downloads and
//!   their fragments, recordings and the songs cut out of them and, with the
//!   tools in a container, a copy of the cookies;
//! * the browser profile of a login or a recording, with whatever was
//!   signed in there;
//! * a half-written file in the output folder.
//!
//! Nothing that was finished is touched: MP3 files, folder lists, saved
//! logins and the kept recording profile stay (the last two are what
//! `fincast logout` is for, or `--logins` here).

use std::path::{Path, PathBuf};

use fincast_core::MANIFEST_FILE;

use crate::args::{CleanArgs, LogoutArgs};
use crate::config::Config;
use crate::library::human_size;
use crate::outcome::Outcome;

/// A folder that a running fincast works in holds a file of this name with
/// the number of its process.
pub const IN_USE: &str = "fincast.pid";

/// Notes in `dir` that this process is using it, so that a `fincast clean`
/// started meanwhile leaves it alone.
pub fn mark_in_use(dir: &Path) {
    // Not being able to is no reason to stop: the folder is only less
    // protected against a clean-up during the run.
    let _ = std::fs::write(dir.join(IN_USE), std::process::id().to_string());
}

/// The scratch folders fincast makes in the temporary directory: these
/// beginnings, followed by six letters or digits.
const SCRATCH_PREFIXES: [&str; 5] = [
    "fincast-record-test-",
    "fincast-doctor-",
    "fincast-update-",
    "fincast-image-",
    "fincast-",
];

/// What kind of leftover something is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// A scratch folder in the temporary directory.
    Scratch,
    /// The browser profile of a login or a recording.
    Profile,
    /// A half-written file in the output folder.
    Partial,
}

/// One leftover.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Leftover {
    kind: Kind,
    path: PathBuf,
    bytes: u64,
    /// The process that is using it, when it is still running.
    used_by: Option<u32>,
}

/// Where to look.
#[derive(Debug, Clone)]
struct Places {
    temp: PathBuf,
    /// Folders that hold temporary browser profiles, and how those begin.
    profiles: Vec<(PathBuf, &'static str)>,
    output: PathBuf,
}

/// Whether the process `pid` exists and belongs to this user.
#[cfg(unix)]
fn alive(pid: u32, _marker: &Path) -> bool {
    use std::process::{Command, Stdio};
    Command::new("kill")
        .arg("-0")
        .arg(pid.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// Without a way to ask: a note of the last half day counts as current (no
/// run takes longer).
#[cfg(not(unix))]
fn alive(_pid: u32, marker: &Path) -> bool {
    std::fs::metadata(marker)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|written| written.elapsed().ok())
        .is_some_and(|age| age < std::time::Duration::from_secs(12 * 3600))
}

/// The running process that works in `dir`, if there is one.
fn user_of(dir: &Path) -> Option<u32> {
    let marker = dir.join(IN_USE);
    let pid: u32 = std::fs::read_to_string(&marker).ok()?.trim().parse().ok()?;
    (pid != std::process::id() && alive(pid, &marker)).then_some(pid)
}

/// The size of everything in `path`, without following links.
fn size_of(path: &Path) -> u64 {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return 0;
    };
    if !meta.is_dir() {
        return meta.len();
    }
    std::fs::read_dir(path)
        .map(|entries| entries.flatten().map(|entry| size_of(&entry.path())).sum())
        .unwrap_or(0)
}

/// A real directory, not a link to one.
fn is_dir(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir())
}

fn names_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

/// Whether `name` is one of fincast's scratch folders.
fn is_scratch(name: &str) -> bool {
    SCRATCH_PREFIXES
        .iter()
        .filter_map(|prefix| name.strip_prefix(prefix))
        .any(|rest| rest.len() == 6 && rest.chars().all(|c| c.is_ascii_alphanumeric()))
}

/// Whether `name` is a file that was still being written.
fn is_partial(name: &str) -> bool {
    name.ends_with(".mp3.part") || name == format!("{MANIFEST_FILE}.tmp")
}

fn find(places: &Places) -> Vec<Leftover> {
    let mut found = Vec::new();
    let mut folder = |kind: Kind, path: PathBuf| {
        found.push(Leftover {
            kind,
            bytes: size_of(&path),
            used_by: user_of(&path),
            path,
        });
    };
    for name in names_in(&places.temp) {
        let path = places.temp.join(&name);
        if is_scratch(&name) && is_dir(&path) {
            folder(Kind::Scratch, path);
        }
    }
    for (dir, prefix) in &places.profiles {
        for name in names_in(dir) {
            let path = dir.join(&name);
            if name.starts_with(prefix) && is_dir(&path) {
                folder(Kind::Profile, path);
            }
        }
    }
    // A run that is converting right now is writing such a file.
    let running = found
        .iter()
        .filter(|leftover| leftover.kind == Kind::Scratch)
        .find_map(|leftover| leftover.used_by);
    let mut partial = |path: PathBuf| {
        found.push(Leftover {
            kind: Kind::Partial,
            bytes: size_of(&path),
            used_by: running,
            path,
        });
    };
    for name in names_in(&places.output) {
        let path = places.output.join(&name);
        if is_dir(&path) {
            for inner in names_in(&path) {
                if is_partial(&inner) && path.join(&inner).is_file() {
                    partial(path.join(&inner));
                }
            }
        } else if is_partial(&name) {
            partial(path);
        }
    }
    found
}

fn remove(leftover: &Leftover) -> std::io::Result<()> {
    match leftover.kind {
        Kind::Partial => std::fs::remove_file(&leftover.path),
        Kind::Scratch | Kind::Profile => std::fs::remove_dir_all(&leftover.path),
    }
}

pub fn run(args: &CleanArgs, config: &Config) -> anyhow::Result<Outcome> {
    let mut profiles = Vec::new();
    if let Some(dir) = crate::login::logins_dir() {
        profiles.push((dir, crate::login::PROFILE_PREFIX));
    }
    if let Some(dir) = crate::record::recording_dir() {
        profiles.push((dir, crate::record::SESSION_PREFIX));
    }
    let places = Places {
        temp: std::env::temp_dir(),
        profiles,
        output: args.output.clone().unwrap_or_else(|| config.output_dir()),
    };
    let found = find(&places);
    let (busy, idle): (Vec<&Leftover>, Vec<&Leftover>) = found
        .iter()
        .partition(|leftover| leftover.used_by.is_some() && !args.force);

    let mut outcome = Outcome::default();
    let (mut removed, mut freed) = (0u32, 0u64);
    let sections = [
        (
            Kind::Scratch,
            "Scratch folders of interrupted runs (downloads and their fragments, recordings, \
             copies of cookies):",
        ),
        (
            Kind::Profile,
            "Browser profiles of interrupted logins and recordings:",
        ),
        (Kind::Partial, "Half-written files in the output folder:"),
    ];
    for (kind, heading) in sections {
        let of_kind: Vec<&&Leftover> = idle.iter().filter(|item| item.kind == kind).collect();
        if of_kind.is_empty() {
            continue;
        }
        println!("{heading}");
        for leftover in of_kind {
            let size = human_size(leftover.bytes);
            let path = leftover.path.display();
            if args.dry_run {
                println!("  would remove  {path}  ({size})");
                continue;
            }
            match remove(leftover) {
                Ok(()) => {
                    println!("  removed  {path}  ({size})");
                    removed += 1;
                    freed += leftover.bytes;
                }
                Err(error) => {
                    println!("  could not remove  {path}: {error}");
                    outcome.other_failures += 1;
                }
            }
        }
    }
    if !busy.is_empty() {
        println!(
            "In use by a fincast that is running, left alone (`--force` removes these as well):"
        );
        for leftover in &busy {
            println!(
                "  {}  (process {})",
                leftover.path.display(),
                leftover.used_by.unwrap_or_default()
            );
        }
    }
    if idle.is_empty() {
        println!(
            "Nothing to clean: no scratch folders in {}, no leftover browser profiles, no \
             half-written files in {}.",
            places.temp.display(),
            places.output.display()
        );
    } else if args.dry_run {
        let bytes: u64 = idle.iter().map(|leftover| leftover.bytes).sum();
        println!(
            "{} item(s), {}. Nothing was removed (--dry-run).",
            idle.len(),
            human_size(bytes)
        );
    } else {
        println!("Removed {removed} item(s), {}.", human_size(freed));
    }
    outcome.succeeded = 1;

    if args.logins {
        if args.dry_run {
            println!(
                "--logins would also remove the saved logins and the recording profile, like \
                 `fincast logout`."
            );
        } else {
            crate::login::logout(&LogoutArgs {
                site: None,
                recording: false,
            })?;
        }
    }
    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn places(root: &Path) -> Places {
        Places {
            temp: root.join("tmp"),
            profiles: vec![
                (root.join("config/logins"), "browser-profile-"),
                (root.join("config/recording"), "session-profile-"),
            ],
            output: root.join("out"),
        }
    }

    fn file(path: &Path, bytes: usize) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, vec![0u8; bytes]).unwrap();
    }

    #[test]
    fn scratch_folders_are_known_by_their_names() {
        for name in [
            "fincast-aB3dE9",
            "fincast-doctor-000000",
            "fincast-update-zzzzzz",
            "fincast-image-Ab12Cd",
            "fincast-record-test-q1w2e3",
        ] {
            assert!(is_scratch(name), "{name}");
        }
        for name in [
            "fincast",
            "fincast-",
            "fincast-out",
            "fincast-notes",
            "fincast-abc12",
            "fincast-abc1234",
            "fincast-ab_12c",
            "fincast-0.2.9-source",
            "other-aB3dE9",
        ] {
            assert!(!is_scratch(name), "{name}");
        }
    }

    #[test]
    fn leftovers_are_found_and_what_is_finished_is_not() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        // Leftovers.
        file(&root.join("tmp/fincast-aB3dE9/video.webm.part"), 3000);
        file(
            &root.join("tmp/fincast-aB3dE9/tracks-0001/recording.wav"),
            5000,
        );
        file(&root.join("tmp/fincast-aB3dE9/cookies-youtube.txt"), 100);
        file(
            &root.join("config/logins/browser-profile-x1/cookies.sqlite"),
            700,
        );
        file(
            &root.join("config/recording/session-profile-y2/prefs.js"),
            300,
        );
        file(&root.join("out/01 Mix/003 - Song.mp3.part"), 900);
        file(&root.join("out/01 Mix/.fincast.json.tmp"), 50);
        // Not leftovers.
        file(&root.join("tmp/fincast-notes/keep.txt"), 10);
        file(&root.join("tmp/fincast-aB3dE0"), 10);
        file(&root.join("tmp/other/x"), 10);
        file(&root.join("config/logins/youtube.cookies.txt"), 10);
        file(&root.join("config/recording/profiles/firefox/prefs.js"), 10);
        file(&root.join("config/recording/fincast-audiotap"), 10);
        file(&root.join("out/01 Mix/001 - Song.mp3"), 10);
        file(&root.join("out/01 Mix/.fincast.json"), 10);
        file(&root.join("out/01 Mix/deeper/x.mp3.part"), 10);
        file(&root.join("out/notes.part"), 10);

        let found = find(&places(root));
        let seen: Vec<(Kind, String, u64)> = found
            .iter()
            .map(|leftover| {
                let path = leftover.path.strip_prefix(root).unwrap();
                (
                    leftover.kind,
                    path.to_string_lossy().replace('\\', "/"),
                    leftover.bytes,
                )
            })
            .collect();
        assert_eq!(
            seen,
            [
                (Kind::Scratch, "tmp/fincast-aB3dE9".to_owned(), 8100),
                (
                    Kind::Profile,
                    "config/logins/browser-profile-x1".to_owned(),
                    700
                ),
                (
                    Kind::Profile,
                    "config/recording/session-profile-y2".to_owned(),
                    300
                ),
                (Kind::Partial, "out/01 Mix/.fincast.json.tmp".to_owned(), 50),
                (
                    Kind::Partial,
                    "out/01 Mix/003 - Song.mp3.part".to_owned(),
                    900
                ),
            ]
        );
        assert!(found.iter().all(|leftover| leftover.used_by.is_none()));
        for leftover in &found {
            remove(leftover).unwrap();
        }
        assert!(find(&places(root)).is_empty());
        assert!(root.join("out/01 Mix/001 - Song.mp3").is_file());
        assert!(root.join("config/logins/youtube.cookies.txt").is_file());
        assert!(root.join("tmp/fincast-notes/keep.txt").is_file());
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_of_a_running_process_is_in_use() {
        use std::process::{Command, Stdio};
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let mut other = Command::new("sleep")
            .arg("30")
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let note = |name: &str, text: &str| {
            let dir = root.join("tmp").join(name);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(IN_USE), text).unwrap();
        };
        note("fincast-aB3dE9", &other.id().to_string());
        file(&root.join("out/01 Mix/003 - Song.mp3.part"), 900);
        // A note that is not a number, and one of this very process: neither
        // protects.
        note("fincast-gone00", "x");
        std::fs::create_dir_all(root.join("tmp/fincast-mine00")).unwrap();
        mark_in_use(&root.join("tmp/fincast-mine00"));

        let used = |found: &[Leftover]| -> Vec<(String, Option<u32>)> {
            found
                .iter()
                .map(|leftover| {
                    (
                        leftover
                            .path
                            .file_name()
                            .unwrap()
                            .to_string_lossy()
                            .into_owned(),
                        leftover.used_by,
                    )
                })
                .collect()
        };
        let found = find(&places(root));
        assert_eq!(
            used(&found),
            [
                ("fincast-aB3dE9".to_owned(), Some(other.id())),
                ("fincast-gone00".to_owned(), None),
                ("fincast-mine00".to_owned(), None),
                // Someone is converting: the half-written file is theirs.
                ("003 - Song.mp3.part".to_owned(), Some(other.id())),
            ]
        );
        other.kill().unwrap();
        other.wait().unwrap();
        let found = find(&places(root));
        assert!(found.iter().all(|leftover| leftover.used_by.is_none()));
    }
}
