//! `fincast list`, `move`, `rename` and `remove`: looking after the output
//! directory.
//!
//! The output directory is the one place to arrange things: what it holds,
//! sorted by name, is what `fincast sync` puts on the device, in that order.
//! These commands change it the way a file manager could (nothing here is
//! needed for `sync` to work), but they keep the numbers in front of the
//! names tidy and the per-folder manifest in step.

use std::collections::BTreeMap;
use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, bail};
use fincast_core::naming;

use crate::args::{ListArgs, MoveArgs, RemoveArgs, RenameArgs};
use crate::config::Config;
use crate::device;
use crate::outcome::Outcome;
use crate::sink::{load_manifest, save_manifest};
use crate::sync::{self, is_hidden, mp3_files};

/// One folder of the output directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folder {
    /// The folder's name.
    pub name: String,
    /// Its MP3 files, sorted: the play order.
    pub files: Vec<String>,
}

/// What a command line argument points at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Target {
    Folder(usize),
    File(usize, usize),
}

fn done() -> Outcome {
    Outcome {
        succeeded: 1,
        ..Outcome::default()
    }
}

fn root_of(output: Option<&PathBuf>, config: &Config) -> PathBuf {
    output.cloned().unwrap_or_else(|| config.output_dir())
}

/// The folders of an output directory, in play order.
pub fn read(root: &Path) -> anyhow::Result<Vec<Folder>> {
    if !root.is_dir() {
        bail!(
            "{} does not exist yet (`fincast convert` creates it, or pass -o)",
            root.display()
        );
    }
    sync::list(root, |path, name| path.is_dir() && !is_hidden(name))?
        .into_iter()
        .map(|name| {
            let files = mp3_files(&root.join(&name))?;
            Ok(Folder { name, files })
        })
        .collect()
}

/// Picks one of `names` by its position in the list (from 1), its exact
/// name, or a part of its name.
fn pick(names: &[String], what: &str, kind: &str) -> anyhow::Result<usize> {
    let what = what.trim();
    if let Ok(position) = what.parse::<usize>() {
        if (1..=names.len()).contains(&position) {
            return Ok(position - 1);
        }
        bail!(
            "there is no {kind} number {position} (there are {})",
            names.len()
        );
    }
    if let Some(index) = names.iter().position(|name| name == what) {
        return Ok(index);
    }
    let needle = what.to_lowercase();
    let matches: Vec<usize> = names
        .iter()
        .enumerate()
        .filter(|(_, name)| name.to_lowercase().contains(&needle))
        .map(|(index, _)| index)
        .collect();
    match matches.as_slice() {
        [index] => Ok(*index),
        [] => bail!("no {kind} matches \"{what}\" (`fincast list` shows what is there)"),
        several => {
            let found: Vec<String> = several
                .iter()
                .map(|index| format!("  {}  {}", index + 1, names[*index]))
                .collect();
            bail!(
                "\"{what}\" matches several {kind}s; use the number in front:\n{}",
                found.join("\n")
            )
        }
    }
}

/// Understands `FOLDER` and `FOLDER/FILE`, each a number from `fincast list`,
/// a name or a part of one, as well as a path into the output directory.
fn resolve(root: &Path, folders: &[Folder], what: &str) -> anyhow::Result<Target> {
    let names: Vec<String> = folders.iter().map(|folder| folder.name.clone()).collect();
    if let (Ok(path), Ok(root)) = (Path::new(what).canonicalize(), root.canonicalize())
        && let Ok(inside) = path.strip_prefix(&root)
    {
        let parts: Vec<String> = inside
            .components()
            .map(|part| part.as_os_str().to_string_lossy().into_owned())
            .collect();
        let folder = |name: &String| names.iter().position(|known| known == name);
        match parts.as_slice() {
            [name] => {
                if let Some(index) = folder(name) {
                    return Ok(Target::Folder(index));
                }
            }
            [name, file] => {
                if let Some(index) = folder(name)
                    && let Some(position) = folders[index].files.iter().position(|f| f == file)
                {
                    return Ok(Target::File(index, position));
                }
            }
            _ => {}
        }
    }
    let what = what.trim().trim_end_matches('/');
    match what.split_once('/') {
        None => Ok(Target::Folder(pick(&names, what, "folder")?)),
        Some((folder, file)) => {
            let index = pick(&names, folder, "folder")?;
            let position = pick(&folders[index].files, file, "file")?;
            Ok(Target::File(index, position))
        }
    }
}

