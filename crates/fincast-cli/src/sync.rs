//! `fincast sync`: make the device match an output directory, in play order.
//!
//! How the OpenSwim Pro orders files is not documented. Shokz only says that
//! file names do not decide it; other tools for the device say it plays in
//! the order the files arrived, read from their timestamps. Small FAT players
//! in general follow the directory-entry order, which is the order of
//! creation as long as no earlier entry was deleted. `sync` satisfies both
//! readings (see docs/device-notes.md):
//!
//! - folders and files are created strictly one at a time, in sorted order,
//!   each fully written before the next starts;
//! - every file gets a modification time later than the one before it;
//! - nothing is ever created behind a gap: when an earlier file or folder
//!   left the device, everything after the gap is removed and copied again
//!   before anything new is added.
//!
//! To know what it may remove, `sync` keeps a small record on the device
//! (`.fincast-sync.json`) of the files it copied, in the order it created
//! them. Files it did not copy are never deleted, except with `--rebuild`
//! when they carry the name of a file that has to be copied, and with
//! `--wipe`, which empties the device of audio before anything is written.
//!
//! `--pick` shows the output directory on a screen (see [`crate::pick`]) and
//! puts only what is picked there on the device.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use anyhow::{Context, bail};
use fincast_core::date::Date;
use fincast_core::manifest::Manifest;
use serde::{Deserialize, Serialize};

use crate::args::SyncArgs;
use crate::config::Config;
use crate::outcome::Outcome;
use crate::{device, library, mp3, pick, sink};

/// The record `sync` keeps in the device's top folder.
pub const RECORD_FILE: &str = ".fincast-sync.json";

const RECORD_VERSION: u32 = 1;

/// FAT stores modification times in steps of two seconds.
const STAMP_STEP: Duration = Duration::from_secs(2);

/// One file `sync` copied.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct RecordFile {
    name: String,
    size: u64,
}

/// One folder `sync` created or filled. `files` is in creation order; `None`
/// marks a place whose file has left the device since.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct RecordFolder {
    name: String,
    files: Vec<Option<RecordFile>>,
}

/// What `sync` knows about the device.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Record {
    version: u32,
    /// The output directory the device was last filled from.
    #[serde(default)]
    library: Option<String>,
    /// Set while a sync is running. If it is still set at the next sync, the
    /// last one was cut short and the order on the device is unknown.
    #[serde(default)]
    interrupted: bool,
    /// Folders in creation order; `None` marks a place whose folder has left.
    #[serde(default)]
    folders: Vec<Option<RecordFolder>>,
}

/// How a sync is to go about it.
#[derive(Debug, Default, Clone, Copy)]
pub struct Options<'a> {
    /// Say what would be done without touching the device.
    pub dry_run: bool,
    /// Take everything fincast copied off the device and copy it again.
    pub rebuild: bool,
    /// Empty the device of audio first, also of what fincast did not copy,
    /// and write everything again.
    pub wipe: bool,
    /// The files that go on the device, as `folder/file`; `None`: all of
    /// them.
    pub only: Option<&'a BTreeSet<String>>,
}

/// What a sync did (or would do with `dry_run`).
#[derive(Debug, Default, PartialEq, Eq)]
pub struct SyncReport {
    /// Files copied, as `folder/file`, in the order they were written.
    pub copied: Vec<String>,
    /// Files removed from the device, as `folder/file`.
    pub removed: Vec<String>,
    /// Files that were already on the device and stay.
    pub already_there: u32,
    /// Folders left alone because files fincast did not copy are in the way.
    pub skipped: Vec<String>,
}

/// How one folder of the output directory compares with the device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderState {
    /// The folder's name.
    pub name: String,
    /// Files in the folder.
    pub total: u32,
    /// Files a sync would copy.
    pub to_copy: u32,
    /// Whether the device holds the folder already.
    pub on_device: bool,
}

/// What a sync would change, for `fincast list`.
#[derive(Debug, Default)]
pub struct Preview {
    /// One entry per folder of the output directory that holds MP3 files.
    pub folders: Vec<FolderState>,
    /// Files a sync would take off the device.
    pub to_remove: u32,
    /// Folders a sync would take off the device for good.
    pub leaving: Vec<String>,
    /// Folders a sync would skip.
    pub skipped: Vec<String>,
}

/// The most files `--wipe` names before it asks.
const NAMED_STRANGERS: usize = 10;

pub fn run(args: SyncArgs, config: &Config) -> anyhow::Result<Outcome> {
    let from = args.from.clone().unwrap_or_else(|| config.output_dir());
    if args.pick {
        // Before the device is looked for: without a terminal there is no list.
        pick::ready()?;
    }
    let to = match args.to.clone() {
        Some(path) => path,
        None => find_device()?,
    };
    let eject = !args.no_eject && (args.eject || config.eject.unwrap_or(false));
    let wipe = !args.no_wipe && (args.wipe || config.wipe.unwrap_or(false));
    let explained =
        |err: anyhow::Error| match drive_permission_hint(&err, cfg!(target_os = "macos")) {
            Some(hint) => anyhow::anyhow!("{err:#}\n{hint}"),
            None => err,
        };

    let only = if args.pick {
        let Some(only) = choose(&from, &to).map_err(explained)? else {
            println!("Nothing picked, nothing changed on the device.");
            return Ok(Outcome::default());
        };
        Some(only)
    } else {
        None
    };
    let options = Options {
        dry_run: args.dry_run,
        rebuild: args.rebuild,
        wipe,
        only: only.as_ref(),
    };
    if wipe && !args.dry_run {
        let strangers = strangers(&from, &to, &options).map_err(explained)?;
        if !strangers.is_empty() {
            println!(
                "--wipe deletes {} from {} that fincast did not copy there:",
                library::files_word(strangers.len()),
                to.display()
            );
            for name in strangers.iter().take(NAMED_STRANGERS) {
                println!("  {name}");
            }
            if strangers.len() > NAMED_STRANGERS {
                println!("  and {} more", strangers.len() - NAMED_STRANGERS);
            }
            let question = format!("Delete {}?", library::files_word(strangers.len()));
            if !library::confirmed(&question, args.yes)? {
                println!("Nothing was changed on the device.");
                return Ok(Outcome::default());
            }
        }
    }
    let report =
        sync_with(&from, &to, &options, &mut |line| println!("{line}")).map_err(explained)?;

    let verb = if args.dry_run { "Would copy" } else { "Copied" };
    println!(
        "{verb} {} file(s) to {}; {} already there.",
        report.copied.len(),
        to.display(),
        report.already_there
    );
    if !report.removed.is_empty() {
        let verb = if args.dry_run {
            "Would remove"
        } else {
            "Removed"
        };
        let why = if wipe {
            "to start from an empty device"
        } else if only.is_some() {
            "that are not picked or had to move"
        } else {
            "that left the folder or had to move"
        };
        println!(
            "{verb} {} file(s) from the device {why}.",
            report.removed.len()
        );
    }
    for folder in &report.skipped {
        println!(
            "Skipped \"{folder}\": the device holds files with the same names that fincast did not copy. \
             Re-run with --rebuild to replace them."
        );
    }
    let mut not_ejected = 0;
    if eject && args.dry_run {
        println!("Would eject {}.", to.display());
    } else if eject {
        match device::eject(&to, &mut |line| println!("{line}")) {
            Ok(()) => println!("Ejected {}: it can be unplugged now.", to.display()),
            Err(err) => {
                not_ejected = 1;
                eprintln!(
                    "warning: could not eject {}: {err:#}\n\
                     If something is still using the drive (a Finder window, a terminal standing \
                     in one of its folders), close that. Eject the drive yourself before \
                     unplugging it.",
                    to.display()
                );
            }
        }
    } else if !args.dry_run && (!report.copied.is_empty() || !report.removed.is_empty()) {
        println!(
            "Eject the device before unplugging it (`fincast sync --eject` does that for you)."
        );
    }
    Ok(Outcome {
        succeeded: report.copied.len() as u32 + report.already_there,
        failures: Vec::new(),
        other_failures: report.skipped.len() as u32 + not_ejected,
    })
}

