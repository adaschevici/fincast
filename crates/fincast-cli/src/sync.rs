//! `fincast sync`: copy an output directory onto the device in play order.
//!
//! Small FAT players tend to play files in directory-entry order, which is
//! the order the files were created in, not name order. So folders and files
//! are created strictly one at a time, in sorted order, each fully written
//! before the next starts. (Likely, not guaranteed: see docs/device-notes.md.)

use std::collections::BTreeSet;
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

use anyhow::{Context, bail};

use crate::args::SyncArgs;
use crate::config::Config;
use crate::device;
use crate::outcome::Outcome;

/// What a sync did (or would do with `dry_run`).
#[derive(Debug, Default, PartialEq, Eq)]
pub struct SyncReport {
    /// Files copied, as `folder/file`, in the order they were written.
    pub copied: Vec<String>,
    /// Files that were already on the device.
    pub already_there: u32,
    /// Folders deleted and re-copied (`--rebuild`).
    pub rebuilt: Vec<String>,
    /// Folders left alone because appending would break the play order.
    pub skipped: Vec<String>,
}

pub fn run(args: SyncArgs, config: &Config) -> anyhow::Result<Outcome> {
    let from = args.from.clone().unwrap_or_else(|| config.output_dir());
    let to = match args.to.clone() {
        Some(path) => path,
        None => {
            let mut mounted = device::find_mounted();
            match mounted.len() {
                1 => mounted.remove(0),
                0 => bail!(
                    "no device found. Connect the OpenSwim Pro in MP3 mode and pass its mount point, \
                     for example: fincast sync --to \"/Volumes/{}\"",
                    device::VOLUME_LABEL
                ),
                _ => bail!("several candidate devices are mounted; pick one with --to"),
            }
        }
    };
    let report = sync(&from, &to, args.dry_run, args.rebuild, &mut |line| {
        println!("{line}")
    })?;

    let verb = if args.dry_run { "Would copy" } else { "Copied" };
    println!(
        "{verb} {} file(s) to {}; {} already there.",
        report.copied.len(),
        to.display(),
        report.already_there
    );
    for folder in &report.skipped {
        println!(
            "Skipped \"{folder}\": the device already holds later files, so new ones would play out of \
             order. Re-run with --rebuild to delete and re-copy that folder on the device."
        );
    }
    if !args.dry_run && !report.copied.is_empty() {
        println!("Eject the device safely before unplugging it.");
    }
    Ok(Outcome {
        succeeded: report.copied.len() as u32 + report.already_there,
        failures: Vec::new(),
        other_failures: report.skipped.len() as u32,
    })
}

fn is_hidden(name: &str) -> bool {
    name.starts_with('.')
}

fn is_mp3(name: &str) -> bool {
    !is_hidden(name)
        && Path::new(name)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("mp3"))
}

/// Sorted names of entries in `dir` accepted by `keep`.
fn list(dir: &Path, keep: impl Fn(&Path, &str) -> bool) -> anyhow::Result<Vec<String>> {
    let mut names = Vec::new();
    for entry in
        std::fs::read_dir(dir).with_context(|| format!("could not read {}", dir.display()))?
    {
        let entry = entry.with_context(|| format!("could not read {}", dir.display()))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if keep(&entry.path(), &name) {
            names.push(name);
        }
    }
    names.sort();
    Ok(names)
}

fn mp3_files(dir: &Path) -> anyhow::Result<Vec<String>> {
    list(dir, |path, name| path.is_file() && is_mp3(name))
}