pub(crate) fn human_size(bytes: u64) -> String {
    const MB: f64 = 1024.0 * 1024.0;
    let megabytes = bytes as f64 / MB;
    if megabytes >= 1024.0 {
        format!("{:.1} GB", megabytes / 1024.0)
    } else if megabytes >= 10.0 {
        format!("{megabytes:.0} MB")
    } else if megabytes >= 0.1 {
        format!("{megabytes:.1} MB")
    } else {
        format!("{} KB", bytes.div_ceil(1024))
    }
}

fn size_of(path: &Path) -> u64 {
    std::fs::metadata(path).map(|meta| meta.len()).unwrap_or(0)
}

pub(crate) fn files_word(count: usize) -> String {
    if count == 1 {
        "1 file".to_owned()
    } else {
        format!("{count} files")
    }
}

/// The device to compare with: the one given, else the one that is mounted.
fn device_for(to: Option<&PathBuf>) -> Option<PathBuf> {
    match to {
        Some(path) => Some(path.clone()),
        None => {
            let mut mounted = device::find_mounted();
            (mounted.len() == 1).then(|| mounted.remove(0))
        }
    }
}

pub fn list(args: &ListArgs, config: &Config) -> anyhow::Result<Outcome> {
    let root = root_of(args.output.as_ref(), config);
    let folders = read(&root)?;
    if let Some(what) = &args.folder {
        let Target::Folder(index) = resolve(&root, &folders, what)? else {
            bail!("\"{what}\" is a file; `fincast list` takes a folder");
        };
        print_files(&root, &folders[index]);
        return Ok(done());
    }

    println!("{}", root.display());
    if folders.is_empty() {
        println!("  nothing here yet: `fincast convert <URL>` fills it");
        return Ok(done());
    }
    let preview = match device_for(args.to.as_ref()) {
        Some(device) => match sync::preview(&root, &device) {
            Ok(preview) => Some((device, preview)),
            Err(error) => {
                println!(
                    "  (the device at {} was not compared: {error:#})",
                    device.display()
                );
                None
            }
        },
        None => None,
    };
    let width = folders.iter().map(|f| f.name.len()).max().unwrap_or(0);
    for (position, folder) in folders.iter().enumerate() {
        let bytes: u64 = folder
            .files
            .iter()
            .map(|file| size_of(&root.join(&folder.name).join(file)))
            .sum();
        let status = preview.as_ref().map(|(_, preview)| {
            if preview.skipped.contains(&folder.name) {
                return "other files are in the way on the device".to_owned();
            }
            match preview.folders.iter().find(|f| f.name == folder.name) {
                Some(state) if state.to_copy == 0 => "on the device".to_owned(),
                Some(state) => format!("{} to copy", files_word(state.to_copy as usize)),
                None => "empty".to_owned(),
            }
        });
        println!(
            "{:>3}  {:<width$}  {:>9}  {:>8}  {}",
            position + 1,
            folder.name,
            files_word(folder.files.len()),
            human_size(bytes),
            status.unwrap_or_default()
        );
    }
    match &preview {
        Some((device, preview)) => {
            let to_copy: u32 = preview.folders.iter().map(|f| f.to_copy).sum();
            for folder in &preview.leaving {
                println!("  -  {folder}  is only on the device");
            }
            if to_copy == 0 && preview.to_remove == 0 && preview.skipped.is_empty() {
                println!("{} is up to date.", device.display());
            } else {
                println!(
                    "The next `fincast sync` copies {} to {} and takes {} off it.",
                    files_word(to_copy as usize),
                    device.display(),
                    files_word(preview.to_remove as usize)
                );
            }
        }
        None if args.to.is_none() => {
            println!("The device is not connected, so this shows the folder only.");
        }
        None => {}
    }
    println!("`fincast list <number>` shows the files of a folder.");
    Ok(done())
}

fn print_files(root: &Path, folder: &Folder) {
    println!("{}", folder.name);
    if folder.files.is_empty() {
        println!("  no MP3 files");
    }
    for (position, file) in folder.files.iter().enumerate() {
        let bytes = size_of(&root.join(&folder.name).join(file));
        println!("{:>4}  {:>8}  {file}", position + 1, human_size(bytes));
    }
}