/// One file of the output directory as `sync --pick` lists it.
fn listed(
    folder: &Wanted,
    file: &RecordFile,
    manifest: Option<&Manifest>,
    there: bool,
) -> pick::Episode {
    let item = manifest.and_then(|manifest| {
        manifest
            .items
            .iter()
            .find(|item| item.files.contains(&file.name))
    });
    let (_, rest) = library::split_file_number(&file.name);
    let plain = Path::new(rest).file_stem().map_or_else(
        || rest.to_owned(),
        |stem| stem.to_string_lossy().into_owned(),
    );
    // The title as the source gave it; the parts of a split episode keep
    // their own names, which say which part they are.
    let title = match item {
        Some(item) if item.files.len() == 1 => item.title.clone(),
        _ => plain,
    };
    let day = |seconds: i64| Date::from_unix(seconds).to_string();
    let mut text = vec![
        if there {
            "On the headphones now.".to_owned()
        } else {
            "Not on the headphones.".to_owned()
        },
        String::new(),
        format!("File: {} ({})", file.name, library::human_size(file.size)),
    ];
    if let Some(item) = item {
        if let Some(url) = &item.source_url {
            text.push(format!("From: {url}"));
        }
        if let Some(converted) = item.converted_at {
            text.push(format!("Converted: {}", day(converted)));
        }
    }
    pick::Episode {
        title,
        date: item.and_then(|item| item.published).map(day),
        seconds: mp3::seconds(&folder.source.join(&file.name)),
        description: Some(text.join("\n")),
        picked: there,
    }
}

/// Shows the output directory on the picking screen, with what the device
/// holds picked already. `None`: the user left the screen. Otherwise the
/// files to have on the device, as `folder/file`.
fn choose(from: &Path, to: &Path) -> anyhow::Result<Option<BTreeSet<String>>> {
    check(from, to)?;
    let (folders, _) = wanted_folders(from, None)?;
    if folders.is_empty() {
        bail!(
            "there is nothing to pick from: {} holds no MP3 files yet (`fincast convert` fills it)",
            from.display()
        );
    }
    let there = on_device(from, to)?;
    let name = |folder: &Wanted, file: &RecordFile| format!("{}/{}", folder.name, file.name);
    let groups = folders
        .iter()
        .map(|folder| {
            // A folder without a readable manifest still lists its files.
            let manifest = sink::load_manifest(&folder.source).ok().flatten();
            pick::Group {
                title: folder.name.clone(),
                episodes: folder
                    .files
                    .iter()
                    .map(|file| {
                        let there = there.contains(&name(folder, file));
                        listed(folder, file, manifest.as_ref(), there)
                    })
                    .collect(),
            }
        })
        .collect();
    let Some(marks) = pick::choose(groups, pick::HEADPHONES)? else {
        return Ok(None);
    };
    let mut only = BTreeSet::new();
    let mut all = 0;
    for (folder, marks) in folders.iter().zip(&marks) {
        for (file, mark) in folder.files.iter().zip(marks) {
            all += 1;
            if *mark {
                only.insert(name(folder, file));
            }
        }
    }
    println!("Picked {} of {all} file(s) for the device.", only.len());
    Ok(Some(only))
}

/// What to add to an error when macOS keeps the program fincast runs in off
/// removable drives: there, reading and writing on the drive fail with
/// "Operation not permitted" until the user allows it in the settings.
fn drive_permission_hint(err: &anyhow::Error, macos: bool) -> Option<&'static str> {
    // EPERM; a write-protected drive or a file of another user fails otherwise.
    const NOT_PERMITTED: i32 = 1;
    let refused = err.chain().any(|cause| {
        cause
            .downcast_ref::<io::Error>()
            .is_some_and(|io| io.raw_os_error() == Some(NOT_PERMITTED))
    });
    (macos && refused).then_some(
        "macOS does not let the terminal app you run fincast in use removable drives. Switch on \
         \"Removable Volumes\" for it under System Settings > Privacy & Security > Files and \
         Folders, then run the command again.",
    )
}

/// The mounted device, when exactly one is found.
pub fn find_device() -> anyhow::Result<PathBuf> {
    let mut mounted = device::find_mounted();
    match mounted.len() {
        1 => Ok(mounted.remove(0)),
        0 => bail!(
            "no device found. Connect the OpenSwim Pro in MP3 mode and pass its mount point, \
             for example: fincast sync --to \"/Volumes/{}\"",
            device::VOLUME_LABEL
        ),
        _ => bail!("several candidate devices are mounted; pick one with --to"),
    }
}

pub(crate) fn is_hidden(name: &str) -> bool {
    name.starts_with('.')
}

pub(crate) fn is_mp3(name: &str) -> bool {
    !is_hidden(name)
        && Path::new(name)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("mp3"))
}

