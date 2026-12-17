//! The documentation: `README.md` and the pages in `docs/`, which are also
//! built into the website (`site/book.toml`).
//!
//! Checked here, without any tool and without the network: every page is in
//! the table of contents, and every link from one page to another leads to a
//! file, and to a heading in it, that exists.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// The pages in `docs/`, by file name.
fn pages() -> BTreeSet<String> {
    std::fs::read_dir(repo().join("docs"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".md"))
        .collect()
}

/// The lines of a page that are not inside a code block.
fn prose(text: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    let mut in_code = false;
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            in_code = !in_code;
        } else if !in_code {
            lines.push(line);
        }
    }
    lines
}

/// Where the links of a page lead: what stands between `](` and `)`, and in
/// `src="…"` and `href="…"`.
fn targets(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    for line in prose(text) {
        for (open, close) in [("](", ')'), ("src=\"", '"'), ("href=\"", '"')] {
            let mut rest = line;
            while let Some(at) = rest.find(open) {
                rest = &rest[at + open.len()..];
                let Some(end) = rest.find(close) else { break };
                found.push(rest[..end].to_string());
                rest = &rest[end..];
            }
        }
    }
    found
}

/// The address of a heading, the way GitHub and mdBook both make it: small
/// letters, spaces as hyphens, everything else but letters, digits, `-` and
/// `_` left out.
fn anchor(heading: &str) -> String {
    heading
        .trim()
        .to_lowercase()
        .chars()
        .filter_map(|c| match c {
            ' ' => Some('-'),
            c if c.is_alphanumeric() || c == '-' || c == '_' => Some(c),
            _ => None,
        })
        .collect()
}

fn anchors(text: &str) -> BTreeSet<String> {
    prose(text)
        .into_iter()
        .filter(|line| line.starts_with('#'))
        .map(|line| anchor(line.trim_start_matches('#')))
        .collect()
}

#[test]
fn every_page_is_in_the_table_of_contents() {
    let summary = read(&repo().join("docs/SUMMARY.md"));
    let listed: BTreeSet<String> = targets(&summary).into_iter().collect();
    for page in &listed {
        assert!(
            repo().join("docs").join(page).is_file(),
            "docs/SUMMARY.md lists {page}, which is not there"
        );
    }
    let mut missing: Vec<String> = pages().difference(&listed).cloned().collect();
    missing.retain(|page| page != "SUMMARY.md");
    assert!(
        missing.is_empty(),
        "not in docs/SUMMARY.md, so not part of the website: {missing:?}"
    );
}

#[test]
fn links_between_the_pages_lead_somewhere() {
    let mut files = vec![repo().join("README.md")];
    files.extend(pages().iter().map(|page| repo().join("docs").join(page)));
    let mut broken = Vec::new();
    for file in &files {
        let text = read(file);
        let folder = file.parent().unwrap();
        for target in targets(&text) {
            if target.contains("://") || target.starts_with("mailto:") {
                continue;
            }
            let (path, fragment) = match target.split_once('#') {
                Some((path, fragment)) => (path, Some(fragment)),
                None => (target.as_str(), None),
            };
            let aim = if path.is_empty() {
                file.clone()
            } else {
                folder.join(path)
            };
            let name = file.strip_prefix(repo()).unwrap_or(file).display();
            if !aim.exists() {
                broken.push(format!("{name}: {target} (no such file)"));
                continue;
            }
            // GitHub's marker for a picture's light or dark version, not a heading.
            let Some(fragment) = fragment.filter(|f| !f.starts_with("gh-")) else {
                continue;
            };
            if aim.is_file() && !anchors(&read(&aim)).contains(fragment) {
                broken.push(format!("{name}: {target} (no such heading)"));
            }
        }
    }
    assert!(broken.is_empty(), "{broken:#?}");
}

/// The website takes its pages from `docs/`, so a link that leaves that
/// folder works on GitHub and is dead on the website.
#[test]
fn pages_link_only_inside_docs() {
    for page in pages() {
        for target in targets(&read(&repo().join("docs").join(&page))) {
            assert!(
                !target.starts_with(".."),
                "docs/{page}: {target} leaves docs/ and would be dead on the website"
            );
        }
    }
}

/// The address of the website, as the pages on crates.io link to it.
const SITE: &str = "https://adaschevici.github.io/fincast/";

/// Each crate has a `README.md` that crates.io shows as the crate's page.
/// Nothing of the repository is next to it there, so every link has to be a
/// whole address; and where it leads to the website, to a page and a heading
/// that exist.
#[test]
fn the_pages_shown_on_crates_io_link_with_whole_addresses() {
    let crates = repo().join("crates");
    let mut broken = Vec::new();
    let mut seen = 0;
    for entry in std::fs::read_dir(&crates).unwrap() {
        let folder = entry.unwrap().path();
        if !folder.join("Cargo.toml").is_file() {
            continue;
        }
        let file = folder.join("README.md");
        let name = file
            .strip_prefix(repo())
            .unwrap_or(&file)
            .display()
            .to_string();
        seen += 1;
        for target in targets(&read(&file)) {
            if !target.starts_with("https://") {
                broken.push(format!("{name}: {target} (not a whole address)"));
                continue;
            }
            let Some(rest) = target.strip_prefix(SITE) else {
                continue;
            };
            let (path, fragment) = match rest.split_once('#') {
                Some((path, fragment)) => (path, Some(fragment)),
                None => (rest, None),
            };
            // The website has every page of docs/ as .html and every other
            // file under its own name; its first page is docs/README.md.
            let source = match path.strip_suffix(".html") {
                Some(page) => format!("{page}.md"),
                None if path.is_empty() => "README.md".to_string(),
                None => path.to_string(),
            };
            let aim = repo().join("docs").join(&source);
            if !aim.is_file() {
                broken.push(format!("{name}: {target} (no docs/{source})"));
                continue;
            }
            if let Some(fragment) = fragment
                && !anchors(&read(&aim)).contains(fragment)
            {
                broken.push(format!("{name}: {target} (no such heading)"));
            }
        }
    }
    assert!(seen > 0);
    assert!(broken.is_empty(), "{broken:#?}");
}

#[test]
fn headings_get_the_addresses_links_use() {
    assert_eq!(anchor(" `convert` options"), "convert-options");
    assert_eq!(
        anchor(" Alternative: fincast inside the container too"),
        "alternative-fincast-inside-the-container-too"
    );
    assert_eq!(
        anchor(" A mix: one file per song"),
        "a-mix-one-file-per-song"
    );
}