/// Splits `012 - Title.mp3` into its number and the rest.
pub(crate) fn split_file_number(name: &str) -> (Option<u32>, &str) {
    match name.split_once(" - ") {
        Some((number, rest))
            if !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()) =>
        {
            (number.parse().ok(), rest)
        }
        _ => (None, name),
    }
}

/// A folder's name without its number.
fn folder_title(name: &str) -> &str {
    match (naming::folder_index(name), name.split_once(' ')) {
        (Some(_), Some((_, rest))) => rest,
        _ => name,
    }
}

/// New names for folders in their new order: `01 …`, `02 …`.
fn renumbered_folders(order: &[String]) -> Vec<(String, String)> {
    order
        .iter()
        .zip(1u32..)
        .map(|(old, number)| (old.clone(), format!("{number:02} {}", folder_title(old))))
        .collect()
}

/// New names for files in their new order. Neighbours that shared a number
/// (the parts of one split item) share the new number too.
fn renumbered_files(order: &[String]) -> Vec<(String, String)> {
    let mut numbers = Vec::with_capacity(order.len());
    let mut number = 0u32;
    let mut previous: Option<u32> = None;
    for name in order {
        let old = split_file_number(name).0;
        if old.is_none() || old != previous || number == 0 {
            number += 1;
        }
        previous = old;
        numbers.push(number);
    }
    let width = naming::index_width(number);
    order
        .iter()
        .zip(numbers)
        .map(|(old, number)| {
            let rest = split_file_number(old).1;
            (old.clone(), format!("{number:0width$} - {rest}"))
        })
        .collect()
}

/// Renames entries of `dir`. Names may swap, so a name that is still taken
/// waits, and a ring of names is opened by parking one under a spare name
/// (a visible one: nothing is ever hidden if this is cut short).
fn rename_all(dir: &Path, renames: &[(String, String)]) -> anyhow::Result<()> {
    let mut pending: Vec<(String, String)> = renames
        .iter()
        .filter(|(old, new)| old != new)
        .cloned()
        .collect();
    for (_, new) in &pending {
        let frees_up = pending.iter().any(|(old, _)| old.eq_ignore_ascii_case(new));
        if dir.join(new).exists() && !frees_up {
            bail!("\"{new}\" is already taken in {}", dir.display());
        }
    }
    let mut spare = 0;
    while !pending.is_empty() {
        let before = pending.len();
        let mut waiting = Vec::new();
        for (old, new) in pending {
            let taken = dir.join(&new).exists() && !old.eq_ignore_ascii_case(&new);
            if taken {
                waiting.push((old, new));
                continue;
            }
            std::fs::rename(dir.join(&old), dir.join(&new))
                .with_context(|| format!("could not rename \"{old}\" to \"{new}\""))?;
        }
        pending = waiting;
        if pending.len() == before {
            // Every remaining name waits for another one: park the first.
            let (old, _) = &pending[0];
            let parked = loop {
                spare += 1;
                let name = format!("{old} (moving {spare})");
                if !dir.join(&name).exists() {
                    break name;
                }
            };
            std::fs::rename(dir.join(old), dir.join(&parked))
                .with_context(|| format!("could not rename \"{old}\""))?;
            pending[0].0 = parked;
        }
    }
    Ok(())
}

/// Brings a folder's manifest in line with its files after renames and
/// removals. Items without files stay listed (so they are not fetched again)
/// with number 0.
fn update_manifest(dir: &Path, renames: &BTreeMap<String, String>) -> anyhow::Result<()> {
    let Some(mut manifest) = load_manifest(dir)? else {
        return Ok(());
    };
    for item in &mut manifest.items {
        let files: Vec<String> = item
            .files
            .iter()
            .map(|file| renames.get(file).unwrap_or(file).clone())
            .filter(|file| dir.join(file).is_file())
            .collect();
        item.index = files
            .first()
            .and_then(|file| split_file_number(file).0)
            .unwrap_or(if files.is_empty() { 0 } else { item.index });
        item.files = files;
    }
    save_manifest(dir, &manifest)?;
    Ok(())
}

fn moved<T: Clone>(items: &[T], from: usize, position: usize) -> Vec<T> {
    let mut items = items.to_vec();
    let item = items.remove(from);
    let to = (position.max(1) - 1).min(items.len());
    items.insert(to, item);
    items
}