/// Sorted names of entries in `dir` accepted by `keep`.
pub(crate) fn list(dir: &Path, keep: impl Fn(&Path, &str) -> bool) -> anyhow::Result<Vec<String>> {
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

pub(crate) fn mp3_files(dir: &Path) -> anyhow::Result<Vec<String>> {
    list(dir, |path, name| path.is_file() && is_mp3(name))
}

/// Copies one file completely (data flushed to the device) before returning.
fn copy_one(source: &Path, dest: &Path, stamp: SystemTime) -> io::Result<u64> {
    let result = (|| {
        let mut input = File::open(source)?;
        let mut output = File::create_new(dest)?;
        let copied = io::copy(&mut input, &mut output)?;
        if copied != input.metadata()?.len() {
            return Err(io::Error::other("the copy is shorter than the original"));
        }
        // Not every filesystem takes a time; the copy order still stands.
        let _ = output.set_modified(stamp);
        output.sync_all()?;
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

/// Sets a directory's modification time (where the platform allows it).
fn stamp_dir(dir: &Path, time: SystemTime) {
    #[cfg(unix)]
    if let Ok(handle) = File::open(dir) {
        let _ = handle.set_modified(time);
    }
    #[cfg(not(unix))]
    let _ = (dir, time);
}

/// A name read from a file (the device's record, a folder's manifest) that is
/// safe to join onto a path: exactly one plain component, so it can neither
/// leave the folder nor (on Windows) name another drive.
pub(crate) fn safe_name(name: &str) -> bool {
    use std::path::Component;
    let mut parts = Path::new(name).components();
    let plain = matches!(
        (parts.next(), parts.next()),
        (Some(Component::Normal(part)), None) if part == std::ffi::OsStr::new(name)
    );
    plain && !is_hidden(name) && !name.contains(['/', '\\'])
}

fn read_record(to: &Path) -> Record {
    let Ok(text) = std::fs::read_to_string(to.join(RECORD_FILE)) else {
        return Record::default();
    };
    match serde_json::from_str::<Record>(&text) {
        Ok(record) if record.version <= RECORD_VERSION => record,
        // Unreadable or written by a newer fincast: own nothing rather than guess.
        _ => Record::default(),
    }
}

/// Writes the record in place, so that its directory entry stays where it is.
fn write_record(to: &Path, record: &Record) -> anyhow::Result<()> {
    let path = to.join(RECORD_FILE);
    let mut text = serde_json::to_string_pretty(record).context("could not write the record")?;
    text.push('\n');
    std::fs::write(&path, text).with_context(|| format!("could not write {}", path.display()))?;
    if let Ok(file) = File::open(&path) {
        let _ = file.sync_all();
    }
    Ok(())
}

/// What comparing a directory's contents (in creation order) with the wanted
/// contents (in play order) asks for.
#[derive(Debug, PartialEq, Eq)]
struct Reconciled<T> {
    /// Places that stay as they are; `None` where an entry has left.
    kept: Vec<Option<T>>,
    /// Entries to take off the device.
    remove: Vec<T>,
    /// Entries of `wanted` from this index on have to be created, in order.
    create_from: usize,
}

/// Keeps the longest run of entries that are already in play order with no
/// gap in front of anything new. Entries that are no longer wanted leave a
/// gap; a gap is harmless until something has to be created after it, and
/// then everything behind the gap is removed and created again.
fn reconcile<T: Clone + PartialEq>(
    slots: &[Option<T>],
    wanted: &[T],
    start_over: bool,
) -> Reconciled<T> {
    let mut slots = slots.to_vec();
    while matches!(slots.last(), Some(None)) {
        slots.pop();
    }
    let mut matched = 0;
    let mut first_gap = start_over.then_some((0, 0));
    let mut out_of_order = None;
    let mut remove = Vec::new();
    for (index, slot) in slots.iter_mut().enumerate() {
        let Some(entry) = slot else {
            first_gap.get_or_insert((index, matched));
            continue;
        };
        if wanted.get(matched) == Some(entry) {
            matched += 1;
        } else if wanted.contains(entry) {
            out_of_order = Some((index, matched));
            break;
        } else {
            remove.push(entry.clone());
            *slot = None;
            first_gap.get_or_insert((index, matched));
        }
    }
    let creates = start_over || out_of_order.is_some() || matched < wanted.len();
    let cut = if creates {
        first_gap.or(out_of_order)
    } else {
        None
    };
    let create_from = match cut {
        Some((index, matched_there)) => {
            remove.extend(slots.drain(index..).flatten());
            matched_there
        }
        None => matched,
    };
    while matches!(slots.last(), Some(None)) {
        slots.pop();
    }
    Reconciled {
        kept: slots,
        remove,
        create_from,
    }
}

/// One folder of the output directory.
struct Wanted {
    name: String,
    source: PathBuf,
    files: Vec<RecordFile>,
}

enum Action {
    RemoveFile { folder: String, file: String },
    RemoveFolder { folder: String },
    CreateFolder { folder: String },
    Copy { folder: String, file: String },
}

struct Plan {
    actions: Vec<Action>,
    sources: BTreeMap<String, PathBuf>,
    /// Everything that may be on the device while the actions run.
    during: Record,
    /// The device once they are done.
    after: Record,
    /// Whether `after` differs from the record on the device.
    record_changed: bool,
    /// Newest modification time among the files that stay.
    newest: Option<SystemTime>,
    already_there: u32,
    skipped: Vec<String>,
    folders: Vec<FolderState>,
    leaving: Vec<String>,
    /// Audio on the device that fincast did not copy and `--wipe` deletes.
    strangers: Vec<String>,
}

/// Size of a file on the device; remembers the newest modification time seen.
fn stat(path: &Path, newest: &mut Option<SystemTime>) -> Option<u64> {
    let meta = std::fs::metadata(path).ok().filter(|meta| meta.is_file())?;
    if let Ok(time) = meta.modified() {
        *newest = Some(newest.map_or(time, |seen| seen.max(time)));
    }
    Some(meta.len())
}

/// The folders to put on the device, and whether `from` is a single folder
/// rather than a whole output directory.
fn wanted_folders(
    from: &Path,
    only: Option<&BTreeSet<String>>,
) -> anyhow::Result<(Vec<Wanted>, bool)> {
    let mut folders: Vec<(PathBuf, String)> =
        list(from, |path, name| path.is_dir() && !is_hidden(name))?
            .into_iter()
            .map(|name| (from.join(&name), name))
            .collect();
    let mut single = false;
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
        single = true;
    }
    let mut wanted = Vec::new();
    for (source, name) in folders {
        let mut files = Vec::new();
        let mut any = false;
        for file in mp3_files(&source)? {
            any = true;
            if only.is_some_and(|only| !only.contains(&format!("{name}/{file}"))) {
                continue;
            }
            let path = source.join(&file);
            let size = std::fs::metadata(&path)
                .with_context(|| format!("could not read {}", path.display()))?
                .len();
            files.push(RecordFile { name: file, size });
        }
        // A single folder stays the subject of the run when nothing of it
        // is picked: its files leave the device then.
        if !files.is_empty() || (single && any) {
            wanted.push(Wanted {
                name,
                source,
                files,
            });
        }
    }
    Ok((wanted, single))
}

fn live_names(files: &[Option<RecordFile>]) -> BTreeSet<&str> {
    files.iter().flatten().map(|f| f.name.as_str()).collect()
}

/// The audio the device plays, by the ending of the file's name.
fn is_audio(name: &str) -> bool {
    const ENDINGS: [&str; 7] = ["mp3", "aac", "m4a", "flac", "wav", "ape", "wma"];
    !is_hidden(name)
        && Path::new(name).extension().is_some_and(|ext| {
            ENDINGS
                .iter()
                .any(|ending| ext.eq_ignore_ascii_case(ending))
        })
}

/// The audio on a device.
struct Audio {
    /// Every audio file, as (folder, file), sorted.
    files: Vec<(String, String)>,
    /// The folders that hold any, deepest first.
    folders: Vec<String>,
}

/// Every audio file on the device with the folders that hold any. Folders
/// are given relative to the device, with `/` between the parts; the top
/// folder is the empty string. Hidden folders and the one Windows keeps on
/// every drive are left alone.
fn audio_on(to: &Path) -> anyhow::Result<Audio> {
    fn walk(
        to: &Path,
        folder: &str,
        files: &mut Vec<(String, String)>,
        folders: &mut Vec<String>,
    ) -> anyhow::Result<()> {
        let dir = if folder.is_empty() {
            to.to_path_buf()
        } else {
            to.join(folder)
        };
        let mut inside = Vec::new();
        let mut found = false;
        for entry in
            std::fs::read_dir(&dir).with_context(|| format!("could not read {}", dir.display()))?
        {
            let entry = entry.with_context(|| format!("could not read {}", dir.display()))?;
            let name = entry.file_name().to_string_lossy().into_owned();
            // Not through links: what they point at is not on the device.
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                if !is_hidden(&name) && name != "System Volume Information" {
                    inside.push(name);
                }
            } else if kind.is_file() && is_audio(&name) {
                files.push((folder.to_owned(), name));
                found = true;
            }
        }
        inside.sort();
        let before = folders.len();
        for name in inside {
            let below = if folder.is_empty() {
                name
            } else {
                format!("{folder}/{name}")
            };
            walk(to, &below, files, folders)?;
        }
        if !folder.is_empty() && (found || folders.len() > before) {
            folders.push(folder.to_owned());
        }
        Ok(())
    }
    let mut files = Vec::new();
    let mut folders = Vec::new();
    walk(to, "", &mut files, &mut folders)?;
    files.sort();
    Ok(Audio { files, folders })
}

/// `folder/file`, or the file alone in the device's top folder.
fn relative(folder: &str, file: &str) -> String {
    if folder.is_empty() {
        file.to_owned()
    } else {
        format!("{folder}/{file}")
    }
}

/// Both ends of a sync have to be there.
fn check(from: &Path, to: &Path) -> anyhow::Result<()> {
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
    Ok(())
}

fn plan(from: &Path, to: &Path, options: &Options) -> anyhow::Result<Plan> {
    // An empty device takes everything anew, whatever was in the way.
    let rebuild = options.rebuild || options.wipe;
    check(from, to)?;
    let (wanted, single) = wanted_folders(from, options.only)?;
    if single && options.wipe {
        bail!(
            "--wipe empties the whole device, and {} is a single collection. Point --from at the \
             output folder that holds the collections",
            from.display()
        );
    }
    let library_dir = if single {
        from.canonicalize()
            .ok()
            .and_then(|path| path.parent().map(Path::to_path_buf))
    } else {
        from.canonicalize().ok()
    };
    let library = library_dir.map(|path| path.to_string_lossy().into_owned());

    let record = read_record(to);
    let before = record.clone();
    let start_over = rebuild || record.interrupted;
    let mut newest = None;

    // What the record says, checked against what is really there.
    let mut slots: Vec<Option<RecordFolder>> = Vec::new();
    let mut seen = BTreeSet::new();
    for slot in record.folders.clone() {
        let folder = slot.filter(|folder| {
            safe_name(&folder.name)
                && to.join(&folder.name).is_dir()
                && seen.insert(folder.name.clone())
        });
        slots.push(folder.map(|mut folder| {
            let dir = to.join(&folder.name);
            let mut names = BTreeSet::new();
            for slot in &mut folder.files {
                let there = slot.as_ref().is_some_and(|file| {
                    safe_name(&file.name)
                        && stat(&dir.join(&file.name), &mut newest) == Some(file.size)
                        && names.insert(file.name.clone())
                });
                if !there {
                    *slot = None;
                }
            }
            folder
        }));
    }

    // Files that are on the device under a wanted name without being in the
    // record: identical ones are taken over (an earlier fincast, or a copy
    // made by hand), different ones are in the way.
    let mut in_the_way: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for folder in &wanted {
        let dir = to.join(&folder.name);
        if !dir.is_dir() {
            continue;
        }
        let position = slots
            .iter()
            .position(|slot| slot.as_ref().is_some_and(|f| f.name == folder.name));
        let position = position.unwrap_or_else(|| {
            slots.push(Some(RecordFolder {
                name: folder.name.clone(),
                files: Vec::new(),
            }));
            slots.len() - 1
        });
        let Some(Some(known)) = slots.get_mut(position) else {
            continue;
        };
        for file in &folder.files {
            if live_names(&known.files).contains(file.name.as_str()) {
                continue;
            }
            match stat(&dir.join(&file.name), &mut newest) {
                Some(size) if size == file.size => known.files.push(Some(file.clone())),
                Some(_) => in_the_way.entry(&folder.name).or_default().push(&file.name),
                None => {}
            }
        }
    }

    let mut plan = Plan {
        actions: Vec::new(),
        sources: wanted
            .iter()
            .map(|folder| (folder.name.clone(), folder.source.clone()))
            .collect(),
        during: Record {
            version: RECORD_VERSION,
            library: library.clone(),
            interrupted: true,
            folders: slots.clone(),
        },
        after: Record {
            version: RECORD_VERSION,
            library: library.clone(),
            // A single folder says nothing about the rest of the device.
            interrupted: single && before.interrupted,
            folders: Vec::new(),
        },
        record_changed: false,
        newest,
        already_there: 0,
        skipped: Vec::new(),
        folders: Vec::new(),
        leaving: Vec::new(),
        strangers: Vec::new(),
    };
    let mut removals = Vec::new();
    // Folders to take away once everything in them has gone.
    let mut emptied = Vec::new();
    if options.wipe {
        let known: BTreeSet<(&str, &str)> = slots
            .iter()
            .flatten()
            .flat_map(|folder| {
                folder
                    .files
                    .iter()
                    .flatten()
                    .map(|file| (folder.name.as_str(), file.name.as_str()))
            })
            .chain(
                in_the_way
                    .iter()
                    .flat_map(|(folder, files)| files.iter().map(|file| (*folder, *file))),
            )
            .collect();
        let audio = audio_on(to)?;
        for (folder, file) in audio.files {
            if known.contains(&(folder.as_str(), file.as_str())) {
                continue;
            }
            plan.strangers.push(relative(&folder, &file));
            removals.push(Action::RemoveFile { folder, file });
        }
        emptied = audio.folders;
    }
    if rebuild {
        for (folder, files) in &in_the_way {
            for file in files {
                removals.push(Action::RemoveFile {
                    folder: (*folder).to_owned(),
                    file: (*file).to_owned(),
                });
            }
        }
    } else {
        plan.skipped = in_the_way.keys().map(|name| (*name).to_owned()).collect();
    }
    let blocked = |name: &str| !rebuild && in_the_way.contains_key(name);

    // The top level: which folders stay where they are.
    let slot_names: Vec<Option<String>> = slots
        .iter()
        .map(|slot| slot.as_ref().map(|folder| folder.name.clone()))
        .collect();
    let wanted_names: Vec<String> = wanted.iter().map(|folder| folder.name.clone()).collect();
    let top = if single {
        // One folder on its own: the others are not this run's business.
        let known = slot_names
            .iter()
            .flatten()
            .any(|name| *name == wanted_names[0]);
        Reconciled {
            kept: slot_names.clone(),
            remove: Vec::new(),
            create_from: usize::from(known),
        }
    } else {
        reconcile(&slot_names, &wanted_names, start_over)
    };
    let slot_of = |name: &str| {
        slots
            .iter()
            .flatten()
            .find(|folder| folder.name == name)
            .cloned()
    };

    for name in &top.remove {
        if blocked(name) {
            continue;
        }
        let folder = slot_of(name).unwrap_or_else(|| RecordFolder {
            name: name.clone(),
            files: Vec::new(),
        });
        for file in folder.files.into_iter().flatten() {
            removals.push(Action::RemoveFile {
                folder: name.clone(),
                file: file.name,
            });
        }
        removals.push(Action::RemoveFolder {
            folder: name.clone(),
        });
        if !wanted_names.contains(name) {
            plan.leaving.push(name.clone());
        }
    }

    let mut creations = Vec::new();
    // Folders that stay in place: bring their files in line.
    for kept in &top.kept {
        let Some(name) = kept else {
            plan.after.folders.push(None);
            continue;
        };
        let known = slot_of(name).unwrap_or_else(|| RecordFolder {
            name: name.clone(),
            files: Vec::new(),
        });
        let Some(folder) = wanted.iter().find(|folder| folder.name == *name) else {
            plan.after.folders.push(Some(known));
            continue;
        };
        if blocked(name) {
            plan.folders.push(FolderState {
                name: name.clone(),
                total: folder.files.len() as u32,
                to_copy: 0,
                on_device: true,
            });
            plan.after.folders.push(Some(known));
            continue;
        }
        let files = reconcile(&known.files, &folder.files, start_over);
        for file in &files.remove {
            removals.push(Action::RemoveFile {
                folder: name.clone(),
                file: file.name.clone(),
            });
        }
        let mut after = files.kept;
        for file in &folder.files[files.create_from..] {
            creations.push(Action::Copy {
                folder: name.clone(),
                file: file.name.clone(),
            });
            after.push(Some(file.clone()));
        }
        plan.already_there += files.create_from as u32;
        plan.folders.push(FolderState {
            name: name.clone(),
            total: folder.files.len() as u32,
            to_copy: (folder.files.len() - files.create_from) as u32,
            on_device: true,
        });
        plan.after.folders.push(Some(RecordFolder {
            name: name.clone(),
            files: after,
        }));
    }
    // Folders to create, in play order.
    let first_new = if single { 0 } else { top.create_from };
    let to_create = if single && top.create_from == 1 {
        &wanted[..0]
    } else {
        &wanted[first_new..]
    };
    for folder in to_create {
        if folder.files.is_empty() {
            // A single folder of which nothing is picked.
            continue;
        }
        if blocked(&folder.name) {
            plan.folders.push(FolderState {
                name: folder.name.clone(),
                total: folder.files.len() as u32,
                to_copy: 0,
                on_device: true,
            });
            plan.after.folders.push(slot_of(&folder.name));
            continue;
        }
        creations.push(Action::CreateFolder {
            folder: folder.name.clone(),
        });
        for file in &folder.files {
            creations.push(Action::Copy {
                folder: folder.name.clone(),
                file: file.name.clone(),
            });
        }
        plan.folders.push(FolderState {
            name: folder.name.clone(),
            total: folder.files.len() as u32,
            to_copy: folder.files.len() as u32,
            on_device: slot_of(&folder.name).is_some(),
        });
        plan.after.folders.push(Some(RecordFolder {
            name: folder.name.clone(),
            files: folder.files.iter().cloned().map(Some).collect(),
        }));
    }
    plan.folders.sort_by(|a, b| a.name.cmp(&b.name));

    // While the actions run, the device may hold the old and the new files.
    for action in &creations {
        let Action::Copy { folder, file } = action else {
            continue;
        };
        let Some(size) = wanted
            .iter()
            .find(|wanted| wanted.name == *folder)
            .and_then(|wanted| wanted.files.iter().find(|wanted| wanted.name == *file))
            .map(|wanted| wanted.size)
        else {
            continue;
        };
        let entry = RecordFile {
            name: file.clone(),
            size,
        };
        let position = plan
            .during
            .folders
            .iter()
            .position(|slot| slot.as_ref().is_some_and(|f| f.name == *folder));
        match position.and_then(|index| plan.during.folders[index].as_mut()) {
            Some(known) => {
                if !known.files.contains(&Some(entry.clone())) {
                    known.files.push(Some(entry));
                }
            }
            None => plan.during.folders.push(Some(RecordFolder {
                name: folder.clone(),
                files: vec![Some(entry)],
            })),
        }
    }

    // After the files: a folder goes only when nothing is left in it.
    for folder in emptied {
        let listed = removals.iter().any(
            |action| matches!(action, Action::RemoveFolder { folder: name } if *name == folder),
        );
        if !listed {
            removals.push(Action::RemoveFolder { folder });
        }
    }

    let removes_files = removals
        .iter()
        .any(|action| matches!(action, Action::RemoveFile { .. }));
    if let (false, true, Some(previous), Some(current)) =
        (rebuild, removes_files, &before.library, &library)
        && previous != current
    {
        bail!(
            "the device was last filled from {previous}. Syncing from {current} would take off what \
             came from there. Use --from \"{previous}\", or pass --rebuild to switch the device over \
             to this folder"
        );
    }

    plan.actions = removals;
    plan.actions.extend(creations);
    plan.record_changed = plan.after != before;
    Ok(plan)
}

/// What `sync` would do, without touching anything.
pub fn preview(from: &Path, to: &Path) -> anyhow::Result<Preview> {
    let plan = plan(from, to, &Options::default())?;
    let to_remove = plan
        .actions
        .iter()
        .filter(|action| matches!(action, Action::RemoveFile { .. }))
        .count() as u32;
    Ok(Preview {
        to_remove,
        folders: plan.folders,
        leaving: plan.leaving,
        skipped: plan.skipped,
    })
}

/// Removes a folder from the device if nothing but hidden files is left in it.
fn remove_folder(dir: &Path) -> io::Result<bool> {
    let mut hidden = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        if !is_hidden(&entry.file_name().to_string_lossy()) {
            return Ok(false);
        }
        hidden.push(entry.path());
    }
    for path in hidden {
        if path.is_dir() {
            std::fs::remove_dir_all(&path)?;
        } else {
            std::fs::remove_file(&path)?;
        }
    }
    std::fs::remove_dir(dir)?;
    Ok(true)
}

/// The audio on the device that a sync with these options deletes although
/// fincast did not copy it: nothing without `wipe`.
pub fn strangers(from: &Path, to: &Path, options: &Options) -> anyhow::Result<Vec<String>> {
    Ok(plan(from, to, options)?.strangers)
}

/// The files of `from` that are on the device as they are, as `folder/file`.
pub fn on_device(from: &Path, to: &Path) -> anyhow::Result<BTreeSet<String>> {
    let (wanted, _) = wanted_folders(from, None)?;
    let mut there = BTreeSet::new();
    for folder in wanted {
        for file in folder.files {
            let size = std::fs::metadata(to.join(&folder.name).join(&file.name))
                .ok()
                .filter(|meta| meta.is_file())
                .map(|meta| meta.len());
            if size == Some(file.size) {
                there.insert(format!("{}/{}", folder.name, file.name));
            }
        }
    }
    Ok(there)
}

/// Makes `to` hold what `from` (a fincast output directory, or a single
/// collection folder) holds, reporting each action through `say`.
#[cfg(test)]
pub fn sync(
    from: &Path,
    to: &Path,
    dry_run: bool,
    rebuild: bool,
    say: &mut dyn FnMut(String),
) -> anyhow::Result<SyncReport> {
    let options = Options {
        dry_run,
        rebuild,
        ..Options::default()
    };
    sync_with(from, to, &options, say)
}

/// As [`sync`], with every option: only some files, an emptied device.
pub fn sync_with(
    from: &Path,
    to: &Path,
    options: &Options,
    say: &mut dyn FnMut(String),
) -> anyhow::Result<SyncReport> {
    let dry_run = options.dry_run;
    let plan = plan(from, to, options)?;
    let mut report = SyncReport {
        already_there: plan.already_there,
        skipped: plan.skipped.clone(),
        ..SyncReport::default()
    };
    let copies = plan
        .actions
        .iter()
        .filter(|action| matches!(action, Action::Copy { .. }))
        .count() as u32;
    // Later than everything that stays, and ending about now.
    let now = SystemTime::now();
    let mut stamp = now.checked_sub(STAMP_STEP * (copies + 1)).unwrap_or(now);
    if let Some(newest) = plan.newest {
        stamp = stamp.max(newest);
    }
    let mut next_stamp = move || {
        stamp += STAMP_STEP;
        stamp
    };

    if !dry_run && !plan.actions.is_empty() {
        write_record(to, &plan.during)?;
    }
    // Folder times: a new folder gets its place in the sequence, a folder
    // that only gains files keeps the time it had.
    let mut folder_times: BTreeMap<&str, Option<SystemTime>> = BTreeMap::new();
    for action in &plan.actions {
        match action {
            Action::RemoveFile { folder, file } => {
                let relative = relative(folder, file);
                say(format!("remove   {relative}"));
                if !dry_run {
                    match std::fs::remove_file(to.join(folder).join(file)) {
                        Ok(()) => {}
                        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                        Err(err) => {
                            return Err(err).with_context(|| {
                                format!("could not remove {relative} from the device")
                            });
                        }
                    }
                }
                report.removed.push(relative);
            }
            Action::RemoveFolder { folder } => {
                if !dry_run {
                    let dir = to.join(folder);
                    let removed = remove_folder(&dir)
                        .with_context(|| format!("could not remove {folder}/ from the device"))?;
                    if !removed {
                        say(format!("keep     {folder}/ (it holds other files)"));
                    }
                    flush_dir(to);
                }
            }
            Action::CreateFolder { folder } => {
                let dir = to.join(folder);
                if !dry_run {
                    let existed = dir.is_dir();
                    std::fs::create_dir_all(&dir)
                        .with_context(|| format!("could not create {}", dir.display()))?;
                    let time = (!existed).then(&mut next_stamp);
                    folder_times.insert(folder, time);
                }
            }
            Action::Copy { folder, file } => {
                let relative = format!("{folder}/{file}");
                say(format!("copy     {relative}"));
                if !dry_run {
                    let dir = to.join(folder);
                    folder_times.entry(folder).or_insert_with(|| {
                        std::fs::metadata(&dir)
                            .and_then(|meta| meta.modified())
                            .ok()
                    });
                    let source = plan
                        .sources
                        .get(folder)
                        .with_context(|| format!("no source for {folder}"))?
                        .join(file);
                    copy_one(&source, &dir.join(file), next_stamp())
                        .with_context(|| format!("could not copy {relative} to the device"))?;
                }
                report.copied.push(relative);
            }
        }
    }
    if !dry_run && (!plan.actions.is_empty() || plan.record_changed) {
        for (folder, time) in folder_times {
            let dir = to.join(folder);
            flush_dir(&dir);
            if let Some(time) = time {
                stamp_dir(&dir, time);
            }
        }
        write_record(to, &plan.after)?;
        flush_dir(to);
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use fincast_core::manifest::ManifestItem;
    use fincast_core::{BackendKind, Collection, CollectionKind, SourceKind};

    use super::*;

    #[test]
    fn a_refused_drive_on_macos_gets_an_explanation() {
        let refused = |code: i32| -> anyhow::Error {
            let result: Result<(), io::Error> = Err(io::Error::from_raw_os_error(code));
            result
                .with_context(|| "could not write /Volumes/SWIM PRO/.fincast-sync.json")
                .unwrap_err()
        };
        // "Operation not permitted" on macOS: the privacy setting.
        let hint = drive_permission_hint(&refused(1), true).unwrap();
        assert!(hint.contains("Removable Volumes"), "{hint}");
        // The same number elsewhere, and other refusals on macOS, mean
        // something else: a write-protected drive (30), a full one (28).
        assert!(drive_permission_hint(&refused(1), false).is_none());
        assert!(drive_permission_hint(&refused(30), true).is_none());
        assert!(drive_permission_hint(&refused(28), true).is_none());
        assert!(drive_permission_hint(&anyhow::anyhow!("no device found"), true).is_none());
    }

    #[test]
    fn only_plain_names_are_joined_onto_a_path() {
        for good in ["01 First Show", "001 - A.mp3", "a..b", "name.with.dots.mp3"] {
            assert!(safe_name(good), "{good:?}");
        }
        for bad in [
            "",
            ".",
            "..",
            ".hidden",
            "../outside.mp3",
            "a/b.mp3",
            "a\\b.mp3",
            "/etc/passwd",
            "folder/",
        ] {
            assert!(!safe_name(bad), "{bad:?}");
        }
        // On Windows `C:name` would leave the folder for another drive.
        #[cfg(windows)]
        assert!(!safe_name("C:name.mp3"));
    }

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

    const ALL: [&str; 5] = [
        "01 First Show/001 - A.mp3",
        "01 First Show/002 - B.mp3",
        "01 First Show/003 - C.mp3",
        "02 Second Show/001 - A.mp3",
        "02 Second Show/002 - B.mp3",
    ];

    fn run_sync(from: &Path, to: &Path, dry_run: bool, rebuild: bool) -> SyncReport {
        sync(from, to, dry_run, rebuild, &mut |_| {}).unwrap()
    }

    /// Every visible file on the device, as `folder/file`, sorted.
    fn device_files(to: &Path) -> Vec<String> {
        let mut files = Vec::new();
        for folder in list(to, |path, name| path.is_dir() && !is_hidden(name)).unwrap() {
            for file in list(&to.join(&folder), |_, name| !is_hidden(name)).unwrap() {
                files.push(format!("{folder}/{file}"));
            }
        }
        files
    }

    fn modified(path: &Path) -> SystemTime {
        std::fs::metadata(path).unwrap().modified().unwrap()
    }

    #[test]
    fn reconcile_table() {
        let some = |text: &str| -> Vec<Option<char>> {
            text.chars().map(|c| (c != '_').then_some(c)).collect()
        };
        let chars = |text: &str| -> Vec<char> { text.chars().collect() };
        // (on the device in creation order, wanted, kept, removed, created)
        let cases = [
            ("", "abc", "", "", "abc"),
            ("abc", "abc", "abc", "", ""),
            ("ab", "abc", "ab", "", "c"),
            // The last one left: no gap in front of anything.
            ("abc", "ab", "ab", "c", ""),
            ("abc", "abd", "ab", "c", "d"),
            // One in the middle left: fine until something new arrives.
            ("abc", "ac", "a_c", "b", ""),
            ("abc", "acd", "a", "bc", "cd"),
            ("a_c", "acd", "a", "c", "cd"),
            ("a_c", "ac", "a_c", "", ""),
            // The first one left and nothing is new: the rest stays.
            ("abc", "bc", "_bc", "a", ""),
            // Something new belongs in front: all after it go again.
            ("bc", "abc", "", "bc", "abc"),
            ("ac", "abc", "a", "c", "bc"),
            // Out of order on the device.
            ("ba", "ab", "", "ab", "ab"),
            ("acb", "abc", "a", "bc", "bc"),
            // Nothing wanted any more.
            ("abc", "", "", "abc", ""),
            ("ab_", "ab", "ab", "", ""),
        ];
        for (slots, wanted, kept, removed, created) in cases {
            let result = reconcile(&some(slots), &chars(wanted), false);
            let mut gone = result.remove.clone();
            gone.sort();
            assert_eq!(
                (
                    result.kept,
                    gone,
                    chars(wanted)[result.create_from..].to_vec()
                ),
                (some(kept), chars(removed), chars(created)),
                "{slots:?} -> {wanted:?}"
            );
        }
        let again = reconcile(&some("abc"), &chars("abc"), true);
        assert_eq!(
            (again.kept, again.remove, again.create_from),
            (vec![], chars("abc"), 0)
        );
    }

    #[test]
    fn copies_folders_and_files_in_sorted_order() {
        let (from, to) = (output(), tempfile::tempdir().unwrap());
        let report = run_sync(from.path(), to.path(), false, false);
        assert_eq!(report.copied, ALL);
        assert_eq!(
            std::fs::read(to.path().join("01 First Show/002 - B.mp3")).unwrap(),
            b"1b"
        );
        // Only MP3s travel: no manifest, no stray or hidden files.
        assert_eq!(device_files(to.path()), ALL);
        assert!(!to.path().join(".hidden").exists());
        assert!(to.path().join(RECORD_FILE).is_file());
    }

    #[test]
    fn every_file_is_stamped_later_than_the_one_before() {
        let (from, to) = (output(), tempfile::tempdir().unwrap());
        run_sync(from.path(), to.path(), false, false);
        write(&from.path().join("01 First Show/004 - D.mp3"), b"1d");
        write(&from.path().join("03 Third Show/001 - A.mp3"), b"3a");
        run_sync(from.path(), to.path(), false, false);

        let in_arrival_order = [
            ALL[0],
            ALL[1],
            ALL[2],
            ALL[3],
            ALL[4],
            "01 First Show/004 - D.mp3",
            "03 Third Show/001 - A.mp3",
        ];
        let times: Vec<SystemTime> = in_arrival_order
            .iter()
            .map(|file| modified(&to.path().join(file)))
            .collect();
        for pair in times.windows(2) {
            assert!(
                pair[1].duration_since(pair[0]).unwrap() >= STAMP_STEP,
                "{times:?}"
            );
        }
        // Within each folder that is the play order too.
        assert!(
            modified(&to.path().join("01 First Show")) < modified(&to.path().join("03 Third Show"))
        );
    }

    #[test]
    fn second_run_copies_nothing() {
        let (from, to) = (output(), tempfile::tempdir().unwrap());
        run_sync(from.path(), to.path(), false, false);
        let report = run_sync(from.path(), to.path(), false, false);
        assert!(report.copied.is_empty() && report.removed.is_empty());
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
        assert!(report.removed.is_empty() && report.skipped.is_empty());
    }

    #[test]
    fn what_leaves_the_folder_leaves_the_device() {
        let (from, to) = (output(), tempfile::tempdir().unwrap());
        run_sync(from.path(), to.path(), false, false);

        // A listened episode is deleted: only that file goes.
        std::fs::remove_file(from.path().join("01 First Show/001 - A.mp3")).unwrap();
        let report = run_sync(from.path(), to.path(), false, false);
        assert_eq!(report.removed, [ALL[0]]);
        assert!(report.copied.is_empty());
        assert_eq!(device_files(to.path()), ALL[1..]);

        // A new episode must not land in the gap in front of the others, so
        // the ones behind the gap are written again, in order.
        write(&from.path().join("01 First Show/004 - D.mp3"), b"1d");
        let report = run_sync(from.path(), to.path(), false, false);
        assert_eq!(report.removed, [ALL[1], ALL[2]]);
        assert_eq!(report.copied, [ALL[1], ALL[2], "01 First Show/004 - D.mp3"]);
        // The other folder is not touched.
        assert_eq!(report.already_there, 2);

        // With no gap left, the next episode is simply added.
        write(&from.path().join("01 First Show/005 - E.mp3"), b"1e");
        let report = run_sync(from.path(), to.path(), false, false);
        assert_eq!(report.copied, ["01 First Show/005 - E.mp3"]);
        assert!(report.removed.is_empty());
    }

    #[test]
    fn a_removed_folder_leaves_and_other_music_stays() {
        let (from, to) = (output(), tempfile::tempdir().unwrap());
        write(&to.path().join("My Music/song.mp3"), b"mine");
        run_sync(from.path(), to.path(), false, false);
        write(&to.path().join("01 First Show/.DS_Store"), b"finder");
        write(&to.path().join("02 Second Show/my own.mp3"), b"mine too");

        std::fs::remove_dir_all(from.path().join("01 First Show")).unwrap();
        std::fs::remove_dir_all(from.path().join("02 Second Show")).unwrap();
        write(&from.path().join("03 Third Show/001 - A.mp3"), b"3a");
        let report = run_sync(from.path(), to.path(), false, false);
        assert_eq!(report.removed, ALL);
        assert_eq!(
            device_files(to.path()),
            [
                "02 Second Show/my own.mp3",
                "03 Third Show/001 - A.mp3",
                "My Music/song.mp3"
            ]
        );
        assert!(!to.path().join("01 First Show").exists());
    }

    #[test]
    fn a_reordered_folder_is_written_again_in_its_new_place() {
        let (from, to) = (output(), tempfile::tempdir().unwrap());
        run_sync(from.path(), to.path(), false, false);
        // "Second Show" moves to the front; its number changes with it.
        std::fs::rename(
            from.path().join("02 Second Show"),
            from.path().join("00 Second Show"),
        )
        .unwrap();
        let report = run_sync(from.path(), to.path(), false, false);
        assert_eq!(report.removed, ALL);
        assert_eq!(
            report.copied,
            [
                "00 Second Show/001 - A.mp3",
                "00 Second Show/002 - B.mp3",
                ALL[0],
                ALL[1],
                ALL[2],
            ]
        );
        assert!(!to.path().join("02 Second Show").exists());
    }

    #[test]
    fn a_file_deleted_on_the_device_comes_back_in_order() {
        let (from, to) = (output(), tempfile::tempdir().unwrap());
        run_sync(from.path(), to.path(), false, false);
        std::fs::remove_file(to.path().join(ALL[0])).unwrap();
        let report = run_sync(from.path(), to.path(), false, false);
        assert_eq!(report.removed, [ALL[1], ALL[2]]);
        assert_eq!(report.copied, [ALL[0], ALL[1], ALL[2]]);
        assert_eq!(device_files(to.path()), ALL);
    }

    #[test]
    fn a_changed_file_is_replaced_along_with_what_follows_it() {
        let (from, to) = (output(), tempfile::tempdir().unwrap());
        run_sync(from.path(), to.path(), false, false);
        write(
            &from.path().join("02 Second Show/001 - A.mp3"),
            b"re-encoded, longer",
        );
        let report = run_sync(from.path(), to.path(), false, false);
        assert_eq!(report.removed, [ALL[3], ALL[4]]);
        assert_eq!(report.copied, [ALL[3], ALL[4]]);
        assert_eq!(
            std::fs::read(to.path().join("02 Second Show/001 - A.mp3")).unwrap(),
            b"re-encoded, longer"
        );
    }

    #[test]
    fn files_fincast_did_not_copy_are_only_replaced_with_rebuild() {
        let (from, to) = (output(), tempfile::tempdir().unwrap());
        // Same name, other content, put there by someone else.
        write(&to.path().join(ALL[0]), b"someone else's");
        // Same name and size: taken over as already there.
        write(&to.path().join(ALL[3]), b"2a");

        let report = run_sync(from.path(), to.path(), false, false);
        assert_eq!(report.skipped, ["01 First Show"]);
        assert_eq!(report.copied, [ALL[4]]);
        assert_eq!(report.already_there, 1);
        assert_eq!(
            std::fs::read(to.path().join(ALL[0])).unwrap(),
            b"someone else's"
        );

        let report = run_sync(from.path(), to.path(), false, true);
        assert!(report.skipped.is_empty());
        assert_eq!(report.copied, ALL);
        assert_eq!(std::fs::read(to.path().join(ALL[0])).unwrap(), b"1a");
    }

    #[test]
    fn a_device_filled_before_there_was_a_record_is_taken_over() {
        let (from, to) = (output(), tempfile::tempdir().unwrap());
        run_sync(from.path(), to.path(), false, false);
        std::fs::remove_file(to.path().join(RECORD_FILE)).unwrap();

        let report = run_sync(from.path(), to.path(), false, false);
        assert!(report.copied.is_empty() && report.removed.is_empty());
        assert_eq!(report.already_there, 5);
        // From now on fincast knows the files are its own.
        std::fs::remove_dir_all(from.path().join("02 Second Show")).unwrap();
        let report = run_sync(from.path(), to.path(), false, false);
        assert_eq!(report.removed, [ALL[3], ALL[4]]);
    }

    #[test]
    fn a_sync_that_was_cut_short_starts_over() {
        let (from, to) = (output(), tempfile::tempdir().unwrap());
        run_sync(from.path(), to.path(), false, false);
        let path = to.path().join(RECORD_FILE);
        let mut record: Record =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert!(!record.interrupted);
        assert_eq!(record.folders.len(), 2);
        record.interrupted = true;
        write_record(to.path(), &record).unwrap();

        let report = run_sync(from.path(), to.path(), false, false);
        assert_eq!(report.removed, ALL);
        assert_eq!(report.copied, ALL);
        let report = run_sync(from.path(), to.path(), false, false);
        assert!(report.copied.is_empty());
    }

    #[test]
    fn another_output_folder_does_not_wipe_the_device_by_accident() {
        let (from, to) = (output(), tempfile::tempdir().unwrap());
        run_sync(from.path(), to.path(), false, false);
        let other = tempfile::tempdir().unwrap();
        write(&other.path().join("01 Test/001 - T.mp3"), b"t");

        let error = sync(other.path(), to.path(), false, false, &mut |_| {}).unwrap_err();
        assert!(error.to_string().contains("--rebuild"), "{error}");
        assert_eq!(device_files(to.path()), ALL);

        let report = run_sync(other.path(), to.path(), false, true);
        assert_eq!(report.copied, ["01 Test/001 - T.mp3"]);
        assert_eq!(device_files(to.path()), ["01 Test/001 - T.mp3"]);
    }

    #[test]
    fn a_tampered_record_cannot_reach_outside_the_device() {
        let (from, to) = (output(), tempfile::tempdir().unwrap());
        let outside = tempfile::tempdir().unwrap();
        write(&outside.path().join("keep.mp3"), b"k");
        let sneaky = format!("../{}", outside.path().file_name().unwrap().display());
        let record = Record {
            version: RECORD_VERSION,
            library: None,
            interrupted: false,
            folders: vec![Some(RecordFolder {
                name: sneaky,
                files: vec![Some(RecordFile {
                    name: "keep.mp3".into(),
                    size: 1,
                })],
            })],
        };
        write_record(to.path(), &record).unwrap();
        run_sync(from.path(), to.path(), false, false);
        assert!(outside.path().join("keep.mp3").is_file());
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
        assert_eq!(report.copied, [ALL[3], ALL[4]]);
        // On a device that holds more, the rest is left as it is.
        run_sync(from.path(), to.path(), false, true);
        write(&from.path().join("02 Second Show/003 - C.mp3"), b"2c");
        let report = run_sync(&from.path().join("02 Second Show"), to.path(), false, false);
        assert_eq!(report.copied, ["02 Second Show/003 - C.mp3"]);
        assert!(report.removed.is_empty());
        assert_eq!(device_files(to.path()).len(), 6);
    }

    fn only(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    fn sync_only(from: &Path, to: &Path, names: &[&str]) -> SyncReport {
        let only = only(names);
        let options = Options {
            only: Some(&only),
            ..Options::default()
        };
        sync_with(from, to, &options, &mut |_| {}).unwrap()
    }

    #[test]
    fn only_what_is_picked_goes_on_the_device() {
        let (from, to) = (output(), tempfile::tempdir().unwrap());
        let report = sync_only(from.path(), to.path(), &[ALL[1], ALL[3]]);
        assert_eq!(report.copied, [ALL[1], ALL[3]]);
        assert_eq!(device_files(to.path()), [ALL[1], ALL[3]]);
        assert_eq!(
            on_device(from.path(), to.path()).unwrap(),
            only(&[ALL[1], ALL[3]])
        );

        // The same pick again changes nothing.
        let report = sync_only(from.path(), to.path(), &[ALL[1], ALL[3]]);
        assert!(report.copied.is_empty() && report.removed.is_empty());
        assert_eq!(report.already_there, 2);

        // Another pick: what is not in it leaves. A file that belongs in
        // front of one that is there makes that one go again behind it.
        let report = sync_only(from.path(), to.path(), &[ALL[0], ALL[1], ALL[4]]);
        assert_eq!(report.copied, [ALL[0], ALL[1], ALL[4]]);
        assert_eq!(device_files(to.path()), [ALL[0], ALL[1], ALL[4]]);
        let first = to.path().join(ALL[0]);
        let second = to.path().join(ALL[1]);
        assert!(modified(&first) < modified(&second));

        // A collection of which nothing is picked leaves with its folder.
        let report = sync_only(from.path(), to.path(), &[ALL[4]]);
        assert_eq!(report.removed.len(), 2);
        assert_eq!(device_files(to.path()), [ALL[4]]);
        assert!(!to.path().join("01 First Show").exists());

        // Nothing picked empties the device of what fincast copied.
        write(&to.path().join("Own/mine.mp3"), b"mine");
        let report = sync_only(from.path(), to.path(), &[]);
        assert_eq!(report.removed, [ALL[4]]);
        assert_eq!(device_files(to.path()), ["Own/mine.mp3"]);

        // Without a pick everything goes on again.
        let report = run_sync(from.path(), to.path(), false, false);
        assert_eq!(report.copied, ALL);
    }

    #[test]
    fn a_pick_from_a_single_collection_leaves_the_others_alone() {
        let (from, to) = (output(), tempfile::tempdir().unwrap());
        run_sync(from.path(), to.path(), false, false);
        let second = from.path().join("02 Second Show");
        let report = sync_only(&second, to.path(), &[ALL[4]]);
        assert_eq!(report.removed, [ALL[3]]);
        assert_eq!(device_files(to.path()), [ALL[0], ALL[1], ALL[2], ALL[4]]);
        let report = sync_only(&second, to.path(), &[]);
        assert_eq!(report.removed, [ALL[4]]);
        assert_eq!(device_files(to.path()), [ALL[0], ALL[1], ALL[2]]);
        // On a device that never had it, nothing picked creates nothing.
        let empty = tempfile::tempdir().unwrap();
        let report = sync_only(&second, empty.path(), &[]);
        assert!(report.copied.is_empty());
        assert!(device_files(empty.path()).is_empty());
        assert!(!empty.path().join("02 Second Show").exists());
    }

    /// The audio a wipe looks at, as `folder/file`, sorted.
    fn audio(to: &Path) -> Vec<String> {
        audio_on(to)
            .unwrap()
            .files
            .iter()
            .map(|(folder, file)| relative(folder, file))
            .collect()
    }

    /// A device that holds a sync, and audio from elsewhere all over it.
    fn crowded() -> (tempfile::TempDir, tempfile::TempDir, [&'static str; 5]) {
        let (from, to) = (output(), tempfile::tempdir().unwrap());
        run_sync(from.path(), to.path(), false, false);
        let root = to.path();
        write(&root.join("loose.MP3"), b"loose");
        write(&root.join("Old Mix/one.mp3"), b"one");
        write(&root.join("Old Mix/Deep/two.flac"), b"two");
        write(&root.join("01 First Show/900 - Mine.m4a"), b"mine");
        write(&root.join("02 Second Show/001 - A.wav"), b"wav");
        // None of these is audio the device plays.
        write(&root.join("Old Mix/Deep/cover.jpg"), b"picture");
        write(&root.join("manual.pdf"), b"manual");
        write(&root.join(".Spotlight-V100/store.mp3"), b"hidden");
        write(&root.join("System Volume Information/x.mp3"), b"windows");
        write(&root.join("01 First Show/._001 - A.mp3"), b"finder");
        let strangers = [
            "01 First Show/900 - Mine.m4a",
            "02 Second Show/001 - A.wav",
            "Old Mix/Deep/two.flac",
            "Old Mix/one.mp3",
            "loose.MP3",
        ];
        (from, to, strangers)
    }

    #[test]
    fn a_wipe_empties_the_device_of_audio_and_writes_everything_again() {
        let (from, to, strangers) = crowded();
        let wipe = Options {
            wipe: true,
            ..Options::default()
        };
        // Without --wipe nothing fincast did not copy is touched.
        assert!(
            super::strangers(from.path(), to.path(), &Options::default())
                .unwrap()
                .is_empty()
        );
        let report = run_sync(from.path(), to.path(), false, false);
        assert!(report.copied.is_empty() && report.removed.is_empty());

        let mut named = super::strangers(from.path(), to.path(), &wipe).unwrap();
        named.sort();
        assert_eq!(named, strangers);

        // A dry run says so and leaves everything where it is.
        let before = device_files(to.path());
        let dry = Options {
            dry_run: true,
            ..wipe
        };
        let report = sync_with(from.path(), to.path(), &dry, &mut |_| {}).unwrap();
        assert_eq!(report.removed.len(), ALL.len() + strangers.len());
        assert_eq!(report.copied, ALL);
        assert_eq!(device_files(to.path()), before);
        assert!(to.path().join("loose.MP3").exists());

        let old = modified(&to.path().join(ALL[0]));
        std::thread::sleep(Duration::from_millis(20));
        let mut lines = Vec::new();
        let report =
            sync_with(from.path(), to.path(), &wipe, &mut |line| lines.push(line)).unwrap();
        assert_eq!(report.copied, ALL);
        assert_eq!(report.already_there, 0);
        assert_eq!(report.removed.len(), ALL.len() + strangers.len());
        assert!(
            lines.contains(&"remove   loose.MP3".to_owned()),
            "{lines:?}"
        );
        // Only fincast's files are left, written anew.
        assert_eq!(audio(to.path()), ALL);
        assert!(modified(&to.path().join(ALL[0])) >= old);
        for gone in ["loose.MP3", "Old Mix/one.mp3", "Old Mix/Deep/two.flac"] {
            assert!(!to.path().join(gone).exists(), "{gone}");
        }
        // What is not audio stays, and with it the folder it is in.
        for kept in [
            "manual.pdf",
            "Old Mix/Deep/cover.jpg",
            ".Spotlight-V100/store.mp3",
            "System Volume Information/x.mp3",
        ] {
            assert!(to.path().join(kept).exists(), "{kept}");
        }
        assert!(
            lines.contains(&"keep     Old Mix/Deep/ (it holds other files)".to_owned()),
            "{lines:?}"
        );

        // Wiped once, there is nothing foreign to ask about any more, and
        // every wipe still writes everything again.
        assert!(
            super::strangers(from.path(), to.path(), &wipe)
                .unwrap()
                .is_empty()
        );
        let report = sync_with(from.path(), to.path(), &wipe, &mut |_| {}).unwrap();
        assert_eq!(report.copied, ALL);
        assert_eq!(audio(to.path()), ALL);
    }

    #[test]
    fn a_wipe_with_a_pick_leaves_just_the_pick() {
        let (from, to, _) = crowded();
        std::fs::remove_file(to.path().join("manual.pdf")).unwrap();
        std::fs::remove_file(to.path().join("Old Mix/Deep/cover.jpg")).unwrap();
        let only = only(&[ALL[2], ALL[3]]);
        let options = Options {
            wipe: true,
            only: Some(&only),
            ..Options::default()
        };
        let report = sync_with(from.path(), to.path(), &options, &mut |_| {}).unwrap();
        assert_eq!(report.copied, [ALL[2], ALL[3]]);
        assert_eq!(audio(to.path()), [ALL[2], ALL[3]]);
        // The folders that held only audio have gone too.
        assert!(!to.path().join("Old Mix").exists());
        let folders = list(to.path(), |path, name| path.is_dir() && !is_hidden(name)).unwrap();
        assert_eq!(
            folders,
            [
                "01 First Show",
                "02 Second Show",
                "System Volume Information"
            ]
        );
    }

    #[test]
    fn a_wipe_from_a_single_collection_is_refused() {
        let (from, to) = (output(), tempfile::tempdir().unwrap());
        write(&to.path().join("Old Mix/one.mp3"), b"one");
        let wipe = Options {
            wipe: true,
            ..Options::default()
        };
        let second = from.path().join("02 Second Show");
        let error = sync_with(&second, to.path(), &wipe, &mut |_| {}).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("--wipe empties the whole device"),
            "{error}"
        );
        assert!(to.path().join("Old Mix/one.mp3").exists());
    }

    #[test]
    fn the_picking_list_shows_titles_lengths_and_what_is_on_the_device() {
        let from = output();
        let item = |id: &str, title: &str, files: &[&str]| ManifestItem {
            id: id.to_owned(),
            index: 1,
            title: title.to_owned(),
            files: files.iter().map(|file| (*file).to_owned()).collect(),
            published: None,
            source_url: None,
            backend: BackendKind::YtDlp,
            converted_at: None,
        };
        let mut manifest = Manifest::new(Collection {
            id: "show".to_owned(),
            title: "First Show".to_owned(),
            author: None,
            kind: CollectionKind::Feed,
            source: SourceKind::ApplePodcasts,
            url: "https://podcast.example/feed".to_owned(),
        });
        manifest.record(ManifestItem {
            published: Some(1_765_670_400),
            source_url: Some("https://podcast.example/a".to_owned()),
            converted_at: Some(1_765_756_800),
            ..item("a", "A: the full title", &["001 - A.mp3"])
        });
        manifest.record(item("b", "B", &["002 - B.mp3", "003 - C.mp3"]));
        let (folders, _) = wanted_folders(from.path(), None).unwrap();
        let first = &folders[0];
        let one = listed(first, &first.files[0], Some(&manifest), true);
        assert_eq!(one.title, "A: the full title");
        assert_eq!(one.date.as_deref(), Some("2025-12-14"));
        assert!(one.picked);
        let text = one.description.unwrap();
        assert!(text.starts_with("On the headphones now."), "{text}");
        assert!(text.contains("File: 001 - A.mp3 (1 KB)"), "{text}");
        assert!(text.contains("From: https://podcast.example/a"), "{text}");
        assert!(text.contains("Converted: 2025-12-15"), "{text}");
        // The parts of a split episode go by their own names.
        let part = listed(first, &first.files[2], Some(&manifest), false);
        assert_eq!(part.title, "C");
        assert_eq!((part.date, part.picked), (None, false));
        assert!(
            part.description
                .unwrap()
                .starts_with("Not on the headphones.")
        );
        // Without a manifest the file's name is all there is.
        let second = &folders[1];
        let plain = listed(second, &second.files[1], None, false);
        assert_eq!(plain.title, "B");
        // These are not real MP3 files, so they have no length.
        assert_eq!(plain.seconds, None);
    }

    #[test]
    fn preview_says_what_a_sync_would_do() {
        let (from, to) = (output(), tempfile::tempdir().unwrap());
        run_sync(from.path(), to.path(), false, false);
        write(&from.path().join("01 First Show/004 - D.mp3"), b"1d");
        std::fs::remove_dir_all(from.path().join("02 Second Show")).unwrap();
        write(&from.path().join("03 Third Show/001 - A.mp3"), b"3a");
        let preview = preview(from.path(), to.path()).unwrap();
        let states: Vec<(&str, u32, u32, bool)> = preview
            .folders
            .iter()
            .map(|f| (f.name.as_str(), f.total, f.to_copy, f.on_device))
            .collect();
        assert_eq!(
            states,
            [
                ("01 First Show", 4, 1, true),
                ("03 Third Show", 1, 1, false)
            ]
        );
        assert_eq!(preview.leaving, ["02 Second Show"]);
        assert_eq!(preview.to_remove, 2);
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