/// Copies one file completely (data flushed to the device) before returning.
fn copy_one(source: &Path, dest: &Path) -> io::Result<u64> {
    let result = (|| {
        let mut input = File::open(source)?;
        let mut output = File::create_new(dest)?;
        let copied = io::copy(&mut input, &mut output)?;
        output.sync_all()?;
        if copied != input.metadata()?.len() {
            return Err(io::Error::other("the copy is shorter than the original"));
        }
        Ok(copied)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(dest);
    }
    result
}

/// Flushes a directory's entries to the device (where the platform allows it).
fn flush_dir(dir: &Path) {
    #[cfg(unix)]
    if let Ok(handle) = File::open(dir) {
        let _ = handle.sync_all();
    }
    #[cfg(not(unix))]
    let _ = dir;
}

/// Copies `from` (a fincast output directory, or a single collection folder)
/// into `to`, reporting each action through `say`.
pub fn sync(
    from: &Path,
    to: &Path,
    dry_run: bool,
    rebuild: bool,
    say: &mut dyn FnMut(String),
) -> anyhow::Result<SyncReport> {
    if !from.is_dir() {
        bail!(
            "{} is not a directory (run `fincast convert` first, or pass --from)",
            from.display()
        );
    }
    if !to.is_dir() {
        bail!(
            "{} does not exist. Is the device connected, in MP3 mode, and mounted?",
            to.display()
        );
    }

    // (source directory, folder name on the device)
    let mut folders: Vec<(PathBuf, String)> =
        list(from, |path, name| path.is_dir() && !is_hidden(name))?
            .into_iter()
            .map(|name| (from.join(&name), name))
            .collect();
    if folders.is_empty() && !mp3_files(from)?.is_empty() {
        let name = from
            .canonicalize()
            .ok()
            .and_then(|path| {
                path.file_name()
                    .map(|name| name.to_string_lossy().into_owned())
            })
            .context("could not work out the folder name to use on the device")?;
        folders.push((from.to_path_buf(), name));
    }

    let mut report = SyncReport::default();
    for (source_dir, name) in folders {
        let files = mp3_files(&source_dir)?;
        if files.is_empty() {
            continue;
        }
        let dest_dir = to.join(&name);
        let mut to_copy = files.clone();

        if dest_dir.is_dir() {
            let on_device: BTreeSet<String> =
                list(&dest_dir, |path, name| path.is_file() && !is_hidden(name))?
                    .into_iter()
                    .collect();
            let same_size = |file: &String| {
                let source = std::fs::metadata(source_dir.join(file))
                    .map(|meta| meta.len())
                    .ok();
                let dest = std::fs::metadata(dest_dir.join(file))
                    .map(|meta| meta.len())
                    .ok();
                source.is_some() && source == dest
            };
            let missing: Vec<String> = files
                .iter()
                .filter(|file| !on_device.contains(*file))
                .cloned()
                .collect();
            let changed = files
                .iter()
                .any(|file| on_device.contains(file) && !same_size(file));
            let last_on_device = on_device.iter().next_back();
            let appendable = !changed
                && missing
                    .iter()
                    .all(|file| last_on_device.is_none_or(|last| file > last));

            if missing.is_empty() && !changed {
                report.already_there += files.len() as u32;
                continue;
            }
            if appendable {
                report.already_there += (files.len() - missing.len()) as u32;
                to_copy = missing;
            } else if rebuild {
                say(format!("rebuild  {name}/"));
                if !dry_run {
                    std::fs::remove_dir_all(&dest_dir)
                        .with_context(|| format!("could not remove {}", dest_dir.display()))?;
                }
                report.rebuilt.push(name.clone());
            } else {
                report.skipped.push(name);
                continue;
            }
        }

        if !dry_run {
            std::fs::create_dir_all(&dest_dir)
                .with_context(|| format!("could not create {}", dest_dir.display()))?;
        }
        for file in to_copy {
            let relative = format!("{name}/{file}");
            say(format!("copy     {relative}"));
            if !dry_run {
                copy_one(&source_dir.join(&file), &dest_dir.join(&file))
                    .with_context(|| format!("could not copy {relative} to the device"))?;
            }
            report.copied.push(relative);
        }
        if !dry_run {
            flush_dir(&dest_dir);
        }
    }
    if !dry_run {
        flush_dir(to);
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, bytes: &[u8]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    /// An output directory with two collections, created in "wrong" order.
    fn output() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(&root.join("02 Second Show/002 - B.mp3"), b"2b");
        write(&root.join("02 Second Show/001 - A.mp3"), b"2a");
        write(&root.join("01 First Show/003 - C.mp3"), b"1c");
        write(&root.join("01 First Show/001 - A.mp3"), b"1a");
        write(&root.join("01 First Show/002 - B.mp3"), b"1b");
        write(&root.join("01 First Show/.fincast.json"), b"{}");
        write(&root.join("01 First Show/notes.txt"), b"not audio");
        write(
            &root.join("01 First Show/._001 - A.mp3"),
            b"macOS resource fork",
        );
        write(&root.join(".hidden/001 - X.mp3"), b"x");
        dir
    }

    fn run_sync(from: &Path, to: &Path, dry_run: bool, rebuild: bool) -> SyncReport {
        sync(from, to, dry_run, rebuild, &mut |_| {}).unwrap()
    }

    #[test]
    fn copies_folders_and_files_in_sorted_order() {
        let (from, to) = (output(), tempfile::tempdir().unwrap());
        let report = run_sync(from.path(), to.path(), false, false);
        assert_eq!(
            report.copied,
            [
                "01 First Show/001 - A.mp3",
                "01 First Show/002 - B.mp3",
                "01 First Show/003 - C.mp3",
                "02 Second Show/001 - A.mp3",
                "02 Second Show/002 - B.mp3",
            ]
        );
        assert_eq!(
            std::fs::read(to.path().join("01 First Show/002 - B.mp3")).unwrap(),
            b"1b"
        );
        // Only MP3s travel: no manifest, no stray or hidden files.
        let on_device = list(&to.path().join("01 First Show"), |_, _| true).unwrap();
        assert_eq!(on_device, ["001 - A.mp3", "002 - B.mp3", "003 - C.mp3"]);
        assert!(!to.path().join(".hidden").exists());
    }

    #[test]
    fn second_run_copies_nothing() {
        let (from, to) = (output(), tempfile::tempdir().unwrap());
        run_sync(from.path(), to.path(), false, false);
        let report = run_sync(from.path(), to.path(), false, false);
        assert!(report.copied.is_empty());
        assert_eq!(report.already_there, 5);
    }

    #[test]
    fn new_episodes_are_appended() {
        let (from, to) = (output(), tempfile::tempdir().unwrap());
        run_sync(from.path(), to.path(), false, false);
        write(&from.path().join("01 First Show/004 - D.mp3"), b"1d");
        write(&from.path().join("01 First Show/005 - E.mp3"), b"1e");
        let report = run_sync(from.path(), to.path(), false, false);
        assert_eq!(
            report.copied,
            ["01 First Show/004 - D.mp3", "01 First Show/005 - E.mp3"]
        );
        assert!(report.skipped.is_empty());
    }

    #[test]
    fn listened_and_deleted_files_come_back_only_with_rebuild() {
        let (from, to) = (output(), tempfile::tempdir().unwrap());
        run_sync(from.path(), to.path(), false, false);
        // The user deleted an early file on the device: re-adding it would put
        // it after the later ones in directory order.
        std::fs::remove_file(to.path().join("01 First Show/001 - A.mp3")).unwrap();

        let report = run_sync(from.path(), to.path(), false, false);
        assert_eq!(report.skipped, ["01 First Show"]);
        assert!(report.copied.is_empty());
        assert!(!to.path().join("01 First Show/001 - A.mp3").exists());

        let report = run_sync(from.path(), to.path(), false, true);
        assert_eq!(report.rebuilt, ["01 First Show"]);
        assert_eq!(
            report.copied,
            [
                "01 First Show/001 - A.mp3",
                "01 First Show/002 - B.mp3",
                "01 First Show/003 - C.mp3"
            ]
        );
    }

    #[test]
    fn changed_file_needs_rebuild() {
        let (from, to) = (output(), tempfile::tempdir().unwrap());
        run_sync(from.path(), to.path(), false, false);
        write(
            &from.path().join("02 Second Show/001 - A.mp3"),
            b"re-encoded, longer",
        );
        let report = run_sync(from.path(), to.path(), false, false);
        assert_eq!(report.skipped, ["02 Second Show"]);
        let report = run_sync(from.path(), to.path(), false, true);
        assert_eq!(report.rebuilt, ["02 Second Show"]);
        assert_eq!(
            std::fs::read(to.path().join("02 Second Show/001 - A.mp3")).unwrap(),
            b"re-encoded, longer"
        );
    }

    #[test]
    fn dry_run_touches_nothing() {
        let (from, to) = (output(), tempfile::tempdir().unwrap());
        let mut lines = Vec::new();
        let report = sync(from.path(), to.path(), true, true, &mut |line| {
            lines.push(line)
        })
        .unwrap();
        assert_eq!(report.copied.len(), 5);
        assert_eq!(lines.len(), 5);
        assert_eq!(std::fs::read_dir(to.path()).unwrap().count(), 0);
    }

    #[test]
    fn a_single_collection_folder_can_be_synced() {
        let (from, to) = (output(), tempfile::tempdir().unwrap());
        let report = run_sync(&from.path().join("02 Second Show"), to.path(), false, false);
        assert_eq!(
            report.copied,
            ["02 Second Show/001 - A.mp3", "02 Second Show/002 - B.mp3"]
        );
    }

    #[test]
    fn other_music_on_the_device_is_left_alone() {
        let (from, to) = (output(), tempfile::tempdir().unwrap());
        write(&to.path().join("My Music/song.mp3"), b"mine");
        run_sync(from.path(), to.path(), false, true);
        assert_eq!(
            std::fs::read(to.path().join("My Music/song.mp3")).unwrap(),
            b"mine"
        );
    }

    #[test]
    fn missing_device_is_a_clear_error() {
        let from = output();
        let error = sync(
            from.path(),
            Path::new("/definitely/not/mounted"),
            false,
            false,
            &mut |_| {},
        )
        .unwrap_err();
        assert!(
            error.to_string().contains("Is the device connected"),
            "{error}"
        );
        assert!(
            !Path::new("/definitely/not/mounted").exists(),
            "the mount point is never created"
        );
    }
}