pub fn move_to(args: &MoveArgs, config: &Config) -> anyhow::Result<Outcome> {
    let root = root_of(args.output.as_ref(), config);
    let folders = read(&root)?;
    match resolve(&root, &folders, &args.what)? {
        Target::Folder(index) => {
            let names: Vec<String> = folders.iter().map(|f| f.name.clone()).collect();
            let renames = renumbered_folders(&moved(&names, index, args.position as usize));
            rename_all(&root, &renames)?;
            println!("Folders now play in this order:");
            for (_, new) in &renames {
                println!("  {new}");
            }
        }
        Target::File(index, position) => {
            let folder = &folders[index];
            let dir = root.join(&folder.name);
            let renames = renumbered_files(&moved(&folder.files, position, args.position as usize));
            rename_all(&dir, &renames)?;
            update_manifest(&dir, &renames.iter().cloned().collect())?;
            println!("{} now plays in this order:", folder.name);
            for (_, new) in &renames {
                println!("  {new}");
            }
        }
    }
    println!(
        "`fincast sync` puts the device in the same order (it writes again what comes after the first change)."
    );
    Ok(done())
}

pub fn rename(args: &RenameArgs, config: &Config) -> anyhow::Result<Outcome> {
    let root = root_of(args.output.as_ref(), config);
    let folders = read(&root)?;
    let Target::Folder(index) = resolve(&root, &folders, &args.folder)? else {
        bail!("only folders can be renamed");
    };
    let old = &folders[index].name;
    let new = match naming::folder_index(old) {
        Some(number) => naming::folder_name(number, &args.name),
        None => naming::sanitize(&args.name),
    };
    if folder_title(&new).is_empty() || new.is_empty() {
        bail!("\"{}\" leaves no usable name", args.name);
    }
    if new == *old {
        println!("\"{old}\" already has that name.");
        return Ok(done());
    }
    if root.join(&new).exists() && !new.eq_ignore_ascii_case(old) {
        bail!("there already is a folder called \"{new}\"");
    }
    std::fs::rename(root.join(old), root.join(&new))
        .with_context(|| format!("could not rename \"{old}\""))?;
    println!("\"{old}\" is now \"{new}\".");
    Ok(done())
}

/// Asks before deleting. Without a terminal there is nobody to ask, so the
/// caller has to pass `--yes`.
pub(crate) fn confirmed(question: &str, yes: bool) -> anyhow::Result<bool> {
    if yes {
        return Ok(true);
    }
    let stdin = std::io::stdin();
    if !stdin.is_terminal() {
        bail!("nothing was removed: pass --yes to remove without being asked");
    }
    print!("{question} [y/N] ");
    std::io::stdout().flush().ok();
    let mut answer = String::new();
    stdin.lock().read_line(&mut answer)?;
    Ok(matches!(answer.trim().to_lowercase().as_str(), "y" | "yes"))
}

pub fn remove(args: &RemoveArgs, config: &Config) -> anyhow::Result<Outcome> {
    let root = root_of(args.output.as_ref(), config);
    let folders = read(&root)?;
    let mut targets = Vec::new();
    for what in &args.what {
        let target = resolve(&root, &folders, what)?;
        if !targets.contains(&target) {
            targets.push(target);
        }
    }
    // A file inside a folder that goes anyway needs no mention.
    let whole: Vec<usize> = targets
        .iter()
        .filter_map(|target| match target {
            Target::Folder(index) => Some(*index),
            Target::File(..) => None,
        })
        .collect();
    targets.retain(|target| match target {
        Target::Folder(_) => true,
        Target::File(index, _) => !whole.contains(index),
    });

    println!("To remove from {}:", root.display());
    for target in &targets {
        match target {
            Target::Folder(index) => println!(
                "  {}/  ({})",
                folders[*index].name,
                files_word(folders[*index].files.len())
            ),
            Target::File(index, position) => println!(
                "  {}/{}",
                folders[*index].name, folders[*index].files[*position]
            ),
        }
    }
    if !confirmed("Remove them?", args.yes)? {
        println!("Nothing was removed.");
        return Ok(done());
    }

    let mut touched = Vec::new();
    for target in &targets {
        match target {
            Target::Folder(index) => {
                let dir = root.join(&folders[*index].name);
                std::fs::remove_dir_all(&dir)
                    .with_context(|| format!("could not remove {}", dir.display()))?;
            }
            Target::File(index, position) => {
                let dir = root.join(&folders[*index].name);
                let path = dir.join(&folders[*index].files[*position]);
                std::fs::remove_file(&path)
                    .with_context(|| format!("could not remove {}", path.display()))?;
                if !touched.contains(&dir) {
                    touched.push(dir);
                }
            }
        }
    }
    for dir in &touched {
        update_manifest(dir, &BTreeMap::new())?;
    }
    println!("Removed. The device loses them at the next `fincast sync`.");
    if !touched.is_empty() {
        println!(
            "fincast remembers removed episodes and does not fetch them again \
             (`fincast convert --force` brings them back)."
        );
    }
    Ok(done())
}

#[cfg(test)]
mod tests {
    use fincast_core::{
        BackendKind, Collection, CollectionKind, Manifest, ManifestItem, SourceKind,
    };

    use super::*;

    fn write(path: &Path, bytes: &[u8]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    fn names(folders: &[Folder]) -> Vec<&str> {
        folders.iter().map(|f| f.name.as_str()).collect()
    }

    fn library() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for file in ["001 - Alpha.mp3", "002 - Beta.mp3", "003 - Gamma.mp3"] {
            write(&root.join("01 Morning Show").join(file), b"x");
        }
        write(&root.join("02 Design Talks/001 - Part 1.mp3"), b"x");
        write(&root.join("03 Evening Show/001 - One.mp3"), b"x");
        write(&root.join(".hidden/001 - X.mp3"), b"x");
        dir
    }

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_owned()).collect()
    }

    #[test]
    fn targets_are_found_by_number_name_part_or_path() {
        let dir = library();
        let root = dir.path();
        let folders = read(root).unwrap();
        assert_eq!(
            names(&folders),
            ["01 Morning Show", "02 Design Talks", "03 Evening Show"]
        );
        let find = |what: &str| resolve(root, &folders, what);
        assert_eq!(find("2").unwrap(), Target::Folder(1));
        assert_eq!(find("design").unwrap(), Target::Folder(1));
        assert_eq!(find("03 Evening Show").unwrap(), Target::Folder(2));
        assert_eq!(find("1/3").unwrap(), Target::File(0, 2));
        assert_eq!(find("morning/beta").unwrap(), Target::File(0, 1));
        assert_eq!(find("3/").unwrap(), Target::Folder(2));
        let path = root.join("01 Morning Show/002 - Beta.mp3");
        assert_eq!(find(path.to_str().unwrap()).unwrap(), Target::File(0, 1));
        let path = root.join("02 Design Talks");
        assert_eq!(find(path.to_str().unwrap()).unwrap(), Target::Folder(1));

        let several = find("show").unwrap_err().to_string();
        assert!(
            several.contains("1  01 Morning Show") && several.contains("3  03 Evening Show"),
            "{several}"
        );
        assert!(find("nothing like it").is_err());
        assert!(find("7").unwrap_err().to_string().contains("there are 3"));
        assert!(find("1/9").is_err());
    }

    #[test]
    fn folders_are_renumbered_in_their_new_order() {
        let order = strings(&["03 Evening Show", "01 Morning Show", "Mix", "2 Fast"]);
        let renamed: Vec<String> = renumbered_folders(&order)
            .into_iter()
            .map(|(_, new)| new)
            .collect();
        // Only a fincast-style number is replaced; other names get one.
        assert_eq!(
            renamed,
            ["01 Evening Show", "02 Morning Show", "03 Mix", "04 2 Fast"]
        );
    }

    #[test]
    fn files_are_renumbered_and_split_parts_stay_together() {
        let order = strings(&[
            "007 - Late.mp3",
            "002 - Long (part 01 of 02).mp3",
            "002 - Long (part 02 of 02).mp3",
            "loose.mp3",
            "001 - First.mp3",
        ]);
        let renamed: Vec<String> = renumbered_files(&order)
            .into_iter()
            .map(|(_, new)| new)
            .collect();
        assert_eq!(
            renamed,
            [
                "001 - Late.mp3",
                "002 - Long (part 01 of 02).mp3",
                "002 - Long (part 02 of 02).mp3",
                "003 - loose.mp3",
                "004 - First.mp3",
            ]
        );
    }

    #[test]
    fn moving_a_position() {
        let items = ["a", "b", "c", "d"];
        assert_eq!(moved(&items, 3, 1), ["d", "a", "b", "c"]);
        assert_eq!(moved(&items, 0, 4), ["b", "c", "d", "a"]);
        assert_eq!(moved(&items, 1, 3), ["a", "c", "b", "d"]);
        assert_eq!(moved(&items, 1, 99), ["a", "c", "d", "b"]);
        assert_eq!(moved(&items, 2, 3), items);
    }

    #[test]
    fn renames_that_swap_names_all_arrive() {
        let dir = tempfile::tempdir().unwrap();
        for (name, content) in [("01 Show", "first"), ("02 Show", "second"), ("03 X", "x")] {
            write(&dir.path().join(name).join("f.mp3"), content.as_bytes());
        }
        let renames = [
            ("01 Show".to_owned(), "02 Show".to_owned()),
            ("02 Show".to_owned(), "01 Show".to_owned()),
            ("03 X".to_owned(), "03 X".to_owned()),
        ];
        rename_all(dir.path(), &renames).unwrap();
        let read_back = |name: &str| std::fs::read_to_string(dir.path().join(name).join("f.mp3"));
        assert_eq!(read_back("01 Show").unwrap(), "second");
        assert_eq!(read_back("02 Show").unwrap(), "first");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 3);
    }

    fn item(id: &str, index: u32, file: &str) -> ManifestItem {
        ManifestItem {
            id: id.into(),
            index,
            title: id.into(),
            files: vec![file.into()],
            published: None,
            source_url: None,
            backend: BackendKind::YtDlp,
            converted_at: None,
        }
    }

    #[test]
    fn the_manifest_follows_moves_and_removals() {
        let dir = library();
        let folder = dir.path().join("01 Morning Show");
        let mut manifest = Manifest::new(Collection {
            id: "feed:morning".into(),
            title: "Morning Show".into(),
            author: None,
            kind: CollectionKind::Feed,
            source: SourceKind::Other,
            url: "https://example.org/feed".into(),
        });
        manifest.record(item("a", 1, "001 - Alpha.mp3"));
        manifest.record(item("b", 2, "002 - Beta.mp3"));
        manifest.record(item("c", 3, "003 - Gamma.mp3"));
        save_manifest(&folder, &manifest).unwrap();

        // Gamma to the front.
        let renames = renumbered_files(&moved(
            &strings(&["001 - Alpha.mp3", "002 - Beta.mp3", "003 - Gamma.mp3"]),
            2,
            1,
        ));
        rename_all(&folder, &renames).unwrap();
        update_manifest(&folder, &renames.iter().cloned().collect()).unwrap();
        assert_eq!(
            mp3_files(&folder).unwrap(),
            ["001 - Gamma.mp3", "002 - Alpha.mp3", "003 - Beta.mp3"]
        );
        let manifest = load_manifest(&folder).unwrap().unwrap();
        let listed: Vec<(&str, u32, &str)> = manifest
            .items
            .iter()
            .map(|item| (item.id.as_str(), item.index, item.files[0].as_str()))
            .collect();
        assert_eq!(
            listed,
            [
                ("a", 2, "002 - Alpha.mp3"),
                ("b", 3, "003 - Beta.mp3"),
                ("c", 1, "001 - Gamma.mp3")
            ]
        );

        // Beta is deleted: it stays known, without a number or files.
        std::fs::remove_file(folder.join("003 - Beta.mp3")).unwrap();
        update_manifest(&folder, &BTreeMap::new()).unwrap();
        let manifest = load_manifest(&folder).unwrap().unwrap();
        assert!(manifest.contains("b"));
        let beta = manifest.items.iter().find(|item| item.id == "b").unwrap();
        assert_eq!((beta.index, beta.files.len()), (0, 0));
        assert_eq!(manifest.last_index(), 2);
    }

    #[test]
    fn sizes_read_well() {
        assert_eq!(human_size(0), "0 KB");
        assert_eq!(human_size(2000), "2 KB");
        assert_eq!(human_size(3 * 1024 * 1024), "3.0 MB");
        assert_eq!(human_size(28 * 1024 * 1024), "28 MB");
        assert_eq!(human_size(1536 * 1024 * 1024), "1.5 GB");
    }
}
